# DocForge (Rust workspace)

Standalone Cargo workspace для проекта DocForge (рабочее название). Материалы и
полный план — в `../../materials/` (`PROJECT_BRIEF.md`, `IMPLEMENTATION_PLAN.md`).

## Состав

- `crates/docforge-core` — единая модель документа (`DocumentSpec`, `PageSpec`,
  `Block`, `BBox`, `Span`, `ImageRef`, `Meta`), PDF-ingest через PDFium и базовые
  конвертеры. `extract_pdf` превращает текстовый слой PDF в `DocumentSpec`;
  `write_epub` создаёт EPUB 3 с `mimetype` (STORE), OPF, навигацией, XHTML-главами
  и CSS. Для EPUB используется небольшой внутренний ZIP32 STORE writer, внешние
  crate-зависимости не добавлены.
- `crates/docforge-cli` — CLI `docforge`: `inspect <file> [--text]` читает текстовый
  слой PDF; `convert <file> --to epub [--out] [--lang]` создаёт EPUB. `convert
  --to docx|pdf`, `digitize`, `compare`, `edit` и `epub-check` пока остаются
  честными заглушками.
- `crates/docforge-server` — локальный `axum`-сервер на `127.0.0.1:8765`:
  `GET /` — HTML-заглушка, `GET /health` — JSON статуса.
- `../../.github/workflows/docforge.yml` — корневой GitHub Actions workflow:
  fmt, clippy (`-D warnings`), test и CLI help на ubuntu-latest и windows-latest.

### Ограничения текущего PDF → EPUB

- Работает с PDF, в котором уже есть текстовый слой; сканы без текста остаются
  пустыми — для них потребуется этап OCR.
- PDFium text segments дают измеренные bbox и font size; `extract_pdf` объединяет
  их в строки и абзацы, распознаёт простые заголовки и списки. Сложные колонки,
  таблицы и чтение порядка ещё требуют улучшения; при отсутствии сегментов
  остаётся текстовый fallback с примерными bbox.
- Каждая страница становится отдельной XHTML-главой. Изображения пока не встраиваются.

## Проверка

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run --locked -p docforge-cli -- --help
cargo run --locked -p docforge-cli -- inspect book.pdf --text
cargo run --locked -p docforge-cli -- convert book.pdf --to epub --out book.epub
```

Нужен Rust stable. При первом запуске PDF-операций/тестов `pdfium-bundled` скачивает
`libpdfium` в кэш (`~/.cache/pdfium-bundled/`), поэтому нужен доступ к GitHub;
документы пользователя никуда не передаются.

Подробный статус и последующие шаги — `../../docs/RUST_STATUS.md` и
`../../docs/NEXT_STEPS.md`.
