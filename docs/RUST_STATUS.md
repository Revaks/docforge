# DocForge (Rust) — текущее состояние

Обновлено для версии v0.3.1 (в разработке).

> v0.3.1: исправление каталогов ярлыков MSI для установки всем пользователям.
> Обычные ярлыки направляются на установленный DocForge.exe; в CI проверяются
> установка, обновление, восстановление и удаление ярлыков.

> v0.3.0: настольное приложение `DocForge.exe` с собственным окном WebView2;
> полный офлайн-установщик MSI с Tesseract, 126 языковыми моделями, PDFium,
> шрифтом, LibreOffice, JRE и EPUBCheck; ярлыки в меню «Пуск» и на рабочем
> столе; каталог данных по умолчанию `%LOCALAPPDATA%\DocForge`.

> v0.2.0: структурный редактор, редактирование таблиц и страниц, стили,
> вставка изображений, поиск и замена, ревизионная отмена/повтор, повторный OCR
> и ручная коррекция перспективы. PaddleOCR подключается опционально через
> локальные модели и требует приёмки на соответствующем runtime.

> v0.1.5: сохраняются исходные слова OCR с оценкой уверенности и координатами;
> веб-редактор показывает оригинал рядом с текстом. Сравнение сообщает
> недоступность оценки при отсутствии текста хотя бы в одном документе.

## Краткий статус

## Релиз v0.1.0

> v0.1.1: добавлена русская локализация SPA (RU/EN переключатель в шапке и на
> экране входа, сохранение выбора языка, перевод всех разделов и сообщений).
>
> v0.1.2: Acrobat-подобный редактор (страница с блоками по bbox, миниатюры,
> зум, навигация, панель ревизий), прогресс по страницам и отмена OCR с
> прерыванием Tesseract, параллельный OCR (до 6 потоков), исправления
> извлечения PDF (порядок сегментов, ToUnicode XeTeX, переносы, абзацы).
>
> v0.1.3: OCR таблиц с сеткой и без неё, автоматическая коррекция наклона,
> редактирование ячеек, исходный или выровненный скан, рукописные подписи
> и экспорт DOCX/PDF/EPUB. Локально пройдены все 103 теста и браузерная приёмка
> на синтетических двуязычных документах.
>
> v0.1.4: исправлено обрезание заголовков и текстовых блоков в редакторе,
> добавлен автоматический подбор размера шрифта и браузерный тест вёрстки;
> навигация и панели инструментов остаются видимыми при прокрутке.

Все этапы 1–6 реализованы и смержены в `main`; 20.12.2026 выпущен релиз
[v0.1.0](https://github.com/Revaks/docforge/releases) с Linux/Windows бинарниками
и MSI-установщиком для Windows. Ручная браузерная регрессия Stage 6 пройдена:
заголовок документа берётся из исходного имени файла (`browser-smoke`, а не
`source`), выбранный файл и значения полей переживают polling/SSE, загрузка
после ожидания работает. Остаются рекомендованные ручные проверки на реальных
PDF/DOCX/сканах в Word/LibreOffice.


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
- Этап 5: локальные API/jobs/SSE, встроенная SPA, редактор с ревизиями/экспортом
  и CLI `ui`/`edit` реализованы; PR #7 смержен в `main` (`b71c425`). В [CI run
  50613791554](https://github.com/Revaks/docforge/actions/runs/50613791554) на
  Ubuntu и Windows прошли fmt, strict Clippy, полный workspace tests и CLI help;
  Ubuntu прошёл обязательный OCR e2e. Пользователь сообщил о завершённой ручной
  браузерной приёмке всех основных Stage 5 потоков.
- Этап 6: issue #8 устраняет два дефекта, найденных этой приёмкой: технический
  title `source` вместо stem исходного имени и полную перерисовку SPA при
  polling/SSE. Добавлены точечные обновления UI, сохранение title для upload,
  `docforge edit` и OCR, HTTP-проверки searchable PDF/DOCX downloads и edit import;
  действующее HTTP compare-покрытие дополнено проверкой различающихся title-based
  имён и скачивания JSON/HTML. PR #9 смержен в `main` (`3a190e0`); [CI run 50634355988](https://github.com/Revaks/docforge/actions/runs/50634355988)
  прошёл на Ubuntu и Windows, включая обязательный Linux OCR e2e; локально
  87 тестов зелёные.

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
  при отсутствии текста хотя бы в одном документе — `null`. `DiffEntry.similarity` — отношение `0..1`;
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

## Этап 5 — Web UI + editor (реализован; PR #7 смержен)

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
  Title upload/import берётся из stem исходного имени; polling/SSE точечно
  обновляют текущую страницу, не пересоздавая upload/form DOM. `data/`,
  `docforge-data/` и `target/` исключены из Git.
- HTTP acceptance tests покрывают health/SPA fallback, auth/session cookie,
  cross-origin protection, upload PDF/DOCX/raster, filename titles, conversion +
  download, SSE, editor patch/revision, OCR job и searchable PDF/DOCX downloads,
  local-file import для editor, compare job/page similarity и скачивание обоих
  JSON/HTML отчётов, persistence/settings, удаление upload и cancellation.
  OCR HTTP e2e требует Tesseract, `eng` и шрифт; CI требует его на Ubuntu и
  позволяет пропустить его на Windows. Compare HTTP покрытие уже было достаточным
  по созданию job, завершённому diff/page similarity и двум отчётам; Stage 6
  дополнительно проверяет report downloads и имена из document title.
- Пользователь сообщил, что ручная браузерная приёмка Stage 5 завершена и прошла;
  после найденных дефектов сценарий «выбрать файл → ждать polling/SSE → upload»
  ещё нужно повторить с новой версией. Локально отсутствует Rust toolchain,
  поэтому Rust-команды подтверждаются CI; JavaScript syntax/whitespace smoke
  checks — только вспомогательные проверки.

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

1. Повторить после Stage 6 точечный browser regression: выбрать файл, дождаться
   более 6 секунд (в том числе с активной задачей), проверить сохранение языка,
   select/checkbox значений и успешно нажать Upload; Stage 5 основной сценарий уже
   был принят пользователем.
2. Выполнить ручную interoperability-приёмку реальных PDF/DOCX/сканов в Word и
   LibreOffice, проверить layout/выводы OCR и страницы compare. Synthetic HTTP/OCR
   tests подтверждают pipeline, но не качество на реальных документах.
3. Stage 6 PR #9 открыт с зелёным cross-platform CI; после browser regression и
   real-document acceptance провести обычный review/merge. Rust-команды в этом
   sandbox не запускаются из-за отсутствующего toolchain.

## Локальные проверки

В текущем sandbox отсутствуют `cargo`, `rustc` и `rustfmt`, поэтому Rust-команды
локально не запускались. Stage 5 проверки прошли на Ubuntu и Windows в [CI run
50613791554](https://github.com/Revaks/docforge/actions/runs/50613791554); Stage 6
прошёл fmt, strict Clippy, workspace tests, CLI help и обязательный Linux OCR e2e
в [CI run 50633690804](https://github.com/Revaks/docforge/actions/runs/50633690804).
Run 50468629782 остаётся историческим подтверждением Stage 3, а run 50474490357 — Stage 4.

```sh
cd rust/docforge
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run --locked -p docforge-cli -- --help
```

Подробный порядок работ: `docs/NEXT_STEPS.md` и `materials/IMPLEMENTATION_PLAN.md`.
