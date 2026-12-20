# DocForge — план реализации

Дата составления: 2026-12-18. Источники: [PROJECT_BRIEF.md](PROJECT_BRIEF.md) (постановка, решения, этапы), [research/explore-build-and-tests.md](research/explore-build-and-tests.md) и [research/explore-frontend-ui.md](research/explore-frontend-ui.md) (исследования референса), исходники в `source/pdf2epub-ai/`.

Этот файл — исходный план и критерии этапов; реализация уже находится в `rust/docforge/`.
Этапы 1–5 реализованы и Stage 5 смержен в `main` (PR #7, `b71c425`). Сейчас
выполняется Stage 6 по issue #8: исправление title из имени файла и безопасное
обновление встроенной SPA при polling/SSE. Актуальное состояние поддерживается в
`docs/RUST_STATUS.md` и `docs/NEXT_STEPS.md`.

---

## 1. Цель и ограничения

Standalone-приложение «DocForge» (рабочее название), объединяющее четыре функции:

1. **Оцифровка** — сканы и изображения → текст (OCR) → PDF с текстовым слоем (поиск) и/или DOCX.
2. **Конвертация** — PDF → DOCX, DOCX → PDF, PDF → EPUB 3.
3. **Редактирование** — веб-редактор: открыть документ, править текст по абзацам, сохранить/экспортировать в DOCX/PDF.
4. **Сравнение** — два документа → построчный/попараграфный diff (+/−/~) и оценка схожести страниц для сканов.

Ограничения, зафиксированные в брифе:

- Отдельный проект, **не** правка и не форк pdf2epub-ai. Исходники — только референс.
- Реализация на **Rust** (Cargo workspace).
- Редактирование — локальный **веб-интерфейс**, а не TUI/GUI.
- Локальный запуск (CLI + локальный HTTP-сервер), без облака и аккаунтов.

Что **не** делается в этом этапе (см. §11): LLM-ревью и LLM-правки (в pdf2epub-ai есть, у DocForge — только опционально позже), GPU-инференс, автоматическая установка OCR-моделей.

---

## 2. Где живёт код

Текущая структура репозитория:

```
repository-root/
├── rust/docforge/            # Cargo workspace: core, CLI, локальный server и SPA
├── .github/workflows/        # fmt, strict Clippy, tests и CLI help на Ubuntu/Windows
├── docs/                     # статус и следующие шаги
└── materials/                # этот план, brief, исследования и исходный reference
```

---

## 3. Слои и зависимости (что и зачем)

Таблица — кандидатов с альтернативами. Конкретные версии фиксируются в `Cargo.lock` при этапе 1; это план, а не фиксация версий.

| Слой | Выбор | Зачем | Альтернативы |
|---|---|---|---|
| PDF: чтение/рендер/извлечение текста | `pdfium-render` | Один движок даёт и текст, и растр (страницы для OCR/сравнения); стабильный бинарный API, работает на Windows | `mupdf`, `lopdf` для низкоуровневых операций |
| PDF: запись (searchable PDF, экспорт) | `lopdf` | Чистая запись: XObject-изображение + невидимый текстовый слой | `pdf-writer`, `printpdf` |
| DOCX: чтение/разбор | `zip` + `quick-xml` | Прямой разбор OPC (`word/document.xml`, styles), полный контроль над моделью | `docx-rs`, `roxmltree` |
| DOCX: запись | собственный OPC-writer на `zip` + `quick-xml` | Полный контроль над XML; предсказуемый результат | `docx-rs` |
| DOCX → PDF / экспорт | LibreOffice headless (`soffice --headless --convert-to pdf`) | Продуктовый конвертер, один вызов | собственный рендер из `DocumentSpec` (stretch, §11) |
| PDF → EPUB 3 | собственный пакет на `zip` + `quick-xml` | Прозрачная реализация OEBPS (mimetype STORE, container.xml, content.opf, nav.xhtml, XHTML главы, ассеты); проверка — внешний `epubcheck` (опционально) | рендер через Vite/Vue как в референсе |
| OCR | `Tesseract` через CLI (дефолт) | Просто, стабильно, без GPU | `ort` (ONNX) + PP-OCR (точнее); Apple Vision на macOS |
| Текстовый diff | `similar` (Myers + Patience) | Готовый, хорошо тестированный diff; построчный и попараграфный уровни | `diff`/`patience`, собственный |
| Схожесть изображений | `image` + `imageproc` | MAD/SSIM между растрами страниц (сканы) | `phash`, хеши |
| Веб-сервер | `axum` + `tokio` + `tower-http` | Локальный HTTP + JSON API; SSE для прогресса задач | `actix-web`, `warp` |
| CLI | `clap` (derive) | Стандартная CLI-надстройка | `argh`, `lexopt` |
| Сериализация/конфиг | `serde`, `serde_json`, `toml`, `directories` | Конфиг в `%APPDATA%`/`~/.config`, JSON для IR | `figment` для layered config |
| Ошибки/логи | `thiserror` (библиотека) + `anyhow` (CLI) + `tracing` | Отдельный error-type для lib и удобный CLI | — |
| Встраивание SPA | `include_str!` | Статические HTML/CSS/JS в бинарнике без build dependency | `rust-embed`/`include_dir` |

Ключевой принцип: **всё, что нужно писать в форматах (DOCX, EPUB), пишем своими средствами на `zip` + `quick-xml`** — форматы OPC/EPUB документированы, а собственный writer даёт предсказуемый, тестируемый результат. Внешние инструменты (LibreOffice, Tesseract, Java/epubcheck) — только как опциональные «внешние» эффекты, с честной ошибкой «инструмент не найден» вместо скрытого fallback. Окружение заказчика (2026-12-18): нет LibreOffice, нет Java, нет Tesseract — план предполагает установку/проверку их в этапе 1, но деградирует честно, если их нет.

## 4. Единая модель документа (`docforge-core`)

Модель по образцу IR референса (`source/pdf2epub-ai/src/pdf2epub/ir.py`): позиции нормализованы к странице (0..1, начало слева сверху) — не зависят от DPI рендера и сравнимы между страницами. Это базис для всех четырёх функций.

```rust
pub struct DocumentSpec {
    pub title: String,
    pub author: String,
    pub language: String,          // BCP-47, напр. "ru"
    pub pages: Vec<PageSpec>,
    pub meta: Meta,                // created, source path, page count и т.п.
}

pub struct PageSpec {
    pub index: usize,              // 0-based
    pub width_pt: f32,
    pub height_pt: f32,
    pub blocks: Vec<Block>,        // heading | paragraph | list | quote | table | figure | footnote | caption
    pub image: Option<ImageRef>,   // скан-страница (для digitize/compare)
}

pub struct Block {
    pub id: String,                // стабильный id для редактора ("p{page}-b{n}")
    pub kind: BlockKind,
    pub text: String,              // основной текст (для редактора)
    pub spans: Vec<Span>,          // форматирование (bold/italic/note_ref/glyph)
    pub bbox: BBox,                // нормализованная bbox страницы
    // поля зависят от kind: table -> Vec<TableRow>, figure -> ImageRef + caption, ...
}

pub struct BBox { pub x0: f32, pub y0: f32, pub x1: f32, pub y1: f32 }  // 0..1
```

Принципы:
- `blocks` — единственное место истины; редактор меняет только `text`/`spans`, позиции не трогает.
- `id` стабилен между запусками (хэш от index+kind+text-prefix) — на нём строятся diff и ключи редакторских правок.
- IR сериализуется в JSON (`.docforge-ir.json`) рядом с выходными файлами — резюм, отладка, экспорт.
- Вся работа с документами — через эту модель: PDF→`DocumentSpec`, DOCX→`DocumentSpec`, изображения→`DocumentSpec`; и обратно (DOCX/PDF/EPUB/XHTML). Единое ядро = единая история документа.
- Для **сканов** модель дополняется OCR-слоем: `blocks` собираются из OCR-сегментов, `image` хранит скан; текст блоков помечается `source: ocr` (в референсе — `Source::OCR`), чтобы редактор мог показывать доверие.

## 5. Конвейеры (по функциям)

### 5.1. Конвертация

**PDF → DOCX.** Этапы (зеркало пайплайна референса, но без LLM-ревью):
1. `ingest` — открыть PDF через `pdfium-render`, получить страницы, размеры, текст-слой.
2. `extract` — текст по блокам: если у PDF есть текстовый слой (цифровой PDF) — используем его (`text`-операции `pdfium`, группировка по строкам/абзацам как в `stages/text.py` референса); если слоя нет (скан) — пройти через OCR (§5.2).
3. `assemble` — `DocumentSpec` (с таблицами/списками по блокам).
4. `write` — собственный OPC-writer → `.docx`.

**DOCX → PDF.** 1) парсим DOCX → `DocumentSpec`, 2) `DocumentSpec` → DOCX-рендер или LibreOffice headless. Порядок: сначала LibreOffice (продуктово); собственный рендер — stretch.

**PDF → EPUB 3.** Сворачиваем референсный пайплайн в Rust без LLM:
1. `ingest` + `extract` (как выше) → `DocumentSpec`.
2. Сборка глав: `DocumentSpec` → XHTML-страницы (на основе блоков: heading → `<h2>`…`<h4>`, paragraph → `<p>`, list → `<ul>`/`<ol>`, quote → `<blockquote>`, table → `<table>`, figure → `<figure><img>`), CSS одной страницы.
3. Пакет: `mimetype` (STORE) + `META-INF/container.xml` + `OEBPS/content.opf` (OPF 3, `unique-identifier`, `dcterms:modified`) + `nav.xhtml` (TOC) + ассеты (картинки в `OEBPS/images/`) — зеркало `web/plugins/epub/package.ts` референса, только на Rust.
4. Проверка — `epubcheck` (Java, опционально): `docforge epub-check <file>` или флаг `--check`.

### 5.2. Оцифровка (scan → searchable PDF / DOCX)

1. **Вход**: один файл (скан или изображение) или директория; принимает `.pdf`, `.png`, `.jpg`, `.jpeg`, `.tif`, `.tiff`, `.bmp`, `.webp`.
2. **Рендер**: PDF → растр (`pdfium`, ~200 dpi — по умолчанию; настраивается `--dpi`), изображения — как есть.
3. **OCR**: трейт `OcrEngine` с двумя реализациями:
   - `TesseractCli` (дефолт): `tesseract <img> stdout --psm 3 -l <lang>` → текст + bbox (через `tsv`-режим);
   - `OrtOcr` (stretch): PP-OCR через ONNX (`ort`), точнее на рукописных и плохих сканах.
4. **Раскладка**: OCR-блоки (`text + bbox`) → `blocks` в `DocumentSpec`, при необходимости сливаются в абзацы (по вертикали/горизонтали).
5. **Выходы**:
   - `searchable PDF`: растр страницы + невидимый текстовый слой (`lopdf`: image XObject + `BT/ET` с текстом в прозрачном стиле); поиск работает в любом PDF-просмотрщике;
   - `DOCX`: `DocumentSpec` → OPC-writer.
6. Языки OCR: BCP-47 → Tesseract `-l` (`ru` → `rus`, `en` → `eng`, и т.п.); автодетект позже.

### 5.3. Редактирование

Веб-редактор (см. §7): `DocumentSpec` грузится из файла/IR, SPA правит поля блоков (`text`, `spans`), сохраняет через `POST /api/documents/:id/revisions` (версионирование — копия файла до правки). Экспорт: DOCX/PDF через те же конвейеры. Хранение — на диске рядом с исходником (`<dir>/<name>.docforge.json` для IR + `.docx/.pdf` для экспорта).

### 5.4. Сравнение

1. Текстовый diff: два документа → `DocumentSpec` → поиск блоков-с-id / параграфный diff → отчёт (JSON + HTML): `added`/`removed`/`changed` по параграфам, по строке — `+/−/~`.
2. Схожесть страниц: скан А vs скан Б (два PDF отсканированы/одинаковы или нет) → растры через `pdfium` → MAD/SSIM между страницами → таблица «страница 3: 92%».
3. Вывод: `--json` для скриптов; HTML-отчёт для взгляда; таблица в веб-интерфейсе.

## 6. CLI (`docforge`)

Команда — `docforge`. Форма: один бинарник-ядро; подкоманды `convert` / `digitize` / `compare` / `edit` / `ui` / `epub-check`. Стиль выводов — как у pdf2epub-ai (`rich`/псевдо-таблицы, честные exit-кодy), но без rich — простой stdout (меньше зависимостей).

```
docforge convert <file> --to epub|docx|pdf [--out <path>] [--dpi N] [--lang ru,en]
docforge digitize <file|dir> --to pdf|docx [--lang ru,en] [--dpi 200] [--out <path>]
docforge compare <a> <b> [--json] [--report <path>] [--pages]
docforge edit <file>                 # открывает веб-редактор для этого документа
docforge ui [--port 8765]            # локальный веб-интерфейс (Convert/Digitize/Compare/Editor/Jobs)
docforge epub-check <file>           # проверка EPUB 3 внешним epubcheck (Java)
```

Принципы CLI:
- **Без скрытых сетевых/системных вызовов**: конвертации не дёргают сеть (кроме явно включённого — нет).
- **Exit-коды**: 0 — успех; 1 — ошибка ввода/конвертации; 2 — внешний инструмент не найден; 3 — невалидный ввод. Скрипто-дружелюбный.
- **Idempotency**: повторный запуск детерминирован (IR пересобирается, выходные файлы перезаписываются).
- **Опции явные**: `--to` — единственное обязательное; всё остальное — опционально с разумными дефолтами.

Привязки к функциям: `convert` → §5.1, `digitize` → §5.2, `edit` → §5.3, `compare` → §5.4.

## 7. Веб-интерфейс

SPA — обычные HTML/CSS/JavaScript assets, вшитые compile-time через `include_str!`: без framework/npm build и без отдельного web toolchain. Сервер `axum` слушает только локальный `127.0.0.1`. Используются hash-роутинг, обмен токена на HttpOnly cookie, JSON API, job progress через polling/SSE и локальный editor draft.

Разделы SPA: **Convert** (PDF→DOCX/EPUB, DOCX→PDF), **Digitize** (сканы → searchable PDF/DOCX), **Compare** (два файла → diff + таблица схожести страниц), **Editor** (правка текста по абзацам, экспорт DOCX/PDF), **Jobs/Settings**.

### 7.1. Токен и доступ
Один пользователь (локально). Токен генерируется при первом запуске и передаётся в URL (`http://127.0.0.1:8765/#token=...`); SPA обменивает его на HttpOnly/SameSite cookie для browser-запросов. API также принимает явный auth header для CLI/local automation. Cookie-authenticated writes проверяют Origin против Host; без валидного credential открывается setup/session flow.

### 7.2. API (JSON), наброс

```
GET    /api/system                       # версии, доступные внешние инструменты (soffice/tesseract/java)
GET    /api/state                        # конфиг, язык по умолчанию, последние работы
POST   /api/uploads                      # загрузка файла (XHR + прогресс)
DELETE /api/uploads/:id
POST   /api/jobs                         # kind + documentId/uploadId + options
GET    /api/jobs                         # список задач (queued/running/done/failed; cancellation указан в stage)
POST   /api/jobs/:id/cancel
GET    /api/jobs/:id/result              # итог: выходной файл(ы), статус этапа, ошибки
GET    /api/jobs/:id/download?format=    # скачать выходной файл
GET    /api/documents/:id                # загруженный документ (DocumentSpec) для редактора
PATCH  /api/documents/:id                # правка блоков: {edits: [{blockId, text}], title?, note?}
POST   /api/documents/:id/export         # {format: docx|pdf}
SSE    /api/jobs/:id/events              # прогресс задачи (этап, done/total)
```

### 7.3. Задача (Job)
Каждая задача выполняется в фоне: `queued → running → done|failed`; отмена проходит через stage `cancelling` и завершается с stage `cancelled`. UI получает progress через SSE и polling (около 0.9–1.1 с для активных jobs и 4.5 с в покое). Для editor-сохранений создаётся JSON revision snapshot без отдельного Job-объекта.

### 7.4. SPA-структура
- `rust/docforge/crates/docforge-server/web/index.html` — app shell, navigation и области разделов.
- `rust/docforge/crates/docforge-server/web/app.js` — build-free hash-router, DOM rendering, API/session helpers, XHR upload progress, job polling/SSE и editor draft/autosave/revision flows.
- `rust/docforge/crates/docforge-server/web/styles.css` — responsive CSS variables и компоненты для Convert, Digitize, Compare, Jobs, Settings и Editor.
- Editor-раздел: текстовые блоки по страницам, debounced autosave, revision history/restore, экспорт DOCX/EPUB/PDF и счётчик правок.

### 7.5. Интеграция с CLI
`docforge ui` запускает тот же сервер (один бинарник). `docforge edit <file>` открывает `http://127.0.0.1:<port>/#editor/:id` в браузере.

## 8. Тестирование и CI

### 8.1. Тесты (`cargo test`)
- **Unit**: модели (DocumentSpec roundtrip JSON), diff, OPC-writer (сверка с python-генерённым DOCX), EPUB-пакет (zip-структура, mimetype STORE, XHTML валидность), searchable PDF (текст ищется через lopdf), ImageRef/bbox-хелперы.
- **Интеграционные**: `DocumentSpec` → DOCX → `DocumentSpec` (roundtrip); PDF → DocumentSpec (синтетический PDF, генерируется в тесте через lopdf); скан → searchable PDF (синтетический растр → Tesseract если доступен; иначе пропуск).
- **CLI**: `docforge --help`, `docforge convert` на синтетическом PDF (smoke), exit-коды.
- **Server**: in-process Axum acceptance через health/static SPA, auth/session cookie, uploads, conversion/OCR/compare jobs, SSE, editor revisions/export, persistence, cancellation и безопасное удаление. Тесты без браузера; отдельная ручная browser acceptance остаётся необходимой.

### 8.2. Фикстуры и генерация
- Синтетические PDF — на `lopdf` (векторные, без растров): 2–4 страницы, абзацы, цифры, таблицы. Без внешних файлов.
- Фикстуры DOCX/EPUB — либо генерируются в тесте, либо `tests/fixtures/` (маленький набор, версионируемый).

### 8.3. CI
GitHub Actions:
- `cargo fmt --all --check`, strict Clippy и `cargo test --workspace --locked` на `ubuntu-latest` и `windows-latest`; отдельно проверяется `docforge-cli --help`.
- Отдельный Node/npm web build не требуется: HTML/CSS/JS вшиваются compile-time, их маршруты покрывает server acceptance suite.
- Ubuntu acceptance устанавливает optional OCR/fonts/LibreOffice для проверки PDF → OCR/searchable PDF/DOCX; внешние инструменты не устанавливаются приложением.

## 9. Этапы и milestones

Порядок — от маленького рабочего ядра к полному продукту. Каждый этап имеет приёмку.

### Этап 1 — Каркас и ядро (≈ 1–2 недели)
- Workspace: `docforge/Cargo.toml` + 3 крейта, `clap` CLI-заглушка, `axum`-заглушка сервера.
- `docforge-core`: `DocumentSpec`/`PageSpec`/`Block`/`BBox`/JSON roundtrip + тесты.
- PDF-ingest: `pdfium-render` — страницы, текст, рендер (растр).
- CLI-заглушка: `docforge --help`, `docforge convert <file> --to epub` → "not implemented" с exit-кодом 1.
- **Приёмка**: `cargo test` зелёный; `docforge convert` честно падает; CI-зелёный.

### Этап 2 — Конвертеры (≈ 2–3 недели)
- `DocumentSpec` → DOCX (собственный OPC-writer) + roundtrip-тест с DOCX→`DocumentSpec`.
- `DOCX` → `DocumentSpec` (парсер word/document.xml).
- `DocumentSpec` → XHTML + EPUB 3 пакет + `epub-check` (опционально, если Java).
- PDF → `DocumentSpec` (извлечение текста) + `convert --to docx` работающий сквозной.
- DOCX → PDF (LibreOffice headless, если найден; иначе честная ошибка).
- **Приёмка**: `docforge convert book.pdf --to docx` и `--to epub` на синтетическом и на реальном PDF; DOCX открываеться в Word/LibreOffice; EPUB — на epubcheck (если Java) или вручную.

### Этап 3 — Digitize (≈ 2–3 недели)
- `OcrEngine` трейт + `TesseractCli` реализация (дефолт).
- Рендер страниц (PDF→растр или изображение→как есть) + OCR (текст + bbox).
- Растр → searchable PDF (`lopdf`: XObject + невидимый слой) + `convert`/`digitize --to docx`.
- **Приёмка**: `docforge digitize scan.png --to pdf` → PDF с ищемым текстом (проверка поиском в просмотрщике); `--to docx` — корректный текст.

### Этап 4 — Compare (≈ 1–2 недели)
- `DocumentSpec` → параграфный diff (added/removed/changed, +/−/~) + JSON-отчёт + HTML-отчёт.
- Растр-схожесть (SSIM/MAD) постранично + таблица схожести.
- CLI `docforge compare <a> <b>`.
- **Приёмка**: тест diff на парах «а»/«б» (независимо/идентично); схожий-отсканированный PDF — таблицы в отчёте.

### Этап 5 — Web UI + Editor (≈ 3–4 недели)
- `axum`-сервер: `/api/system`, `/api/state`, `/api/uploads`, `/api/jobs`, `/api/documents`, SSE, встроенная SPA.
- SPA: Convert / Digitize / Compare / Editor / Jobs/Settings (hash-роутинг, token → HttpOnly cookie, polling + SSE).
- Editor: правка текста блоков, автосохранение, экспорт DOCX/EPUB/PDF и JSON snapshot-ревизии до каждой правки.
- CLI `docforge ui` и `docforge edit <file>`; локальное хранилище на диске, bind только `127.0.0.1`, без Node/npm build.
- **Статус реализации**: API/jobs/UI/CLI и HTTP acceptance tests смержены в PR #7 (`b71c425`). CI run [50613791554](https://github.com/Revaks/docforge/actions/runs/50613791554) подтвердил fmt, strict Clippy, полный workspace tests и CLI help на Ubuntu/Windows; на Ubuntu прошёл обязательный OCR e2e. Пользователь сообщил, что ручной браузерный сценарий Stage 5 (upload, conversion, editor, compare, OCR, settings, SSE и downloads) завершён успешно; выявленные title/перерисовка дефекты переданы в Stage 6 issue #8.
- **Приёмка**: Stage 5 browser acceptance выполнена пользователем; interoperability на реальных документах в Word/LibreOffice остаётся отдельной ручной задачей.

### Этап 6 — Исправления браузерной приёмки и стабилизация
- Для серверного upload и `docforge edit <file>` задавать `DocumentSpec.title` из stem исходного имени; проверить PDF, DOCX и raster, корректные имена editor/export/compare/OCR и сохранение source metadata.
- Убрать полное SPA rerender при polling/SSE; менять только динамические области и сохранять file input, выбранные значения, поля/checkbox и open forms.
- Добавить guarded HTTP digitize acceptance: upload → job → download searchable PDF/DOCX; проверить извлечённый OCR-текст и правильные имена. Проверить `docforge edit`-import/server path.
- Compare HTTP acceptance уже проверяет создание/завершение job, diff, page similarity и два отчёта; Stage 6 добавил title-based имена для разных документов и проверку скачивания JSON+HTML.
- CI: fmt, strict Clippy, workspace tests и CLI help на Ubuntu/Windows; обязательный Linux OCR e2e; Node/npm web build не добавлять. Stage 6 PR #9 открыт; проверки прошли в [CI run 50633690804](https://github.com/Revaks/docforge/actions/runs/50633690804).
- README/status/next-step документы обновлены; проверено, что `data/`, `docforge-data/`, `target/` и временные файлы игнорируются, а `Cargo.lock` не изменён.
- **Приёмка**: CI на Ubuntu и Windows зелёный; остаётся ручной regression «выбрать файл → ждать polling/SSE → Upload» и interoperability-проверка реальных PDF/DOCX/сканов в Word/LibreOffice.

## 10. Риски и открытые вопросы

| Риск | Митигация |
|---|---|
| `pdfium-render` бинарники/платформа | Тест-генерация синтетических PDF в тесте, CI на Windows + Linux; держать fallback на `mupdf` если pdfium сломается |
| EPUB 3: собственный пакет (не Vite/Vue) — разошлись детали spec | MVP — базовый OPF 3 + nav + XHTML, проверка epubcheck опционально; позже — валидация по epubcheck, фикс проблем |
| DOCX: собственный writer — не идеален | MVP — простой writer (абзацы, заголовки, списки, таблицы, картинки); roundtrip-тест с python-генерённым DOCX; fallback — LibreOffice для DOCX→PDF, не для записи DOCX |
| OCR: Tesseract на плохих сканах — низкая точность | Интерфейс трейта `OcrEngine` — легко подключить `ort`/PP-OCR; предупреждение в UI о качестве |
| LibreOffice/Tesseract/Java — отсутствуют в окружении заказчика | Честные exit-коды (2) и сообщения; `docforge doctor` (stretch) — диагностика окружения |
| Editor: правки текста блоков → потеря layout | Правки только текста/форматирования; позиции не трогаются; diff показывает изменения |
| EPUB: `dcterms:modified`/uuid — нет сетевых вызовов | uuid — v4 (случайные) или v5 (от path); no network |
| Workspace внутри materials-папки | Дерево не трогаем: `research/`/`source/` только read; код — в `docforge/` |

Открытые вопросы (решаются в этапе 1–2, не заблокированы планом):
1. `lopdf` vs `pdfium-render` для searchable PDF: писать растр+невидимый текст через lopdf vs через mupdf — решить при этапе 3.
2. Встраивание SPA выбрано: `include_str!` для статических assets внутри `docforge-server`; отдельный Node/npm build не нужен.
3. `pdfium-render` версия и бинарный источник (download vs system) — зафиксировать в этапе 1.

## 11. Что **не** входит в этот этап

- LLM-ревью (у pdf2epub-ai есть; у DocForge — позже, опционально, как у референса через трейт `LlmEngine`).
- GPU-инференс / PaddleOCR-модели (только CLI Tesseract в MVP).
- Auto-install OCR-моделей и внешних инструментов (только диагностика `docforge doctor` — stretch).
- Собственный рендер DOCX→PDF (stretch; MVP — LibreOffice).
- Полная поддержка DOCX (таблицы, поля TOC, cross-references) — MVP по минимуму.
- EPUB через Vite/Vue (как в референсе) — только если epubcheck покажет проблемы.
- Автоматические обновления, подписи, аккаунты — вне MVP.

## 12. Обновление README

Корневой `README.md`, `rust/docforge/README.md`, `docs/RUST_STATUS.md` и
`docs/NEXT_STEPS.md` поддерживаются вместе с фактической реализацией. В Stage 6
они отражают завершённую Stage 5 браузерную приёмку, исправления issue #8, статус
CI и оставшуюся проверку реальных документов.

## 13. Итог

План фиксирует:
- Workspace layout в `rust/docforge/` (3 крейта + встроенная build-free SPA).
- Единую модель `DocumentSpec` как основу для всех четырёх функций.
- CLI (`convert`/`digitize`/`compare`/`edit`/`ui`/`epub-check`) и веб-интерфейс (hash-роутинг, токен, задачи, editor).
- Конвейеры: PDF→DOCX/EPUB, DOCX→PDF, сканы→searchable PDF/DOCX, diff.
- 6 этапов с приёмкой и чеклистом тестов/CI.
- Риски и открытые вопросы (решаются в этапе 1–2).

Следующий шаг: повторить точечный browser regression для Stage 6 PR #9, а также
выполнить interoperability-проверку реальных PDF/DOCX/сканов в Word/LibreOffice;
затем завершить review/merge workflow.

