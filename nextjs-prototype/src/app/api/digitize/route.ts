import { NextResponse } from "next/server";
import { runDigitizeJob, type OcrBlock } from "@/lib/jobs";

export const dynamic = "force-dynamic";
export const maxDuration = 300;

/**
 * Оцифровка: клиент присылает растр + результат OCR (текст и bbox),
 * сервер собирает searchable PDF и DOCX.
 */
export async function POST(req: Request) {
  const form = await req.formData();
  const file = form.get("file");
  const blocksRaw = form.get("blocks");
  const language = String(form.get("language") ?? "ru") || "ru";
  const dpi = Math.min(600, Math.max(72, Number(form.get("dpi") ?? 200) || 200));

  if (!(file instanceof File)) {
    return NextResponse.json({ error: "Изображение не передано" }, { status: 400 });
  }
  if (typeof blocksRaw !== "string") {
    return NextResponse.json({ error: "Результат OCR не передан" }, { status: 400 });
  }

  let blocks: OcrBlock[];
  try {
    blocks = JSON.parse(blocksRaw) as OcrBlock[];
  } catch {
    return NextResponse.json({ error: "Некорректный JSON блоков OCR" }, { status: 400 });
  }

  const lower = file.name.toLowerCase();
  const mime: "image/png" | "image/jpeg" | null = lower.endsWith(".png")
    ? "image/png"
    : lower.endsWith(".jpg") || lower.endsWith(".jpeg")
      ? "image/jpeg"
      : null;

  if (!mime) {
    return NextResponse.json(
      { error: "Поддерживаются изображения PNG и JPEG" },
      { status: 400 },
    );
  }

  try {
    const image = new Uint8Array(await file.arrayBuffer());
    const result = await runDigitizeJob({
      fileName: file.name,
      image,
      mime,
      blocks: blocks.filter((block) => block.text && block.text.trim()),
      language,
      dpi,
    });
    return NextResponse.json(result, { status: 201 });
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    return NextResponse.json({ error: message }, { status: 422 });
  }
}
