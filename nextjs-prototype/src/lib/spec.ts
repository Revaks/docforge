/**
 * Единая модель документа DocForge — зеркало `docforge-core/src/model.rs`.
 *
 * Позиции нормализованы к странице (0..1, начало слева сверху): не зависят от
 * DPI рендера и сравнимы между страницами. Формат JSON имеет ключ `version`.
 */

export const FORMAT_VERSION = 1;

/** Нормализованная bbox страницы (0..1). */
export interface BBox {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

export type BlockKind =
  | "title"
  | "heading"
  | "paragraph"
  | "list"
  | "quote"
  | "table"
  | "figure"
  | "footnote"
  | "caption";

export interface Span {
  text: string;
  bold: boolean;
  italic: boolean;
  lang: string | null;
  note_ref: string | null;
}

export interface Block {
  /** Стабильный позиционный id: `p{page}-b{ordinal:03}`. */
  id: string;
  kind: BlockKind;
  /** Основной текст (редактируемо). */
  text: string;
  spans: Span[];
  bbox: BBox;
}

export interface ImageRef {
  /** Путь к изображению (posix, относительно каталога данных). */
  path: string;
  width: number;
  height: number;
}

export interface Meta {
  sourcePath: string | null;
  createdAt: string | null;
  pageCount: number;
}

export interface PageSpec {
  /** Индекс страницы (0-based). */
  index: number;
  widthPt: number;
  heightPt: number;
  blocks: Block[];
  /** Скан страницы (для digitize/compare). */
  image: ImageRef | null;
}

export interface DocumentSpec {
  version: number;
  title: string;
  author: string;
  /** BCP-47 язык документа, напр. `"ru"`. */
  language: string;
  pages: PageSpec[];
  meta: Meta;
}

export const EMPTY_BOX: BBox = { x0: 0, y0: 0, x1: 1, y1: 1 };

export function bbox(
  x0: number,
  y0: number,
  x1: number,
  y1: number,
): BBox {
  return {
    x0: Math.min(x0, x1),
    y0: Math.min(y0, y1),
    x1: Math.max(x0, x1),
    y1: Math.max(y0, y1),
  };
}

/** Стабильный позиционный id блока. */
export function stableId(pageIndex: number, ordinal: number): string {
  return `p${pageIndex}-b${String(ordinal).padStart(3, "0")}`;
}

export function plainSpan(text: string): Span {
  return { text, bold: false, italic: false, lang: null, note_ref: null };
}

export function makeBlock(
  pageIndex: number,
  ordinal: number,
  kind: BlockKind,
  text: string,
  box: BBox,
): Block {
  return {
    id: stableId(pageIndex, ordinal),
    kind,
    text,
    spans: [plainSpan(text)],
    bbox: box,
  };
}

export function emptySpec(title = "", language = "ru"): DocumentSpec {
  return {
    version: FORMAT_VERSION,
    title,
    author: "",
    language,
    pages: [],
    meta: { sourcePath: null, createdAt: null, pageCount: 0 },
  };
}

export function countBlocks(spec: DocumentSpec): number {
  return spec.pages.reduce((sum, page) => sum + page.blocks.length, 0);
}

/** Весь текст документа постранично (для поиска/сравнения). */
export function pageText(page: PageSpec): string {
  return page.blocks
    .map((block) => block.text.trim())
    .filter(Boolean)
    .join("\n\n");
}

export function fullText(spec: DocumentSpec): string {
  return spec.pages.map(pageText).filter(Boolean).join("\n\n");
}

/** Плоский список блоков документа с номером страницы. */
export function flatBlocks(
  spec: DocumentSpec,
): Array<{ page: number; block: Block }> {
  return spec.pages.flatMap((page) =>
    page.blocks.map((block) => ({ page: page.index, block })),
  );
}

/** Все абзацы документа (для сравнения). */
export function paragraphs(spec: DocumentSpec): string[] {
  return flatBlocks(spec).map(({ block }) => block.text);
}

/** Проверка целостности: id блоков уникальны, bbox в пределах страницы. */
export function validateSpec(spec: DocumentSpec): string[] {
  const errors: string[] = [];
  const seen = new Set<string>();
  for (const page of spec.pages) {
    for (const block of page.blocks) {
      if (seen.has(block.id)) errors.push(`дубликат id блока: ${block.id}`);
      seen.add(block.id);
      const b = block.bbox;
      if (
        b.x0 < -0.01 ||
        b.y0 < -0.01 ||
        b.x1 > 1.01 ||
        b.y1 > 1.01 ||
        b.x1 < b.x0 ||
        b.y1 < b.y0
      ) {
        errors.push(`некорректная bbox у блока ${block.id}`);
      }
    }
  }
  return errors;
}
