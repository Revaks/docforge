# DocForge (Rust) — дальнейшие шаги

## Текущий ориентир

Продолжать строго по `materials/IMPLEMENTATION_PLAN.md`. Продукт остаётся
standalone Rust Cargo workspace (CLI и локальный `axum`-сервер); не переносить
реализацию на Next.js, PostgreSQL, LLM или скрытые сетевые вызовы.
`nextjs-prototype/` — только справочник поведения/UX.

## Состояние

- Этап 2 смержен в `main` (PR #1, merge commit `4b1c318`). Есть PDF text layer →
  `DocumentSpec` → EPUB/DOCX, DOCX reader/writer, `inspect`, DOCX → PDF через
  LibreOffice и `epub-check`. Приёмку на реальных PDF/DOCX ещё провести; сложная
  вёрстка и DOCX roundtrip остаются ограничениями.
- Этап 3 — рабочая реализация OCR: `OcrEngine`, `TesseractCli`, языковой mapping,
  TSV word parsing и bbox `0..1`, группировка в строки/абзацы, PDF/image/directory
  input, sidecar PNG без перезаписи исходников, searchable PDF с TTF и DOCX через
  существующий writer. CLI: `docforge digitize <file|dir> --to pdf|docx
  [--out] [--lang] [--dpi 200]`.
- Этап 3 прошёл `cargo fmt`, strict Clippy, весь workspace test suite и CLI `--help`
  на Ubuntu/Windows; Linux OCR e2e обязателен и прошёл. [CI run 50468629782](https://github.com/Revaks/docforge/actions/runs/50468629782).
  Ручная приёмка на реальных сканах/PDF и DOCX остаётся открытой.
- Этапы 4–6: `compare`, полноценный API/jobs/SPA/editor и интеграционная приёмка.

## Ближайшие действия

1. Провести ручную проверку OCR на реальном скане/PDF и открыть созданный DOCX в
   Word или LibreOffice. В репозитории нет реальных входных образцов; synthetic e2e
   подтверждает интеграцию, но не точность распознавания/layout и interoperability.
2. Дополнить приёмку этапа 2 реальными PDF/DOCX в Word/LibreOffice; сохранить
   известные ограничения layout и DOCX roundtrip.
3. Затем продолжить этап 4: текстовое и графическое сравнение, JSON/HTML отчёты
   и CLI `compare`.

## Технические ограничения и установки

- Вызов OCR только через установленный `tesseract`; нет автоустановки и сетевой
  загрузки traineddata. BCP-47 `ru,en` преобразуется в `rus+eng`; языки моделей
  должны быть заранее установлены. При отсутствии бинарника/traineddata CLI
  возвращает code 2, неподдержанный тег объясняется отдельно.
- Для searchable PDF используется встроенный TTF-шрифт. Ищутся системные
  DejaVu/Liberation/Arial; можно задать `DOCFORGE_FONT_PATH`. При отсутствии
  подходящего шрифта — понятная ошибка и code 2. PDF содержит растр и невидимый
  текстовый слой; TTF встраивается в выходной файл.
- Поддержанные растры: PNG/JPEG/TIFF/BMP/WebP. PDF рендерится существующим
  PDFium `render_page`; `--dpi` default 200 (1–1200). Каталог обрабатывает
  поддержанные непосредственные файлы в сортировке по имени. Сгенерированные PNG
  пишутся в новую `<output-stem>.assets[-N]` папку, источники не перезаписываются.
- `PageSpec.image` указывает на эти PNG. Текущий `write_docx` сохраняет OCR-текст,
  но не встраивает растровую страницу.
- Сохранять единственный `static Mutex<Option<Pdfium>>` в `ingest.rs`; не вызывать
  PDFium bind на каждый запрос. Сохранять `#![forbid(unsafe_code)]`.
- Не добавлять `target/`, большие тестовые данные или результаты конвертации в
  Git. Использовать синтетические input fixtures и временные директории.

## Команды Rust stable

```sh
cd rust/docforge
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run --locked -p docforge-cli -- --help
cargo run --locked -p docforge-cli -- digitize scan.pdf --to pdf --lang ru,en
```

В этой sandbox-копии нет `cargo`, `rustc` и `rustfmt`, поэтому локальные Rust-команды
невозможны. Текущие проверки прошли в [CI run 50468629782](https://github.com/Revaks/docforge/actions/runs/50468629782)
на Ubuntu и Windows. Весь код и CI остаются в `rust/docforge` и
`.github/workflows/docforge.yml`.
