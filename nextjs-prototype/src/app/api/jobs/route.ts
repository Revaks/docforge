import { desc } from "drizzle-orm";
import { NextResponse } from "next/server";
import { db } from "@/db";
import { jobs } from "@/db/schema";
import { runCompareJob, runConvertJob, type ConvertTarget } from "@/lib/jobs";

export const dynamic = "force-dynamic";

const LIMIT = 50;

/** Список задач (новые сверху). */
export async function GET(req: Request) {
  const { searchParams } = new URL(req.url);
  const limit = Math.min(200, Number(searchParams.get("limit") ?? LIMIT) || LIMIT);
  const rows = await db.select().from(jobs).orderBy(desc(jobs.createdAt)).limit(limit);
  return NextResponse.json({ jobs: rows });
}

interface CreateBody {
  kind?: string;
  documentId?: string;
  target?: ConvertTarget;
  aId?: string;
  bId?: string;
  pages?: boolean;
}

/** Создание и синхронный запуск задачи. */
export async function POST(req: Request) {
  const body = (await req.json()) as CreateBody;

  try {
    if (body.kind === "convert") {
      if (!body.documentId || !body.target) {
        return NextResponse.json(
          { error: "Нужны documentId и target (docx | pdf | epub)" },
          { status: 400 },
        );
      }
      if (!["docx", "pdf", "epub"].includes(body.target)) {
        return NextResponse.json({ error: `Неизвестный формат: ${body.target}` }, { status: 400 });
      }
      const job = await runConvertJob(body.documentId, body.target);
      return NextResponse.json({ job }, { status: 201 });
    }

    if (body.kind === "compare") {
      if (!body.aId || !body.bId) {
        return NextResponse.json({ error: "Нужны aId и bId" }, { status: 400 });
      }
      const job = await runCompareJob(body.aId, body.bId, Boolean(body.pages));
      return NextResponse.json({ job }, { status: 201 });
    }

    return NextResponse.json({ error: `Неизвестная задача: ${body.kind ?? "?"}` }, { status: 400 });
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    return NextResponse.json({ error: message }, { status: 422 });
  }
}
