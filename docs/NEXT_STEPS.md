# DocForge (Rust) — дальнейшие шаги

> Статус: релиз v0.1.0 (2026-12-20) опубликован. Основная разработка этапов 1–6
> завершена, CI зелёный; внизу — только оставшиеся ручные проверки.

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
- Этап 5 реализован и смержен в `main` PR #7 (`b71c425`): локальный API,
  фоновые jobs/SSE, build-free SPA/editor, ревизии/экспорт и CLI `ui`/`edit`.
  [CI run 50613791554](https://github.com/Revaks/docforge/actions/runs/50613791554)
  прошёл на Ubuntu/Windows; пользователь сообщил, что основная браузерная приёмка
  Stage 5 завершена.
- Этап 6 (issue #8) фиксирует регрессии из этой приёмки: для upload и
  `docforge edit` title берётся из stem оригинального файла; polling/SSE обновляют
  только изменившиеся области страницы, не удаляя file input и значения форм;
  HTTP tests проверяют guarded digitize downloads и успешный editor import.
  Compare HTTP уже проверял job/diff/page similarity и наличие двух reports; теперь
  дополнительно проверяются различающиеся title-based имена и скачивание JSON/HTML.
  Stage 6 PR #9 смержен в `main` (`3a190e0`); [CI run 50634355988](https://github.com/Revaks/docforge/actions/runs/50634355988)
  прошёл на Ubuntu/Windows, включая обязательный Linux OCR e2e. Browser regression
  после исправлений пройдена вручную (title из имени файла, сохранение file input
  и значений форм при polling/SSE).

## Ближайшие действия

1. При необходимости повторить browser regression на другом ПК/браузере;
   основной сценарий «выбрать файл → ждать polling → Upload» и title из имени
   файла уже проверены 20.12.2026.
2. Проверить реальные PDF/DOCX и сканы в Word и LibreOffice — форматирование,
   searchable PDF, DOCX roundtrip и экспорт. Автотесты на синтетических файлах не
   заменяют interoperability acceptance.
3. Оценить OCR/layout на реальных сканах/PDF и сравнить реальные документы;
   синтетические OCR/compare tests подтверждают pipeline, но не качество на сложных
   страницах и отчётах.
4. Сверить в GitHub, что Stage 6 PR имеет зелёный Ubuntu/Windows CI (fmt, strict
   Clippy, workspace tests, CLI help и обязательный Linux OCR e2e); затем провести
   обычный review/merge workflow.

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
- Не добавлять `data/`, `docforge-data/`, `target/`, временные файлы и большие
  тестовые данные/результаты конвертации в Git. Использовать синтетические input
  fixtures и временные директории.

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
невозможны. Stage 5 прошёл fmt, strict Clippy, полный workspace suite и CLI help на
Ubuntu/Windows в [CI run 50613791554](https://github.com/Revaks/docforge/actions/runs/50613791554);
Ubuntu job выполнил обязательный OCR e2e. Stage 6 PR #9 прошёл те же проверки в
[CI run 50633690804](https://github.com/Revaks/docforge/actions/runs/50633690804).
Весь код и CI остаются в `rust/docforge` и `.github/workflows/docforge.yml`.
