# DocForge (рабочее название) — материалы проекта

Дата сбора: 2026-12-18.

## 1. Задача

Разработать приложение, которое объединяет четыре функции работы с документами:

1. **Оцифровка** — сканы и изображения → текст (OCR) → PDF с текстовым слоем (поиск по документу) и/или DOCX.
2. **Конвертация** — PDF → Word (.docx), Word (.docx) → PDF, PDF → EPUB 3.
3. **Редактирование** — веб-редактор: открыть документ, править текст по абзацам, сохранить и экспортировать в DOCX/PDF.
4. **Сравнение** — два документа → построчный/попараграфный diff (добавлено / удалено / изменено) + оценка схожести страниц для сканов.

## 2. Зафиксированные решения (из уточнений с заказчиком)

| Вопрос | Решение |
|---|---|
| Формат проекта | **Отдельный standalone-проект** (не правка и не форк pdf2epub-ai; исходники pdf2epub-ai — только референс и источник идей) |
| Язык реализации | **Rust** |
| Направления конвертации | PDF → DOCX; DOCX → PDF; оцифровка (сканы/изображения → searchable PDF/DOCX); **сохранить существующий пайплайн PDF → EPUB 3** |
| Редактирование | **Веб-редактор** (локальный веб-интерфейс) |
| Сравнение | **Текстовый diff + схожесть страниц** для сканов |

## 3. Референсный репозиторий

- URL: https://github.com/tajirhas9/pdf2epub-ai
- Коммит: `c028c81` (chore(deps): bump the web group in /web with 4 updates, #39)
- Лицензия: PolyForm Noncommercial 1.0.0
- Копия исходников: `source/pdf2epub-ai/` (без `.git`)
- Кратко об архитектуре референса:
  - Python 3.11, `uv`, `pytest`, `ruff`.
  - Пайплайн PDF → EPUB: `ingest` → стадии `rasterize`, `layout` (PaddleLayout), `text` (PaddleOCR / Apple Vision), `running`, `figures`, `spreads`, `order`, `glyphs` → IR (`work/<book>/ir/*.json`) → LLM-ревью → `codegen` (Vue-страницы) → сборка EPUB через Vite-плагин (`web/plugins/epub/`) → `epubcheck`.
  - Веб-интерфейс: `src/pdf2epub/webui/server.py` (stdlib HTTP + JSON API + токен/cookie), `jobs.py` (очередь задач, пауза/резюм, восстановление после перезапуска), Vue 3 + Vite SPA в `web/src/ui/`.
  - Зависимости: pymupdf, paddleocr, opencv-python-headless, pillow, playwright, pydantic, typer, rich, httpx, openai.
  - Тесты: `tests/` (pytest; e2e собирает синтетический PDF через pymupdf), `web/tests/` (vitest).
  - CI: `.github/workflows/ci.yml` — Python (ruff + pytest) и Web (typecheck + vitest + build:ui).

## 4. Предлагаемая архитектура на Rust

Cargo-workspace из трёх крейтов:

```
docforge/
├── crates/
│   ├── docforge-core/     # библиотека: модели документа, извлечение, конвертеры, OCR, diff, редактор
│   ├── docforge-cli/      # CLI (clap): convert / digitize / compare / edit
│   └── docforge-server/   # локальный HTTP-сервер (axum) + встроенная SPA
└── web/                   # SPA (Vite + Vue 3 / TS), встраивается в бинарник через rust-embed
```

### Крейты и библиотеки (кандидаты)

| Слой | Крейты |
|---|---|
| PDF: чтение/рендер/текст | `pdfium-render` (рендер страниц, текст, поиск) или `mupdf`; `lopdf` для низкоуровневых операций |
| PDF-запись (searchable PDF, экспорт) | `lopdf` / `pdf-writer` |
| DOCX | `docx-rs` (запись), `quick-xml` + `zip` (чтение/разбор), `roxmltree` |
| DOCX → PDF | LibreOffice headless (`soffice --headless --convert-to pdf`) как внешний процесс; fallback — собственный рендер из `DocumentSpec` |
| OCR (сканы) | `ort` (ONNX Runtime) + модели PP-OCR (детекция/распознавание) или `tesseract` через CLI; вынести за трейт `OcrEngine` |
| Diff | `similar` (Myers/Patience) + собственный абзацный diff |
| Сравнение изображений | `image`, `imageproc` (mean absolute difference, при желании SSIM) |
| Веб-сервер | `axum` + `tokio`, SSE/WebSocket для прогресса задач, `rust-embed` для SPA |
| CLI | `clap` (derive) |
| Сериализация/конфиг | `serde`, `serde_json`, `toml`, `directories` |
| Логи/ошибки | `tracing`, `thiserror`, `anyhow` |

### Общая модель документа (`docforge-core`)

```rust
pub struct DocumentSpec {
    pub title: String,
    pub author: String,
    pub language: String,
    pub pages: Vec<PageSpec>,
}
pub struct PageSpec {
    pub index: usize,
    pub width_pt: f32,
    pub height_pt: f32,
    pub blocks: Vec<Block>,   // heading | paragraph | image | table | quote
    pub image: Option<ImageRef>, // для сканов
}
```

Единая модель используется всеми четырьмя функциями: извлечение (PDF/DOCX/изображение → `DocumentSpec`), запись (→ DOCX / PDF), редактор (правки по `block.id`) и сравнение (текст блоков).

### CLI (план)

```
docforge convert <file> --to epub|docx|pdf [--out <path>]
docforge digitize <file|dir> --to pdf|docx [--lang ru,en] [--out <path>]
docforge compare <a> <b> [--json] [--report <path>]
docforge edit <file>            # открывает веб-редактор для документа
docforge ui [--port 8765]       # локальный веб-интерфейс
```

### Веб-интерфейс (план)

Разделы: **Convert** (PDF→EPUB/DOCX/PDF, DOCX→PDF), **Digitize** (сканы → searchable PDF/DOCX), **Compare** (два файла → diff + таблица схожести страниц), **Editor** (правка текста по абзацам, экспорт DOCX/PDF), **Jobs/Settings**.
Паттерны, которые можно повторить из референса: токен в URL → HttpOnly cookie; очередь задач с прогрессом; API-ответы в JSON; hash-роутинг SPA.

### Этапы

1. **Каркас workspace** + `docforge-core` (модель, PDF→DocumentSpec через pdfium).
2. **Конвертеры**: DocumentSpec→DOCX, DOCX→DocumentSpec, DOCX→PDF (LibreOffice), PDF→EPUB 3 (упрощённый/перенос идей референса).
3. **Digitize**: рендер страниц, OCR, searchable PDF + DOCX.
4. **Compare**: извлечение текста, абзацный diff, схожесть страниц (изображения), JSON/HTML-отчёт.
5. **Web UI**: сервер на axum, SPA, задачи, редактор.
6. **Тесты/CI**: unit-тесты крейтов, smoke-e2e (генерация PDF в тесте), cargo clippy/fmt в CI.

## 5. Состав архива

```
docforge-materials/
├── README.md                         # индекс архива
├── PROJECT_BRIEF.md                  # этот файл: постановка, решения, архитектура, этапы
├── research/
│   ├── explore-build-and-tests.md    # отчёт исследования: тесты, сборка, CI, зависимости референса
│   └── explore-frontend-ui.md        # отчёт исследования: Vue-приложение, API-клиент, паттерны UI
└── source/
    └── pdf2epub-ai/                  # исходники референсного репозитория (коммит c028c81, без .git)
```
