# DocForge (Rust workspace) — этап 1

Standalone Cargo workspace для проекта DocForge (рабочее название). Материалы и
полный план — в `../../materials/` (`PROJECT_BRIEF.md`, `IMPLEMENTATION_PLAN.md`).

## Состав

- `crates/docforge-core` — единая модель документа (`model.rs`: `DocumentSpec`,
  `PageSpec`, `Block`, `BBox`, `Span`, `ImageRef`, `Meta`) и низкоуровневый PDF-ingest
  (`ingest.rs`: `page_count`, `page_texts`, `render_page` через `pdfium-render` +
  `pdfium-bundled`).
- `crates/docforge-cli` — CLI `docforge` (`clap`): команды `convert`, `digitize`,
  `compare`, `edit`, `ui`, `epub-check`. Реализована пока только `ui`; остальные —
  честные заглушки с exit code 1 («пока не реализована»).
- `crates/docforge-server` — локальный `axum`-сервер на `127.0.0.1:8765`:
  `GET /` — HTML-заглушка, `GET /health` — JSON статуса.
- `.github/workflows/docforge.yml` — CI: fmt, clippy (`-D warnings`), test на
  ubuntu-latest и windows-latest.

## Проверка

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked     # 19 тестов: 12 core + 4 cli + 3 server
cargo run --locked -p docforge-cli -- --help
cargo run --locked -p docforge-cli -- ui --port 8765
```

Нужен Rust stable. При первом запуске PDF-операций/тестов `pdfium-bundled` скачивает
`libpdfium` в кэш (`~/.cache/pdfium-bundled/`), поэтому нужен доступ к GitHub;
документы пользователя никуда не передаются.

## Статус

Подробно — в `../../docs/RUST_STATUS.md` и `../../docs/NEXT_STEPS.md`. Кратко: выполнен этап 1
(каркас + ядро + честные заглушки), впереди этапы 2–6 (конвертеры, OCR/digitize,
compare, web UI + редактор, e2e/CI).
