"use client";

import Link from "next/link";
import { useEffect, useState } from "react";
import { call, formatDate } from "@/lib/api";
import type { DocumentRow } from "@/db/schema";

type DocListItem = Pick<
  DocumentRow,
  "id" | "name" | "title" | "kind" | "pageCount" | "blockCount" | "createdAt"
>;

export default function EditorIndexPage() {
  const [docs, setDocs] = useState<DocListItem[]>([]);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    call<{ documents: DocListItem[] }>("GET", "/api/documents")
      .then((result) => setDocs(result.documents))
      .catch((err: unknown) =>
        setError(err instanceof Error ? err.message : String(err)),
      );
  }, []);

  return (
    <div>
      <header className="border-b border-ink pb-6 pt-10">
        <p className="caps">04 · редактор</p>
        <h1 className="display mt-3 text-[clamp(32px,5vw,52px)]">
          Правка по абзацам
        </h1>
        <p className="mt-3 max-w-2xl text-[16px] text-ink-soft">
          Откройте документ: текст правится абзац за абзацем, каждая сохранённая
          версия остаётся ревизией, экспорт — в DOCX и PDF.
        </p>
      </header>

      {error && (
        <p className="mt-4 border-l-2 border-accent bg-sheet px-3 py-2 text-[14px]">
          {error}
        </p>
      )}

      {docs.length === 0 ? (
        <div className="panel mt-8 px-6 py-10 text-center">
          <p className="caps">документов пока нет</p>
          <p className="mx-auto mt-2 max-w-md text-[15px] text-ink-soft">
            Сначала загрузите PDF или DOCX в разделе «Конвертация» либо
            оцифровайте скан — документ появится здесь.
          </p>
          <div className="mt-5 flex flex-wrap justify-center gap-3">
            <Link href="/convert" className="btn btn-primary btn-sm">
              загрузить документ
            </Link>
            <Link href="/digitize" className="btn btn-sm">
              оцифровать скан
            </Link>
          </div>
        </div>
      ) : (
        <ul className="mt-6">
          {docs.map((doc) => (
            <li key={doc.id} className="border-b border-rule">
              <Link
                href={`/editor/${doc.id}`}
                className="index-row !grid-cols-[64px_1fr_auto] !py-4"
              >
                <span className="caps">{doc.kind}</span>
                <span>
                  <span className="display block text-[22px]">
                    {doc.title || doc.name}
                  </span>
                  <span className="mono mt-1 block text-[12px] text-muted">
                    {doc.pageCount} стр. · {doc.blockCount} абзацев ·{" "}
                    {formatDate(doc.createdAt)}
                  </span>
                </span>
                <span className="index-arrow text-2xl">→</span>
              </Link>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
