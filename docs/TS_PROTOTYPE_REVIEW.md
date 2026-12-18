# Next.js/TypeScript-прототип Astra — обзор (2026-12-19)

Каталог: `../nextjs-prototype/` (полный исходный код последнего архива
`docforge-project-context-review(1).zip`; `node_modules`/`.next` не включены;
`package-lock.json` сгенерирован при проверке).

## Проверка

- `npm install --ignore-scripts` → ок.
- `npx tsc --noEmit` → без ошибок.
- `npm run build` (с фиктивным `DATABASE_URL`) → production-build проходит.

## Что реализовано

- **Next.js 16 (App Router) + TypeScript**, ~5.5 тыс. строк.
- **PostgreSQL + Drizzle ORM** (`src/db/schema.ts`: documents, revisions, jobs;
  `drizzle.config.json`; нужен `DATABASE_URL` и `npx drizzle-kit push`).
- Разделы:
  - `01 Конвертация` (`/convert`): загрузка PDF/DOCX → `DocumentSpec` → DOCX/PDF/EPUB 3.
  - `02 Оцифровка` (`/digitize`): OCR в браузере (Tesseract.js) → searchable PDF + DOCX.
  - `03 Сравнение` (`/compare`): попараграфный diff + схожесть страниц (для оцифрованных
    изображений), отчёты JSON/HTML.
  - `04 Редактор` (`/editor/[id]`): правка текста блоков, ревизии в БД, экспорт DOCX/PDF/EPUB.
  - `05 Задачи` (`/jobs`) + `/api/system`.
- Библиотеки: `src/lib/spec.ts`, `pdf-read.ts`, `pdf-write.ts`, `docx-read.ts`,
  `docx-write.ts`, `epub-write.ts`, `diff.ts`, `image-sim.ts`, `jobs.ts`, `storage.ts`, `system.ts`.
- `src/lib/*` — хороший справочник алгоритмов для переноса на Rust.

## Ограничения и замечания

- **Стек не по брифу**: вместо standalone Rust — Next.js + PostgreSQL. Каталог
  `nextjs-prototype/docforge/` содержит лишь обрывки старого Rust-этапа 1
  (5 файлов), не собирается.
- **Нет тестов** (ни unit, ни e2e), нет CI workflow; `package-lock.json` в исходном
  архиве отсутствовал.
- Оцифровка: только PNG/JPEG, одна страница-изображение, OCR в браузере (Tesseract.js
  тянет языковые данные из сети).
- Схожесть страниц сканов работает только для документов с `image` (оцифрованные
  картинки); для загруженных PDF-сканов растр страниц не сохраняется.
- Конвертация базовая: pdf.js-текст без сложного layout/таблиц; DOCX через mammoth+regex;
  PDF-экспорт на pdf-lib без картинок/сложной вёрстки; DOCX→PDF не через LibreOffice.
- Редактор: ревизии пишутся в БД, но истории/отката в UI нет; авторизации нет.
- Задачи синхронные внутри HTTP-запроса (очереди/SSE нет).
- Для работы нужны PostgreSQL и `DATABASE_URL`; деплой в Arena завис/не завершился,
  сессия Arena упёрлась в лимит токенов.

## Вывод

Как прототип поведения и алгоритмов — полезен и может использоваться как референс
(`docs/NEXT_STEPS.md`). Как основа продукта по брифу — не подходит из-за стека;
продолжение ведём на Rust (`rust/docforge/`).
