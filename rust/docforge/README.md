# DocForge (Rust workspace)

Standalone Cargo workspace для проекта DocForge (рабочее название). Материалы и
полный план — в `../../materials/` (`PROJECT_BRIEF.md`, `IMPLEMENTATION_PLAN.md`).

## Состав

- `crates/docforge-core` — единая модель документа (`DocumentSpec`, `PageSpec`,
  `Block`, `BBox`, `Span`, `ImageRef`, `Meta`), PDF-ingest через PDFium, DOCX
  reader/writer и EPUB writer. `extract_pdf` превращает текстовый слой PDF в
  `DocumentSpec`; `write_epub` создаёт EPUB 3 с `mimetype` (STORE), OPF,
  навигацией, XHTML-главами и CSS; `write_docx` создаёт OPC/ZIP32 DOCX, а
  `read_docx` загружает WordprocessingML обратно в общую модель.
- `crates/docforge-cli` — CLI `docforge`: `inspect <file> [--text]` читает текстовый
  слой PDF; `convert <file.pdf> --to epub|docx [--out] [--lang]` создаёт EPUB или
  DOCX из PDF; `convert <file.docx> --to pdf [--out]` вызывает LibreOffice
  (`soffice`); `epub-check <file.epub>` запускает внешний EPUBCheck. Отсутствие
  этих внешних программ объясняется явно с кодом 2. `digitize`, `compare` и
  `edit` пока остаются честными заглушками.
- `crates/docforge-server` — локальный `axum`-сервер на `127.0.0.1:8765`:
  `GET /` — HTML-заглушка, `GET /health` — JSON статуса.
- `../../.github/workflows/docforge.yml` — корневой GitHub Actions workflow:
  fmt, clippy (`-D warnings`), test и CLI help на ubuntu-latest и windows-latest.

### Ограничения текущих конвертеров

- Работает с PDF, в котором уже есть текстовый слой; сканы без текста остаются
  пустыми — для них потребуется этап OCR.
- PDFium text segments дают измеренные bbox и font size; `extract_pdf` объединяет
  их в строки и абзацы, распознаёт простые заголовки/списки, двухколоночный reading
  order и целые простые таблицы из коротких выровненных ячеек. Эти эвристики
  ограничены и не заменяют layout engine; смешанные колонки, сложные/вложенные
  таблицы и реальные макеты требуют отдельной проверки. Без пригодных сегментов
  остаётся текстовый fallback с примерными bbox.
- Каждая страница становится отдельной XHTML-главой. Изображения пока не встраиваются.

### DOCX

- `read_docx(path, lang)` читает основной `word/document.xml` из ZIP/OPC, включая
  текст, title/heading/quote/caption/footnote styles, списки, bold/italic runs и
  табличный текст. Чтение поддерживает ZIP STORE и DEFLATE; `write_docx` сохраняет
  простые переносы строк и табуляции как WordprocessingML break/tab elements.
- `write_docx` сохраняет базовые типы блоков, bold/italic, список и таблицу в
  самодостаточный OPC/ZIP32 пакет. Картинки, сноски как отдельные части,
  колонтитулы, сложные стили/нумерация и точная вёрстка пока не поддерживаются.
- DOCX преобразуется в одну потоковую страницу `DocumentSpec`; для неё создаются
  последовательные оценочные bbox, поскольку DOCX хранит reflowable layout, а не
  измеренные координаты текста. Это отдельно от измеренных PDF bbox; fallback
  оценки PDF используются только для страниц без пригодной сегментной геометрии.

## Проверка

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run --locked -p docforge-cli -- --help
cargo run --locked -p docforge-cli -- inspect book.pdf --text
cargo run --locked -p docforge-cli -- convert book.pdf --to epub --out book.epub
cargo run --locked -p docforge-cli -- convert book.pdf --to docx --out book.docx
cargo run --locked -p docforge-cli -- convert book.docx --to pdf --out book.pdf
cargo run --locked -p docforge-cli -- epub-check book.epub
```

Для последних двух команд `soffice` (LibreOffice) и `epubcheck` должны быть в
`PATH`; оба внешних процесса ограничены таймаутом. Проверки CLI e2e используют
Python 3 stdlib для независимой проверки ZIP/XML. GitHub Actions устанавливает
Python явно и запускает DOCX → PDF через LibreOffice на Ubuntu; EPUBCheck
остаётся optional, если он не установлен.

Нужен Rust stable. При первом запуске PDF-операций/тестов `pdfium-bundled` скачивает
`libpdfium` в кэш (`~/.cache/pdfium-bundled/`), поэтому нужен доступ к GitHub;
документы пользователя никуда не передаются.

Подробный статус и последующие шаги — `../../docs/RUST_STATUS.md` и
`../../docs/NEXT_STEPS.md`.
