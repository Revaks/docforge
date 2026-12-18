"use client";

import type { JobRow } from "@/db/schema";
import { formatDate, formatSize } from "@/lib/api";

interface Props {
  job: JobRow;
  compact?: boolean;
}

function statusBadge(job: JobRow): { cls: string; label: string } {
  switch (job.status) {
    case "done":
      return { cls: "badge badge-ok", label: "готово" };
    case "failed":
      return { cls: "badge badge-err", label: "ошибка" };
    default:
      return { cls: "badge badge-run", label: "выполняется" };
  }
}

/** Карточка задачи: статус, стадия, прогресс, файлы результата. */
export function JobCard({ job, compact = false }: Props) {
  const badge = statusBadge(job);
  const output = job.output as { files?: Array<{ name: string; url: string; size: number }> } | null;
  const files = output?.files ?? [];

  return (
    <div className="panel p-4" id={job.id}>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <span className="mono text-[13px] uppercase tracking-[0.14em]">
            {job.kind}
          </span>
          <span className={badge.cls}>
            {job.status === "running" && <span className="pulse">●</span>}
            {badge.label}
          </span>
        </div>
        <span className="mono text-[12px] text-muted">{formatDate(job.createdAt)}</span>
      </div>

      <p className="mt-2 text-[15px] text-ink-soft">
        {job.error ?? job.stage ?? "в очереди"}
      </p>

      {job.status === "running" && (
        <div className="progress mt-3">
          <span style={{ width: `${Math.max(4, job.progress)}%` }} />
        </div>
      )}

      {files.length > 0 && !compact && (
        <ul className="mt-4 border-t border-rule pt-3">
          {files.map((file) => (
            <li
              key={file.url}
              className="flex items-center justify-between gap-4 py-1.5"
            >
              <a
                href={file.url}
                className="truncate text-[15px] underline decoration-rule underline-offset-4 hover:text-accent hover:decoration-accent"
              >
                {file.name}
              </a>
              <span className="mono shrink-0 text-[12px] text-muted">
                {formatSize(file.size)} ↓
              </span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
