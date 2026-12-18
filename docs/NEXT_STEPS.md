# DocForge (Rust) — дальнейшие шаги

## Текущий ориентир

Продолжать **строго по `materials/IMPLEMENTATION_PLAN.md`**, не возвращая основной
продукт на Next.js: проект по брифу — standalone Rust (Cargo workspace, CLI +
локальный axum-сервер). `nextjs-prototype/` остаётся справочником алгоритмов и UX.

В текущей рабочей копии реализован начальный вертикальный срез этапа 2:

- `docforge inspect <file> [--text]` читает текстовый слой PDF;
- `extract_pdf` собирает страницы и абзацы в `DocumentSpec`; эвристики для
  двухколоночного чтения и простых табличных строк покрыты синтетическими тестами;
- `docforge convert <file.pdf> --to epub|docx [--out path] [--lang und]` создаёт
  EPUB 3 или DOCX из PDF;
- core API `read_docx(path, lang)` читает `word/document.xml` в `DocumentSpec`,
  `write_docx` создаёт OPC/ZIP32 пакет; roundtrip покрывает блоки, списки,
  таблицы, форматирование и переводы строк;
- `docforge convert <file.docx> --to pdf` вызывает LibreOffice `soffice` с
  ограничением ожидания 120 секунд и честной ошибкой/кодом 2, если программа
  отсутствует; `docforge epub-check <file.epub>` запускает EPUBCheck аналогично.

PDFium отдаёт текстовые сегменты, измеренные bbox и оценку font size. Эвристики
колонок требуют достаточно выраженного двухколоночного разрыва; таблица
распознаётся только при повторяющихся коротких ячейках с выровненными координатами.
Это начальные heuristics, не общий layout engine: сложные колонки, вложенные или
смешанные таблицы и reading order остаются ограничениями. Для страниц без usable
geometry сохранён fallback с примерными bbox. EPUB не содержит встроенных
изображений; каждая страница — отдельная глава. DOCX layout сворачивается в одну
страницу с оценочными bbox.

CLI e2e-тест создаёт синтетический PDF, конвертирует его в EPUB и DOCX, читает
DOCX обратно, проверяет ZIP/XML и OPC-ссылки независимым Python stdlib validator,
а также читает внешний DEFLATE DOCX. GitHub Actions готовит Python; Ubuntu job
устанавливает LibreOffice и требует успешную DOCX → PDF конвертацию с проверкой
выходного PDF, Windows проверяет optional-tool путь. Актуальный
[CI run 50408050562](https://github.com/Revaks/docforge/actions/runs/50408050562)
прошёл на Ubuntu и Windows, включая strict Clippy и все tests. EPUBCheck запускается,
если найден; иначе независимая структурная/XML-проверка остаётся обязательной.

Реального PDF/DOCX-образца в рабочем дереве нет. Поэтому synthetic/CI coverage
не заменяет приёмку на реальном PDF и фактическую проверку DOCX в Word/LibreOffice.
Этап 2 не считать принятым до проверки на реальном документе.

**Проверяй каждый срез на Rust stable.** В этой среде `rustc`, `cargo` и
`rustfmt` отсутствуют, поэтому локальные Cargo-команды недоступны. Выполняй их
через GitHub Actions либо на машине с Rust stable:

```sh
cd rust/docforge
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run --locked -p docforge-cli -- --help
```

Корневой workflow `.github/workflows/docforge.yml` запускает эти проверки на
Ubuntu и Windows; количество `#[test]`-атрибутов не является результатом.
Требуй зелёный актуальный run перед тем, как считать текущую реализацию проверенной.
Если упадут fmt/clippy/test — сначала исправь это и обнови `Cargo.lock`, затем
продолжай конвертеры.

## Порядок следующих работ

### 1. Довести этап 2 — конвертеры

1. **PDF layout:** PDFium text segments дают bbox в pt; `extract.rs` нормализует
   их в `0..1`, группирует строки/абзацы и распознаёт базовые заголовки/списки.
   Добавлены начальные эвристики двух колонок и коротких повторяющихся таблиц с
   unit-тестами. Проверить на разных реальных макетах; алгоритм не поддерживает
   произвольные/вложенные таблицы и сложное чередование колонок.
2. **DOCX → `DocumentSpec`:** `docx.rs` читает `word/document.xml` из OPC ZIP
   через `quick-xml`; поддержаны XML references, STORE/DEFLATE, paragraph styles,
   lists, bold/italic runs и табличный текст. DOCX превращается в одну flow-page
   с оценочными bbox. Metadata, images, footnotes и сложная структура пока не
   поддерживаются; namespace проверяется по local name, а не URI.
3. **`DocumentSpec` → DOCX:** writer выдаёт `word/document.xml`, styles, numbering,
   relationships и `[Content_Types].xml` в ZIP32; базовые block kinds, таблицы,
   bold/italic и `w:br`/`w:tab` представлены. Roundtrip покрыт unit-тестом;
   independent XML/ZIP/OPC relationship проверки находятся в CLI e2e. Проверить
   открытие и roundtrip на реальном DOCX в LibreOffice/Word.
4. **CLI:** PDF → EPUB/DOCX работает через `DocumentSpec`; DOCX → PDF запускает
   `soffice --headless --convert-to pdf` без shell interpolation, ограничивает
   ожидание 120 сек и возвращает код 2, если программа отсутствует. Реальная
   конвертация обязательна в Linux CI (Ubuntu устанавливает LibreOffice); Windows
   тестирует корректный успех либо честную ошибку отсутствующего инструмента.
5. **EPUB-проверка:** `epub-check` вызывает установленный EPUBCheck с timeout и
   кодом 2 при отсутствии. CLI e2e обязателен независимо: Python stdlib проверяет
   CRC ZIP, `mimetype` первой записью STORE, XML/XHTML, manifest/spine и ссылки
   навигации. EPUBCheck остаётся optional в окружениях, где не установлен.
6. **Приёмка этапа:** synthetic PDF → EPUB/DOCX → DOCX readback и независимые
   checks добавлены в CLI e2e; Ubuntu CI успешно открыл созданный DOCX через
   LibreOffice DOCX → PDF. CI run 50408050562 зелёный на Ubuntu/Windows, а Python
   stdlib validator независимо проверил ZIP/XML/OPC и EPUB-ссылки. Остаются
   реальная PDF-файл и проверка PDF → EPUB/DOCX на нём, плюс DOCX на реальном
   входном документе. До этого этап 2 не помечать завершённым; при появлении
   образца провести приёмку и обновить `docs/RUST_STATUS.md`.

Для PDF алгоритма можно читать `nextjs-prototype/src/lib/pdf-read.ts`; DOCX/EPUB
ориентиры — `docx-read.ts`, `docx-write.ts`, `epub-write.ts`. Переносить нужно
поведение, а не Next.js/PostgreSQL архитектуру.

### 2. Этап 3 — Digitize (OCR)

- Трейт `OcrEngine` и реализация `TesseractCli`: `tesseract <img> stdout --psm 3
  -l <lang> tsv` → текст + bbox; `ru` → `rus`, `en` → `eng`.
- PDF рендерить через `render_page`, изображения PNG/JPEG/TIFF/WebP читать явно
  включёнными image features. При отсутствии Tesseract — понятная ошибка и exit 2.
- Собрать `DocumentSpec`, добавить `PageSpec.image` для скан-страниц.
- Генерировать searchable PDF (изображение + невидимый текстовый слой) и DOCX;
  добавить `digitize <file|dir> --to pdf|docx`.

### 3. Этап 4 — Compare

- Текстовый diff (`similar`, Myers/Patience) и абзацная классификация
  added/removed/changed; JSON и HTML-отчёты.
- Схожесть сканов через `image`/`imageproc` (MAD/SSIM) при одинаковом размере и
  grayscale.
- CLI `compare <a> <b> [--json] [--report path] [--pages]`; тесты для identical,
  changed, added, removed и сравнения страниц.

### 4. Этап 5 — Web UI + Editor

- `axum` API: `/api/system`, `/api/state`, `/api/documents`, `/api/jobs`, uploads,
  revisions и SSE/WS прогресс; локальный доступ, токен/HttpOnly cookie по брифу.
- SPA по плану Vue 3 + Vite/TS (или обосновать изменение стека); разделы Convert,
  Digitize, Compare, Editor, Jobs.
- Редактирование текста/спанов `DocumentSpec`, сохранение ревизий и экспорт через
  те же core-конвертеры. Не плодить отдельные реализации DOCX/PDF для UI.

### 5. Этап 6 — качество

- Интеграционные тесты на синтетических PDF/DOCX/EPUB; Windows + Ubuntu в CI.
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked --
  -D warnings`, `cargo test --workspace --locked` должны проходить после каждого
  шага.
- Документировать ограничения, внешние инструменты, установку и команды CLI.

## Технические ограничения

- PDFium инициализировать один раз через общий `static Mutex<Option<Pdfium>>` из
  `ingest.rs`; не создавать новую binding на каждый вызов.
- Внешние инструменты (LibreOffice, Tesseract, Java/EPUBCheck) опциональны; при
  отсутствии — честная ошибка/код 2. Не выполнять скрытые сетевые запросы.
- `pdfium-bundled` может скачать библиотеку PDFium из GitHub; это не означает
  отправку пользовательских документов.
- Не коммитить `target/`, `node_modules/`, результаты конвертации и большие
  фикстуры. Тестовые PDF/DOCX создавать программно или генерировать во временном
  каталоге.

## Готовый промпт для продолжения

```text
Продолжи DocForge на текущей ветке. Основной проект — Rust workspace в
rust/docforge; материалы — materials/PROJECT_BRIEF.md и
materials/IMPLEMENTATION_PLAN.md. Не переключай стек на Next.js: nextjs-prototype/
используется только как справочник.

Текущие изменения: этап 2 частично сделан — `docforge inspect`, PDF text layer →
`DocumentSpec` с PDFium segment geometry, PDF → EPUB 3 и PDF → DOCX через CLI.
Core API `read_docx`/`write_docx` поддерживает начальный DOCX roundtrip. Сначала
проверь `cargo fmt/clippy/test` и исправь ошибки; локально Rust toolchain
отсутствует, поэтому ориентируйся на CI либо машине с Rust stable.

Дальше по плану: подтвердить DOCX поведение CI, добавить командный e2e и
независимую проверку ZIP/XML, улучшать DOCX coverage по реальным документам и
реализовать DOCX→PDF через LibreOffice с честным exit code 2, когда инструмент
не найден. EPUB структура/XML и optional EPUBCheck остаются проверкой. Улучшение
PDF columns/tables/reading order — отдельная задача. Не реализованные пока этапы —
OCR, compare, Web UI/editor. Документы не отправлять по сети; PDFium binding —
одна static Mutex на процесс. Обнови README/status и оставь fmt/clippy/test
зелёными.

```
