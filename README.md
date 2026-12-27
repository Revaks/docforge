# DocForge

**Локальное приложение для работы с документами** на Rust с конвертацией
PDF и DOCX, экспортом EPUB 3, оцифровкой сканов (OCR → searchable PDF/DOCX),
сравнением документов и веб-редактором. Всё работает локально: сервер слушает только
`127.0.0.1`, документы не отправляются в облако.

Текущая версия — [**0.1.4**](https://github.com/Revaks/docforge/releases/tag/v0.1.4) (2026-12-27). [История изменений](CHANGELOG.md).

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

## Что нового в 0.1.4

- Исправлено обрезание заголовков, абзацев и текста в ячейках редактора.
  Размер шрифта подбирается с учётом геометрии блока и масштаба страницы.
- Длинный текст доступен через прокрутку и расширение поля при редактировании.
- Панели инструментов и навигация по страницам остаются видимыми при прокрутке листа.
- Добавлена браузерная регрессия для компактных заголовков, длинных абзацев,
  ячеек, масштабирования и автосохранения.

## Что нового в 0.1.3

- OCR распознаёт таблицы с видимой сеткой и без неё, пустые ячейки,
  многострочный текст, объединения ячеек в таблицах с сеткой и положение колонок.
- Автоматическое выравнивание наклонённых сканов примерно до ±24° перед OCR.
  Исходник сохраняется, а исправленный угол отображается в редакторе.
- Редактор поддерживает независимое изменение ячеек, полужирное и курсивное
  форматирование, автосохранение без потери фокуса и `Ctrl+S`.
- Рукописная подпись мышью с перемещением, изменением размера, отменой штрихов
  и экспортом в PDF, DOCX и EPUB.

## Установка

Готовые сборки доступны на [странице релиза v0.1.4](https://github.com/Revaks/docforge/releases/tag/v0.1.4).

| Платформа | Скачать |
|---|---|
| Windows x64, установщик | [DocForge-0.1.4-x64.msi](https://github.com/Revaks/docforge/releases/download/v0.1.4/DocForge-0.1.4-x64.msi) |
| Windows x64, портативная версия | [docforge-0.1.4-x86_64-pc-windows-msvc.zip](https://github.com/Revaks/docforge/releases/download/v0.1.4/docforge-0.1.4-x86_64-pc-windows-msvc.zip) |
| Linux x86_64 | [docforge-0.1.4-x86_64-unknown-linux-gnu.tar.gz](https://github.com/Revaks/docforge/releases/download/v0.1.4/docforge-0.1.4-x86_64-unknown-linux-gnu.tar.gz) |

### Windows (x64)

Запустите MSI. Установщик размещает `docforge.exe` в `C:\Program Files\DocForge`,
добавляет каталог в системный `PATH` и кладёт README. Откройте новый PowerShell
и выполните `docforge --version`, затем `docforge ui`.

Для портативной версии распакуйте ZIP и запустите `.\docforge.exe ui` из
каталога с бинарником.

### Linux (x86_64)

```sh
tar -xzf docforge-0.1.4-x86_64-unknown-linux-gnu.tar.gz
install -Dm755 docforge "$HOME/.local/bin/docforge"
docforge --version
docforge ui
```

Каталог `~/.local/bin` должен входить в `PATH`. При обновлении остановите
запущенный сервер, замените бинарник приведённой командой `install` и снова
запустите `docforge ui` из прежнего рабочего каталога. Для явного выбора каталога
документов используйте `docforge ui --data-dir /путь/к/docforge-data`.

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

## Оцифровка, правки и подпись через веб-интерфейс

1. Запустите `docforge ui` и откройте ссылку из терминала.
2. В разделе «Оцифровка» загрузите PDF или изображение, укажите языки
   (`ru,en` для русско-английских документов) и разрешение. Запустите OCR.
3. После завершения задачи нажмите «Открыть документ OCR». Редактируйте текст
   и отдельные ячейки. Редактор подбирает размер шрифта, чтобы содержимое
   помещалось в блоке. При необходимости нажмите на поле для просмотра длинной
   правки. Пунктирные границы обозначают ячейки таблиц без сетки.
4. Чтобы сверить распознанный текст, переключитесь на «Исходную страницу»
   или «Выровненный скан». Для рукописной подписи нажмите «Подписать от руки»,
   нарисуйте подпись мышью, при необходимости переместите или измените её размер.
5. Сохраните изменения (`Ctrl+S`) и выберите формат экспорта.

| Экспорт | Результат |
|---|---|
| DOCX | Редактируемые текст, таблицы и подпись с сохранением геометрии OCR. |
| PDF (с правками) | Видимый исправленный текст, таблицы и подпись через LibreOffice. |
| PDF (оригинал / выровненный скан) | Исходное или выровненное изображение страницы, подпись и исправленный поисковый слой. |
| EPUB | Текст, таблицы и подпись в адаптивном макете для чтения. |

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
cargo test --workspace --locked     # 103 теста
cargo run --locked -p docforge-cli -- --help
```

GitHub Actions (`.github/workflows/docforge.yml`) запускает fmt, strict Clippy,
все тесты и `--help` на Ubuntu и Windows; Ubuntu дополнительно прогоняет
обязательный OCR e2e (Tesseract `eng`/`rus`) и DOCX → PDF через LibreOffice.
Релизный workflow (`.github/workflows/release.yml`) собирает Linux/Windows
бинарники и MSI-установщик и прикладывает их к GitHub Release по тегу `v*`.

## Ограничения

- Качество OCR зависит от скана и языковых моделей Tesseract. Автовыравнивание
  исправляет наклон в плоскости примерно до ±24° при достаточной уверенности.
- Таблицы с неявными объединениями, нерегулярной структурой и слабым контрастом
  требуют ручной проверки. Геометрия DOCX восстанавливается приближённо.
- DOCX → PDF с видимыми правками требует LibreOffice. Поисковый PDF сохраняет
  изображение страницы и исправленный невидимый текстовый слой.
- Рукописная подпись представляет собой графическое изображение росчерка.
- Сравнение изображений производится по соответствующим индексам страниц.
