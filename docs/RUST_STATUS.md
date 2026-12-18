# DocForge (Rust) — текущее состояние

Обновлено: 2026-12-18.

## Краткий статус

- Этап 1 (workspace, модель, PDFium-ingest, CLI/server skeleton) сохранён.
- Этап 2 начат: готов первый вертикальный срез **PDF с текстовым слоем →
  `DocumentSpec` → EPUB 3**, плюс CLI `inspect`.
- DOCX read/write, DOCX → PDF, точная реконструкция PDF layout, OCR, compare,
  редактор и Web API ещё не реализованы.

## Что добавлено в этапе 2

### `docforge-core`

- `extract.rs`: `extract_pdf` и `document_from_page_texts`. Текстовые строки
  объединяются в абзацы по пустым строкам; строки внутри абзаца соединяются,
  есть осторожная де-расстановка переносов. Для блоков генерируются стабильные
  ID и нормализованные примерные bbox.
- Ограничение извлечения: используемый сейчас `PageText` содержит только текст и
  размер страницы, но не позиции глифов. Поэтому bbox — оценка по порядку и числу
  строк, а не измеренная геометрия PDF.
- `epub.rs`: EPUB 3 (OPF, `container.xml`, nav XHTML, XHTML-глава на страницу,
  CSS, `dcterms:modified`, escaping текста/XML). В пакет входит внутренний
  ZIP32 STORE writer; `mimetype` идёт первым и без сжатия. Не добавлялись внешние
  crate-зависимости.
- Тесты покрывают группировку текста/геометрию, структуру EPUB, экранирование,
  CRC32 и ZIP-поля; есть smoke-тест PDF → `DocumentSpec` → EPUB на синтетическом PDF.

### CLI

- Добавлен `docforge inspect <file> [--text]` для сводки PDF или вывода текстового
  слоя по страницам.
- `docforge convert <file.pdf> --to epub [--out path] [--lang und]` создаёт EPUB;
  по умолчанию использует имя исходника с расширением `.epub`.
- `convert --to docx|pdf`, `digitize`, `compare`, `edit`, `epub-check` пока
  возвращают честную заглушку. Невалидный вход/перезапись исходного PDF дают
  код 3; ошибки преобразования — 1; недоступный PDFium — 2.
- Зависимость `docforge-core` возвращена в `docforge-cli`; `Cargo.lock` обновлён
  только для этой внутренней path-зависимости.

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
- CI workflow `.github/workflows/docforge.yml` запускает fmt/clippy/test на
  Ubuntu и Windows.
- Базовый импорт ранее был проверен: 19 тестов (12 core + 4 CLI + 3 server).
  В этой рабочей среде Rust toolchain (`rustc`, `cargo`, `rustfmt`) отсутствует,
  поэтому новые изменения пока не прошли `cargo fmt`, `clippy` или `test`.
  Добавлено 13 тестов, общее ожидаемое число — 32; это число не является
  подтверждением успешного прогона.

## Ограничения EPUB-среза

- Вход — PDF с уже имеющимся текстовым слоем; сканы сохраняются пустыми.
- Абзацы определяются только по пустым строкам; без PDFium text-object geometry
  сложная вёрстка, колонки, таблицы и заголовки реконструируются ограниченно.
- Каждая входная страница превращается в отдельную XHTML-главу. Встраивание
  изображений пока не поддерживается.
- EPUB создаётся без сжатия содержимого, что допустимо для ZIP/EPUB, но может
  давать более крупный файл.

## Что ещё не сделано

- **Этап 2**: DOCX writer/reader и roundtrip; DOCX → PDF (LibreOffice); PDF →
  `DocumentSpec` с реальными bbox/типами блоков; расширенные интеграционные тесты
  и EPUBCheck.
- **Этап 3**: `OcrEngine`, Tesseract CLI, searchable PDF, `digitize`.
- **Этап 4**: текстовый и графический diff, JSON/HTML-отчёты, `compare`.
- **Этап 5**: API сервера, jobs, SPA и редактор.
- **Этап 6**: e2e и фактически зелёный CI на Ubuntu/Windows.

См. `docs/NEXT_STEPS.md` и `materials/IMPLEMENTATION_PLAN.md` для порядка работ.
