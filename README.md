# DocForge — полный пакет исходников и материалов

Дата сборки: 2026-12-18.

## Состав

| Путь | Что внутри |
|---|---|
| `rust/docforge/` | **Основной проект по брифу** — standalone Rust Cargo workspace: `docforge-core`, `docforge-cli`, локальный `docforge-server`, `Cargo.lock`, CI workflow. Этапы 1–4 реализованы; текущая ветка содержит Stage 5 API/jobs/SSE, встроенную SPA/editor и CLI `ui`/`edit`. Stage 5 Rust CI прошёл на Ubuntu/Windows; браузерная приёмка ещё впереди (PR #7). |
| `nextjs-prototype/` | Полный исходный код последнего TS/Next.js-прототипа Astra (все 4 функции: конвертация, оцифровка, сравнение, редактор, задачи). Не по брифу (Next.js + PostgreSQL), но полезен как справочник алгоритмов и UX. `npm run build` и `tsc --noEmit` проходят. |
| `materials/` | `PROJECT_BRIEF.md`, `IMPLEMENTATION_PLAN.md`, `README.md`, `TRANSFER_NOTES.md`, `research/`, `source/pdf2epub-ai/` (референсный репозиторий). |
| `reference/old-web-viewer/` | Старый React-просмотрщик PDF из первого архива Astra (не подключён к текущему `docforge-server`). |
| `docs/RUST_STATUS.md` | Что сделано в Rust, что не сделано, исправленные проблемы, нюансы. |
| `docs/NEXT_STEPS.md` | Как продолжать работу + готовый промпт для следующего агента/модели. |
| `docs/TS_PROTOTYPE_REVIEW.md` | Разбор TS/Next.js-прототипа: что умеет, ограничения, проверка сборки. |

## Быстрая проверка

### Rust (основной проект)

```sh
cd rust/docforge
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked     # тесты модели, PDF-ingest, EPUB, CLI и сервера
cargo run --locked -p docforge-cli -- --help
```

Нужен Rust stable. При первом запуске PDF-операций `pdfium-bundled` скачивает
`libpdfium` в кэш (`~/.cache/pdfium-bundled/`) — нужен доступ к GitHub; документы
никуда не передаются.

### Next.js-прототип (справочно)

```sh
cd nextjs-prototype
npm install
npx drizzle-kit push          # нужен DATABASE_URL (PostgreSQL) в .env
npm run dev                   # http://127.0.0.1:3000
```

Проверено: `npx tsc --noEmit` и `npm run build` (с фиктивным `DATABASE_URL`) проходят.

## Что дальше

Коротко: продолжать **Rust-версию по `materials/IMPLEMENTATION_PLAN.md`**.
Stage 5 Rust CI прошёл fmt, strict Clippy, полный workspace tests и CLI help на
Ubuntu и Windows (CI run 50613015153); остаются ручная браузерная приёмка и
расширенная Stage 6 проверка. Не переносить основную реализацию на Next.js-
прототип. Подробности — в `docs/NEXT_STEPS.md` и `docs/RUST_STATUS.md`.
