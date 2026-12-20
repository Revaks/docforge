# Changelog

## [0.1.0] — 2026-12-20

Первый публичный релиз DocForge — локального standalone-приложения на Rust для
работы с документами (CLI + локальный веб-интерфейс).

### Добавлено

- **Ядро (`docforge-core`)**: единая модель `DocumentSpec` (страницы, блоки,
  нормализованные bbox, стабильные id), чтение PDF через PDFium (текст, геометрия,
  рендер страниц), извлечение абзацев/заголовков/списков с эвристиками колонок и
  простых таблиц.
- **Конвертация**: PDF → EPUB 3 и DOCX, DOCX → `DocumentSpec`/DOCX (OPC/ZIP32),
  DOCX → PDF через LibreOffice (`soffice`), `epub-check` через EPUBCheck.
- **Оцифровка (OCR)**: `OcrEngine` + `TesseractCli`, BCP-47 языки (`ru,en` и др.),
  OCR PDF и растров (PNG/JPEG/TIFF/BMP/WebP, каталоги), searchable PDF с
  невидимым текстовым слоем и встраиваемым TTF, экспорт OCR в DOCX.
- **Сравнение**: попараграфный diff (`equal`/`added`/`removed`/`changed`,
  similarity), JSON и самодостаточный HTML-отчёт, попиксельная схожесть страниц
  (PDF/растры, DOCX через LibreOffice).
- **Веб-интерфейс**: локальный `axum`-сервер (`docforge ui`, `docforge edit`),
  встроенная SPA без Node-сборки (Convert, Digitize, Compare, Editor, Jobs,
  Settings), вход по токену → HttpOnly cookie, фоновые задачи с прогрессом/SSE,
  отмена, редактор абзацев с автосохранением, ревизиями/восстановлением и
  экспортом DOCX/PDF/EPUB.
- **CLI**: `docforge inspect|convert|digitize|compare|epub-check|ui|edit`.
- **Тесты и CI**: 87 тестов (unit, CLI/HTTP acceptance, синтетические PDF/DOCX/
  EPUB, OCR e2e), GitHub Actions на Ubuntu и Windows (fmt, strict Clippy,
  `cargo test --locked`, `--help`), релизный workflow с Linux/Windows сборками
  и MSI-установщиком.
- **Упаковка**: `packaging/windows/docforge.wxs` (WiX), MSI ставит `docforge.exe`
  в `Program Files\DocForge` и добавляет каталог в системный `PATH`.

### Исправлено

- Заголовки документов формируются из исходного имени файла (upload, `docforge
  edit`, digitize), а не из внутреннего `source.<ext>`; экспорты и отчёты
  сравнения получают осмысленные имена.
- Polling/SSE в SPA больше не перерисовывает страницу целиком: выбранный файл,
  значения полей и формы сохраняются; обновляются только изменившиеся области.

### Известные ограничения

- Конвертация PDF/DOCX — базовый MVP: сложная вёрстка, многоколоночные макеты,
  таблицы, картинки, сноски/колонтитулы и точная Word-вёрстка не гарантируются.
- OCR зависит от установленного Tesseract и его языковых данных; качество на
  сложных/рукописных сканах не гарантируется. Для searchable PDF нужен системный
  TTF-шрифт с кириллицей (DejaVu/Liberation/Arial или `DOCFORGE_FONT_PATH`).
- DOCX → PDF и рендер страниц DOCX требуют установленного LibreOffice;
  `epub-check` требует Java/EPUBCheck.
- Схожесть страниц сравнивает страницы строго по индексу (без выравнивания);
  растры не проходят OCR при сравнении.
- При первом обращении к PDF `pdfium-bundled` скачивает `libpdfium` в кэш
  пользователя — нужен доступ к GitHub; документы пользователя никуда не
  передаются.
