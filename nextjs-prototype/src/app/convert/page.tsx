"use client";

import Link from "next/link";
import { useEffect, useState } from "react";
import { FileDrop } from "@/components/file-drop";
import { JobCard } from "@/components/job-card";
import { ApiError, call, formatDate } from "@/lib/api";
import type { DocumentRow, JobRow } from "@/db/schema";

type DocListItem = Pick<
  DocumentRow,
  "id" | "name" | "kind" | "title" | "pageCount" | "blockCount" | "createdAt"
>;

const TARGETS = [
  { id: "docx", label: "DOCX", hint: "Word-документ: абзацы, заголовки, таблицы" },
  { id: "pdf", label: "PDF", hint: "Печатный PDF со встроенными шрифтами" },
  { id: "epub", label: "EPUB 3", hint: "Книга с оглавлением и главами" },
] as const;

type Target = (typeof TARGETS)[number]["id"];

export default function ConvertPage() {
  const [docs, setDocs] = useState<DocListItem[]>([]);
  const [selected, setSelected] = useState<DocumentRow | null>(null);
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState(0);
  const [target, setTarget] = useState<Target>("docx");
  const [job, setJob] = useState<JobRow | null>(null);
  const [running, setRunning] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const loadList = () => {
    call<{ documents: DocListItem[] }>("GET", "/api/documents")
      .then((result) => setDocs(result.documents))
      .catch(() => undefined);
  };

  useEffect(loadList, []);

  const takeFile = async (file: File) => {
    setError(null);
    setJob(null);
    setBusy(true);
    setProgress(0);
    try {
      const result = await uploadDocument(file);
      setSelected(result.document);
      loadList();
    } catch (err) {
      setError(err instanceof ApiError || err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const uploadDocument = (file: File) =>
    uploadWithProgress<DocumentRow>(file);

  const run = async () => {
    if (!selected) return;
    setRunning(true);
    setError(null);
    setJob(null);
    try {
      const result = await call<{ job: JobRow }>("POST", "/api/jobs", {
        kind: "convert",
        documentId: selected.id,
        target,
      });
      setJob(result.job);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRunning(false);
    }
  };

  const noTextLayer = selected !== null && selected.blockCount === 0;

  return (
    <div>
      <header className="border-b border-ink pb-6 pt-10">
        <p className="caps">01 · конвертация</p>
        <h1 className="display mt-3 text-[clamp(32px,5vw,52px)]">
          PDF ↔ Word, PDF → EPUB&nbsp;3
        </h1>
        <p className="mt-3 max-w-2xl text-[16px] text-ink-soft">
          Загрузите документ или выберите уже открытый, отметьте целевой формат —
          DocForge собрёт файл и положит его в журнал задач.
        </p>
      </header>

      <div className="mt-8 grid gap-8 lg:grid-cols-[1.15fr_0.85fr]">
        {/* Источник */}
        <section>
          <h2 className="caps border-b border-rule pb-2">источник</h2>

          <div className="mt-4">
            <FileDrop
              accept=".pdf,.docx"
              hint="PDF или DOCX · файл не покидает машину"
              disabled={busy}
              onFile={(file) => void takeFile(file)}
            />
          </div>

          {busy && (
            <div className="mt-3">
              <div className="progress">
                <span style={{ width: `${Math.round(progress * 100)}%` }} />
              </div>
              <p className="caps mt-2">разбор документа…</p>
            </div>
          )}

          {selected && (
            <div className="panel mt-4 p-4 rise">
              <div className="flex items-start justify-between gap-4">
                <div>
                  <p className="caps">выбран</p>
                  <p className="display mt-1 text-[24px]">
                    {selected.title || selected.name}
                  </p>
                  <p className="mono mt-1 text-[12px] text-muted">
                    {selected.kind.toUpperCase()} · {selected.pageCount} стр. ·{" "}
                    {selected.blockCount} блоков
                  </p>
                </div>
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  onClick={() => {
                    setSelected(null);
                    setJob(null);
                  }}
                >
                  сбросить
                </button>
              </div>

              {noTextLayer && (
                <p className="mt-3 border-l-2 border-accent bg-sheet px-3 py-2 text-[14px] text-ink-soft">
                  В документе нет текстового слоя — похоже на скан.{" "}
                  <Link href="/digitize" className="text-accent underline underline-offset-4">
                    Оцифровать его в разделе 02 →
                  </Link>
                </p>
              )}
            </div>
          )}

          {docs.length > 0 && (
            <div className="mt-6">
              <h3 className="caps border-b border-rule pb-2">
                или откройте ранее загруженное
              </h3>
              <ul className="mt-1">
                {docs.slice(0, 8).map((doc) => (
                  <li key={doc.id} className="border-b border-rule">
                    <button
                      type="button"
                      className="flex w-full items-baseline justify-between gap-4 py-2.5 text-left transition-colors hover:bg-sheet"
                      onClick={async () => {
                        setError(null);
                        setJob(null);
                        try {
                          const result = await call<{ document: DocumentRow }>(
                            "GET",
                            `/api/documents/${doc.id}`,
                          );
                          setSelected(result.document);
                        } catch (err) {
                          setError(err instanceof Error ? err.message : String(err));
                        }
                      }}
                    >
                      <span className="truncate">
                        <span className="font-medium">{doc.title || doc.name}</span>
                        <span className="caps ml-3">{doc.kind}</span>
                      </span>
                      <span className="mono shrink-0 text-[12px] text-muted">
                        {doc.pageCount} стр. · {formatDate(doc.createdAt)}
                      </span>
                    </button>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </section>

        {/* Цель */}
        <section>
          <h2 className="caps border-b border-rule pb-2">цель</h2>

          <div className="mt-4 flex flex-col gap-2">
            {TARGETS.map((option) => {
              const active = target === option.id;
              return (
                <button
                  key={option.id}
                  type="button"
                  onClick={() => setTarget(option.id)}
                  className={`panel px-4 py-3 text-left transition-colors ${
                    active ? "border-ink bg-paper-2" : "hover:border-muted"
                  }`}
                  aria-pressed={active}
                >
                  <span className="flex items-baseline justify-between gap-3">
                    <span className="mono text-[14px] uppercase tracking-[0.12em]">
                      {option.label}
                    </span>
                    <span
                      className="caps"
                      style={{ color: active ? "var(--color-accent)" : undefined }}
                    >
                      {active ? "выбрано" : "выбрать"}
                    </span>
                  </span>
                  <span className="mt-1 block text-[14px] text-ink-soft">
                    {option.hint}
                  </span>
                </button>
              );
            })}
          </div>

          <button
            type="button"
            className="btn btn-primary mt-5 w-full justify-center"
            disabled={!selected || running}
            onClick={() => void run()}
          >
            {running ? "собираем…" : "Сконвертировать"}
          </button>

          {error && (
            <p className="mt-4 border-l-2 border-accent bg-sheet px-3 py-2 text-[14px]">
              {error}
            </p>
          )}

          {job && (
            <div className="mt-5">
              <JobCard job={job} />
              {job.status === "done" && selected && (
                <Link
                  href={`/editor/${selected.id}`}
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
              PDF разбирается на страницы и абзацы, DOCX читается из OPC, EPUB
              собирается как OEBPS-пакет. Конвертация идёт на сервере рядом с
              вами, сетевых вызовов нет.
            </p>
          </div>
        </section>
      </div>
    </div>
  );
}

/** Загрузка файла с прогрессом (XHR). */
function uploadWithProgress<T>(file: File): Promise<{ document: T }> {
  return new Promise((resolve, reject) => {
    const form = new FormData();
    form.append("file", file);

    const xhr = new XMLHttpRequest();
    xhr.open("POST", "/api/documents");
    xhr.upload.onprogress = (event) => {
      if (event.lengthComputable) {
        const element = document.querySelector<HTMLElement>(".progress > span");
        if (element) element.style.width = `${Math.round((event.loaded / event.total) * 100)}%`;
      }
    };
    xhr.onload = () => {
      try {
        const data = JSON.parse(xhr.responseText) as { document: T; error?: string };
        if (xhr.status >= 200 && xhr.status < 300) resolve(data);
        else reject(new Error(data.error ?? `Ошибка ${xhr.status}`));
      } catch {
        reject(new Error(`Ошибка ${xhr.status}`));
      }
    };
    xhr.onerror = () => reject(new Error("Сетевая ошибка"));
    xhr.send(form);
  });
}
