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
- Проверки этапа 3 в CI ещё не подтверждены. Не заявлять готовность до зелёного
  `cargo fmt`, strict Clippy и полного набора тестов на Ubuntu и Windows.
- Этапы 4–6: `compare`, полноценный API/jobs/SPA/editor и интеграционная приёмка.

## Ближайшие действия

1. Проверить текущую ветку на CI: `cargo fmt --all --check`,
   `cargo clippy --workspace --all-targets --locked -- -D warnings`,
   `cargo test --workspace --locked`, CLI `--help`. Исправить ошибки, обновить
   `Cargo.lock` и повторить CI до успеха на обеих ОС.
2. Убедиться, что Ubuntu OCR e2e требует успешный путь: synthetic PDF →
   `render_page` → Tesseract `rus+eng` TSV → searchable PDF → извлечение через
   PDFium, плюс OCR DOCX readback. Windows не должен требовать установленный
   Tesseract; локальный тест пропускается, если нет runtime или `eng`/`rus` data.
3. Провести отдельную ручную проверку на реальном скане/PDF и реальных DOCX.
   Синтетические тесты не доказывают точность OCR/layout и interoperability.
4. После стабилизации продолжить этап 4: текстовое и графическое сравнение,
   JSON/HTML отчёты и CLI `compare`.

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

В этой sandbox-копии на момент реализации нет `cargo`, `rustc` и `rustfmt`;
локальные Rust-команды невозможны, поэтому проверять изменения CI и не отмечать
проверки прошедшими до результата актуального workflow. Весь код и CI остаются в
`rust/docforge` и `.github/workflows/docforge.yml`.
