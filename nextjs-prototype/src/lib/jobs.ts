/**
 * Исполнение задач: convert (→ DOCX/PDF/EPUB), compare (diff + схожесть
 * страниц), digitize (searchable PDF + DOCX), export из редактора.
 *
 * Задачи выполняются синхронно внутри запроса, но статусы и прогресс
 * записываются в БД — интерфейс опрашивает их как обычную очередь.
 */
import { eq } from "drizzle-orm";
import { db } from "@/db";
import { documents, jobs, type DocumentRow, type JobRow } from "@/db/schema";
import { compareSpecs, type DiffResult } from "@/lib/diff";
import { writeDocx } from "@/lib/docx-write";
import { writeEpub, escapeXml } from "@/lib/epub-write";
import { compareScanPages, decodeImage } from "@/lib/image-sim";
import { writePdf, writeSearchablePdf, type ScanPage } from "@/lib/pdf-write";
import { readDataFile, saveExport, saveUpload } from "@/lib/storage";

export type ConvertTarget = "docx" | "pdf" | "epub";

export interface JobFile {
  name: string;
  url: string;
  size: number;
  type: string;
}

export interface CompareOutput {
  diff: DiffResult;
  pages: Array<{ page: number; similarity: number }>;
  files: JobFile[];
}

export type JobOutput = { files: JobFile[] } | CompareOutput;

const MIME: Record<string, string> = {
  docx: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  pdf: "application/pdf",
  epub: "application/epub+zip",
  json: "application/json; charset=utf-8",
  html: "text/html; charset=utf-8",
};

function slug(text: string, fallback: string): string {
  const cleaned = text
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 60);
  return cleaned || fallback;
}

function jobUrl(jobId: string, name: string): string {
  return `/api/jobs/${jobId}/download?file=${encodeURIComponent(name)}`;
}

async function getDocument(id: string): Promise<DocumentRow> {
  const [row] = await db.select().from(documents).where(eq(documents.id, id)).limit(1);
  if (!row) throw new Error(`Документ не найден: ${id}`);
  return row;
}

export async function createJob(
  kind: string,
  input: Record<string, unknown>,
): Promise<JobRow> {
  const [row] = await db
    .insert(jobs)
    .values({ kind, status: "running", stage: "подготовка", progress: 5, input })
    .returning();
  if (!row) throw new Error("Не удалось создать задачу");
  return row;
}

async function updateJob(
  id: string,
  patch: Partial<{
    status: string;
    stage: string | null;
    progress: number;
    output: Record<string, unknown> | null;
    error: string | null;
  }>,
): Promise<void> {
  await db
    .update(jobs)
    .set({ ...patch, updatedAt: new Date() })
    .where(eq(jobs.id, id));
}

async function loadSpec(documentId: string) {
  const doc = await getDocument(documentId);
  return { doc, spec: doc.spec };
}

/** Конвертация документа в целевой формат. */
export async function runConvertJob(
  documentId: string,
  target: ConvertTarget,
): Promise<JobRow> {
  const job = await createJob("convert", { documentId, target });
  try {
    await updateJob(job.id, { stage: "чтение документа", progress: 20 });
    const { doc, spec } = await loadSpec(documentId);

    await updateJob(job.id, { stage: `сборка ${target.toUpperCase()}`, progress: 55 });
    let bytes: Uint8Array;
    let extension: string;
    if (target === "docx") {
      bytes = await writeDocx(spec);
      extension = "docx";
    } else if (target === "epub") {
      bytes = await writeEpub(spec);
      extension = "epub";
    } else {
      bytes = await writePdf(spec);
      extension = "pdf";
    }

    const name = `${slug(spec.title || doc.name, "document")}.${extension}`;
    const stored = saveExport(job.id, name, bytes);
    const file: JobFile = {
      name,
      url: jobUrl(job.id, name),
      size: stored ? bytes.byteLength : bytes.byteLength,
      type: MIME[extension],
    };

    await updateJob(job.id, {
      status: "done",
      stage: "готово",
      progress: 100,
      output: { files: [file] },
    });
    return (await getJob(job.id))!;
  } catch (error) {
    await updateJob(job.id, {
      status: "failed",
      stage: "ошибка",
      progress: 100,
      error: error instanceof Error ? error.message : String(error),
    });
    throw error;
  }
}

/** Сравнение двух документов: абзацный diff + схожесть страниц сканов. */
export async function runCompareJob(
  aId: string,
  bId: string,
  withPages: boolean,
): Promise<JobRow> {
  const job = await createJob("compare", { aId, bId, pages: withPages });
  try {
    await updateJob(job.id, { stage: "извлечение текста", progress: 25 });
    const a = await loadSpec(aId);
    const b = await loadSpec(bId);

    await updateJob(job.id, { stage: "сравнение абзацев", progress: 55 });
    const diff = compareSpecs(a.spec, b.spec);

    let pages: Array<{ page: number; similarity: number }> = [];
    if (withPages) {
      await updateJob(job.id, { stage: "схожесть страниц", progress: 75 });
      pages = await compareScanPages(a.spec, b.spec, (relative) =>
        decodeImage(readDataFile(relative)),
      );
    }

    await updateJob(job.id, { stage: "отчёт", progress: 88 });
    const jsonName = `${slug(a.spec.title, "a")}-vs-${slug(b.spec.title, "b")}.json`;
    const htmlName = `${slug(a.spec.title, "a")}-vs-${slug(b.spec.title, "b")}.html`;
    const json = JSON.stringify(
      { summary: diff.summary, entries: diff.entries, pages },
      null,
      2,
    );
    const html = renderReport(a.doc.name, b.doc.name, diff, pages);
    saveExport(job.id, jsonName, new TextEncoder().encode(json));
    saveExport(job.id, htmlName, new TextEncoder().encode(html));

    const files: JobFile[] = [
      { name: jsonName, url: jobUrl(job.id, jsonName), size: json.length, type: MIME.json },
      { name: htmlName, url: jobUrl(job.id, htmlName), size: html.length, type: MIME.html },
    ];

    const output: CompareOutput = { diff, pages, files };
    await updateJob(job.id, {
      status: "done",
      stage: "готово",
      progress: 100,
      output: output as unknown as Record<string, unknown>,
    });
    return (await getJob(job.id))!;
  } catch (error) {
    await updateJob(job.id, {
      status: "failed",
      stage: "ошибка",
      progress: 100,
      error: error instanceof Error ? error.message : String(error),
    });
    throw error;
  }
}

export interface OcrBlock {
  text: string;
  kind: string;
  bbox: { x0: number; y0: number; x1: number; y1: number };
}

/** Оцифровка: растр + OCR-блоки → searchable PDF и DOCX. */
export async function runDigitizeJob(params: {
  fileName: string;
  image: Uint8Array;
  mime: "image/png" | "image/jpeg";
  blocks: OcrBlock[];
  language: string;
  dpi: number;
}): Promise<{ job: JobRow; documentId: string }> {
  const stored = saveUpload(params.fileName, params.image);

  const decoded = await decodeImage(params.image);
  const spec = {
    version: 1,
    title: params.fileName.replace(/\.[a-z]+$/i, ""),
    author: "",
    language: params.language,
    pages: [
      {
        index: 0,
        widthPt: (decoded.width / params.dpi) * 72,
        heightPt: (decoded.height / params.dpi) * 72,
        blocks: params.blocks.map((block, index) => ({
          id: `p0-b${String(index).padStart(3, "0")}`,
          kind: (block.kind || "paragraph") as DocumentRow["spec"]["pages"][0]["blocks"][number]["kind"],
          text: block.text,
          spans: [
            {
              text: block.text,
              bold: false,
              italic: false,
              lang: null as string | null,
              note_ref: null as string | null,
            },
          ],
          bbox: block.bbox,
        })),
        image: { path: stored.relative, width: decoded.width, height: decoded.height },
      },
    ],
    meta: { sourcePath: params.fileName, createdAt: null, pageCount: 1 },
  };

  const [document] = await db
    .insert(documents)
    .values({
      name: params.fileName,
      kind: "image",
      title: spec.title,
      language: params.language,
      spec,
      pageCount: 1,
      blockCount: params.blocks.length,
      sourcePath: stored.relative,
    })
    .returning();
  if (!document) throw new Error("Не удалось сохранить документ");

  const job = await createJob("digitize", { documentId: document.id, dpi: params.dpi });
  try {
    await updateJob(job.id, { stage: "поисковый PDF", progress: 55 });
    const scan: ScanPage[] = [
      {
        image: params.image,
        mime: params.mime,
        widthPx: decoded.width,
        heightPx: decoded.height,
        blocks: spec.pages[0].blocks,
      },
    ];
    const pdfBytes = await writeSearchablePdf(scan, params.dpi);
    const docxBytes = await writeDocx(spec);

    const base = slug(spec.title, "scan");
    const pdfName = `${base}-searchable.pdf`;
    const docxName = `${base}.docx`;
    saveExport(job.id, pdfName, pdfBytes);
    saveExport(job.id, docxName, docxBytes);

    const files: JobFile[] = [
      { name: pdfName, url: jobUrl(job.id, pdfName), size: pdfBytes.byteLength, type: MIME.pdf },
      { name: docxName, url: jobUrl(job.id, docxName), size: docxBytes.byteLength, type: MIME.docx },
    ];

    await updateJob(job.id, {
      status: "done",
      stage: "готово",
      progress: 100,
      output: { files },
    });
    return { job: (await getJob(job.id))!, documentId: document.id };
  } catch (error) {
    await updateJob(job.id, {
      status: "failed",
      stage: "ошибка",
      progress: 100,
      error: error instanceof Error ? error.message : String(error),
    });
    throw error;
  }
}

export async function getJob(id: string): Promise<JobRow | null> {
  const [row] = await db.select().from(jobs).where(eq(jobs.id, id)).limit(1);
  return row ?? null;
}

function renderReport(
  nameA: string,
  nameB: string,
  diff: DiffResult,
  pages: Array<{ page: number; similarity: number }>,
): string {
  const rows = diff.entries
    .map((entry) => {
      const label =
        entry.op === "equal"
          ? "без изменений"
          : entry.op === "added"
            ? "добавлено"
            : entry.op === "removed"
              ? "удалено"
              : `изменено · ${Math.round(entry.similarity * 100)}%`;
      const marker =
        entry.op === "equal" ? "·" : entry.op === "added" ? "+" : entry.op === "removed" ? "−" : "~";
      const before = entry.before ? `<p class="before">${escapeXml(entry.before)}</p>` : "";
      const after = entry.after ? `<p class="after">${escapeXml(entry.after)}</p>` : "";
      return `<article class="entry ${entry.op}"><span class="marker">${marker}</span>
        <div class="text">${before}${after}</div><span class="label">${label}</span></article>`;
    })
    .join("\n");

  const bar = (value: number) =>
    `<span class="bar"><span style="width:${value}%"></span></span>`;

  const pageRows = pages
    .map(
      (row) =>
        `<tr><td>${row.page}</td><td>${row.similarity}%</td><td>${bar(row.similarity)}</td></tr>`,
    )
    .join("");

  return `<!DOCTYPE html>
<html lang="ru"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Отчёт о сравнении — DocForge</title>
<style>
:root{--paper:#f3ede3;--ink:#171310;--accent:#c7452a;--rule:#dcd3c4;--muted:#8a8073}
*{box-sizing:border-box}body{margin:0;background:var(--paper);color:var(--ink);
font:16px/1.55 "IBM Plex Sans",system-ui,sans-serif;padding:32px}
main{max-width:920px;margin:0 auto}
h1{font-family:Georgia,serif;font-size:34px;margin:0 0 4px}
.meta{color:var(--muted);font-size:13px;letter-spacing:.08em;text-transform:uppercase}
.stats{display:flex;gap:24px;border-top:1px solid var(--rule);border-bottom:1px solid var(--rule);
padding:14px 0;margin:18px 0 26px;font-variant-numeric:tabular-nums}
.stats b{font-size:24px;font-family:Georgia,serif}
.entry{display:grid;grid-template-columns:24px 1fr auto;gap:14px;padding:10px 0;
border-bottom:1px solid var(--rule)}
.marker{font-family:"IBM Plex Mono",monospace;font-size:18px;color:var(--muted)}
.entry.added .marker{color:#2f7a4f}.entry.removed .marker{color:var(--accent)}
.entry.changed .marker{color:#b8860b}
.entry p{margin:2px 0}.before{color:var(--muted);text-decoration:line-through;
text-decoration-color:rgba(199,69,42,.55)}.after{color:var(--ink)}
.label{font-size:12px;color:var(--muted);text-transform:uppercase;letter-spacing:.06em}
table{border-collapse:collapse;width:100%;margin-top:24px}
td,th{border-bottom:1px solid var(--rule);padding:8px;text-align:left;font-variant-numeric:tabular-nums}
.bar{display:inline-block;width:160px;height:8px;background:var(--rule);vertical-align:middle}
.bar span{display:block;height:8px;background:var(--accent)}
@media print{body{background:#fff}}
</style></head><body><main>
<h1>Сравнение документов</h1>
<p class="meta">${escapeXml(nameA)} ↔ ${escapeXml(nameB)}</p>
<div class="stats">
<div><b>${diff.summary.similarityPercent}%</b><br>схожесть</div>
<div><b>${diff.summary.added}</b><br>добавлено</div>
<div><b>${diff.summary.removed}</b><br>удалено</div>
<div><b>${diff.summary.changed}</b><br>изменено</div>
<div><b>${diff.summary.equal}</b><br>без изменений</div>
</div>
${rows || "<p>Документы не содержат абзацев для сравнения.</p>"}
${
  pages.length > 0
    ? `<h2>Схожесть страниц</h2><table><tr><th>Страница</th><th>Схожесть</th><th></th></tr>${pageRows}</table>`
    : ""
}
</main></body></html>`;
}
