import { desc } from "drizzle-orm";
import Link from "next/link";
import { db } from "@/db";
import { documents, jobs } from "@/db/schema";

export const dynamic = "force-dynamic";

const FUNCTIONS = [
  {
    n: "01",
    href: "/convert",
    title: "Конвертация",
    text: "PDF → DOCX, DOCX → PDF, PDF → EPUB 3. Единая модель документа на входе и на выходе.",
    meta: "pdf · docx · epub",
  },
  {
    n: "02",
    href: "/digitize",
    title: "Оцифровка",
    text: "Скан или изображение → распознавание в браузере → searchable PDF с невидимым текстовым слоем и DOCX.",
    meta: "tesseract.js · 200 dpi",
  },
  {
    n: "03",
    href: "/compare",
    title: "Сравнение",
    text: "Попараграфный diff: добавлено / удалено / изменено плюс попиксельная схожесть страниц сканов.",
    meta: "diff · mad",
  },
  {
    n: "04",
    href: "/editor",
    title: "Редактор",
    text: "Правка текста по абзацам с ревизиями на диске, экспорт обратно в DOCX и PDF.",
    meta: "абзацы · ревизии",
  },
];

async function loadRecent() {
  try {
    const [docs, recentJobs, docCount, jobCount] = await Promise.all([
      db
        .select({
          id: documents.id,
          name: documents.name,
          kind: documents.kind,
          title: documents.title,
          pageCount: documents.pageCount,
          blockCount: documents.blockCount,
          createdAt: documents.createdAt,
        })
        .from(documents)
        .orderBy(desc(documents.createdAt))
        .limit(6),
      db
        .select({
          id: jobs.id,
          kind: jobs.kind,
          status: jobs.status,
          stage: jobs.stage,
          createdAt: jobs.createdAt,
        })
        .from(jobs)
        .orderBy(desc(jobs.createdAt))
        .limit(5),
      db.select({ id: documents.id }).from(documents),
      db.select({ id: jobs.id }).from(jobs),
    ]);
    return {
      docs,
      recentJobs,
      totals: { documents: docCount.length, jobs: jobCount.length },
    };
  } catch {
    return { docs: [], recentJobs: [], totals: { documents: 0, jobs: 0 } };
  }
}

function formatDate(value: Date | string): string {
  const date = typeof value === "string" ? new Date(value) : value;
  return date.toLocaleString("ru-RU", {
    day: "2-digit",
    month: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export default async function HomePage() {
  const { docs, recentJobs, totals } = await loadRecent();

  return (
    <div className="pb-8">
      {/* Шапка ------------------------------------------------------- */}
      <section className="grid items-end gap-10 py-10 md:grid-cols-[1.02fr_0.98fr] md:py-14">
        <div className="rise">
          <p className="caps mb-6">01–04 · четыре операции над документом</p>
          <h1 className="display text-[clamp(38px,6.5vw,68px)]">
            Оцифровать, сверстать,
            <br />
            <span className="italic text-accent">сверить,</span> отредактировать.
          </h1>
          <p className="mt-6 max-w-xl text-[17px] text-ink-soft">
            DocForge — локальный верстак для работы с документами: распознавание
            сканов, конвертация между PDF, Word и EPUB, правка по абзацам и
            сравнение версий. Всё считается на вашей машине, без облака и
            аккаунтов.
          </p>

          <div className="mt-8 flex flex-wrap gap-3">
            <Link href="/convert" className="btn btn-primary">
              Начать конвертацию
            </Link>
            <Link href="/digitize" className="btn">
              Оцифровать скан
            </Link>
          </div>

          <dl className="mt-10 grid max-w-lg grid-cols-3 gap-4 border-t border-rule pt-5">
            <div>
              <dt className="caps">документов</dt>
              <dd className="display text-3xl">{totals.documents}</dd>
            </div>
            <div>
              <dt className="caps">задач</dt>
              <dd className="display text-3xl">{totals.jobs}</dd>
            </div>
            <div>
              <dt className="caps">форматы</dt>
              <dd className="display text-3xl">5</dd>
            </div>
          </dl>
        </div>

        <figure className="rise relative" style={{ animationDelay: "120ms" }}>
          <img
            src="/images/press.jpg"
            alt="Верстак небольшой типографии: стопки бумаги, печатный станок, стальные линейки"
            width={1536}
            height={1024}
            className="h-[300px] w-full object-cover md:h-[420px]"
            style={{ objectPosition: "58% 50%" }}
          />
          <div
            className="absolute inset-0 pointer-events-none"
            style={{
              background:
                "linear-gradient(180deg, rgba(243,237,227,0.18) 0%, rgba(23,19,16,0.06) 55%, rgba(23,19,16,0.28) 100%)",
            }}
          />
          <figcaption className="caps flex items-center justify-between border-t border-ink px-1 pt-2">
            <span>верстак · рабочее место</span>
            <span className="text-accent">docforge</span>
          </figcaption>
        </figure>
      </section>

      {/* Индекс функций ---------------------------------------------- */}
      <section className="mt-6">
        <div className="flex items-baseline justify-between pb-3">
          <h2 className="caps">функции верстака</h2>
          <span className="caps">четыре операции · одна модель документа</span>
        </div>

        <div>
          {FUNCTIONS.map((item, index) => (
            <Link
              key={item.href}
              href={item.href}
              className="index-row rise"
              style={{ animationDelay: `${60 + index * 70}ms` }}
            >
              <span className="mono text-[26px] text-muted">{item.n}</span>
              <span>
                <span className="display block text-[26px] md:text-[30px]">
                  {item.title}
                </span>
                <span className="mt-1 block max-w-2xl text-[15px] text-ink-soft">
                  {item.text}
                </span>
              </span>
              <span className="flex items-center gap-5">
                <span className="caps hidden sm:block">{item.meta}</span>
                <span className="index-arrow text-2xl">→</span>
              </span>
            </Link>
          ))}
        </div>
      </section>

      {/* Последние материалы ------------------------------------------ */}
      <section className="mt-14 grid gap-10 md:grid-cols-2">
        <div>
          <div className="flex items-baseline justify-between border-b border-ink pb-2">
            <h2 className="caps">на верстаке</h2>
            <Link href="/editor" className="caps hover:text-accent">
              все документы →
            </Link>
          </div>

          {docs.length === 0 ? (
            <p className="py-6 text-[15px] text-muted">
              Пока пусто. Загрузите{" "}
              <Link href="/convert" className="text-accent underline underline-offset-4">
                PDF или DOCX
              </Link>{" "}
              — документ появится здесь.
            </p>
          ) : (
            <ul>
              {docs.map((doc) => (
                <li key={doc.id} className="border-b border-rule">
                  <Link
                    href={`/editor/${doc.id}`}
                    className="flex items-baseline justify-between gap-4 py-3 transition-colors hover:bg-sheet"
                  >
                    <span className="truncate">
                      <span className="font-medium">{doc.title || doc.name}</span>
                      <span className="caps ml-3">{doc.kind}</span>
                    </span>
                    <span className="mono shrink-0 text-[12px] text-muted">
                      {doc.pageCount} стр. · {doc.blockCount} бл.
                    </span>
                  </Link>
                </li>
              ))}
            </ul>
          )}
        </div>

        <div>
          <div className="flex items-baseline justify-between border-b border-ink pb-2">
            <h2 className="caps">журнал задач</h2>
            <Link href="/jobs" className="caps hover:text-accent">
              все задачи →
            </Link>
          </div>

          {recentJobs.length === 0 ? (
            <p className="py-6 text-[15px] text-muted">
              Задачи появятся после первой конвертации, оцифровки или сравнения.
            </p>
          ) : (
            <ul>
              {recentJobs.map((job) => (
                <li key={job.id} className="border-b border-rule">
                  <Link
                    href={`/jobs#${job.id}`}
                    className="flex items-baseline justify-between gap-4 py-3 transition-colors hover:bg-sheet"
                  >
                    <span className="mono text-[13px] uppercase tracking-wider">
                      {job.kind}
                      <span className="ml-3 text-muted normal-case tracking-normal">
                        {job.stage ?? job.status}
                      </span>
                    </span>
                    <span className="mono shrink-0 text-[12px] text-muted">
                      {formatDate(job.createdAt)}
                    </span>
                  </Link>
                </li>
              ))}
            </ul>
          )}
        </div>
      </section>
    </div>
  );
}
