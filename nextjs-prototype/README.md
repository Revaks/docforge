# DocForge — верстак документов

Локальное приложение для работы с документами: **оцифровка**, **конвертация**,
**редактирование** и **сравнение**. Данные не покидают машину — сервер слушает
только `127.0.0.1`.

Рабочее название проекта, материалы (бриф, план реализации, отчёты
исследования) лежат рядом: `PROJECT_BRIEF.md`, `IMPLEMENTATION_PLAN.md`,
`research/`.

## Что работает сейчас

| Раздел | Что делает |
|---|---|
| `01 Конвертация` (`/convert`) | Загрузка PDF/DOCX → `DocumentSpec` → DOCX / PDF / EPUB 3 |
| `02 Оцифровка` (`/digitize`) | Распознавание изображения в браузере (Tesseract.js) → searchable PDF с невидимым текстовым слоем + DOCX |
| `03 Сравнение` (`/compare`) | Попараграфный diff (+/−/~, оценка схожести) + попиксельная схожесть страниц сканов + отчёты JSON/HTML |
| `04 Редактор` (`/editor/[id]`) | Правка текста по абзацам, ревизии в PostgreSQL, экспорт DOCX/PDF/EPUB |
| `05 Задачи` (`/jobs`) | Журнал задач: стадия, прогресс, скачивание результатов |

## Стек

- **Next.js 16 (App Router) + TypeScript** — UI и JSON API.
- **PostgreSQL + Drizzle ORM** — документы, ревизии, задачи (`npx drizzle-kit push`).
- **pdfjs-dist** — чтение PDF (текст, страницы), **pdf-lib** — запись PDF и
  searchable PDF, **docx** — запись DOCX, **mammoth** — чтение DOCX,
  **jszip** — пакет EPUB 3, **diff** — попараграфный diff.
- Шрифты для PDF ищутся в системе (DejaVu / Liberation / Arial) — они покрывают
  кириллицу; без шрифта экспорт в PDF падает честной ошибкой.

## Структура

```
src/
├── app/
│   ├── page.tsx              # главная: индекс функций, последние материалы
│   ├── convert|digitize|compare|jobs|editor/   # разделы
│   └── api/                  # system, documents, jobs, digitize, download
├── components/               # nav, file-drop, job-card, system-pill
├── db/                       # drizzle: documents, revisions, jobs
└── lib/                      # spec (модель), pdf-read, docx-*, epub, pdf-write,
                              # diff, image-sim, jobs, storage, system
docforge/                     # Rust-workspace (этап 1: core + cli + server)
data/                         # uploads/ и exports/ (не версионируется)
```

Единая модель `DocumentSpec` (`src/lib/spec.ts`) — зеркало
`docforge/crates/docforge-core/src/model.rs`: страницы, блоки с нормализованными
bbox (0..1), стабильные id вида `p0-b003`.

## Запуск

```sh
npm install
npx drizzle-kit push     # нужен DATABASE_URL в .env
npm run dev              # или npm run build && npm start
```

Внешние инструменты (LibreOffice, Tesseract CLI, Java/epubcheck) **не
обязательны**: их наличие видно в футере и на `/api/system`. Отсутствие —
честный статус, а не скрытый fallback.

## API (кратко)

```
GET    /api/system                    # внешние инструменты и шрифты
GET    /api/documents                 # список документов
POST   /api/documents                 # multipart: file → разбор в DocumentSpec
GET    /api/documents/:id             # полный документ со spec
PATCH  /api/documents/:id             # {edits:[{blockId,text}], title} → ревизия
GET    /api/jobs                      # журнал задач
POST   /api/jobs                      # {kind: convert|compare, ...}
GET    /api/jobs/:id/download?file=   # скачать результат
POST   /api/digitize                  # multipart: file + blocks + language + dpi
```

## Rust-workspace (`docforge/`)

Этап 1 по `TRANSFER_NOTES.md`: `docforge-core` (модель + PDF-ingest через
`pdfium-render`), `docforge-cli` (заглушка `clap` со всеми подкомандами),
`docforge-server` (axum: `/` и `/health`). Сборка и тесты — `cargo test`
(в этой среде Rust не установлен, поэтому workspace здесь не компилировался).
