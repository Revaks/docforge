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
- Этап 4: `compare` прошёл fmt, strict Clippy, workspace tests и CLI help на
  Ubuntu/Windows в CI run 50474490357; PR #5 смержен в `main` на `9f69e90`.
- Этап 5: в текущей ветке реализованы локальные API/jobs/SSE, встроенная SPA,
  редактор с ревизиями/экспортом и CLI `ui`/`edit`. Добавлены HTTP acceptance и
  CLI integration tests. В [CI run 50613015153](https://github.com/Revaks/docforge/actions/runs/50613015153)
  на Ubuntu и Windows прошли `cargo fmt --all --check`, strict Clippy, полный
  `cargo test --workspace --locked` и CLI help; на Ubuntu прошёл обязательный OCR
  e2e. Stage 5 PR #7 открыт. Ручная браузерная приёмка не выполнялась.
- Этап 6: расширенная cross-platform integration/quality приёмка остаётся впереди.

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

## Этап 4 — Compare

- `compare.rs`: попараграфный diff непустых текстовых блоков в порядке страниц;
  whitespace нормализуется. Bounded Myers edit script ограничен расстоянием 512;
  при превышении остаются точные общий префикс/суффикс и консервативный middle
  hunk. Unicode-aware multiset Dice similarity с порогом `0.5` классифицирует
  пары `removed + added` как `changed`.
- `DiffEntry`, `DiffSummary`, `DiffResult`, `PageSimilarity` и
  `ComparisonReport` сериализуются в стабильный JSON. Score summary округлён до
  0.1%: `(equal + сумма changed similarity) / max(total_before,total_after) × 100`;
  два пустых текста дают 100%. `DiffEntry.similarity` — отношение `0..1`;
  `PageSimilarity.similarity` — проценты `0..100` с одним десятичным знаком.
- HTML-отчёт самодостаточен, использует inline CSS и экранирует имена файлов и
  извлечённый текст. `--report` создаёт родительские каталоги и запрещает
  перезапись любого входного файла.
- `--pages`: PDFium рендерит PDF на ширине 1100 px; image formats PNG/JPEG/TIFF/
  BMP/WebP декодируются через `image`. Grayscale-страницы вписываются с
  сохранением пропорций в белый canvas 160×160; similarity = `1 - MAD/255`.
  Сопоставление идёт по индексу (1-based в JSON/HTML); непарные хвостовые страницы
  указываются через `page_counts` и в отчёте.
- Для DOCX `--pages` использует явно вызванный `soffice` с timeout 120 секунд;
  отсутствие LibreOffice — exit code 2. `--json` не смешивает stdout с сообщениями
  `soffice`; warnings/errors идут в stderr. Различие документов не меняет exit code
  0 успешного сравнения.
- Unit-тесты покрывают diff, Unicode, пустые абзацы, bounded fallback, HTML escaping,
  JSON roundtrip и image MAD. CLI acceptance создаёт синтетические PDF без бинарных
  fixtures, проверяет PDFium page render, JSON-only stdout, HTML report, mismatched
  page counts, raster inputs и DOCX/LibreOffice при наличии инструмента.
- CI run 50474490357 подтвердил fmt, strict Clippy, workspace tests и CLI help
  на Ubuntu и Windows; PR #5 смержен. Реальная ручная приёмка compare на PDF/DOCX/
  сканах остаётся открытой.

## Этап 5 — Web UI + editor (реализация в текущей ветке)

- `docforge-server` хранит uploads, `DocumentSpec`, настройки, jobs, output-файлы
  и JSON revision snapshots локально в выбранном data-dir. Идентификаторы и
  output paths валидируются; состояние jobs восстанавливается после перезапуска.
- Axum API включает `/health`, `/api/system`, `/api/state`, session exchange,
  uploads, documents/revisions/export, jobs/cancel/download/result и SSE. UI token
  обменивается на HttpOnly/SameSite cookie; прочие API routes защищены token auth,
  а cookie-authenticated writes сверяют Origin с Host.
- Задачи conversion, OCR/digitize и comparison используют существующий
  `docforge-core`. Upload ограничен 64 MiB; внешние Tesseract/LibreOffice/EPUBCheck
  не устанавливаются автоматически и сообщают явную ошибку при отсутствии.
- Встроенная SPA — обычные `include_str!` HTML/CSS/JS assets без Node/npm build:
  Convert, Digitize, Compare, Jobs, Settings, editor hash-route; upload progress,
  polling + SSE, text autosave, revisions и DOCX/EPUB/PDF export.
- Сервер слушает только `127.0.0.1`. CLI `ui` поддерживает `--port`/`--data-dir`;
  `edit <file>` импортирует локальный PDF/DOCX/растр и открывает маршрут editor.
  Локальные каталоги данных исключены из Git.
- HTTP acceptance tests покрывают health/SPA fallback, auth/session cookie,
  блокировку cross-origin writes по cookie, synthetic PDF upload, conversion +
  download, SSE terminal event, text + page-comparison job/reports, editor patch +
  revision, DOCX export + download, persistence/settings, удаление upload и
  cancellation; CLI integration tests проверяют help и обработку отсутствующего
  файла. Полный workspace suite прошёл в Stage 5 CI на Ubuntu и Windows.
- Локально отсутствует Rust toolchain, поэтому Rust-команды выполнялись CI, а не
  sandbox. JavaScript syntax/HTML/whitespace smoke checks дополняют, но не заменяют
  Rust-проверки. Ручная браузерная приёмка Stage 5 ещё не выполнялась.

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

1. Провести ручную browser-приёмку Stage 5 по полному сценарию и при необходимости
   исправить интеграцию SPA/API; Rust CI для текущей реализации уже зелёный.
2. Проверить OCR на реальных сканах/PDF и качество Tesseract/layout. Synthetic e2e
   подтверждает pipeline, но не точность на сложных документах.
3. Провести ранее отложенную ручную приёмку этапов 2–4 на реальных PDF/DOCX/сканах
   в Word/LibreOffice; отдельно проверить compare reports и сохранить ограничения
   `extract_pdf`/DOCX roundtrip. Synthetic tests не заменяют реальную проверку.
4. Выполнить расширенную cross-platform интеграционную приёмку Stage 6.

## Локальные проверки

В текущем sandbox отсутствуют `cargo`, `rustc` и `rustfmt`, поэтому Rust-команды
локально не запускались. Все перечисленные ниже команды для текущего Stage 5
прошли на Ubuntu и Windows в [CI run 50613015153](https://github.com/Revaks/docforge/actions/runs/50613015153).
Run 50468629782 остаётся историческим подтверждением Stage 3, а run 50474490357 —
Stage 4.

```sh
cd rust/docforge
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run --locked -p docforge-cli -- --help
```

Подробный порядок работ: `docs/NEXT_STEPS.md` и `materials/IMPLEMENTATION_PLAN.md`.
