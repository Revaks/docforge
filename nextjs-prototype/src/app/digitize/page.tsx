"use client";

import Link from "next/link";
import { useEffect, useRef, useState } from "react";
import { FileDrop } from "@/components/file-drop";
import { JobCard } from "@/components/job-card";
import { call } from "@/lib/api";
import type { JobRow } from "@/db/schema";

interface NormBox {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

interface OcrBlock {
  text: string;
  kind: string;
  bbox: NormBox;
}

type Stage = "idle" | "ocr" | "ready" | "running";

const LANGS = [
  { id: "rus+eng", label: "русский + английский" },
  { id: "rus", label: "русский" },
  { id: "eng", label: "английский" },
];

function normalizeBox(box: NormBox, width: number, height: number): NormBox {
  return {
    x0: Math.max(0, Math.min(1, box.x0 / width)),
    y0: Math.max(0, Math.min(1, box.y0 / height)),
    x1: Math.max(0, Math.min(1, box.x1 / width)),
    y1: Math.max(0, Math.min(1, box.y1 / height)),
  };
}

/** Сборка абзацев из TSV-вывода Tesseract (запасной путь). */
function blocksFromTsv(tsv: string, width: number, height: number): OcrBlock[] {
  const rows = tsv.split("\n").slice(1).filter(Boolean);
  const groups = new Map<
    string,
    { words: Array<{ text: string; line: string; box: NormBox }> }
  >();

  for (const row of rows) {
    const cols = row.split("\t");
    if (cols.length < 11) continue;
    const level = Number(cols[0]);
    if (level !== 5) continue;
    const conf = Number(cols[9]);
    const text = cols[10]?.trim();
    if (!text || conf < 0) continue;

    const key = `${cols[2]}-${cols[3]}`;
    const left = Number(cols[5]);
    const top = Number(cols[6]);
    const w = Number(cols[7]);
    const h = Number(cols[8]);
    const entry = groups.get(key) ?? { words: [] };
    entry.words.push({
      text,
      line: `${cols[4]}`,
      box: { x0: left, y0: top, x1: left + w, y1: top + h },
    });
    groups.set(key, entry);
  }

  const blocks: OcrBlock[] = [];
  for (const { words } of groups.values()) {
    let text = "";
    let lastLine: string | null = null;
    let box: NormBox | null = null;

    for (const word of words) {
      if (lastLine !== null && word.line !== lastLine) text += "\n";
      else if (text && !text.endsWith("\n")) text += " ";
      text += word.text;
      lastLine = word.line;
      box = box
        ? {
            x0: Math.min(box.x0, word.box.x0),
            y0: Math.min(box.y0, word.box.y0),
            x1: Math.max(box.x1, word.box.x1),
            y1: Math.max(box.y1, word.box.y1),
          }
        : word.box;
    }

    if (box && text.trim()) {
      blocks.push({
        text: text.replace(/\n/g, " ").trim(),
        kind: "paragraph",
        bbox: normalizeBox(box, width, height),
      });
    }
  }
  return blocks;
}

export default function DigitizePage() {
  const [stage, setStage] = useState<Stage>("idle");
  const [file, setFile] = useState<File | null>(null);
  const [preview, setPreview] = useState<string | null>(null);
  const [size, setSize] = useState({ width: 1, height: 1 });
  const [blocks, setBlocks] = useState<OcrBlock[]>([]);
  const [phase, setPhase] = useState("");
  const [progress, setProgress] = useState(0);
  const [lang, setLang] = useState("rus+eng");
  const [dpi, setDpi] = useState(200);
  const [job, setJob] = useState<JobRow | null>(null);
  const [documentId, setDocumentId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const previewRef = useRef<string | null>(null);

  useEffect(() => {
    return () => {
      if (previewRef.current) URL.revokeObjectURL(previewRef.current);
    };
  }, []);

  const start = async (picked: File) => {
    setError(null);
    setJob(null);
    setDocumentId(null);
    setFile(picked);
    setStage("ocr");
    setPhase("загрузка движка");
    setProgress(0.05);

    if (previewRef.current) URL.revokeObjectURL(previewRef.current);
    const url = URL.createObjectURL(picked);
    previewRef.current = url;
    setPreview(url);

    try {
      const dimensions = await measure(url);
      setSize(dimensions);

      const Tesseract = await import("tesseract.js");
      const worker = await Tesseract.createWorker(lang, 1, {
        logger: (message: { status: string; progress: number }) => {
          setPhase(translatePhase(message.status));
          setProgress(message.progress ?? 0);
        },
      });

      const result = await worker.recognize(
        picked,
        {},
        { blocks: true, tsv: true, text: true },
      );
      await worker.terminate();

      const data = result.data;
      let extracted: OcrBlock[] = [];

      if (data.blocks && data.blocks.length > 0) {
        for (const block of data.blocks) {
          for (const paragraph of block.paragraphs) {
            const text = paragraph.text.trim();
            if (!text) continue;
            extracted.push({
              text,
              kind: "paragraph",
              bbox: normalizeBox(paragraph.bbox, dimensions.width, dimensions.height),
            });
          }
        }
      }

      if (extracted.length === 0 && data.tsv) {
        extracted = blocksFromTsv(data.tsv, dimensions.width, dimensions.height);
      }

      if (extracted.length === 0 && data.text.trim()) {
        extracted = [
          {
            text: data.text.trim(),
            kind: "paragraph",
            bbox: { x0: 0.06, y0: 0.05, x1: 0.94, y1: 0.95 },
          },
        ];
      }

      if (extracted.length === 0) {
        throw new Error(
          "Текст не найден: похоже, на изображении нет читаемого текста или не удалось загрузить языковые данные.",
        );
      }

      setBlocks(extracted);
      setStage("ready");
    } catch (err) {
      setStage("idle");
      setError(
        err instanceof Error
          ? err.message
          : "Не удалось распознать изображение",
      );
    }
  };

  const run = async () => {
    if (!file) return;
    setStage("running");
    setError(null);
    try {
      const form = new FormData();
      form.append("file", file);
      form.append("blocks", JSON.stringify(blocks));
      form.append("language", lang);
      form.append("dpi", String(dpi));

      const response = await fetch("/api/digitize", {
        method: "POST",
        body: form,
      });
      const data = (await response.json()) as {
        job?: JobRow;
        documentId?: string;
        error?: string;
      };
      if (!response.ok || !data.job) {
        throw new Error(data.error ?? `Ошибка ${response.status}`);
      }
      setJob(data.job);
      setDocumentId(data.documentId ?? null);
      setStage("ready");
    } catch (err) {
      setStage("ready");
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div>
      <header className="border-b border-ink pb-6 pt-10">
        <p className="caps">02 · оцифровка</p>
        <h1 className="display mt-3 text-[clamp(32px,5vw,52px)]">
          Скан → текст → searchable&nbsp;PDF
        </h1>
        <p className="mt-3 max-w-2xl text-[16px] text-ink-soft">
          Распознавание идёт прямо в браузере (Tesseract.js), результат — PDF с
          невидимым текстовым слоем (поиск и копирование работают) и DOCX.
        </p>
      </header>

      <div className="mt-8 grid gap-8 lg:grid-cols-[1fr_1fr]">
        <section>
          <h2 className="caps border-b border-rule pb-2">изображение</h2>

          {stage === "idle" && (
            <div className="mt-4">
              <FileDrop
                accept="image/png,image/jpeg"
                hint="PNG или JPEG · страница скана целиком"
                onFile={(picked) => void start(picked)}
              />
            </div>
          )}

          {stage !== "idle" && preview && (
            <div className="mt-4">
              <div className="panel relative overflow-hidden">
                {/* eslint-disable-next-line @next/next/no-img-element */}
                <img
                  src={preview}
                  alt="Загруженный скан"
                  className="block w-full"
                  style={{ maxHeight: 520, objectFit: "contain" }}
                />
                <div className="pointer-events-none absolute inset-0">
                  {blocks.map((block, index) => (
                    <span
                      key={index}
                      title={block.text.slice(0, 60)}
                      style={{
                        position: "absolute",
                        left: `${block.bbox.x0 * 100}%`,
                        top: `${block.bbox.y0 * 100}%`,
                        width: `${(block.bbox.x1 - block.bbox.x0) * 100}%`,
                        height: `${(block.bbox.y1 - block.bbox.y0) * 100}%`,
                        border: "1px solid rgba(199,69,42,0.75)",
                        background: "rgba(199,69,42,0.08)",
                      }}
                    />
                  ))}
                </div>
              </div>

              <div className="mt-3 flex flex-wrap items-center gap-3">
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  onClick={() => {
                    setStage("idle");
                    setBlocks([]);
                    setFile(null);
                    setJob(null);
                    setError(null);
                  }}
                >
                  другой файл
                </button>
                <span className="caps">
                  {size.width}×{size.height} px · {blocks.length} абзацев
                </span>
              </div>
            </div>
          )}

          {stage === "ocr" && (
            <div className="mt-4">
              <div className="progress">
                <span style={{ width: `${Math.round(progress * 100)}%` }} />
              </div>
              <p className="caps mt-2">
                {phase} · {Math.round(progress * 100)}%
              </p>
              <p className="mt-2 text-[14px] text-ink-soft">
                Первый запуск скачивает языковые данные Tesseract — это нормально.
              </p>
            </div>
          )}

          {stage === "ready" && blocks.length > 0 && (
            <div className="mt-6">
              <h3 className="caps border-b border-rule pb-2">распознанный текст</h3>
              <ul className="mt-2 space-y-2">
                {blocks.slice(0, 6).map((block, index) => (
                  <li
                    key={index}
                    className="border-l-2 border-rule pl-3 text-[15px] text-ink-soft"
                  >
                    {block.text.slice(0, 220)}
                    {block.text.length > 220 ? "…" : ""}
                  </li>
                ))}
              </ul>
              {blocks.length > 6 && (
                <p className="caps mt-2">…и ещё {blocks.length - 6} абзацев</p>
              )}
            </div>
          )}
        </section>

        <section>
          <h2 className="caps border-b border-rule pb-2">настройки и сборка</h2>

          <div className="mt-4 grid gap-4 sm:grid-cols-2">
            <label className="block">
              <span className="caps">язык распознавания</span>
              <select
                className="field mt-1"
                value={lang}
                disabled={stage === "ocr" || stage === "running"}
                onChange={(event) => setLang(event.target.value)}
              >
                {LANGS.map((option) => (
                  <option key={option.id} value={option.id}>
                    {option.label}
                  </option>
                ))}
              </select>
            </label>

            <label className="block">
              <span className="caps">разрешение, dpi</span>
              <select
                className="field mt-1"
                value={dpi}
                disabled={stage === "running"}
                onChange={(event) => setDpi(Number(event.target.value))}
              >
                {[150, 200, 300, 400].map((value) => (
                  <option key={value} value={value}>
                    {value}
                  </option>
                ))}
              </select>
            </label>
          </div>

          <button
            type="button"
            className="btn btn-primary mt-5 w-full justify-center"
            disabled={stage !== "ready" || blocks.length === 0}
            onClick={() => void run()}
          >
            {stage === "running" ? "собираем…" : "Собрать searchable PDF и DOCX"}
          </button>

          {error && (
            <p className="mt-4 border-l-2 border-accent bg-sheet px-3 py-2 text-[14px]">
              {error}
            </p>
          )}

          {job && (
            <div className="mt-5">
              <JobCard job={job} />
              {documentId && (
                <Link
                  href={`/editor/${documentId}`}
                  className="btn btn-ghost mt-3 w-full justify-center"
                >
                  открыть в редакторе
                </Link>
              )}
            </div>
          )}

          <div className="mt-8 border-t border-rule pt-4">
            <p className="caps">как это считается</p>
            <p className="mt-2 text-[14px] text-ink-soft">
              Блоки OCR приходят с координатами в пикселях, нормализуются к
              странице (0..1) и ложатся в PDF тем же слоем, что и растр: текст
              невидим, но ищется в любом просмотрщике. Вертикальные зазоры и
              отступы собирают строки в абзацы.
            </p>
          </div>
        </section>
      </div>
    </div>
  );
}

function translatePhase(status: string): string {
  const map: Record<string, string> = {
    "loading tesseract core": "загрузка ядра tesseract",
    "initializing tesseract": "инициализация",
    "loading language traineddata": "загрузка языковых данных",
    "initializing api": "подготовка API",
    "recognizing text": "распознавание текста",
  };
  return map[status] ?? status;
}

function measure(url: string): Promise<{ width: number; height: number }> {
  return new Promise((resolve, reject) => {
    const image = new Image();
    image.onload = () =>
      resolve({
        width: image.naturalWidth || 1,
        height: image.naturalHeight || 1,
      });
    image.onerror = () => reject(new Error("Не удалось прочитать изображение"));
    image.src = url;
  });
}
