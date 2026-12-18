"use client";

import Link from "next/link";
import { useEffect, useState } from "react";
import { JobCard } from "@/components/job-card";
import { call, formatDate } from "@/lib/api";
import type { JobRow } from "@/db/schema";

type Filter = "all" | "running" | "done" | "failed";

const FILTERS: Array<{ id: Filter; label: string }> = [
  { id: "all", label: "все" },
  { id: "running", label: "в работе" },
  { id: "done", label: "готовые" },
  { id: "failed", label: "с ошибкой" },
];

export default function JobsPage() {
  const [list, setList] = useState<JobRow[]>([]);
  const [filter, setFilter] = useState<Filter>("all");
  const [error, setError] = useState<string | null>(null);

  const refresh = async () => {
    try {
      const result = await call<{ jobs: JobRow[] }>("GET", "/api/jobs");
      setList(result.jobs);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  useEffect(() => {
    void refresh();
    // Локальный сервер: опрос каждые 2 с, пока страница открыта.
    const timer = window.setInterval(() => void refresh(), 2000);
    return () => window.clearInterval(timer);
  }, []);

  const visible = list.filter((job) => filter === "all" || job.status === filter);
  const active = list.filter((job) => job.status === "running").length;

  return (
    <div>
      <header className="border-b border-ink pb-6 pt-10">
        <p className="caps">05 · задачи</p>
        <h1 className="display mt-3 text-[clamp(32px,5vw,52px)]">Журнал работ</h1>
        <p className="mt-3 max-w-2xl text-[16px] text-ink-soft">
          Каждая конвертация, оцифровка и сравнение — задача со стадией,
          прогрессом и файлами результата.{" "}
          {active > 0 ? `Сейчас в работе: ${active}.` : "Очередь пуста."}
        </p>
      </header>

      <div className="mt-6 flex flex-wrap items-center gap-2">
        {FILTERS.map((option) => (
          <button
            key={option.id}
            type="button"
            onClick={() => setFilter(option.id)}
            className={`btn btn-sm ${filter === option.id ? "btn-primary" : "btn-ghost"}`}
          >
            {option.label}
          </button>
        ))}
        <button type="button" className="btn btn-sm btn-ghost" onClick={() => void refresh()}>
          обновить
        </button>
        <span className="caps ml-auto">всего: {list.length}</span>
      </div>

      {error && (
        <p className="mt-4 border-l-2 border-accent bg-sheet px-3 py-2 text-[14px]">
          {error}
        </p>
      )}

      {visible.length === 0 ? (
        <div className="panel mt-6 px-6 py-10 text-center">
          <p className="caps">задач нет</p>
          <p className="mx-auto mt-2 max-w-md text-[15px] text-ink-soft">
            Запустите конвертацию, оцифровку или сравнение — журнал заполнится
            сам.
          </p>
          <div className="mt-5 flex flex-wrap justify-center gap-3">
            <Link href="/convert" className="btn btn-sm">
              конвертация
            </Link>
            <Link href="/digitize" className="btn btn-sm">
              оцифровка
            </Link>
            <Link href="/compare" className="btn btn-sm">
              сравнение
            </Link>
          </div>
        </div>
      ) : (
        <div className="mt-6 grid gap-4 md:grid-cols-2">
          {visible.map((job) => (
            <JobCard key={job.id} job={job} />
          ))}
        </div>
      )}

      <p className="caps mt-8 border-t border-rule pt-4">
        последнее обновление · {formatDate(new Date())}
      </p>
    </div>
  );
}
