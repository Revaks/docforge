# DocForge (Rust) — состояние наработок

Дата: 2026-12-19. Собрано из двух архивов Astra:
1. `docforge-project-context-review.zip` — полный Cargo workspace (модель, ingest, CLI, server, `Cargo.lock`, тесты) + React-просмотрщик.
2. `docforge-project-context-review(1).zip` — более поздние версии `cli/main.rs`, `server/lib.rs`, `ingest.rs` (отформатированы, с doc-комментариями), но без части файлов workspace.

## Что сделано при сборке этого пакета

- Восстановлены отсутствовавшие во втором архиве файлы из первого: корневой
  `Cargo.toml`, `Cargo.lock`, `docforge-core/Cargo.toml`, `src/lib.rs`, `src/model.rs`.
- Взяты более новые версии `docforge-cli` и `docforge-server` из второго архива.
- **Исправлена регрессия в `ingest.rs`**: новая версия вызывала
  `pdfium_bundled::bind_pdfium_silent()` на каждый вызов, из-за чего параллельные
  тесты падали с `PdfiumLibraryBindingsAlreadyInitialized`. Возвращена рабочая
  версия с глобальным `static Mutex<Option<Pdfium>>` (как в первом архиве).
- Убраны неиспользуемые зависимости (`rust-embed`, `anyhow`, лишние path-зависимости),
  чтобы `cargo clippy -- -D warnings` проходил чисто.
- Обновлён CI workflow (`.github/workflows/docforge.yml`): `fmt`, `clippy -D warnings`,
  `test --locked`, `--help` на ubuntu и windows. Убрана несуществующая команда
  `inspect web/dist/sample.pdf`.
- Старый `docforge/web/` (React-просмотрщик) вынесен в `../reference/old-web-viewer/`,
  чтобы Rust-воркспейс собирался без отсутствующего `web/dist/`.

## Проверено локально

```text
cargo fmt --all --check                                            OK
cargo clippy --workspace --all-targets --locked -- -D warnings    OK
cargo test --workspace --locked                                   19 passed
```
Тесты: `docforge-cli` — 4, `docforge-core` — 12 (7 model + 5 ingest/PDFium), `docforge-server` — 3.

## Что уже есть

### `docforge-core`
- `model.rs`: `DocumentSpec`, `PageSpec`, `Block`, `BlockKind`, `Span`, `BBox`, `ImageRef`,
  `Meta`, `FORMAT_VERSION`; JSON roundtrip; нормализация bbox; позиционные id
  `p{page}-b{ordinal:03}`; 7 unit-тестов.
- `ingest.rs`: низкоуровневый доступ к PDF через `pdfium-render` + `pdfium-bundled`:
  `page_count`, `page_texts` (текст + размеры страниц в pt), `render_page` (растр
  заданной ширины), `IngestError`; PDFium инициализируется один раз под `Mutex`;
  5 unit-тестов на синтетическом PDF через PDFium.
- `lib.rs` реэкспортирует модель и ingest.

### `docforge-cli`
- `clap`-CLI с командами: `convert`, `digitize`, `compare`, `edit`, `ui`, `epub-check`.
- `ui` запускает `docforge-server::run(port)` (по умолчанию 8765).
- Остальные команды — честные заглушки: печатают «пока не реализована» и возвращают exit code 1.
- 4 unit-теста парсинга.

### `docforge-server`
- `axum` на `127.0.0.1:8765` (в `run(port)`), graceful shutdown по Ctrl+C.
- `GET /` — HTML-заглушка, `GET /health` — JSON `{status, application, version}`.
- 3 unit-теста через `tower::ServiceExt`.

### Инфраструктура
- `Cargo.lock` зафиксирован; workspace из 3 крейтов; `#![forbid(unsafe_code)]`;
- CI workflow для ubuntu-latest и windows-latest.

## Что НЕ сделано (этапы 2–6 плана)

- **Этап 2 (конвертеры)**: нет `PDF → DocumentSpec` (блоки/абзацы/заголовки),
  нет DOCX writer/reader, нет EPUB 3 писателя, нет PDF writer (`lopdf`),
  `docforge convert` не реализован.
- **Этап 3 (digitize/OCR)**: нет трейта `OcrEngine`, `TesseractCli`, генерации
  searchable PDF, `docforge digitize` не реализован.
- **Этап 4 (compare)**: нет diff (текстового/абзацного), схемы сравнения страниц,
  JSON/HTML отчётов, `docforge compare` не реализован.
- **Этап 5 (Web UI + редактор)**: сервер — только заглушка; нет API, задач, SPA,
  редактора, ревизий; `docforge edit` не реализован. React-просмотрщик из первого
  архива не встроен (вынесен в `reference/old-web-viewer/`).
- **Этап 6**: нет интеграционных/e2e тестов, CI не запускался на GitHub.

## Известные нюансы

- `pdfium-bundled` при первом запуске скачивает `libpdfium` из GitHub — нужен доступ
  в сеть; тесты без кэша могут быть медленнее. Документы не передаются.
- `DocumentSpec` в модели пока без kind-specific полей (строки таблиц, ссылки на
  изображения фигур, сноски и т.п.) — план §4 предполагает их добавить.
- `stable_id` позиционный (`p{page}-b{ordinal}`), а не хэш от index+kind+text-prefix,
  как обсуждалось в плане; при необходимости поменять — обновить и TS-референс.
- CLI сейчас не зависит от `docforge-core` (неиспользуемая зависимость удалена);
  при реализации `convert`/`inspect` её нужно вернуть.
- Старый `docforge/README.md` из первого архива описывал веб-просмотрщик и команду
  `inspect`; README в этом пакете обновлён под фактическое состояние.
- В `nextjs-prototype/` лежит TS/Next.js-прототип Astra (все 4 функции, ~5.5k строк):
  его можно использовать как **референс алгоритмов** (`src/lib/pdf-read.ts`,
  `docx-read.ts`, `docx-write.ts`, `epub-write.ts`, `diff.ts`, `image-sim.ts`,
  `pdf-write.ts`), но не копировать архитектуру (Next.js + PostgreSQL не
  соответствует брифу «standalone Rust»).
