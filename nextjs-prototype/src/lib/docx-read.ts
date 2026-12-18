/**
 * Чтение DOCX → `DocumentSpec`.
 *
 * Разбор OPC: `mammoth` даёт чистый HTML, дальше собственный разбор блоков
 * (заголовки, абзацы, списки, цитаты, таблицы).
 */
import type { Block, DocumentSpec } from "./spec";
import { bbox, emptySpec, makeBlock } from "./spec";

type PlainKind = Block["kind"];

function decodeEntities(text: string): string {
  return text
    .replace(/&nbsp;/g, " ")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&");
}

function stripTags(html: string): string {
  return decodeEntities(html.replace(/<[^>]+>/g, "")).replace(/\s+/g, " ").trim();
}

interface RawBlock {
  kind: PlainKind;
  text: string;
}

function parseTables(html: string): { html: string; blocks: Map<string, RawBlock> } {
  const blocks = new Map<string, RawBlock>();
  let index = 0;

  const withPlaceholders = html.replace(/<table[\s\S]*?<\/table>/gi, (match) => {
    const rows: string[][] = [];
    const trRe = /<tr[\s\S]*?<\/tr>/gi;
    let tr: RegExpExecArray | null;
    while ((tr = trRe.exec(match)) !== null) {
      const cells: string[] = [];
      const tdRe = /<t[hd][^>]*>([\s\S]*?)<\/t[hd]>/gi;
      let td: RegExpExecArray | null;
      while ((td = tdRe.exec(tr[0])) !== null) cells.push(stripTags(td[1]));
      if (cells.length > 0) rows.push(cells);
    }
    if (rows.length === 0) return "";
    const key = `\u0000table${index++}\u0000`;
    blocks.set(key, {
      kind: "table",
      text: rows.map((row) => row.join("\t")).join("\n"),
    });
    return key;
  });

  return { html: withPlaceholders, blocks };
}

function htmlToBlocks(html: string): RawBlock[] {
  const { html: rest, blocks: tableBlocks } = parseTables(html);
  const out: RawBlock[] = [];

  const tagRe = /<\/?(h[1-6]|p|ul|ol|li|blockquote|figcaption|pre|div)\b[^>]*>/gi;
  const parts = rest.split(tagRe);

  // parts: [text, tagName, innerText, tagName, innerText, ...]
  let listDepth = 0;
  let listOpen = false;

  for (let i = 0; i < parts.length; i += 2) {
    const text = parts[i] ?? "";
    const tag = (parts[i + 1] ?? "").toLowerCase();

    if (tableBlocks.has(text.trim())) {
      const block = tableBlocks.get(text.trim());
      if (block) out.push(block);
      continue;
    }

    const placeholderMatch = text.match(/\u0000table\d+\u0000/g);
    if (placeholderMatch) {
      for (const key of placeholderMatch) {
        const block = tableBlocks.get(key);
        if (block) out.push(block);
      }
      continue;
    }

    if (!tag) {
      const inline = stripTags(text);
      if (inline) out.push({ kind: "paragraph", text: inline });
      continue;
    }

    const inner = stripTags(text);
    if (!inner) {
      if (tag === "ul" || tag === "ol") listOpen = false;
      continue;
    }

    if (/^h[1-6]$/.test(tag)) {
      const level = Number(tag[1]);
      out.push({ kind: level === 1 ? "title" : "heading", text: inner });
    } else if (tag === "li") {
      void listDepth;
      out.push({ kind: "list", text: inner });
    } else if (tag === "blockquote") {
      out.push({ kind: "quote", text: inner });
    } else if (tag === "figcaption" || tag === "pre") {
      out.push({ kind: "caption", text: inner });
    } else if (tag === "ul" || tag === "ol") {
      listOpen = false;
    } else {
      out.push({ kind: listOpen ? "list" : "paragraph", text: inner });
    }
  }

  return out.filter((block) => block.text.trim().length > 0);
}

/** Читает DOCX и собирает `DocumentSpec` (одна виртуальная страница A4). */
export async function readDocx(data: Uint8Array, name: string): Promise<DocumentSpec> {
  const mammoth = (await import("mammoth")).default;
  const { value } = await mammoth.convertToHtml({
    buffer: Buffer.from(data),
  });

  const spec = emptySpec(name.replace(/\.docx$/i, ""), "ru");
  const raw = htmlToBlocks(value);

  const page = {
    index: 0,
    widthPt: 595.28,
    heightPt: 841.89,
    blocks: [] as Block[],
    image: null,
  };

  let cursor = 0.06;
  raw.forEach((entry, ordinal) => {
    const lines = Math.max(1, Math.ceil(entry.text.length / 95));
    const height = Math.min(0.9, lines * 0.028 + 0.012);
    const block = makeBlock(
      0,
      ordinal,
      entry.kind,
      entry.text,
      bbox(0.08, cursor, 0.92, Math.min(0.98, cursor + height)),
    );
    page.blocks.push(block);
    cursor = Math.min(0.97, cursor + height + 0.012);
  });

  spec.pages.push(page);
  spec.meta.pageCount = 1;

  const titleBlock = page.blocks.find((b) => b.kind === "title");
  if (titleBlock) spec.title = titleBlock.text;

  return spec;
}
