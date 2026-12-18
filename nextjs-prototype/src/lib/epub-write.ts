/**
 * Сборка EPUB 3 из `DocumentSpec`.
 *
 * Пакет: `mimetype` (STORE) → `META-INF/container.xml` → `OEBPS/content.opf`
 * (OPF 3, unique-identifier, dcterms:modified) → `nav.xhtml` → XHTML-главы.
 */
import JSZip from "jszip";
import type { Block, DocumentSpec } from "./spec";

export function escapeXml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function uuidV4(): string {
  return "xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx".replace(/[xy]/g, (c) => {
    const r = (Math.random() * 16) | 0;
    const v = c === "x" ? r : (r & 0x3) | 0x8;
    return v.toString(16);
  });
}

function blockToXhtml(block: Block): string {
  const text = escapeXml(block.text);
  switch (block.kind) {
    case "title":
      return `<h1>${text}</h1>`;
    case "heading":
      return `<h2>${text}</h2>`;
    case "list":
      return `<li>${text}</li>`;
    case "quote":
      return `<blockquote>${text}</blockquote>`;
    case "caption":
    case "figure":
      return `<p class="caption">${text}</p>`;
    case "footnote":
      return `<p class="footnote">${text}</p>`;
    case "table": {
      const rows = block.text.split("\n");
      const body = rows
        .map((row) => {
          const cells = row.split("\t").map((cell) => `<td>${escapeXml(cell.trim())}</td>`);
          return `<tr>${cells.join("")}</tr>`;
        })
        .join("");
      return `<table>${body}</table>`;
    }
    default:
      return `<p>${text}</p>`;
  }
}

interface Chapter {
  id: string;
  title: string;
  xhtml: string;
}

/** Разбивает документ на главы: каждая новая heading-блок открывает главу. */
function buildChapters(spec: DocumentSpec): Chapter[] {
  const chapters: Chapter[] = [];
  let current: { title: string; parts: string[] } | null = null;
  let ordinal = 0;
  let hasListItem = false;

  const flush = () => {
    if (!current) return;
    const parts = [...current.parts];
    if (hasListItem) parts.push("</ul>");
    chapters.push({
      id: `chapter${String(chapters.length + 1).padStart(2, "0")}`,
      title: current.title,
      xhtml: parts.join("\n"),
    });
    hasListItem = false;
    current = null;
  };

  for (const page of spec.pages) {
    for (const block of page.blocks) {
      const isHeading = block.kind === "heading" || block.kind === "title";
      if (isHeading) {
        flush();
        current = { title: block.text.slice(0, 120) || `Глава ${ordinal + 1}`, parts: [] };
      }
      if (!current) {
        current = { title: spec.title || "Документ", parts: [] };
      }
      const isItem = block.kind === "list";
      if (isItem && !hasListItem) {
        current.parts.push("<ul>");
        hasListItem = true;
      } else if (!isItem && hasListItem) {
        current.parts.push("</ul>");
        hasListItem = false;
      }
      current.parts.push(blockToXhtml(block));
      ordinal += 1;
    }
  }
  flush();

  if (chapters.length === 0) {
    chapters.push({
      id: "chapter01",
      title: spec.title || "Документ",
      xhtml: "<p>Документ не содержит текста.</p>",
    });
  }
  return chapters;
}

const STYLES = `@charset "UTF-8";
body { font-family: serif; line-height: 1.5; margin: 0 5%; }
h1 { font-size: 1.6em; margin: 1em 0 0.5em; }
h2 { font-size: 1.3em; margin: 1em 0 0.4em; }
p { margin: 0 0 0.8em; text-align: justify; }
blockquote { margin: 1em 1.5em; font-style: italic; }
.caption, .footnote { font-size: 0.85em; color: #444; }
table { border-collapse: collapse; width: 100%; margin: 1em 0; }
td, th { border: 1px solid #999; padding: 0.3em 0.5em; font-size: 0.9em; }
ul { margin: 0 0 0.8em 1.2em; }
`;

/** Собирает EPUB 3 (bytes). */
export async function writeEpub(spec: DocumentSpec): Promise<Uint8Array> {
  const zip = new JSZip();
  const title = spec.title || "Документ DocForge";
  const language = spec.language || "ru";
  const identifier = uuidV4();
  const modified = new Date().toISOString().replace(/\.\d+Z$/, "Z");
  const chapters = buildChapters(spec);

  // mimetype обязан быть первым и без сжатия.
  zip.file("mimetype", "application/epub+zip", { compression: "STORE" });

  zip.file(
    "META-INF/container.xml",
    `<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
`,
  );

  const manifestItems = [
    `<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>`,
    `<item id="css" href="styles.css" media-type="text/css"/>`,
    ...chapters.map(
      (chapter) =>
        `<item id="${chapter.id}" href="${chapter.id}.xhtml" media-type="application/xhtml+xml"/>`,
    ),
  ].join("\n    ");

  const spineItems = chapters
    .map((chapter) => `<itemref idref="${chapter.id}"/>`)
    .join("\n    ");

  zip.file(
    "OEBPS/content.opf",
    `<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="docforge-id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="docforge-id">urn:uuid:${identifier}</dc:identifier>
    <dc:title>${escapeXml(title)}</dc:title>
    <dc:language>${escapeXml(language)}</dc:language>
    <dc:creator>DocForge</dc:creator>
    <meta property="dcterms:modified">${modified}</meta>
  </metadata>
  <manifest>
    ${manifestItems}
  </manifest>
  <spine>
    ${spineItems}
  </spine>
</package>
`,
  );

  const navList = chapters
    .map(
      (chapter) =>
        `      <li><a href="${chapter.id}.xhtml">${escapeXml(chapter.title)}</a></li>`,
    )
    .join("\n");

  zip.file(
    "OEBPS/nav.xhtml",
    `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="${escapeXml(language)}">
<head><title>Содержание</title><meta charset="utf-8"/></head>
<body>
  <nav epub:type="toc" id="toc">
    <h1>Содержание</h1>
    <ol>
${navList}
    </ol>
  </nav>
</body>
</html>
`,
  );

  zip.file("OEBPS/styles.css", STYLES);

  for (const chapter of chapters) {
    zip.file(
      `OEBPS/${chapter.id}.xhtml`,
      `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" lang="${escapeXml(language)}">
<head>
  <title>${escapeXml(chapter.title)}</title>
  <meta charset="utf-8"/>
  <link rel="stylesheet" type="text/css" href="styles.css"/>
</head>
<body>
  <section id="${chapter.id}">
${chapter.xhtml}
  </section>
</body>
</html>
`,
    );
  }

  return zip.generateAsync({
    type: "uint8array",
    mimeType: "application/epub+zip",
    compression: "DEFLATE",
    compressionOptions: { level: 6 },
  });
}
