# DocForge (Rust) — дальнейшие шаги

## Текущий ориентир

Продолжать **строго по `materials/IMPLEMENTATION_PLAN.md`**, не возвращая основной
продукт на Next.js: проект по брифу — standalone Rust (Cargo workspace, CLI +
локальный axum-сервер). `nextjs-prototype/` остаётся справочником алгоритмов и UX.

В текущей рабочей копии есть начальный вертикальный срез этапа 2:

- `docforge inspect <file> [--text]` читает текстовый слой PDF;
- `extract_pdf` собирает страницы и абзацы в `DocumentSpec`;
- `docforge convert <file.pdf> --to epub|docx [--out path] [--lang und]` создаёт
  EPUB 3 или DOCX из PDF;
- core API `read_docx(path, lang)` читает `word/document.xml` обратно в
  `DocumentSpec`; `write_docx` создаёт OPC/ZIP32 пакет. Добавлены DOCX parser,
  writer и roundtrip-тесты.

PDFium отдаёт текстовые сегменты, измеренные bbox и оценку font size; `extract_pdf`
группирует сегменты в строки/абзацы и распознаёт простые заголовки и списки. Для
страниц без usable geometry сохранён fallback с примерными bbox. Колонки, таблицы
и сложное чтение порядка остаются ограничениями. EPUB не содержит встроенных
изображений; каждая страница — отдельная глава. DOCX пока сохраняет только текст,
основные типы блоков, bold/italic, простые списки и табличный текст; layout
сворачивается в одну страницу с оценочными bbox. `convert --to pdf` и оставшиеся
команды пока заглушки.

**Проверяй каждый срез на Rust stable.** В среде, где подготовлены изменения,
нет `rustc`, `cargo` и `rustfmt`, поэтому локальные команды недоступны. Выполни
на машине с Rust stable:

```sh
cd rust/docforge
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run --locked -p docforge-cli -- --help
```

Корневой workflow `.github/workflows/docforge.yml` запускает эти проверки на
Ubuntu и Windows; количество `#[test]`-атрибутов не является результатом.
Требуй зелёный актуальный run перед тем, как считать текущую реализацию проверенной.
Если упадут fmt/clippy/test — сначала исправь это и обнови `Cargo.lock`, затем
продолжай конвертеры.

## Порядок следующих работ

### 1. Довести этап 2 — конвертеры

1. **PDF layout:** базовая геометрия уже извлекается через text segments PDFium,
   bbox переводятся из pt в `0..1`, строки группируются в абзацы, есть простые
   эвристики заголовков/списков. Улучшить column detection, таблицы, multi-column
   reading order и тесты на нескольких стилях/страницах; сохранить пустые страницы
   (сканы) для отдельного OCR-процесса.
2. **DOCX → `DocumentSpec` (initial implementation added):** `docx.rs` reads
   `word/document.xml` from OPC ZIP with `quick-xml` (namespace prefixes are
   ignored by local element name); it handles entities, STORE/DEFLATE, paragraph
   styles, lists, bold/italic runs and flattened table cell text. Extend with
   richer namespace validation, metadata, page/section breaks, footnotes and
   media when needed; gracefully ignore absent optional parts.
3. **`DocumentSpec` → DOCX (initial implementation added):** writer emits
   `word/document.xml`, styles, numbering, relationships and `[Content_Types].xml`
   in a ZIP32 package; basic title/heading/paragraph/list/quote/table/caption/
   footnote and bold/italic are represented. Roundtrip/parser/error tests exist;
   validate via CI and improve against real Word/LibreOffice documents.
4. **CLI:** `convert --to docx` now runs PDF → `DocumentSpec` → DOCX. For
   `docx → pdf` call LibreOffice headless through `Command`, with timeout/clear
   errors and exit code 2 when `soffice` is missing. Do not interpolate a shell
   command or send files over the network.
5. **EPUB-проверка:** прогнать созданный архив через `unzip -t` и, если доступен,
   `epubcheck`; проверить generated XML парсером, `mimetype` в первой записи STORE,
   ссылки manifest/spine и escaping. Если найдены ошибки, добавить регрессионные
   тесты. Решить, оставлять ли внутренний ZIP writer или заменить его на `zip`
   crate, не меняя EPUB API.
6. **Приёмка этапа:** core smoke test now runs a synthetic searchable PDF through
   `DocumentSpec` → EPUB and DOCX, and DOCX is read back; DOCX roundtrip/parser
   unit tests cover block kinds and formatting. Remaining: command-line end-to-end
   conversion coverage, verify archives/XML with an independent tool, run optional
   EPUBCheck, and keep `rust/docforge/README.md` current.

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

Текущие изменения: этап 2 частично сделан — `docforge inspect`, PDF text layer →
`DocumentSpec` с PDFium segment geometry, PDF → EPUB 3 и PDF → DOCX через CLI.
Core API `read_docx`/`write_docx` поддерживает начальный DOCX roundtrip. Сначала
проверь `cargo fmt/clippy/test` и исправь ошибки; локально Rust toolchain
отсутствует, поэтому ориентируйся на CI либо машине с Rust stable.

Дальше по плану: подтвердить DOCX поведение CI, добавить командный e2e и
независимую проверку ZIP/XML, улучшать DOCX coverage по реальным документам и
реализовать DOCX→PDF через LibreOffice с честным exit code 2, когда инструмент
не найден. EPUB структура/XML и optional EPUBCheck остаются проверкой. Улучшение
PDF columns/tables/reading order — отдельная задача. Не реализованные пока этапы —
OCR, compare, Web UI/editor. Документы не отправлять по сети; PDFium binding —
одна static Mutex на процесс. Обнови README/status и оставь fmt/clippy/test
зелёными.

```
