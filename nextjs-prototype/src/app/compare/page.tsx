"use client";

import { useEffect, useState } from "react";
import { JobCard } from "@/components/job-card";
import { call, formatDate } from "@/lib/api";
import type { DocumentRow, JobRow } from "@/db/schema";
import type { DiffEntry, DiffSummary } from "@/lib/diff";

type DocListItem = Pick<
  DocumentRow,
  "id" | "name" | "title" | "kind" | "pageCount" | "blockCount" | "createdAt"
>;

interface CompareOutput {
  diff: { entries: DiffEntry[]; summary: DiffSummary };
  pages: Array<{ page: number; similarity: number }>;
  files: Array<{ name: string; url: string; size: number }>;
}

const OP_LABEL: Record<string, string> = {
  equal: "без изменений",
  added: "добавлено",
  removed: "удалено",
  changed: "изменено",
};

const OP_MARKER: Record<string, string> = {
  equal: "·",
  added: "+",
  removed: "−",
  changed: "~",
};

export default function ComparePage() {
  const [docs, setDocs] = useState<DocListItem[]>([]);
  const [aId, setAId] = useState("");
  const [bId, setBId] = useState("");
  const [withPages, setWithPages] = useState(true);
  const [running, setRunning] = useState(false);
  const [job, setJob] = useState<JobRow | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [limit, setLimit] = useState(40);

  useEffect(() => {
    call<{ documents: DocListItem[] }>("GET", "/api/documents")
      .then((result) => {
        setDocs(result.documents);
        if (result.documents.length >= 1) setAId(result.documents[0].id);
        if (result.documents.length >= 2) setBId(result.documents[1].id);
      })
      .catch((err: unknown) =>
        setError(err instanceof Error ? err.message : String(err)),
      );
  }, []);

  const output = job?.output as CompareOutput | null;
  const diff = output?.diff ?? null;
  const pages = output?.pages ?? [];

  const run = async () => {
    if (!aId || !bId) return;
    setRunning(true);
    setError(null);
    setJob(null);
    setLimit(40);
    try {
      const result = await call<{ job: JobRow }>("POST", "/api/jobs", {
        kind: "compare",
        aId,
        bId,
        pages: withPages,
      });
      setJob(result.job);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRunning(false);
    }
  };

  const selectedA = docs.find((doc) => doc.id === aId);
  const selectedB = docs.find((doc) => doc.id === bId);
  const canRun = Boolean(aId && bId && aId !== bId && !running);

  return (
    <div>
      <header className="border-b border-ink pb-6 pt-10">
        <p className="caps">03 · сравнение</p>
        <h1 className="display mt-3 text-[clamp(32px,5vw,52px)]">
          Diff по абзацам и схожесть страниц
        </h1>
        <p className="mt-3 max-w-2xl text-[16px] text-ink-soft">
          Два документа сводятся к одной модели: абзацы сопоставляются, изменения
          помечаются как добавлено / удалено / изменено, а для сканов считается
          попиксельная схожесть страниц.
        </p>
      </header>

      <section className="mt-8 grid gap-6 md:grid-cols-[1fr_1fr_auto] md:items-end">
        <label className="block">
          <span className="caps">документ А</span>
          <select
            className="field mt-1"
            value={aId}
            onChange={(event) => setAId(event.target.value)}
          >
            <option value="">— выберите —</option>
            {docs.map((doc) => (
              <option key={doc.id} value={doc.id}>
                {doc.title || doc.name} · {doc.pageCount} стр.
              </option>
            ))}
          </select>
        </label>

        <label className="block">
          <span className="caps">документ Б</span>
          <select
            className="field mt-1"
            value={bId}
            onChange={(event) => setBId(event.target.value)}
          >
            <option value="">— выберите —</option>
            {docs.map((doc) => (
              <option key={doc.id} value={doc.id}>
                {doc.title || doc.name} · {doc.pageCount} стр.
              </option>
            ))}
          </select>
        </label>

        <button
          type="button"
          className="btn btn-primary justify-center"
          disabled={!canRun}
          onClick={() => void run()}
        >
          {running ? "сравниваем…" : "Сравнить"}
        </button>
      </section>

      <div className="mt-4 flex flex-wrap items-center gap-4">
        <label className="flex cursor-pointer items-center gap-2 text-[14px] text-ink-soft">
          <input
            type="checkbox"
            checked={withPages}
            onChange={(event) => setWithPages(event.target.checked)}
            className="h-4 w-4 accent-[var(--color-accent)]"
          />
          сравнивать страницы сканов (попиксельно)
        </label>
        <span className="caps">
          {aId && bId && aId === bId
            ? "выберите два разных документа"
            : selectedA && selectedB
              ? `${selectedA.kind} ↔ ${selectedB.kind}`
              : "нужно два документа"}
        </span>
      </div>

      {error && (
        <p className="mt-4 border-l-2 border-accent bg-sheet px-3 py-2 text-[14px]">
          {error}
        </p>
      )}

      {job && (
        <div className="mt-6">
          <JobCard job={job} />
        </div>
      )}

      {diff && (
        <section className="mt-8">
          <div className="grid grid-cols-2 gap-4 border-y border-ink py-4 sm:grid-cols-5">
            <Stat label="схожесть" value={`${diff.summary.similarityPercent}%`} accent />
            <Stat label="добавлено" value={diff.summary.added} />
            <Stat label="удалено" value={diff.summary.removed} />
            <Stat label="изменено" value={diff.summary.changed} />
            <Stat label="без изменений" value={diff.summary.equal} />
          </div>

          <div className="mt-6 grid gap-8 lg:grid-cols-[1.4fr_0.6fr]">
            <div>
              <div className="flex items-baseline justify-between border-b border-rule pb-2">
                <h2 className="caps">попараграфный diff</h2>
                <span className="caps">
                  {selectedA?.title || "А"} → {selectedB?.title || "Б"}
                </span>
              </div>

              <div className="mt-2">
                {diff.entries.length === 0 && (
                  <p className="py-6 text-[15px] text-muted">
                    В документах нет абзацев для сравнения.
                  </p>
                )}

                {diff.entries.slice(0, limit).map((entry, index) => (
                  <div
                    key={index}
                    className={`diff-entry diff-${entry.op}`}
                  >
                    <span className="diff-marker">{OP_MARKER[entry.op]}</span>
                    <div>
                      {entry.before !== null && entry.op !== "equal" && (
                        <p className="diff-before text-[15px]">{entry.before}</p>
                      )}
                      {entry.after !== null && (
                        <p className="text-[15px]">{entry.after}</p>
                      )}
                      <p className="caps mt-1">
                        {OP_LABEL[entry.op]}
                        {entry.op === "changed" &&
                          ` · ${Math.round(entry.similarity * 100)}%`}
                      </p>
                    </div>
                  </div>
                ))}

                {diff.entries.length > limit && (
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm mt-4"
                    onClick={() => setLimit((value) => value + 80)}
                  >
                    показать ещё ({diff.entries.length - limit})
                  </button>
                )}
              </div>
            </div>

            <aside>
              {pages.length > 0 && (
                <div>
                  <h2 className="caps border-b border-rule pb-2">
                    схожесть страниц
                  </h2>
                  <table className="mt-2 w-full text-[14px]">
                    <tbody>
                      {pages.map((row) => (
                        <tr key={row.page} className="border-b border-rule">
                          <td className="mono py-2 text-muted">
                            стр. {row.page}
                          </td>
                          <td className="mono py-2 text-right">
                            {row.similarity}%
                          </td>
                          <td className="w-24 py-2">
                            <span className="progress block">
                              <span style={{ width: `${row.similarity}%` }} />
                            </span>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}

              <div className="mt-6 border-t border-rule pt-4">
                <p className="caps">легенда</p>
                <ul className="mt-2 space-y-1 text-[14px] text-ink-soft">
                  <li>
                    <span className="mono text-good">+</span> добавлено в Б
                  </li>
                  <li>
                    <span className="mono text-accent">−</span> удалено из А
                  </li>
                  <li>
                    <span className="mono text-warn">~</span> изменено (схожесть
                    абзацев)
                  </li>
                  <li>
                    <span className="mono text-muted">·</span> без изменений
                  </li>
                </ul>
                <p className="caps mt-4">
                  отчёт · {formatDate(job?.createdAt ?? new Date())}
                </p>
              </div>
            </aside>
          </div>
        </section>
      )}

      {!diff && !job && (
        <div className="panel mt-8 px-6 py-10 text-center">
          <p className="caps">сравнение не запускалось</p>
          <p className="mx-auto mt-2 max-w-md text-[15px] text-ink-soft">
            Выберите два документа — например, два варианта одной книги или два
            скана одного издания.
          </p>
        </div>
      )}
    </div>
  );
}

function Stat({
  label,
  value,
  accent = false,
}: {
  label: string;
  value: string | number;
  accent?: boolean;
}) {
  return (
    <div>
      <p className="caps">{label}</p>
      <p
        className="display text-[30px]"
        style={{ color: accent ? "var(--color-accent)" : undefined }}
      >
        {value}
      </p>
    </div>
  );
}
