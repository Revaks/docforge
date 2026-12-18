# DocForge (Rust) — дальнейшие шаги

## Текущий ориентир

Продолжать **строго по `materials/IMPLEMENTATION_PLAN.md`**, не возвращая основной
продукт на Next.js: проект по брифу — standalone Rust (Cargo workspace, CLI +
локальный axum-сервер). `nextjs-prototype/` остаётся справочником алгоритмов и UX.

В текущей рабочей копии уже есть начальный вертикальный срез этапа 2:

- `docforge inspect <file> [--text]` читает текстовый слой PDF;
- `extract_pdf` собирает страницы и абзацы в `DocumentSpec`;
- `docforge convert <file.pdf> --to epub [--out path] [--lang und]` создаёт EPUB 3
  (ZIP STORE, OPF, `container.xml`, nav, XHTML-главы и CSS).

Извлечение пока не получает координаты отдельных строк/слов: bbox оцениваются,
а абзацы разделяются по пустым строкам. EPUB не содержит встроенных изображений;
каждая страница — отдельная глава. `convert --to docx|pdf` пока заглушка.

**Сначала проверь текущую ветку на машине с Rust stable** — в среде, где были
подготовлены последние изменения, нет `rustc`, `cargo` и `rustfmt`; тесты и
форматирование здесь не запускались. Выполни:

```sh
cd rust/docforge
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run --locked -p docforge-cli -- --help
```

В workspace добавлено 13 тестов к базовым 19 (ожидаемо 32 всего), но количество
тестов не означает, что они прошли. Если упадут fmt/clippy/test — сначала исправь
это и обнови `Cargo.lock`, затем продолжай конвертеры.

## Порядок следующих работ

### 1. Довести этап 2 — конвертеры

1. **PDF layout:** расширить `ingest.rs` извлечением text objects/строк с bbox в pt
   через API `pdfium-render`. Сгруппировать строки в абзацы, заголовки и списки;
   перевести координаты в `0..1`. Заменить примерные bbox из `extract.rs` реальными,
   сохранив пустые страницы (сканы) для отдельного OCR-процесса.
2. **DOCX → `DocumentSpec`:** разобрать OPC ZIP и `word/document.xml` с `zip` +
   `quick-xml` (или другим обоснованным XML parser); сохранить heading, paragraph,
   list, quote и table. Парсер должен корректно обрабатывать XML namespaces,
   entities и отсутствие необязательных файлов.
3. **`DocumentSpec` → DOCX:** writer с `word/document.xml`, styles и
   `[Content_Types].xml`; поддержать title/heading/paragraph/list/quote/table/
   caption/footnote. Добавить roundtrip-тест, проверяющий текст и виды блоков.
4. **CLI:** включить `convert --to docx`; вход PDF → `DocumentSpec` → DOCX. Для
   `docx → pdf` вызвать LibreOffice headless через `Command`, с timeout/понятными
   ошибками и exit code 2, если `soffice` отсутствует. Не запускать shell-команду
   через строковую интерполяцию и не отправлять файлы по сети.
5. **EPUB-проверка:** прогнать созданный архив через `unzip -t` и, если доступен,
   `epubcheck`; проверить generated XML парсером, `mimetype` в первой записи STORE,
   ссылки manifest/spine и escaping. Если найдены ошибки, добавить регрессионные
   тесты. Решить, оставлять ли внутренний ZIP writer или заменить его на `zip`
   crate, не меняя EPUB API.
6. **Приёмка этапа:** синтетический searchable PDF → `convert --to epub` и DOCX;
   проверка архива и DOCX roundtrip. Добавить командные smoke/e2e тесты и обновить
   `rust/docforge/README.md`.

Для PDF алгоритма можно читать `nextjs-prototype/src/lib/pdf-read.ts`; DOCX/EPUB
ориентиры — `docx-read.ts`, `docx-write.ts`, `epub-write.ts`. Переносить нужно
поведение, а не Next.js/PostgreSQL архитектуру.

### 2. Этап 3 — Digitize (OCR)

- Трейт `OcrEngine` и реализация `TesseractCli`: `tesseract <img> stdout --psm 3
  -l <lang> tsv` → текст + bbox; `ru` → `rus`, `en` → `eng`.
- PDF рендерить через `render_page`, изображения PNG/JPEG/TIFF/WebP читать явно
  включёнными image features. При отсутствии Tesseract — понятная ошибка и exit 2.
- Собрать `DocumentSpec`, добавить `PageSpec.image` для скан-страниц.
- Генерировать searchable PDF (изображение + невидимый текстовый слой) и DOCX;
  добавить `digitize <file|dir> --to pdf|docx`.

### 3. Этап 4 — Compare

- Текстовый diff (`similar`, Myers/Patience) и абзацная классификация
  added/removed/changed; JSON и HTML-отчёты.
- Схожесть сканов через `image`/`imageproc` (MAD/SSIM) при одинаковом размере и
  grayscale.
- CLI `compare <a> <b> [--json] [--report path] [--pages]`; тесты для identical,
  changed, added, removed и сравнения страниц.

### 4. Этап 5 — Web UI + Editor

- `axum` API: `/api/system`, `/api/state`, `/api/documents`, `/api/jobs`, uploads,
  revisions и SSE/WS прогресс; локальный доступ, токен/HttpOnly cookie по брифу.
- SPA по плану Vue 3 + Vite/TS (или обосновать изменение стека); разделы Convert,
  Digitize, Compare, Editor, Jobs.
- Редактирование текста/спанов `DocumentSpec`, сохранение ревизий и экспорт через
  те же core-конвертеры. Не плодить отдельные реализации DOCX/PDF для UI.

### 5. Этап 6 — качество

- Интеграционные тесты на синтетических PDF/DOCX/EPUB; Windows + Ubuntu в CI.
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked --
  -D warnings`, `cargo test --workspace --locked` должны проходить после каждого
  шага.
- Документировать ограничения, внешние инструменты, установку и команды CLI.

## Технические ограничения

- PDFium инициализировать один раз через общий `static Mutex<Option<Pdfium>>` из
  `ingest.rs`; не создавать новую binding на каждый вызов.
- Внешние инструменты (LibreOffice, Tesseract, Java/EPUBCheck) опциональны; при
  отсутствии — честная ошибка/код 2. Не выполнять скрытые сетевые запросы.
- `pdfium-bundled` может скачать библиотеку PDFium из GitHub; это не означает
  отправку пользовательских документов.
- Не коммитить `target/`, `node_modules/`, результаты конвертации и большие
  фикстуры. Тестовые PDF/DOCX создавать программно или генерировать во временном
  каталоге.

## Готовый промпт для продолжения

```text
Продолжи DocForge на текущей ветке. Основной проект — Rust workspace в
rust/docforge; материалы — materials/PROJECT_BRIEF.md и
materials/IMPLEMENTATION_PLAN.md. Не переключай стек на Next.js: nextjs-prototype/
используется только как справочник.

Текущие изменения: этап 2 частично сделан — docforge inspect, PDF text layer →
DocumentSpec (примерные bbox) и PDF → EPUB 3 через convert --to epub. Сначала
проверь cargo fmt/clippy/test на Rust stable и исправь ошибки. В этой среде в
момент последних изменений Rust toolchain отсутствовал, так что проверки не были
запущены.

Дальше: извлеки реальные text-object bbox из PDFium и улучши PDF→DocumentSpec;
реализуй DOCX→DocumentSpec и DocumentSpec→DOCX с roundtrip; добавь convert --to
docx и DOCX→PDF через LibreOffice с честным exit code 2, когда инструмент не
найден. Проверь EPUB структуру и XML, добавь интеграционные smoke tests. Не
реализованные пока этапы — OCR, compare, Web UI/editor. Документы не отправлять
по сети; PDFium binding — одна static Mutex на процесс. Обнови README/status и
оставь fmt/clippy/test зелёными.
```
