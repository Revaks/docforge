# DocForge — полный пакет исходников и материалов

Дата сборки: 2026-12-18.

## Состав

| Путь | Что внутри |
|---|---|
| `rust/docforge/` | **Основной проект по брифу** — standalone Rust Cargo workspace: `docforge-core`, `docforge-cli`, локальный `docforge-server`, `Cargo.lock`, CI workflow. Этапы 1–5 реализованы; PR #7 смержен в `main` (`b71c425`). Пользователь сообщил, что ручная браузерная приёмка Stage 5 прошла; Stage 6 PR #9 по issue #8 открыт, CI run 50633690804 прошёл на Ubuntu/Windows; остаются browser regression и real-document acceptance. |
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
PR #7 для Stage 5 смержен; Rust CI run [50613791554](https://github.com/Revaks/docforge/actions/runs/50613791554)
прошёл на Ubuntu и Windows, а пользовательская браузерная приёмка завершена.
Stage 6 PR #9 по issue #8 исправляет исходные имена и точечное обновление SPA;
[CI run 50633690804](https://github.com/Revaks/docforge/actions/runs/50633690804)
прошёл на Ubuntu/Windows (fmt, strict Clippy, workspace tests, CLI help и
обязательный Linux OCR e2e). Точечный browser regression и реальные PDF/DOCX/сканы
в Word/LibreOffice остаются отдельной ручной приёмкой. Не переносить основную
реализацию на Next.js-прототип. Подробности — в `docs/NEXT_STEPS.md` и
`docs/RUST_STATUS.md`.
