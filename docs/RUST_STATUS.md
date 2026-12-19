# DocForge (Rust) — текущее состояние

Обновлено: 2026-12-18.

## Краткий статус

- Этап 1: workspace, единая модель, PDFium-ingest и CLI/server skeleton.
- Этап 2: PDF с текстовым слоем → `DocumentSpec` → EPUB/DOCX; DOCX reader/writer,
  `inspect`, DOCX → PDF через LibreOffice и `epub-check` через EPUBCheck. PR #1
  смержен в `main` (`4b1c318`). Ручная проверка на реальных PDF/DOCX всё ещё
  нужна, поэтому ограничения layout/document interoperability остаются открытыми.
- Этап 3: OCR / `digitize` реализован. `cargo fmt`, strict Clippy, полный
  `cargo test --workspace --locked` и CLI `--help` прошли на Ubuntu и Windows;
  обязательный Linux OCR e2e также прошёл. [CI run 50468629782](https://github.com/Revaks/docforge/actions/runs/50468629782).
  Ручная приёмка на реальных сканах/PDF и DOCX остаётся открытой.
- Этапы 4–6 (compare, полноценный API/UI/editor и последующая интеграционная
  приёмка) не реализованы.

## Этап 3 — OCR / `digitize`

### Core

- `ocr.rs`: трейт `OcrEngine`, адаптер `TesseractCli` с timeout 120 секунд,
  команда Tesseract TSV, обработка stderr/exit status и диагностика отсутствующего
  executable/traineddata. BCP-47 alias mapping включает `ru,en` → `rus+eng`,
  региональные варианты `zh`, распространённые языки и явный отказ для неизвестных
  тегов. TSV parser извлекает строки уровня word, confidence и bbox, нормализует
  координаты к `0..1`; слова собираются в строки и абзацы по TSV IDs.
- `digitize.rs`: входной PDF рендерится через существующий `render_page` по DPI
  (default 200); PNG/JPEG/TIFF/BMP/WebP читаются через включённые image features.
  Каталог обрабатывает только поддержанные непосредственные файлы в сортировке по
  имени. Каждая страница получает OCR-блоки и `PageSpec.image`; растры пишутся
  эксклюзивно в новую `<output>.assets[-N]` папку, исходники не перезаписываются.
- `searchable_pdf.rs`: searchable PDF содержит полноразмерный RGB-растр и
  невидимый Unicode-текстовый слой с ToUnicode CMap; TTF встраивается в документ.
  Используются распространённые системные DejaVu/Liberation/Arial шрифты или
  `DOCFORGE_FONT_PATH`; отсутствие подходящего TTF объясняется и возвращает CLI
  code 2. DOCX использует существующий `write_docx`.
- CLI: `docforge digitize <file|dir> --to pdf|docx [--out] [--lang] [--dpi 200]`.
  Exit codes: 0 success; 1 read/conversion/write error; 2 missing Tesseract,
  traineddata, PDFium binding or font; 3 invalid input, format, language or DPI.
- Тесты добавлены для mapping языка, TSV/bbox, группировки, размеров/порядка
  файлов, исключительного assets naming, форматов, CLI args и OCR e2e. CLI e2e
  создаёт synthetic PDF, рендерит через PDFium, запускает Tesseract с `rus+eng`,
  проверяет searchable PDF через PDFium и проверяет OCR DOCX через `read_docx`.
  E2E пропускается локально, если нет Tesseract или `eng`/`rus` моделей.

### CI

- [CI run 50468629782](https://github.com/Revaks/docforge/actions/runs/50468629782)
  зелёный на Ubuntu и Windows: rustfmt, strict Clippy (`-D warnings`), весь
  workspace test suite и CLI `--help` прошли.
- Ubuntu устанавливает `tesseract-ocr`, модели `eng`/`rus`, `fonts-dejavu-core`
  и LibreOffice. `DOCFORGE_REQUIRE_TESSERACT=1` делает synthetic OCR e2e
  обязательным: PDF → PDFium render → Tesseract `rus+eng` → searchable PDF
  с проверкой текста через PDFium и OCR DOCX с readback.
- Windows job не ставит Tesseract; e2e пропускается при отсутствии runtime и
  моделей, остальные compile/test проверки обязательны.
- В sandbox локально нет `cargo`, `rustc` и `rustfmt`; Rust-проверки подтверждены
  CI, а не локальным запуском.

## Базовые компоненты и сохранённые ограничения

- `model.rs`: `DocumentSpec`, `PageSpec`, `Block`, `BlockKind`, `Span`, `BBox`,
  `ImageRef`, `Meta`; JSON roundtrip и стабильные ID.
- `ingest.rs`: `page_count`, `page_texts`, `render_page` через `pdfium-render` +
  `pdfium-bundled`; одна `static Mutex<Option<Pdfium>>` защищает от повторной
  инициализации PDFium. Этот singleton не изменялся.
- `extract.rs`: bbox сегментов PDFium нормализуются; строки/абзацы, простые
  заголовки/списки, базовый двухколоночный порядок и простые выровненные таблицы.
  Это начальные эвристики, а не общий layout engine.
- `docx.rs`: ZIP/OPC reader/writer, XML/relationship checks и roundtrip; DOCX
  потоковая модель сворачивается в одну страницу с оценочными bbox. Картинки,
  отдельные footnote parts, headers/footers, сложная нумерация и точная вёрстка
  пока не поддерживаются.
- `epub.rs`: EPUB 3 package с `mimetype` STORE, OPF, nav, XHTML-главами и CSS;
  изображения в EPUB пока не встраиваются.
- `#![forbid(unsafe_code)]` сохранён; проект остаётся standalone Rust. Новые OCR
  зависимости не добавлены; image crate включает только PNG/JPEG/TIFF/BMP/WebP
  функции для входных растров.

## Оставшаяся работа

1. Провести ручную проверку OCR на реальных сканах/PDF и проверить качество
   Tesseract/layout. Synthetic e2e подтверждает прохождение пайплайна, но не
   точность распознавания или устойчивость на сложных макетах.
2. До закрытия этапа 2 проверить реальные PDF/DOCX в Word/LibreOffice и сохранить
   ограничения `extract_pdf`/DOCX roundtrip.
3. Этап 4: text/image diff, JSON/HTML reports и CLI `compare`.
4. Этапы 5–6: API/jobs, SPA/editor и расширенная cross-platform интеграционная
   приёмка.

## Локальные проверки

В текущем sandbox отсутствуют `cargo`, `rustc` и `rustfmt`, поэтому Rust-команды
локально не запускались. Все команды ниже прошли в [CI run 50468629782](https://github.com/Revaks/docforge/actions/runs/50468629782)
на Ubuntu и Windows:

```sh
cd rust/docforge
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run --locked -p docforge-cli -- --help
```

Подробный порядок работ: `docs/NEXT_STEPS.md` и `materials/IMPLEMENTATION_PLAN.md`.
