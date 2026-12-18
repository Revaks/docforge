import { desc, eq } from "drizzle-orm";
import { NextResponse } from "next/server";
import { db } from "@/db";
import { documents } from "@/db/schema";
import { readDocx } from "@/lib/docx-read";
import { readPdf } from "@/lib/pdf-read";
import { saveUpload } from "@/lib/storage";
import { countBlocks } from "@/lib/spec";

export const dynamic = "force-dynamic";

/** Список документов (без тяжёлого `spec`). */
export async function GET() {
  const rows = await db
    .select({
      id: documents.id,
      name: documents.name,
      kind: documents.kind,
      title: documents.title,
      language: documents.language,
      pageCount: documents.pageCount,
      blockCount: documents.blockCount,
      createdAt: documents.createdAt,
    })
    .from(documents)
    .orderBy(desc(documents.createdAt));
  return NextResponse.json({ documents: rows });
}

function extensionOf(name: string): string {
  const parts = name.toLowerCase().split(".");
  return parts.length > 1 ? parts[parts.length - 1] : "";
}

/** Загрузка файла и разбор в `DocumentSpec`. */
export async function POST(req: Request) {
  const form = await req.formData();
  const file = form.get("file");
  const language = String(form.get("language") ?? "ru") || "ru";

  if (!(file instanceof File)) {
    return NextResponse.json({ error: "Файл не передан" }, { status: 400 });
  }

  const ext = extensionOf(file.name);
  if (ext === "png" || ext === "jpg" || ext === "jpeg" || ext === "webp" || ext === "tif" || ext === "tiff") {
    return NextResponse.json(
      { error: "Изображения оцифровываются в разделе «Оцифровка»" },
      { status: 400 },
    );
  }
  if (ext !== "pdf" && ext !== "docx") {
    return NextResponse.json(
      { error: `Формат .${ext || "?"} не поддерживается. Нужны .pdf или .docx` },
      { status: 400 },
    );
  }

  try {
    const bytes = new Uint8Array(await file.arrayBuffer());
    const spec = ext === "pdf" ? await readPdf(bytes, file.name) : await readDocx(bytes, file.name);
    spec.language = language;
    const stored = saveUpload(file.name, bytes);

    const [row] = await db
      .insert(documents)
      .values({
        name: file.name,
        kind: ext,
        title: spec.title || file.name,
        language,
        spec,
        pageCount: spec.pages.length,
        blockCount: countBlocks(spec),
        sourcePath: stored.relative,
      })
      .returning();

    if (!row) {
      return NextResponse.json({ error: "Не удалось сохранить документ" }, { status: 500 });
    }
    return NextResponse.json({ document: row }, { status: 201 });
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    return NextResponse.json({ error: `Не удалось разобрать файл: ${message}` }, { status: 422 });
  }
}

/** Удаление документа по фильтру (используется в тестах/очистке). */
export async function DELETE(req: Request) {
  const { searchParams } = new URL(req.url);
  const id = searchParams.get("id");
  if (!id) return NextResponse.json({ error: "id не указан" }, { status: 400 });
  await db.delete(documents).where(eq(documents.id, id));
  return NextResponse.json({ ok: true });
}
