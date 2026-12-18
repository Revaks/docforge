# DocForge (Rust) — как лучше продолжать

## Главная рекомендация

Продолжать **строго по `materials/IMPLEMENTATION_PLAN.md`**, не меняя стек обратно на
Next.js: проект по брифу — standalone Rust (Cargo workspace, CLI + локальный axum-сервер).
`nextjs-prototype/` — это готовый прототип поведения и алгоритмов (PDF-парсинг,
DOCX/EPUB/PDF-запись, diff, OCR через Tesseract.js); его код можно читать и переносить
по смыслу, но архитектуру (Next.js + PostgreSQL) повторять не нужно.

Правило работы: после каждого шага `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets --locked -- -D warnings`,
`cargo test --workspace --locked` должны быть зелёными. Новую функциональность
покрывать тестами сразу; `Cargo.lock` обновлять и коммитить.

## Порядок работ

### 0. База (уже зелёная)
- Проверить `cd rust/docforge && cargo test --workspace --locked` (19 тестов).
- Опционально быстрый бонус: вернуть/добавить в CLI команду `inspect <file> [--text]`
  на основе `docforge_core::{page_count, page_texts}` (вернуть зависимость
  `docforge-core` в `docforge-cli/Cargo.toml`). Это полезно для отладки ingest.
- При старте тестов `pdfium-bundled` первый раз скачает `libpdfium` в кэш
  (`~/.cache/pdfium-bundled/`), нужен интернет. Это не передача документов.

### 1. Этап 2 — Конвертеры (главный приоритет)
Цель: `docforge convert book.pdf --to docx|epub|pdf --out ...` работает сквозным.

Рекомендуемые модули в `docforge-core`:
- `extract.rs` (или `pdf_read.rs`): PDF → `DocumentSpec`.
  - Взять `page_texts`/`render_page` из `ingest.rs`; `page_texts` уже даёт текст
    и размеры страниц. Для разбиения на блоки нужен доступ к строкам/фрагментам с
    координатами: расширить `ingest.rs` функцией, возвращающей текстовые items
    (текст + bbox в pt), либо использовать `pdfium-render` text/page objects.
  - Алгоритм группировки строк в абзацы/заголовки/списки/таблицы подсмотреть в
    `nextjs-prototype/src/lib/pdf-read.ts` (вертикальные зазоры, размер шрифта,
    отступы; bbox нормализовать в 0..1).
  - `DocumentSpec`: title/author/language, страницы с блоками и стабильными id.
- `docx.rs`: запись и чтение DOCX.
  - По плану — собственный OPC-writer на `zip` + `quick-xml` (или `docx-rs` для
    записи, если так быстрее; решение зафиксировать в README). Читать — `zip` +
    `quick-xml` (word/document.xml) или `mammoth`-аналог; в TS-референсе —
    `docx-write.ts` и `docx-read.ts`.
  - Минимум для MVP: title/heading/paragraph/list/quote/table/figure/caption/footnote;
    таблицы можно хранить как текст с `\t`/`\n` (как в TS-референсе), но лучше
    добавить типизированные поля в модель позже.
  - Roundtrip-тест: `DocumentSpec → DOCX → DocumentSpec`.
- `epub.rs`: `DocumentSpec` → EPUB 3.
  - `zip` + `quick-xml`; `mimetype` первым и STORE; `META-INF/container.xml`;
    `OEBPS/content.opf` (OPF 3, `unique-identifier`, `dcterms:modified`);
    `OEBPS/nav.xhtml`; XHTML-главы (экранирование XML!), CSS.
  - Тест: распаковать zip, проверить `mimetype` STORE, наличие всех файлов,
    корректность XML; опционально epubcheck, если Java установлена.
- `pdf_write.rs`: `DocumentSpec` → PDF (через `lopdf` или `pdf-writer`); для MVP —
  текст/заголовки/списки/таблицы; шрифты с кириллицей (DejaVu/Liberation/Arial),
  иначе честная ошибка.
- CLI `convert`: формат `--to`, `--out`, `--dpi`, `--lang`; exit-коды по плану
  (0 успех, 1 ошибка входа/конвертации, 2 внешний инструмент не найден,
  3 невалидный ввод). README/help обновить.
- Приёмка этапа: `cargo test` зелёный; на синтетическом PDF (генерируется в тесте
  через PDFium или `lopdf`) и на реальном PDF:
  `docforge convert file.pdf --to docx`, `--to epub`, `--to pdf` создают валидные
  файлы; DOCX открывается в Word/LibreOffice; EPUB — структурно валиден.
- DOCX → PDF: по плану — LibreOffice headless (`soffice --headless --convert-to pdf`),
  если найден; иначе честная ошибка с exit-кодом 2 (либо fallback собственным
  рендером из `DocumentSpec` — stretch).

### 2. Этап 3 — Digitize (OCR)
- Трейт `OcrEngine`; реализация `TesseractCli` (дефолт): `tesseract <img> stdout
  --psm 3 -l <lang> tsv` → текст + bbox; маппинг BCP-47 → tesseract (`ru`→`rus`,
  `en`→`eng`); при отсутствии `tesseract` — exit code 2.
- Вход: PDF (рендер страниц через `render_page` в ~200 dpi) + изображения
  PNG/JPEG/TIFF/WebP (добавить features `image`).
- Собрать `DocumentSpec`: блоки из OCR-боксов с нормализованными bbox; `PageSpec.image`
  (ImageRef) для сканов.
- Выход: searchable PDF (`lopdf`: XObject-картинка + невидимый текстовый слой,
  render mode 3/opacity 0) и DOCX (`docx.rs`).
- CLI `digitize <file|dir> --to pdf|docx [--lang] [--dpi] [--out]`.
- Тесты: юнит-тесты маппинга/геометрии; интеграционный с синтетическим изображением
  (если tesseract недоступен — тест должен корректно пропуститься/проверить ошибку 2).

### 3. Этап 4 — Compare
- Текстовый diff: `similar` (Myers/Patience) + абзацный diff; `+ / − / ~` с оценкой
  схожести (в TS-референсе `diff.ts` — формула через общие слова).
- Схожесть страниц сканов: `image` + `imageproc` (MAD/SSIM; привести к общему
  размеру, серый канал) — порт `image-sim.ts`.
- CLI `compare <a> <b> [--json] [--report <path>] [--pages]`; JSON + HTML-отчёт.
- Приёмка: тесты diff на парах «идентично/изменено/добавлено/удалено»;
  для сканов — таблица схожести страниц.

### 4. Этап 5 — Web UI + редактор
- `axum` API: `/api/system`, `/api/state`, `/api/documents`, `/api/jobs`,
  `/api/uploads` (multipart), `/api/documents/:id/revisions`, `/api/jobs/:id/download`,
  SSE/WebSocket для прогресса; токен/HttpOnly cookie по плану.
- SPA (по плану Vue 3 + Vite/TS; отклонение допустимо только с обоснованием):
  Convert/Digitize/Compare/Editor/Jobs; встроить через `rust-embed` (или отдельный
  каталог на время разработки). Старый `reference/old-web-viewer/` можно взять как
  основу просмотрщика PDF.
- Редактор: правка `text`/`spans` блоков, ревизии (снимок `DocumentSpec` до и после),
  экспорт DOCX/PDF/EPUB через те же конвейеры; `docforge edit <file>`, `docforge ui`.
- Приёмка: сценарий в браузере — загрузить PDF → конвертировать → задача → редактор →
  изменить абзац → экспортировать DOCX.

### 5. Этап 6 — Качество
- Интеграционные/e2e тесты (gen PDF → convert → проверка; EPUB-структура).
- CI: fmt/clippy/test на ubuntu + windows; web typecheck/vitest/build (если SPA).
- `docforge --help`/подкоманды документированы; README с установкой/сборкой.

## Технические заметки

- В `ingest.rs` **обязательно** сохранять единый `static Mutex<Option<Pdfium>>`:
  `pdfium-bundled` допускает только одну инициализацию на процесс; иначе
  параллельные тесты/потоки падают с `PdfiumLibraryBindingsAlreadyInitialized`.
- Не добавлять скрытые сетевые вызовы в конвертеры: сеть только у `pdfium-bundled`
  (загрузка библиотеки) и у Tesseract (если ставит данные); документы никуда не уходят.
- Внешние инструменты (LibreOffice, Tesseract, Java/EPUBCheck) — опциональны; при
  отсутствии честный exit code 2 и понятное сообщение.
- Платформы: Linux + Windows; пути и шрифты — аккуратно (DejaVu/Liberation/Arial).
- Не тащить в репозиторий `target/`, `node_modules/`, сгенерированные файлы.
- Синтетические фикстуры PDF генерировать в тестах (PDFium `create_new_pdf` или `lopdf`),
  не бинарниками в репо.

## Готовый промпт для следующего агента (можно скопировать)

```text
Ты продолжаешь разработку проекта DocForge на Rust в репозитории/архиве
docforge-complete. Внутри:
- rust/docforge/ — Cargo workspace (этап 1: docforge-core, docforge-cli, docforge-server),
  всё зелёное: cargo fmt --check, cargo clippy -D warnings, cargo test --locked (19 тестов);
- materials/ — PROJECT_BRIEF.md, IMPLEMENTATION_PLAN.md, research/, TRANSFER_NOTES.md;
- nextjs-prototype/ — TypeScript-прототип Astra с реализацией всех 4 функций
  (используй как справочник алгоритмов, не копируй стек Next.js/PostgreSQL);
- docs/RUST_STATUS.md и docs/NEXT_STEPS.md — текущее состояние и план.

Сначала прочитай materials/PROJECT_BRIEF.md, materials/IMPLEMENTATION_PLAN.md,
docs/RUST_STATUS.md и docs/NEXT_STEPS.md. Затем проверь базовую сборку:
  cd rust/docforge
  cargo fmt --all --check
  cargo clippy --workspace --all-targets --locked -- -D warnings
  cargo test --workspace --locked

Задача: реализовать этап 2 плана — конвертеры в Rust:
1) PDF → DocumentSpec (извлечение текста/заголовков/абзацев с bbox; за основу
   возьми nextjs-prototype/src/lib/pdf-read.ts и текущий rust/docforge/crates/docforge-core/src/ingest.rs);
2) DocumentSpec → DOCX и DOCX → DocumentSpec (roundtrip; nextjs-prototype/src/lib/docx-*.ts);
3) DocumentSpec → EPUB 3 (mimetype STORE, container.xml, content.opf OPF3,
   nav.xhtml, XHTML-главы, экранирование XML; nextjs-prototype/src/lib/epub-write.ts);
4) CLI `docforge convert <file> --to docx|pdf|epub [--out]` с честными exit-кодами;
5) тесты: синтетический PDF (PDFium/lopdf), roundtrip DOCX, проверка структуры EPUB,
   smoke-тест convert; обнови README и CI при необходимости.

Ограничения: standalone Rust (без Next.js/PostgreSQL), локальный запуск, без LLM,
без скрытых сетевых вызовов, pdfium инициализируется один раз через static Mutex
(иначе PdfiumLibraryBindingsAlreadyInitialized). После каждого шага держи
cargo fmt --check, cargo clippy -D warnings и cargo test --locked зелёными.
В конце отчитайся: что реализовано, какие тесты добавлены, что осталось из этапов 3–6.
```
