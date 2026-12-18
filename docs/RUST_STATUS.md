# DocForge (Rust) — текущее состояние

Обновлено: 2026-12-18.

## Краткий статус

- Этап 1 (workspace, модель, PDFium-ingest, CLI/server skeleton) сохранён.
- Этап 2 в работе: реализованы **PDF с текстовым слоем → `DocumentSpec` → EPUB 3
  или DOCX**, CLI `inspect` и базовые DOCX core API `read_docx`/`write_docx`.
- DOCX parser/writer и roundtrip прошли fmt, strict Clippy и tests на Ubuntu и
  Windows в [CI run 50405204012](https://github.com/Revaks/docforge/actions/runs/50405204012).
  Это initial implementation, не завершение всего этапа 2.
- Сложные PDF колонки/таблицы и точный reading order ограничены. DOCX → PDF,
  OCR, compare, редактор и полноценный Web API ещё не реализованы.

## Что добавлено в этапе 2

### `docforge-core`

- `extract.rs`: `extract_pdf` и `document_from_page_texts`. Сегменты сортируются
  по координатам PDFium, объединяются в строки и абзацы; есть простые эвристики
  для заголовков и маркированных/нумерованных списков, а переносы на границах
  строк де-гипенируются. Bbox измеренные и нормализованы в `0..1`.
- `ingest.rs` добавляет в `PageText.items` сегментный текст, bbox в pt с началом
  координат сверху слева и размер шрифта; если геометрии нет, extractor оставляет
  текстовый fallback с примерными bbox.
- `epub.rs`: EPUB 3 (OPF, `container.xml`, nav XHTML, XHTML-глава на страницу,
  CSS, `dcterms:modified`, escaping текста/XML). EPUB использует внутренний
  ZIP32 STORE writer; `mimetype` идёт первым и без сжатия.
- `docx.rs`: OPC/ZIP32 writer и reader `word/document.xml`; чтение ZIP STORE/
  DEFLATE, XML entities и character references, paragraph styles, lists,
  bold/italic runs и простые таблицы; запись styles, numbering, relationships,
  content types и базовых типов блоков. DOCX потоковая модель сворачивается в одну
  страницу с оценочными bbox.
- DOCX использует workspace crates `crc32fast`, `flate2` и `quick-xml`; `Cargo.lock`
  обновлён. Тесты покрывают roundtrip, XML entities/prefixes, invalid/missing parts,
  а synthetic-PDF smoke проверяет обе записи — EPUB и DOCX — и DOCX readback.

### CLI

- Добавлен `docforge inspect <file> [--text]` для сводки PDF или вывода текстового
  слоя по страницам.
- `docforge convert <file.pdf> --to epub|docx [--out path] [--lang und]` создаёт
  EPUB или DOCX; дефолтное расширение соответствует формату.
- `convert --to pdf`, `digitize`, `compare`, `edit`, `epub-check` пока возвращают
  честную заглушку. Невалидный вход/перезапись исходного PDF дают код 3; ошибки
  преобразования — 1; недоступный PDFium — 2.

## Состояние базовых компонентов

### `docforge-core`

- `model.rs`: `DocumentSpec`, `PageSpec`, `Block`, `BlockKind`, `Span`, `BBox`,
  `ImageRef`, `Meta`; JSON roundtrip и стабильные ID.
- `ingest.rs`: `page_count`, `page_texts`, `render_page` через `pdfium-render` +
  `pdfium-bundled`; один `static Mutex<Option<Pdfium>>` защищает от повторной
  инициализации PDFium.

### `docforge-server`

- `axum` на `127.0.0.1:8765`, graceful shutdown по Ctrl+C.
- `GET /` — HTML-заглушка, `GET /health` — JSON `{status, application, version}`.

### Инфраструктура

- Cargo workspace из `docforge-core`, `docforge-cli`, `docforge-server`;
  `Cargo.lock`; `#![forbid(unsafe_code)]`.
- CI workflow в корне репозитория `.github/workflows/docforge.yml` запускает
  fmt/clippy/test и CLI help на Ubuntu и Windows.
- [CI run 50405204012](https://github.com/Revaks/docforge/actions/runs/50405204012)
  прошёл полный набор на Ubuntu и Windows: `cargo fmt --all --check`, strict
  Clippy, `cargo test --workspace --locked` и CLI `--help`.
- В текущей среде `rustc`, `cargo` и `rustfmt` отсутствуют, поэтому локальные
  проверки недоступны; подтверждение опирается на GitHub Actions.

## Ограничения конвертеров

- Вход — PDF с уже имеющимся текстовым слоем; сканы сохраняются пустыми.
- Геометрия берётся из PDFium text segments, но columns/table detection и reading
  order при сложной вёрстке пока ограничены; эвристики типов блоков базовые.
- Каждая входная страница превращается в отдельную XHTML-главу. Встраивание
  изображений пока не поддерживается.
- EPUB создаётся без сжатия содержимого, что допустимо для ZIP/EPUB, но может
  давать более крупный файл.
- DOCX сохраняет текст, основные типы блоков, bold/italic, простые списки и
  табличный текст. Не поддержаны картинки, отдельные footnote parts, headers/
  footers, сложная нумерация/стили, section/page-break layout и точная вёрстка.
  Reader пока игнорирует namespace URI и классифицирует теги по local name;
  custom XML entities не поддерживаются.
- DOCX блоки читаются как один flow page с оценочными bbox, а не как фактическая
  визуальная раскладка Word. Для writer ZIP/XML требуется дальнейшая проверка
  независимыми инструментами и тестирование на реальных Word/LibreOffice файлах.

## Что ещё не сделано

- **Этап 2**: DOCX → PDF (LibreOffice); улучшение PDF columns/tables/layout;
  command-line end-to-end conversion coverage; independent ZIP/XML validation,
  real-document DOCX coverage and optional EPUBCheck.
- **Этап 3**: `OcrEngine`, Tesseract CLI, searchable PDF, `digitize`.
- **Этап 4**: текстовый и графический diff, JSON/HTML-отчёты, `compare`.
- **Этап 5**: API сервера, jobs, SPA и редактор.
- **Этап 6**: e2e и фактически зелёный CI на Ubuntu/Windows.

См. `docs/NEXT_STEPS.md` и `materials/IMPLEMENTATION_PLAN.md` для порядка работ.
