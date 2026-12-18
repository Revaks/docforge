/**
 * Извлечение текста из PDF → `DocumentSpec` (этап «конвертация»).
 *
 * Строки группируются в абзацы по вертикальным зазорам и отступам, крупные
 * строки распознаются как заголовки. Страницы без текстового слоя (сканы)
 * остаются пустыми — их нужно оцифровывать через раздел «Оцифровка».
 */
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import type { Block, DocumentSpec, PageSpec } from "./spec";
import { bbox, emptySpec, makeBlock } from "./spec";

/**
 * pdf.js в Next-бандле сам не находит воркер: подставляем абсолютный file://
 * путь к `pdf.worker.mjs` из node_modules, чтобы работал фейковый воркер.
 */
function resolveWorkerSrc(): string {
  const candidates = [
    path.join(process.cwd(), "node_modules/pdfjs-dist/build/pdf.worker.mjs"),
    path.join(process.cwd(), "node_modules/pdfjs-dist/legacy/build/pdf.worker.mjs"),
  ];
  for (const candidate of candidates) {
    try {
      if (fs.existsSync(candidate)) return pathToFileURL(candidate).href;
    } catch {
      /* пробуем следующий */
    }
  }
  return pathToFileURL(candidates[0]).href;
}

interface RawItem {
  str: string;
  transform: number[];
  width: number;
  height: number;
}

interface Line {
  /** Верхняя граница строки (координаты PDF, pt, начало снизу). */
  top: number;
  /** Нижняя граница строки. */
  bottom: number;
  x0: number;
  x1: number;
  size: number;
  text: string;
}

function isRawItem(value: unknown): value is RawItem {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as RawItem).str === "string" &&
    Array.isArray((value as RawItem).transform)
  );
}

function median(values: number[]): number {
  if (values.length === 0) return 11;
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 0
    ? (sorted[mid - 1] + sorted[mid]) / 2
    : sorted[mid];
}

function buildLines(items: RawItem[]): Line[] {
  const usable = items.filter((item) => item.str.trim().length > 0);
  const lines: Line[] = [];

  for (const item of usable) {
    const size = Math.hypot(item.transform[2], item.transform[3]) || 11;
    const x = item.transform[4];
    const baseline = item.transform[5];
    const top = baseline + size * 0.82;
    const bottom = baseline - size * 0.22;
    const width = item.width || 0;

    const current = lines[lines.length - 1];
    const sameLine =
      current !== undefined && Math.abs(current.top - top) <= Math.max(1.6, size * 0.45);

    if (sameLine) {
      const gap = x - current.x1;
      const needsSpace =
        gap > size * 0.18 &&
        !current.text.endsWith(" ") &&
        !current.text.endsWith("-") &&
        !item.str.startsWith(" ");
      if (needsSpace) current.text += " ";
      current.text += item.str;
      current.x1 = Math.max(current.x1, x + width);
      current.top = Math.max(current.top, top);
      current.bottom = Math.min(current.bottom, bottom);
      current.size = Math.max(current.size, size);
    } else {
      lines.push({
        top,
        bottom,
        x0: x,
        x1: x + width,
        size,
        text: item.str,
      });
    }
  }

  // Сортировка сверху вниз (в PDF ось Y направлена вверх).
  lines.sort((a, b) => b.top - a.top || a.x0 - b.x0);
  return lines;
}

interface Assembled {
  kind: Block["kind"];
  text: string;
  x0: number;
  x1: number;
  top: number;
  bottom: number;
  size: number;
}

function assemble(lines: Line[], pageWidth: number, isFirstPage: boolean): Assembled[] {
  if (lines.length === 0) return [];
  const bodySize = median(lines.map((line) => line.size));
  const leftMargin = Math.min(...lines.map((line) => line.x0));

  const out: Assembled[] = [];
  let current: Assembled | null = null;
  let firstDone = false;

  const flush = () => {
    if (current && current.text.trim().length > 0) out.push(current);
    current = null;
  };

  for (const line of lines) {
    const text = line.text.replace(/\s+/g, " ").trim();
    if (!text) continue;

    const isBig = line.size >= bodySize * 1.25;
    const isVeryBig = isFirstPage && !firstDone && line.size >= bodySize * 1.5;

    if (isBig) {
      flush();
      out.push({
        kind: isVeryBig ? "title" : "heading",
        text,
        x0: line.x0,
        x1: line.x1,
        top: line.top,
        bottom: line.bottom,
        size: line.size,
      });
      firstDone = true;
      continue;
    }

    if (!current) {
      current = {
        kind: "paragraph",
        text,
        x0: line.x0,
        x1: line.x1,
        top: line.top,
        bottom: line.bottom,
        size: line.size,
      };
      firstDone = true;
      continue;
    }

    const gap = current.bottom - line.top; // >0 — строка ниже предыдущей
    const indent = line.x0 - current.x0;
    const newParagraph =
      gap > current.size * 0.8 || indent > current.size * 1.6 || indent < -current.size * 1.6;

    if (newParagraph) {
      flush();
      current = {
        kind: "paragraph",
        text,
        x0: line.x0,
        x1: line.x1,
        top: line.top,
        bottom: line.bottom,
        size: line.size,
      };
      continue;
    }

    const dehyphenate = current.text.endsWith("-") && /^[a-zа-яё]/.test(text);
    current.text = dehyphenate
      ? current.text.slice(0, -1) + text
      : `${current.text} ${text}`;
    current.x1 = Math.max(current.x1, line.x1);
    current.bottom = Math.min(current.bottom, line.bottom);
    current.size = Math.max(current.size, line.size);
    firstDone = true;
  }
  flush();

  void pageWidth;
  return out;
}

/** Читает PDF и собирает `DocumentSpec`. */
export async function readPdf(
  data: Uint8Array,
  name: string,
): Promise<DocumentSpec> {
  const pdfjs = await import("pdfjs-dist/legacy/build/pdf.mjs");
  pdfjs.GlobalWorkerOptions.workerSrc = resolveWorkerSrc();
  const task = pdfjs.getDocument({
    data,
    disableFontFace: true,
  });
  const pdf = await task.promise;

  const spec = emptySpec(name.replace(/\.pdf$/i, ""), "ru");

  try {
    const meta = await pdf.getMetadata();
    const title = (meta.info as { Title?: string } | undefined)?.Title?.trim();
    if (title) spec.title = title;
  } catch {
    /* метаданные опциональны */
  }

  for (let pageNumber = 1; pageNumber <= pdf.numPages; pageNumber++) {
    const page = await pdf.getPage(pageNumber);
    const viewport = page.getViewport({ scale: 1 });
    const content = await page.getTextContent();
    const items = content.items.filter((item) => isRawItem(item)) as RawItem[];
    const lines = buildLines(items);
    const assembled = assemble(lines, viewport.width, pageNumber === 1);

    const pageSpec: PageSpec = {
      index: pageNumber - 1,
      widthPt: viewport.width,
      heightPt: viewport.height,
      blocks: [],
      image: null,
    };

    assembled.forEach((entry, ordinal) => {
      const x0 = entry.x0 / viewport.width;
      const x1 = entry.x1 / viewport.width;
      const y0 = 1 - entry.top / viewport.height;
      const y1 = 1 - entry.bottom / viewport.height;
      const block: Block = makeBlock(
        pageNumber - 1,
        ordinal,
        entry.kind,
        entry.text,
        bbox(x0, y0, x1, y1),
      );
      pageSpec.blocks.push(block);
    });

    spec.pages.push(pageSpec);
    page.cleanup();
  }

  spec.meta.pageCount = spec.pages.length;
  pdf.cleanup();
  return spec;
}

/** Есть ли в PDF хотя бы одна страница с текстовым слоем. */
export function hasTextLayer(spec: DocumentSpec): boolean {
  return spec.pages.some((page) => page.blocks.length > 0);
}
