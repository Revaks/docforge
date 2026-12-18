/**
 * Запись PDF: `DocumentSpec` → PDF (человекочитаемый) и searchable PDF
 * (растр страницы + невидимый текстовый слой).
 *
 * Шрифты ищутся в системе (DejaVu/Arial/ Liberation): они покрывают кириллицу.
 * Без подходящего шрифта возвращаем честную ошибку вместо «кракозябр».
 */
import fs from "node:fs";
import { PDFDocument, PDFFont, PDFPage, rgb, StandardFonts } from "pdf-lib";
import fontkit from "@pdf-lib/fontkit";
import type { Block, DocumentSpec, PageSpec } from "./spec";

const FONT_CANDIDATES = {
  regular: [
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "C:/Windows/Fonts/arial.ttf",
    "/Library/Fonts/Arial.ttf",
  ],
  bold: [
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "C:/Windows/Fonts/arialbd.ttf",
    "/Library/Fonts/Arial Bold.ttf",
  ],
};

function firstExisting(paths: string[]): Uint8Array | null {
  for (const candidate of paths) {
    try {
      if (fs.existsSync(candidate)) return new Uint8Array(fs.readFileSync(candidate));
    } catch {
      /* пробуем следующий */
    }
  }
  return null;
}

export class FontUnavailableError extends Error {
  constructor() {
    super(
      "Не найден системный шрифт с кириллицей (DejaVu/Arial/Liberation). Экспорт в PDF невозможен.",
    );
    this.name = "FontUnavailableError";
  }
}

interface Fonts {
  regular: PDFFont;
  bold: PDFFont;
}

async function embedFonts(pdf: PDFDocument): Promise<Fonts> {
  const regularBytes = firstExisting(FONT_CANDIDATES.regular);
  const boldBytes = firstExisting(FONT_CANDIDATES.bold);

  if (!regularBytes) throw new FontUnavailableError();

  pdf.registerFontkit(fontkit);
  const regular = await pdf.embedFont(regularBytes);
  const bold = boldBytes ? await pdf.embedFont(boldBytes) : regular;
  return { regular, bold };
}

/** Убирает символы, которых нет в системных шрифтах (эмодзи и пр.). */
export function sanitizeForFont(text: string): string {
  let out = "";
  for (const ch of text) {
    const cp = ch.codePointAt(0) ?? 63;
    out += cp < 0x2070 || (cp >= 0x2100 && cp < 0x2200) ? ch : "?";
  }
  return out;
}

function wrapText(text: string, font: PDFFont, size: number, maxWidth: number): string[] {
  const paragraphs = sanitizeForFont(text).split(/\n/);
  const lines: string[] = [];

  for (const paragraph of paragraphs) {
    const words = paragraph.split(/\s+/).filter(Boolean);
    if (words.length === 0) {
      lines.push("");
      continue;
    }
    let line = "";
    for (const word of words) {
      const candidate = line ? `${line} ${word}` : word;
      let width = 0;
      try {
        width = font.widthOfTextAtSize(candidate, size);
      } catch {
        width = candidate.length * size * 0.5;
      }
      if (width > maxWidth && line) {
        lines.push(line);
        line = word;
      } else {
        line = candidate;
      }
    }
    if (line) lines.push(line);
  }
  return lines.length > 0 ? lines : [""];
}

interface Writer {
  page: PDFPage;
  y: number;
  pageIndex: number;
  pageWidth: number;
  pageHeight: number;
}

const MARGIN = 56;

/** Собирает человекочитаемый PDF из модели документа. */
export async function writePdf(spec: DocumentSpec): Promise<Uint8Array> {
  const pdf = await PDFDocument.create();
  const fonts = await embedFonts(pdf);

  let writer: Writer | null = null;

  const newPage = (width: number, height: number): Writer => {
    const page = pdf.addPage([width, height]);
    return {
      page,
      y: height - MARGIN,
      pageIndex: pdf.getPageCount() - 1,
      pageWidth: width,
      pageHeight: height,
    };
  };

  const ensureSpace = (needed: number) => {
    if (!writer || writer.y - needed < MARGIN) {
      const width = writer?.pageWidth ?? 595.28;
      const height = writer?.pageHeight ?? 841.89;
      writer = newPage(width, height);
    }
  };

  const drawLines = (
    lines: string[],
    font: PDFFont,
    size: number,
    opts: { indent?: number; color?: ReturnType<typeof rgb>; gapAfter?: number; center?: boolean } = {},
  ) => {
    const indent = opts.indent ?? 0;
    const gap = opts.gapAfter ?? size * 0.45;
    for (const line of lines) {
      ensureSpace(size * 1.5);
      const w = writer as Writer;
      const maxWidth = w.pageWidth - MARGIN * 2 - indent;
      let x = MARGIN + indent;
      if (opts.center) {
        let lineWidth = 0;
        try {
          lineWidth = font.widthOfTextAtSize(line, size);
        } catch {
          lineWidth = line.length * size * 0.5;
        }
        x = Math.max(MARGIN, (w.pageWidth - lineWidth) / 2);
      }
      w.page.drawText(line, {
        x,
        y: w.y - size,
        size,
        font,
        color: opts.color ?? rgb(0.09, 0.08, 0.07),
      });
      w.y -= size * 1.45;
    }
    (writer as Writer).y -= gap;
  };

  const drawBlock = (block: Block) => {
    const text = block.text;
    if (!text.trim()) return;

    switch (block.kind) {
      case "title":
        drawLines(wrapText(text, fonts.bold, 24, 483), fonts.bold, 24, { gapAfter: 18 });
        break;
      case "heading":
        ensureSpace(60);
        drawLines(wrapText(text, fonts.bold, 16, 483), fonts.bold, 16, {
          gapAfter: 8,
        });
        break;
      case "list":
        drawLines(wrapText(`•  ${text}`, fonts.regular, 11, 470), fonts.regular, 11, {
          indent: 14,
          gapAfter: 2,
        });
        break;
      case "quote":
        drawLines(wrapText(text, fonts.regular, 11, 430), fonts.regular, 11, {
          indent: 36,
          color: rgb(0.28, 0.25, 0.22),
          gapAfter: 8,
        });
        break;
      case "footnote":
        drawLines(wrapText(text, fonts.regular, 8.5, 483), fonts.regular, 8.5, {
          gapAfter: 3,
        });
        break;
      case "caption":
      case "figure":
        drawLines(wrapText(text, fonts.regular, 9.5, 460), fonts.regular, 9.5, {
          center: true,
          color: rgb(0.3, 0.28, 0.25),
          gapAfter: 10,
        });
        break;
      case "table": {
        const rows = text.split("\n").map((row) => row.split("\t").map((c) => c.trim()));
        for (const row of rows) {
          const line = row.join("   |   ");
          drawLines(wrapText(line, fonts.regular, 9.5, 470), fonts.regular, 9.5, {
            gapAfter: 1,
          });
        }
        if (writer) writer.y -= 8;
        break;
      }
      default:
        drawLines(wrapText(text, fonts.regular, 11, 483), fonts.regular, 11, {
          gapAfter: 7,
        });
    }
  };

  for (const page of spec.pages as PageSpec[]) {
    if (!writer) writer = newPage(page.widthPt || 595.28, page.heightPt || 841.89);
    page.blocks.forEach((block, index) => {
      if (page.index > 0 && index === 0) {
        writer = newPage(page.widthPt || 595.28, page.heightPt || 841.89);
      }
      drawBlock(block);
    });
  }

  if (!writer) writer = newPage(595.28, 841.89);

  return pdf.save();
}

export interface ScanPage {
  /** Растр страницы (PNG или JPEG). */
  image: Uint8Array;
  mime: "image/png" | "image/jpeg";
  widthPx: number;
  heightPx: number;
  blocks: Block[];
}

/**
 * Searchable PDF: растр + невидимый текстовый слой (renderMode 3).
 * Координаты блоков нормализованы (0..1) — масштабируются к странице.
 */
export async function writeSearchablePdf(
  pages: ScanPage[],
  dpi = 200,
): Promise<Uint8Array> {
  const pdf = await PDFDocument.create();
  const fonts = await embedFonts(pdf);

  for (const entry of pages) {
    const widthPt = (entry.widthPx / dpi) * 72;
    const heightPt = (entry.heightPx / dpi) * 72;
    const page = pdf.addPage([widthPt, heightPt]);

    const embedded =
      entry.mime === "image/png"
        ? await pdf.embedPng(entry.image)
        : await pdf.embedJpg(entry.image);

    page.drawImage(embedded, {
      x: 0,
      y: 0,
      width: widthPt,
      height: heightPt,
    });

    for (const block of entry.blocks) {
      if (!block.text.trim()) continue;
      const safeText = sanitizeForFont(block.text);
      const boxHeight = Math.max(4, (block.bbox.y1 - block.bbox.y0) * heightPt);
      const boxWidth = Math.max(10, (block.bbox.x1 - block.bbox.x0) * widthPt);
      let size = boxHeight * 0.92;
      try {
        while (
          size > 4 &&
          fonts.regular.widthOfTextAtSize(safeText, size) > boxWidth * 1.6
        ) {
          size -= 0.5;
        }
      } catch {
        size = Math.max(6, boxHeight * 0.92);
      }
      const lines = [safeText];

      let y = heightPt - block.bbox.y1 * heightPt;
      for (const line of lines) {
        page.drawText(line, {
          x: block.bbox.x0 * widthPt,
          y: y + size * 0.1,
          size,
          font: fonts.regular,
          color: rgb(0, 0, 0),
          opacity: 0, // невидимый, но извлекаемый текстовый слой
        });
        y += size * 1.2;
      }
    }
  }

  return pdf.save();
}
