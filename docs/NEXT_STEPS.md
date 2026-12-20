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
- Этап 3 смержен в `main` (PR #3, merge commit `96fd1b3`). OCR и `digitize`
  реализованы; fmt, strict Clippy, workspace tests и обязательный Linux OCR e2e
  прошли в [CI run 50468629782](https://github.com/Revaks/docforge/actions/runs/50468629782)
  на Ubuntu/Windows. Ручная приёмка реальных сканов/PDF и DOCX остаётся открытой.
- Этап 4 — `compare` смержен в `main` как PR #5 после успешного fmt, strict
  Clippy, workspace tests и CLI help на Ubuntu/Windows (CI run 50474490357).
  Реальная ручная проверка документов остаётся открытой.
- Этап 5 реализован в текущей ветке `arena/65c0ee43-docforge`: локальный API,
  фоновые jobs/SSE, build-free SPA/editor, ревизии/экспорт и CLI `ui`/`edit`.
  Добавлены HTTP и CLI integration tests, но Rust validation для этих изменений
  ещё не запускалась; у sandbox отсутствует Rust toolchain.
- Этап 6 — cross-platform качество и расширенная интеграционная приёмка; текущий
  приоритет — сначала подтвердить Stage 5 CI, затем проверить browser/API flow.

## Ближайшие действия

1. Push current Stage 5 changes to `arena/65c0ee43-docforge` to trigger `.github/workflows/docforge.yml`; check fmt, strict Clippy, all workspace tests and CLI help on Ubuntu/Windows. Fix failures and repeat CI before opening the Stage 5 PR.
2. Run the synthetic HTTP acceptance flow in CI: PDF upload → conversion job/download → editor patch/revision → DOCX export/download, plus auth/session cookie, SSE, settings/persistence and cancellation.
3. Manually exercise the browser flow (`docforge ui` or `docforge edit <file>`) after a Rust build is available. Confirm hash-route restoration, token exchange, upload progress, job updates/downloads, editor autosave/revision restore and optional-tool messages.
4. Conduct the previously deferred real-document acceptance for stages 2–4 on PDFs/DOCX/scans in Word/LibreOffice and check OCR/layout quality; synthetic tests cannot replace this.
5. Complete Stage 6 cross-platform integration/quality acceptance after Stage 5 CI and browser review.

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
- `compare` нормализует paragraph whitespace, использует bounded Myers (distance
  до 512; далее общий prefix/suffix + один middle hunk) и Dice similarity с
  threshold 0.5 для `changed`. Page similarity сравнивает страницы по индексу:
  PDFium width 1100 px, grayscale + aspect-fit 160×160 и `1 - MAD/255`; JSON
  `PageSimilarity.similarity` — percent до 0.1. DOCX `--pages` требует `soffice`
  (timeout 120 секунд; отсутствующий executable → exit 2). Расхождение page count
  не фатально и видно в `page_counts`/HTML.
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
cargo run --locked -p docforge-cli -- compare old.pdf new.pdf --json --pages
```

В этой sandbox-копии нет `cargo`, `rustc` и `rustfmt`, поэтому локальные Rust-команды
невозможны. Текущие проверки прошли в [CI run 50468629782](https://github.com/Revaks/docforge/actions/runs/50468629782)
на Ubuntu и Windows. Весь код и CI остаются в `rust/docforge` и
`.github/workflows/docforge.yml`.
