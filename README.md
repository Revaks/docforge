# DocForge — полный пакет исходников и материалов

Дата сборки: 2026-12-19.

## Состав

| Путь | Что внутри |
|---|---|
| `rust/docforge/` | **Основной проект по брифу** — объединённый Cargo workspace (этап 1): `docforge-core`, `docforge-cli`, `docforge-server`, `Cargo.lock`, CI workflow. Собирается и проходит тесты: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test --locked` — **19 тестов зелёные**. |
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
cargo test --workspace --locked     # 19 тестов: 12 core + 4 cli + 3 server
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

Коротко: продолжать **Rust-версию по `materials/IMPLEMENTATION_PLAN.md`** (этап 2 —
конвертеры), используя `nextjs-prototype/src/lib/*` как справочник алгоритмов.
Подробности и готовый промпт — в `docs/NEXT_STEPS.md`.
