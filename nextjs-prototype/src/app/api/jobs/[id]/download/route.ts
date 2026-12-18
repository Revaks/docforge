import fs from "node:fs";
import path from "node:path";
import { NextResponse } from "next/server";
import { EXPORTS_DIR } from "@/lib/storage";

export const dynamic = "force-dynamic";

interface Params {
  params: Promise<{ id: string }>;
}

const MIME: Record<string, string> = {
  docx: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  pdf: "application/pdf",
  epub: "application/epub+zip",
  json: "application/json; charset=utf-8",
  html: "text/html; charset=utf-8",
};

/** Отдаёт файл результата задачи. */
export async function GET(req: Request, ctx: Params) {
  const { id } = await ctx.params;
  const { searchParams } = new URL(req.url);
  const file = searchParams.get("file");

  if (!file || file.includes("/") || file.includes("\\") || file.includes("..")) {
    return NextResponse.json({ error: "Некорректное имя файла" }, { status: 400 });
  }

  const safeId = id.replace(/[^0-9a-f-]/gi, "");
  const absolute = path.join(EXPORTS_DIR, safeId, path.basename(file));
  if (!absolute.startsWith(EXPORTS_DIR + path.sep) || !fs.existsSync(absolute)) {
    return NextResponse.json({ error: "Файл не найден" }, { status: 404 });
  }

  const data = fs.readFileSync(absolute);
  const ext = path.extname(file).replace(".", "").toLowerCase();

  return new NextResponse(new Uint8Array(data), {
    headers: {
      "Content-Type": MIME[ext] ?? "application/octet-stream",
      "Content-Length": String(data.byteLength),
      "Content-Disposition": `attachment; filename="${encodeURIComponent(file)}"`,
      "Cache-Control": "no-store",
    },
  });
}
