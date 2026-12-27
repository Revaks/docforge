# DocForge

**Локальное приложение для работы с документами** на Rust: конвертация
PDF ↔ DOCX / EPUB 3, оцифровка сканов (OCR → searchable PDF/DOCX), сравнение
документов и веб-редактор. Всё работает локально: сервер слушает только
`127.0.0.1`, документы не отправляются в облако.

Текущая версия: **0.1.2** (2026-12-20). История изменений — [CHANGELOG.md](CHANGELOG.md).

## Возможности

- **Конвертация**: PDF → EPUB 3 / DOCX, DOCX → `DocumentSpec` / DOCX, DOCX → PDF
  через LibreOffice, проверка EPUB (`epub-check`).
- **Оцифровка**: OCR (`tesseract`) для PDF и изображений PNG/JPEG/TIFF/BMP/WebP и
  каталогов → searchable PDF (растр + невидимый текстовый слой) и DOCX.
  Распознавание таблиц с сеткой и без видимых границ, пустых и
  объединённых ячеек, колонок и геометрии страницы. Автоматическая
  коррекция наклона перед OCR.
- **Сравнение**: попараграфный diff (`equal`/`added`/`removed`/`changed`),
  JSON- и HTML-отчёты, попиксельная схожесть страниц PDF/растров (DOCX — через
  LibreOffice).
- **Веб-интерфейс**: `docforge ui` — локальный сервер + встроенная SPA (Convert,
  Digitize, Compare, Editor, Jobs, Settings): загрузка файлов, фоновые задачи с
  прогрессом/SSE, редактирование текста и ячеек таблиц, просмотр исходной
  страницы, автосохранение, история ревизий и рукописная подпись мышью.
- **CLI**: `inspect`, `convert`, `digitize`, `compare`, `epub-check`, `ui`, `edit`.

## Установка

### Windows (x64)

Скачайте **`DocForge-0.1.2-x64.msi`** со страницы
[Releases](https://github.com/Revaks/docforge/releases) и запустите установщик.
MSI устанавливает `docforge.exe` в `C:\Program Files\DocForge`, добавляет каталог
в системный `PATH` и кладёт `README.md`. Можно также использовать портативный
`docforge-0.1.2-x86_64-pc-windows-msvc.zip`.

### Linux (x86_64)

Скачайте `docforge-0.1.2-x86_64-unknown-linux-gnu.tar.gz` из
[Releases](https://github.com/Revaks/docforge/releases), распакуйте и запустите:

```sh
tar -xzf docforge-0.1.2-x86_64-unknown-linux-gnu.tar.gz
./docforge --help
```

### Сборка из исходников

Нужен Rust stable:

```sh
cd rust/docforge
cargo build --release --locked -p docforge-cli
./target/release/docforge --help
```

## Быстрый старт

```sh
# Локальный веб-интерфейс: откройте напечатанную ссылку с #token=...
docforge ui --port 8765
docforge edit book.pdf --port 8765

# PDF → EPUB / DOCX; DOCX → PDF (LibreOffice)
docforge convert book.pdf --to epub --out book.epub --lang ru
docforge convert book.pdf --to docx --out book.docx --lang ru
docforge convert book.docx --to pdf --out book.pdf

# Оцифровка скана/PDF/каталога изображений → searchable PDF / DOCX
docforge digitize scan.pdf --to pdf --lang ru,en --dpi 200 --out scan-searchable.pdf
docforge digitize ./scans --to docx --out scans.docx

# Сравнение документов + отчёт
docforge compare old.pdf new.pdf --json --report compare.html --pages

# Сводка по PDF
docforge inspect scan.pdf --text

docforge epub-check book.epub
```

Подробное описание CLI, API и ограничений — в
[`rust/docforge/README.md`](rust/docforge/README.md).

## Внешние зависимости (опционально)

DocForge не устанавливает внешние инструменты автоматически и сообщает честную
ошибку, если их нет:

- **Tesseract OCR** (`tesseract`, языковые данные `eng`/`rus` и др.) — для
  `digitize`/OCR. Без него доступны остальные функции.
- **LibreOffice** (`soffice`) — для DOCX → PDF и рендера DOCX в compare.
- **Java + EPUBCheck** — для `epub-check` (структура EPUB в тестах проверяется и без него).
- **TTF-шрифт с кириллицей** (DejaVu Sans, Liberation Sans, Arial) — для
  searchable PDF; можно задать путь через `DOCFORGE_FONT_PATH`.
- **PDFium** — библиотека `pdfium-bundled` скачивается в пользовательский кэш
  при первом PDF-действии (нужен доступ к GitHub). Сами документы никуда не
  передаются.

## Структура репозитория

| Путь | Что внутри |
|---|---|
| `rust/docforge/` | Основной standalone Rust Cargo workspace: `docforge-core`, `docforge-cli`, `docforge-server`, встроенная SPA `web/`, тесты и CI. |
| `packaging/windows/` | WiX-исходник для сборки MSI-установщика. |
| `docs/` | `RUST_STATUS.md` (детальный статус), `NEXT_STEPS.md` (что осталось вручную проверить), `TS_PROTOTYPE_REVIEW.md`. |
| `materials/` | Исходные материалы проекта: бриф, план реализации, research, референсный `pdf2epub-ai`. |
| `nextjs-prototype/` | Справочный TS/Next.js-прототип UX/алгоритмов (не используется в сборке DocForge). |
| `reference/old-web-viewer/` | Ранний React-просмотрщик PDF (справочно). |

## Проверка и CI

```sh
cd rust/docforge
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked     # 87 тестов
cargo run --locked -p docforge-cli -- --help
```

GitHub Actions (`.github/workflows/docforge.yml`) запускает fmt, strict Clippy,
все тесты и `--help` на Ubuntu и Windows; Ubuntu дополнительно прогоняет
обязательный OCR e2e (Tesseract `eng`/`rus`) и DOCX → PDF через LibreOffice.
Релизный workflow (`.github/workflows/release.yml`) собирает Linux/Windows
бинарники и MSI-установщик и прикладывает их к GitHub Release по тегу `v*`.

## Ограничения

- Конвертация — базовый MVP: сложная вёрстка, многоколоночные макеты, вложенные
  таблицы, картинки, сноски и точная Word-вёрстка не гарантируются.
- Качество OCR зависит от скана и языковых моделей Tesseract; DOCX не встраивает
  растр страницы, только распознанный текст.
- Схожесть страниц сравнивает страницы по индексу без выравнивания; растры не
  проходят OCR при сравнении.
- Ручная проверка на реальных PDF/DOCX/сканах в Word и LibreOffice остаётся
  рекомендованной (автотесты используют синтетические документы).
