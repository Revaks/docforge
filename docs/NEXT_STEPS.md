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
- Этап 4 — `compare` реализован в текущей рабочей ветке; PR/финальный CI ещё
  ожидаются. Включает bounded Myers diff, JSON/HTML отчёты, page MAD similarity,
  PDFium и DOCX → PDF через LibreOffice.
- Этапы 5–6: полноценный API/jobs/SPA/editor и расширенная интеграционная приёмка.

## Ближайшие действия

1. Довести этап 4 до зелёного CI на Ubuntu/Windows: `cargo fmt --all --check`,
   strict Clippy, весь workspace test suite и CLI `--help`; отдельно проверить,
   что Ubuntu DOCX page comparison проходит с LibreOffice, а Windows остаётся
   зелёным без требования `soffice`.
2. После CI вручную проверить `compare` на реальных PDF/DOCX и сканах. Тесты
   синтетических PDF/изображений проверяют интеграцию и метрику, но не качество
   layout, OCR или реальные документы.
3. Провести ранее отложенную ручную приёмку этапов 2–3 на реальных PDF/DOCX и
   сканах в Word/LibreOffice; синтетические тесты её не заменяют.
4. Затем продолжить этап 5: API/jobs, SPA/editor; этап 6 — расширенная
   cross-platform интеграционная приёмка.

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
