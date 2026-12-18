import { eq } from "drizzle-orm";
import { NextResponse } from "next/server";
import { db } from "@/db";
import { documents, revisions } from "@/db/schema";
import { countBlocks, validateSpec, type DocumentSpec } from "@/lib/spec";

export const dynamic = "force-dynamic";

interface Params {
  params: Promise<{ id: string }>;
}

/** Полный документ вместе с `spec` (для редактора). */
export async function GET(_req: Request, ctx: Params) {
  const { id } = await ctx.params;
  const [row] = await db.select().from(documents).where(eq(documents.id, id)).limit(1);
  if (!row) return NextResponse.json({ error: "Документ не найден" }, { status: 404 });
  return NextResponse.json({ document: row });
}

interface Edit {
  blockId: string;
  text: string;
}

/**
 * Правка блоков: снимок ревизии → применение изменений → обновление счётчиков.
 */
export async function PATCH(req: Request, ctx: Params) {
  const { id } = await ctx.params;
  const body = (await req.json()) as { edits?: Edit[]; title?: string; note?: string };

  const [row] = await db.select().from(documents).where(eq(documents.id, id)).limit(1);
  if (!row) return NextResponse.json({ error: "Документ не найден" }, { status: 404 });

  const spec: DocumentSpec = structuredClone(row.spec);
  const edits = body.edits ?? [];
  let applied = 0;

  for (const edit of edits) {
    for (const page of spec.pages) {
      const block = page.blocks.find((candidate) => candidate.id === edit.blockId);
      if (block) {
        block.text = edit.text;
        block.spans =
          block.spans.length > 0
            ? block.spans.map((span, index) =>
                index === 0 ? { ...span, text: edit.text } : span,
              )
            : [
                {
                  text: edit.text,
                  bold: false,
                  italic: false,
                  lang: null,
                  note_ref: null,
                },
              ];
        applied += 1;
        break;
      }
    }
  }

  if (body.title !== undefined && body.title.trim()) spec.title = body.title.trim();

  const errors = validateSpec(spec);
  if (errors.length > 0) {
    return NextResponse.json({ error: errors.join("; ") }, { status: 422 });
  }

  if (applied > 0 || body.title !== undefined) {
    await db.insert(revisions).values({
      documentId: row.id,
      spec: row.spec,
      note: body.note ?? (applied > 0 ? `правка блоков: ${applied}` : "смена заголовка"),
    });

    const [updated] = await db
      .update(documents)
      .set({
        spec,
        title: spec.title,
        blockCount: countBlocks(spec),
      })
      .where(eq(documents.id, id))
      .returning();

    return NextResponse.json({ document: updated, applied });
  }

  return NextResponse.json({ document: row, applied: 0 });
}

export async function DELETE(_req: Request, ctx: Params) {
  const { id } = await ctx.params;
  await db.delete(documents).where(eq(documents.id, id));
  return NextResponse.json({ ok: true });
}
