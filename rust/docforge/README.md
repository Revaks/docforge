# DocForge (Rust workspace)

Standalone Cargo workspace DocForge **0.3.0**. Материалы и
полный план — в `../../materials/` (`PROJECT_BRIEF.md`, `IMPLEMENTATION_PLAN.md`).
Скрытых сетевых вызовов для обработки пользовательских документов нет.

## Установка

Готовые сборки публикуются в [GitHub Releases](https://github.com/Revaks/docforge/releases):
Windows x64 MSI (`DocForge-0.3.0-x64.msi`), portable Windows ZIP и Linux
x86_64 tar.gz. MSI устанавливает настольное приложение `DocForge.exe` с
собственным окном WebView2, CLI в `Program Files\DocForge\bin`, ярлыки в меню
«Пуск» и на рабочем столе и добавляет каталог CLI в системный `PATH`.
Tesseract с языковыми моделями, PDFium, шрифт, LibreOffice, Java и EPUBCheck
входят в состав установщика; он работает офлайн. На Linux после распаковки
архива установите бинарник командой
`install -Dm755 docforge "$HOME/.local/bin/docforge"`.
Если `~/.local/bin` находится в `PATH`, запуск доступен через `docforge ui`.

Сборка из исходников:

```sh
cargo build --release --locked -p docforge-cli
./target/release/docforge --help
```

## Экспериментальный локальный PaddleOCR 3.x

Tesseract используется по умолчанию. Дополнительный адаптер принимает уже
установленную локальную среду Python с PaddleOCR 3.x и каталоги моделей,
которые явно указывает пользователь. DocForge не устанавливает эти зависимости.
Отключены дополнительные модели ориентации и выравнивания PaddleOCR. Языки
определяются выбранной моделью распознавания; оценка уверенности и координаты
PaddleOCR относятся к распознанным строкам, а Tesseract — к словам.

Пример настройки на Linux перед запуском CLI или веб-сервера:

```sh
export DOCFORGE_OCR_ENGINE=paddleocr
export DOCFORGE_PADDLE_PYTHON=/path/to/venv/bin/python
export DOCFORGE_PADDLE_DETECT_DIR=/path/to/detection-model
export DOCFORGE_PADDLE_RECOGNIZE_DIR=/path/to/recognition-model
export DOCFORGE_PADDLE_DETECT_MODEL=PP-OCRv5_mobile_det
export DOCFORGE_PADDLE_RECOGNIZE_MODEL=PP-OCRv5_mobile_rec
docforge ui
```

Имена моделей должны соответствовать локальным файлам и нужным языкам. Для
возврата к Tesseract установите `DOCFORGE_OCR_ENGINE=tesseract`. Спецификация
параметров и результатов: [документация PaddleOCR 3.x](https://www.paddleocr.ai/v3.6.0/en/version3.x/pipeline_usage/OCR.html).
Адаптер покрыт тестом декодирования результатов, а приёмка с реальными весами и
сравнение точности моделей остаются открытыми.

## Состав

- `crates/docforge-core` — `DocumentSpec`, PDF-ingest через PDFium, извлечение
  текста и bbox, DOCX reader/writer, EPUB writer, `OcrEngine`/`TesseractCli` и
  модуль `compare` с попараграфным diff, MAD-схожестью изображений и HTML/JSON
  отчётами. OCR поддерживает PDF и растры PNG/JPEG/TIFF/BMP/WebP; изображения
  сохраняются в `.assets` без перезаписи исходников. Перед OCR выполняется
  коррекция наклона, распознаются таблицы с сеткой и без неё. `write_searchable_pdf`
  встраивает растровые страницы и невидимый Unicode-текст.
- `crates/docforge-cli` — `inspect`, `convert`, `digitize`, `compare`,
  `epub-check`, `ui` и `edit`. Внешние программы запускаются явно, аргументы не
  передаются через shell.
- `crates/docforge-server` — локальный `axum`-сервер с API, SSE-задачами,
  файловым хранилищем и встроенной build-free SPA/editor.
- `../../.github/workflows/docforge.yml` — fmt, строгий Clippy, tests и CLI help
  на Ubuntu и Windows. Ubuntu CI устанавливает Tesseract с `eng`/`rus`, DejaVu
  Sans и LibreOffice и требует OCR/DOCX smoke tests.

## CLI

```sh
# Сводка и текстовый слой PDF
docforge inspect scan.pdf --text

# PDF → EPUB/DOCX; DOCX → PDF через LibreOffice
docforge convert book.pdf --to epub --out book.epub --lang ru
docforge convert book.pdf --to docx --out book.docx --lang ru
docforge convert book.docx --to pdf --out book.pdf

# Скан/PDF/одно изображение или каталог изображений → searchable PDF/DOCX
docforge digitize scan.pdf --to pdf --lang ru,en --dpi 200 --out scan-searchable.pdf
docforge digitize page.webp --to docx --lang pl --out page.docx
docforge digitize ./scans --to pdf --out scans.pdf

# Попараграфный diff; JSON в stdout и самодостаточный HTML-отчёт
docforge compare old.pdf new.pdf --json --report reports/compare.html
# Текст DOCX плюс схожесть соответствующих страниц через LibreOffice/PDFium
docforge compare old.docx new.docx --pages
# Изображения принимаются только в режиме сравнения страниц
docforge compare scan-a.png scan-b.png --pages --json

# Локальный веб-интерфейс и редактор файла
docforge ui --port 8765 --data-dir ./docforge-data
docforge edit book.pdf --port 8765 --data-dir ./docforge-data

docforge epub-check book.epub
```

`digitize` принимает один PDF или PNG/JPEG/TIFF/BMP/WebP файл. Каталог
обрабатывается как нерекурсивный набор поддержанных растров, отсортированный
по имени; остальные файлы игнорируются. `--lang` по умолчанию равен `ru,en`.
Для каждой страницы создаётся PNG-копия в уникальной папке
`<output-stem>.assets[-N]`, рядом с результатом. Папка не
перезаписывает уже существующие файлы и исходники. `PageSpec.image` ссылается на
эти PNG с учётом автоматической коррекции наклона. PDF рендерится через
существующий PDFium `render_page`; DPI по умолчанию
200, разрешены значения 1–1200. Языки BCP-47, например `ru,en` или `pl`,
маппятся в идентификаторы Tesseract (`rus+eng`, `pol` и т. д.). Неизвестный тег
отклоняется с объяснением; неизвестный язык не подставляется молча.

Для `digitize --to pdf` нужен TTF-шрифт с кириллицей. Сначала используется
встроенный DejaVu Sans, затем DejaVu Sans/Liberation Sans/Arial/Segoe UI в
обычных системных путях; можно задать точный путь переменной `DOCFORGE_FONT_PATH`.
Если Tesseract/его обучающие данные или подходящий шрифт отсутствуют, CLI
сообщает причину и возвращает код 2.
`--to docx` использует `write_docx` и сохраняет редактируемые распознанные
блоки, нативные таблицы и приблизительную геометрию страницы.

### `compare`

`docforge compare <a> <b> [--json] [--report <path>] [--pages]` сравнивает
`.pdf` (текстовый слой) и `.docx` по непустым блокам в порядке страниц. Внутри
абзаца пробелы/переводы строк сводятся к одному пробелу; регистр и пунктуация
остаются значимыми для exact match. Diff использует bounded Myers с пределом
512 операций редактирования; при большем расстоянии сохраняются точный общий
префикс/суффикс, а середина обрабатывается как один edit hunk. Парные удаление и
добавление становятся `changed`, если Unicode-aware multiset Dice similarity
(токены из букв/цифр с lower-case) не меньше `0.5`; иначе остаются `removed` и
`added`. В `DiffEntry.similarity` хранится доля `0..1` для `equal`/`changed`.

`DiffSummary.similarity_percent` округляется до 0.1% и считается как
`(equal + сумма similarity для changed) / max(total_before, total_after) * 100`;
добавленные/удалённые абзацы дают нулевой вклад. Если хотя бы одна сторона
не содержит извлекаемого текста, `similarity_percent` равен `null`, а массив
текстовых изменений пуст. Для сканов можно использовать `--pages` и выполнить
OCR перед последующим сравнением текста. OCR автоматически не запускается.

`--json` печатает только JSON в stdout со схемой:

```json
{
  "a": "old.pdf",
  "b": "new.pdf",
  "diff": { "entries": [], "summary": {} },
  "pages": [{ "page": 1, "similarity": 99.3 }],
  "page_counts": { "a": 1, "b": 2 }
}
```

`page_counts` присутствует только при `--pages`; `pages` — `null` без флага и
массив с общей страницей при его наличии. Индексы в JSON/HTML — 1-based;
`PageSimilarity.similarity` — процент `0.0..100.0`, округлённый до одного знака.
PDF-страницы рендерятся существующим PDFium при ширине 1100 px; входные PNG,
JPEG, TIFF, BMP и WebP декодируются локально. У непосредственных изображений
текстовая часть diff пустая: OCR автоматически не запускается. Изображения
переводятся в серый, сохраняют пропорции при вписывании в белый холст 160×160,
затем сравниваются по
`1 - MAD/255`. Страницы сравниваются по индексу без выравнивания; хвостовые
страницы сверх общего количества отражаются в `page_counts` и HTML сводке.

Для `.docx --pages` CLI явно конвертирует обе стороны через `soffice` с таймаутом
120 секунд и затем рендерит PDF через PDFium. Без LibreOffice возвращается exit
code 2; сам diff DOCX без `--pages` LibreOffice не требует. `--report` создаёт
каталоги родителя и пишет самодостаточный HTML без внешних ресурсов, с
экранированием текста файлов/абзацев; путь отчёта не может совпадать с входным
файлом. Успешный diff всегда имеет exit code 0, даже когда документы различаются.

### Exit-коды

- `0` — успех;
- `1` — ошибка чтения, запуска/конвертации или записи;
- `2` — отсутствует внешний инструмент, OCR traineddata или нужный шрифт;
- `3` — невалидный/неподдерживаемый вход, язык или DPI.

В полном Windows MSI Tesseract, PDFium, LibreOffice, Java, EPUBCheck, шрифт и
фиксированный WebView2 уже встроены и подхватываются автоматически. В
CLI-архивах и Linux-сборке для `convert <file.docx> --to pdf` нужна `soffice`
(LibreOffice), для `epub-check` — Java + `epubcheck`, для OCR — Tesseract с
нужными traineddata. Их можно указать через `DOCFORGE_TESSERACT`,
`DOCFORGE_TESSDATA_DIR`, `DOCFORGE_SOFFICE`, `DOCFORGE_JAVA`,
`DOCFORGE_EPUBCHECK_JAR`, `DOCFORGE_FONT_PATH` и `PDFIUM_LIB_PATH`; иначе они
ищутся в `PATH`. Подробный перечень — в корневом README.

## Работа с документами и ограничения

- `extract_pdf` преобразует PDF с текстовым слоем в `DocumentSpec`. PDFium text
  segments дают bbox/font size; эвристики собирают строки и абзацы, распознают
  простые заголовки/списки, двухколоночный reading order и короткие выровненные
  табличные строки. Это не универсальный layout engine; сложные смешанные
  колонки/таблицы и реальные макеты требуют ручной проверки.
- `read_docx(path, lang)` читает основной `word/document.xml` из ZIP/OPC
  (STORE/DEFLATE), тексты, некоторые стили, списки, bold/italic и таблицы.
  `write_docx` создаёт OPC/ZIP32 пакет. DOCX сворачивается в одну flow-page с
  оценочными bbox; writer поддерживает изображения рукописных подписей,
  нативные OCR-таблицы и позиционирование распознанных блоков.
  Отдельные footnote parts, колонтитулы, сложная нумерация и точная вёрстка
  произвольных DOCX пока ограничены.
- OCR TSV обрабатывается на уровне слов; bbox нормализуется в `0..1`, далее
  группируется по строкам/абзацам. Для таблиц с видимой прямоугольной сеткой
  анализируются горизонтальные и вертикальные линии, восстанавливаются пустые
  ячейки, размеры строк/столбцов и объединения; после удаления найденных линий
  выполняется дополнительный OCR-проход. Для таблиц без видимых границ
  анализируются повторяющееся выравнивание строк, пробелы между колонками,
  короткие поля и компактные многострочные ячейки. Восстанавливаются пустые
  ячейки, размеры строк и положение содержимого. DOCX и EPUB сохраняют
  бесконтурный вид, редактор показывает вспомогательные пунктирные границы.
  Нерегулярные таблицы и неоднозначные объединения без сетки требуют проверки.
- Перед OCR автоматически оценивается и исправляется наклон скана примерно
  до ±24°. Поворот применяется при достаточной уверенности, с сохранением
  исходного размера страницы, если её содержимое помещается после поворота.
  При необходимости добавляются белые поля, чтобы не обрезать содержимое.
  Исходный файл сохраняется; `deskew_angle_deg` в `PageSpec` содержит угол
  применённого поворота. Коррекция перспективы и поворотов на 90° не входит
  в этот алгоритм.
- Searchable PDF использует изображения страниц и невидимый текстовый слой.
  TTF встраивается целиком; качество, компактность и лицензия выбранного
  системного шрифта зависят от среды.

## Локальный веб-интерфейс

`docforge ui` запускает встроенную статическую SPA и API только на
`127.0.0.1`; сетевого bind на внешние интерфейсы нет. Откройте напечатанную
локальную ссылку с access-token во фрагменте URL для входа. CLI `edit <file>`
импортирует поддерживаемый PDF, DOCX или растр в рабочее хранилище и запускает
редактор конкретного документа. `--port` и `--data-dir` доступны обеим командам;
каталог также задаётся через `DOCFORGE_DATA_DIR`, язык по умолчанию —
`DOCFORGE_LANG`. Для upload через API и импорта `docforge edit` заголовок
`DocumentSpec` строится по stem исходного имени файла, а не по внутреннему
`source.<ext>`; поэтому редактор, селекторы, OCR-выходы, экспорты и comparison
reports получают осмысленные имена. Polling/SSE обновляют только изменившиеся
фрагменты текущей страницы, не заменяя SPA и не сбрасывая поля/выбранный файл.

API сессии обменивает ссылочный token на HttpOnly/SameSite cookie; остальные
API-маршруты требуют cookie или локальный auth header. Для cookie-authenticated
запросов, меняющих данные, сервер также проверяет Origin. Документы, настройки,
история ревизий, задачи и результаты сохраняются JSON/файлами в каталоге данных.
По умолчанию это `%LOCALAPPDATA%\DocForge` в Windows, `$XDG_DATA_HOME/DocForge`
или `~/.local/share/DocForge` в Unix; `--data-dir` и `DOCFORGE_DATA_DIR` имеют
приоритет. Upload ограничен 64 MiB.
Задачи конвертации, OCR и сравнения выполняются в фоне; их состояние доступно
через API, SSE и страницу Jobs. Editor сохраняет текстовые правки, изменения
ячеек, полужирное/курсивное форматирование и подписи с ревизиями. Для работы
на скане откройте «Исходную страницу», а затем «Подписать от руки». Рисуйте
мышью на листе; подпись можно переместить, изменить размер, убрать последний
штрих или удалить. Повторное нажатие кнопки подписи возвращает обычный режим.
Tab переключает редактируемые поля, Ctrl+S сохраняет изменения. Автосохранение
сохраняет фокус в редактируемом поле. Шрифт текста и ячеек автоматически
подбирается по фактическим размерам поля. При переполнении поле прокручивается
и расширяется при фокусе. На широком экране панели редактора остаются видимыми
при прокрутке листа.

DOCX и EPUB содержат редактируемый текст, таблицы и подписи. «PDF (с правками)»
создаёт PDF через LibreOffice. «PDF (оригинал)» для PDF и растров сохраняет
изображение страниц и положение подписи, а исправленный OCR-текст используется
в поисковом слое. Для автоматически выровненных страниц доступны просмотр
«Выровненный скан» с указанием угла и экспорт «PDF (выровненный скан)».
Подпись представляет собой графическое изображение росчерка.
Сравнение страниц для DOCX также требует LibreOffice. OCR/searchable PDF требуют Tesseract, traineddata и
подходящий TTF-шрифт. Недостающие optional-инструменты сообщаются в состоянии
системы и ошибке задачи, автоматически они не устанавливаются.

SPA встроена через `include_str!`, поэтому сборка Node/npm не нужна. Для
проверки HTTP-приёмки используйте workspace tests и CI. Регрессионный
сценарий отображения текста в редакторе запускается отдельно при наличии
Node.js, Playwright и Chromium:

```sh
cargo build --locked -p docforge-cli
node crates/docforge-server/web/tests/editor-layout.cjs ./target/debug/docforge
```

Сценарий проверяет плотные текстовые блоки, масштабирование, прокрутку листа,
табличные ячейки, подсветку неуверенных слов OCR, просмотр оригинала рядом с
текстом, переход от слова к полю и автосохранение. Для установленного Chromium можно указать
`DOCFORGE_CHROMIUM_PATH`. Ручная проверка реальных документов также полезна.

## Проверка

```sh
cd rust/docforge
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run --locked -p docforge-cli -- --help
cargo run --locked -p docforge-cli -- digitize scan.pdf --to pdf --lang ru,en
```

OCR e2e пропускается локально, если Tesseract или `eng`/`rus` traineddata не
установлены. Ubuntu CI задаёт `DOCFORGE_REQUIRE_TESSERACT=1`, устанавливает
обе модели и требует прохода синтетического PDF → render → OCR → searchable PDF
→ PDFium text extraction и DOCX readback. Защищённый server HTTP e2e при тех же
условиях создаёт digitize job для наклонённой страницы с обычной и
бесконтурной таблицами, проверяет коррекцию угла, исходный файл, структуру
ячеек, searchable PDF, DOCX и EPUB; на Windows он пропускается без Tesseract/eng/font. HTTP acceptance также
проверяет local-file import для editor, скачивание compare JSON/HTML отчётов и
имена файлов, сформированные из title. Windows не устанавливает OCR runtime;
проверка компиляции и оставшиеся тесты выполняются там без этого внешнего
инструмента. Python stdlib используется для независимой проверки DOCX/EPUB
ZIP/XML/OPC в CLI e2e.

Нужен Rust stable. При PDF-операциях/тестах `pdfium-bundled` может загрузить
библиотеку PDFium в пользовательский кэш; содержимое документов по сети не
передаётся. Подробный статус и дальнейшие шаги: `../../docs/RUST_STATUS.md` и
`../../docs/NEXT_STEPS.md`.
