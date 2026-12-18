"use client";

import Link from "next/link";
import { useParams } from "next/navigation";
import { useCallback, useEffect, useMemo, useState } from "react";
import { JobCard } from "@/components/job-card";
import { call, formatDate } from "@/lib/api";
import type { DocumentRow, JobRow } from "@/db/schema";
import type { DocumentSpec } from "@/lib/spec";

const KIND_LABEL: Record<string, string> = {
  title: "заголовок",
  heading: "подзаголовок",
  paragraph: "абзац",
  list: "список",
  quote: "цитата",
  table: "таблица",
  figure: "иллюстрация",
  footnote: "сноска",
  caption: "подпись",
};

export default function EditorPage() {
  const params = useParams<{ id: string }>();
  const id = params.id;

  const [doc, setDoc] = useState<DocumentRow | null>(null);
  const [edits, setEdits] = useState<Record<string, string>>({});
  const [title, setTitle] = useState("");
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [job, setJob] = useState<JobRow | null>(null);
  const [revisions, setRevisions] = useState(0);
  const [loading, setLoading] = useState(true);

  const load = useCallback(async () => {
    try {
      const result = await call<{ document: DocumentRow }>(
        "GET",
        `/api/documents/${id}`,
      );
      setDoc(result.document);
      setTitle(result.document.title);
      setLoading(false);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setLoading(false);
    }
  }, [id]);

  useEffect(() => {
    void load();
  }, [load]);

  const dirty = useMemo(() => Object.keys(edits).length > 0, [edits]);

  const save = useCallback(async () => {
    if (!doc || Object.keys(edits).length === 0) return;
    setSaving(true);
    setError(null);
    try {
      const result = await call<{ document: DocumentRow; applied: number }>(
        "PATCH",
        `/api/documents/${doc.id}`,
        {
          edits: Object.entries(edits).map(([blockId, text]) => ({ blockId, text })),
          title,
          note: "правка в редакторе",
        },
      );
      setDoc(result.document);
      setEdits({});
      setRevisions((value) => value + 1);
      setMessage(`сохранено · правок в этой сессии: ${result.applied}`);
      window.setTimeout(() => setMessage(null), 4000);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  }, [doc, edits, title]);

  // Ctrl/Cmd+S — сохранить
  useEffect(() => {
    const handler = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "s") {
        event.preventDefault();
        void save();
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [save]);

  // Предупреждение о несохранённых правках
  useEffect(() => {
    if (!dirty) return;
    const handler = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = "";
    };
    window.addEventListener("beforeunload", handler);
    return () => window.removeEventListener("beforeunload", handler);
  }, [dirty]);

  const exportAs = async (target: "docx" | "pdf" | "epub") => {
    if (!doc) return;
    setJob(null);
    setError(null);
    try {
      const result = await call<{ job: JobRow }>("POST", "/api/jobs", {
        kind: "convert",
        documentId: doc.id,
        target,
      });
      setJob(result.job);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  if (loading) {
    return (
      <p className="caps py-16 text-center">загрузка документа…</p>
    );
  }

  if (!doc) {
    return (
      <div className="py-16 text-center">
        <p className="display text-3xl">Документ не найден</p>
        <p className="mt-3 text-[15px] text-ink-soft">{error}</p>
        <Link href="/editor" className="btn mt-6">
          к списку документов
        </Link>
      </div>
    );
  }

  const spec: DocumentSpec = doc.spec;
  const editedCount = Object.keys(edits).length;

  return (
    <div>
      <header className="border-b border-ink pb-5 pt-10">
        <div className="flex flex-wrap items-end justify-between gap-4">
          <div className="min-w-0">
            <p className="caps">04 · редактор · {doc.kind.toUpperCase()}</p>
            <input
              className="display mt-2 w-full max-w-2xl border-b border-transparent bg-transparent text-[clamp(28px,4.5vw,44px)] leading-tight outline-none transition-colors hover:border-rule focus:border-accent"
              value={title}
              onChange={(event) => setTitle(event.target.value)}
              aria-label="Заголовок документа"
            />
            <p className="mono mt-2 text-[12px] text-muted">
              {spec.pages.length} стр. · {doc.blockCount} абзацев · ревизий в
              сессии: {revisions}
            </p>
          </div>

          <div className="flex flex-wrap gap-2">
            <button
              type="button"
              className="btn btn-primary"
              disabled={!dirty || saving}
              onClick={() => void save()}
            >
              {saving ? "сохраняем…" : dirty ? `Сохранить (${editedCount})` : "Сохранено"}
            </button>
            <button
              type="button"
              className="btn btn-ghost"
              onClick={() => void exportAs("docx")}
            >
              экспорт DOCX
            </button>
            <button
              type="button"
              className="btn btn-ghost"
              onClick={() => void exportAs("pdf")}
            >
              экспорт PDF
            </button>
            <button
              type="button"
              className="btn btn-ghost"
              onClick={() => void exportAs("epub")}
            >
              экспорт EPUB
            </button>
          </div>
        </div>

        <div className="mt-4 flex flex-wrap items-center gap-4">
          <span className="caps">
            правки только текста · позиции блоков не меняются
          </span>
          {message && <span className="caps text-good">{message}</span>}
          {dirty && <span className="caps text-accent">не сохранено: {editedCount}</span>}
        </div>
      </header>

      {error && (
        <p className="mt-4 border-l-2 border-accent bg-sheet px-3 py-2 text-[14px]">
          {error}
        </p>
      )}

      {job && (
        <div className="mt-5">
          <JobCard job={job} />
        </div>
      )}

      <div className="mt-8 grid gap-8 lg:grid-cols-[180px_1fr]">
        <nav className="hidden lg:block">
          <div className="sticky top-28">
            <p className="caps border-b border-rule pb-2">страницы</p>
            <ul className="mt-2 space-y-1">
              {spec.pages.map((page) => (
                <li key={page.index}>
                  <a
                    href={`#page-${page.index}`}
                    className="mono block py-1 text-[13px] text-ink-soft transition-colors hover:text-accent"
                  >
                    {String(page.index + 1).padStart(2, "0")} ·{" "}
                    {page.blocks.length} бл.
                  </a>
                </li>
              ))}
            </ul>
            <p className="caps mt-6 border-t border-rule pt-3">
              ctrl+s — сохранить
            </p>
          </div>
        </nav>

        <div>
          {spec.pages.map((page) => (
            <section key={page.index} id={`page-${page.index}`} className="mb-10">
              <div className="flex items-baseline justify-between border-b border-ink pb-1">
                <h2 className="caps">
                  страница {String(page.index + 1).padStart(2, "0")}
                </h2>
                <span className="caps">
                  {Math.round(page.widthPt)}×{Math.round(page.heightPt)} pt
                </span>
              </div>

              {page.blocks.length === 0 && (
                <p className="py-4 text-[15px] text-muted">
                  На странице нет текстового слоя —{" "}
                  <Link href="/digitize" className="text-accent underline underline-offset-4">
                    оцифровать скан
                  </Link>
                  .
                </p>
              )}

              <div className="mt-3 space-y-4">
                {page.blocks.map((block) => {
                  const value = edits[block.id] ?? block.text;
                  const changed = block.id in edits;
                  return (
                    <div
                      key={block.id}
                      className={`grid gap-3 border-l-2 pl-4 sm:grid-cols-[110px_1fr] ${
                        changed ? "border-accent" : "border-rule"
                      }`}
                    >
                      <div>
                        <p className="mono text-[11px] text-muted">{block.id}</p>
                        <p className="caps mt-1">
                          {KIND_LABEL[block.kind] ?? block.kind}
                        </p>
                      </div>
                      <div>
                        <textarea
                          className="field"
                          rows={Math.min(10, Math.max(2, Math.ceil(value.length / 70)))}
                          value={value}
                          onChange={(event) =>
                            setEdits((current) => ({
                              ...current,
                              [block.id]: event.target.value,
                            }))
                          }
                          onBlur={() => {
                            if (value === block.text) {
                              setEdits((current) => {
                                const next = { ...current };
                                delete next[block.id];
                                return next;
                              });
                            }
                          }}
                        />
                        <div className="mt-1 flex items-center justify-between">
                          <span className="caps">
                            {value.length} зн. · x {block.bbox.x0.toFixed(2)}…
                            {block.bbox.x1.toFixed(2)}
                          </span>
                          {changed && (
                            <button
                              type="button"
                              className="caps text-accent hover:underline"
                              onClick={() =>
                                setEdits((current) => {
                                  const next = { ...current };
                                  delete next[block.id];
                                  return next;
                                })
                              }
                            >
                              откатить абзац
                            </button>
                          )}
                        </div>
                      </div>
                    </div>
                  );
                })}
              </div>
            </section>
          ))}

          <p className="caps border-t border-rule pt-4">
            последнее открытие · {formatDate(doc.createdAt)}
          </p>
        </div>
      </div>
    </div>
  );
}
