# DocForge (Rust) — текущее состояние

Обновлено: 2026-12-18.

## Краткий статус

- Этап 1 (workspace, модель, PDFium-ingest, CLI/server skeleton) сохранён.
- Этап 2 в работе: реализованы **PDF с текстовым слоем → `DocumentSpec` → EPUB 3
  или DOCX**, DOCX reader/writer, `inspect`, DOCX → PDF через LibreOffice и
  `epub-check` через внешний EPUBCheck.
- Базовая реализация DOCX parser/writer прошла fmt, strict Clippy и tests на
  Ubuntu/Windows в [CI run 50405204012](https://github.com/Revaks/docforge/actions/runs/50405204012).
  Последние изменения (layout heuristics, внешние CLI команды, e2e и CI setup)
  ожидают отдельного запуска CI; они пока не подтверждены.
- Новые synthetic tests покрывают две колонки, простую таблицу, PDF → EPUB/DOCX,
  DOCX readback, ZIP/XML/OPC-проверку и DOCX → PDF. Ubuntu CI настроен требовать
  LibreOffice; остаётся подтвердить run и приёмку на реальном PDF/DOCX.
- OCR, compare, редактор и полноценный Web API ещё не реализованы.

## Что добавлено в этапе 2

### `docforge-core`

- `extract.rs`: `extract_pdf` и `document_from_page_texts`. Сегменты сортируются
  по координатам PDFium, объединяются в строки и абзацы; простые эвристики
  распознают заголовки, списки и переносы. Добавлена оценка двухколоночного
  reading order и коротких выровненных табличных ячеек, покрытая синтетическими
  unit-тестами. Bbox измеренные и нормализованы в `0..1`; сложная вёрстка не
  гарантируется.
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
  обновлён. Тесты покрывают roundtrip, XML references/prefixes, отсутствующие и
  некорректные части, STORE/DEFLATE и переносы/табуляции. Новый CLI e2e независимо
  проверяет ZIP/XML/OPC-ссылки стандартной библиотекой Python.

### CLI

- `docforge inspect <file> [--text]` показывает сводку PDF или текст по страницам.
- `docforge convert <file.pdf> --to epub|docx [--out path] [--lang und]` создаёт
  EPUB или DOCX; расширение по умолчанию соответствует формату.
- `docforge convert <file.docx> --to pdf [--out path]` вызывает `soffice` с
  120-секундным timeout и безопасной передачей аргументов без shell; если
  LibreOffice отсутствует, выводится ясная ошибка и код 2.
- `docforge epub-check <file.epub>` вызывает `epubcheck`; отсутствующая программа
  также даёт код 2. Без EPUBCheck остаётся обязательная независимая проверка
  структуры/XML в тестах.
- `digitize`, `compare`, `edit` пока заглушки. Невалидный вход/перезапись
  исходника дают код 3; ошибки преобразования — 1; недоступный PDFium — 2.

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
- CI workflow в корне `.github/workflows/docforge.yml` запускает fmt/clippy/test
  и CLI help на Ubuntu и Windows; Python устанавливается явно, LibreOffice Writer
  — на Ubuntu для обязательного DOCX → PDF smoke test.
- [CI run 50405204012](https://github.com/Revaks/docforge/actions/runs/50405204012)
  подтверждает базовый предыдущий набор на Ubuntu и Windows: fmt, strict Clippy,
  tests и CLI `--help`. Это не проверяет текущие незакоммиченные изменения.
- В текущей среде `rustc`, `cargo` и `rustfmt` отсутствуют; новые изменения нужно
  подтвердить актуальными GitHub Actions runs перед приёмкой.

## Ограничения конвертеров

- Вход — PDF с уже имеющимся текстовым слоем; сканы сохраняются пустыми.
- Геометрия берётся из PDFium text segments; добавлены ограниченные эвристики
  двух колонок и целых страниц с повторяющимися короткими табличными ячейками.
  Смешанная вёрстка, сложный reading order, вложенные таблицы и реальные PDF пока
  не покрыты; эвристики могут ошибаться.
- Каждая входная страница превращается в отдельную XHTML-главу. Встраивание
  изображений пока не поддерживается.
- EPUB создаётся без сжатия содержимого, что допустимо для ZIP/EPUB, но может
  давать более крупный файл.
- DOCX сохраняет текст, основные типы блоков, bold/italic, простые списки и
  табличный текст. Не поддержаны картинки, отдельные footnote parts, headers/
  footers, сложная нумерация/стили, section/page-break layout и точная вёрстка.
  Reader пока игнорирует namespace URI и классифицирует теги по local name;
  custom XML entities не поддерживаются.
- DOCX блоки читаются как одна flow page с оценочными bbox, а не как фактическая
  визуальная раскладка Word. В writer пока нет изображений, сносок как отдельной
  части, колонтитулов, сложной нумерации и page/section-break layout. E2E проверяет
  XML/ZIP/OPC references, но проверка на реальном Word-документе остаётся нужна.
- В рабочем дереве не найден реальный PDF для ручной проверки. Synthetic e2e и
  CI-конверсия DOCX через LibreOffice не заменяют приёмку PDF → EPUB/DOCX на
  реальном документе. EPUBCheck может отсутствовать; тогда используется
  независимая XML/ZIP проверка, а не заявление о прохождении EPUBCheck.

## Что ещё не сделано

- **Этап 2 (остаётся открытым до приёмки):** прогнать PDF → EPUB/DOCX на реальном
  PDF, проверить DOCX на реальном входном файле в Word/LibreOffice, подтвердить
  текущий CI и запустить EPUBCheck, если он доступен. Layout heuristics остаются
  ограниченными.
- **Этап 3**: `OcrEngine`, Tesseract CLI, searchable PDF, `digitize`.
- **Этап 4**: текстовый и графический diff, JSON/HTML-отчёты, `compare`.
- **Этап 5**: API сервера, jobs, SPA и редактор.
- **Этап 6**: e2e и фактически зелёный CI на Ubuntu/Windows.

См. `docs/NEXT_STEPS.md` и `materials/IMPLEMENTATION_PLAN.md` для порядка работ.
