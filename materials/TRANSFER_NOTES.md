# Передача наработок DocForge на Arch Linux

Дата передачи: 2026-12-18.

- Источник: Windows, `C:\Users\vvvetkovskiy\Desktop\docforge-materials` + экспорт сессии `C:\Users\vvvetkovskiy\Desktop\Docforge`.
- Назначение: Arch Linux (`archlinux`, Tailscale `100.85.117.83`), каталог `/home/Tavriv/Projects/docforge-materials`.
- Целостность: `sha256sum -c SHA256SUMS` из корня проекта.

## Что перенесено

| Путь | Содержимое |
|---|---|
| `PROJECT_BRIEF.md` | Постановка задачи и зафиксированные решения |
| `IMPLEMENTATION_PLAN.md` | План реализации (13 разделов) |
| `README.md` | Индекс материалов |
| `research/` | Отчёты исследования референсного репозитория |
| `source/pdf2epub-ai/` | Исходники референса (коммит `c028c81`, без `.git`) |
| `docforge/` | Начатый Cargo workspace |
| `session/opencode-session-2026-12-18.json` | Полный экспорт сессии OpenCode, в которой велась работа над проектом |
| `SHA256SUMS` | Контрольные суммы всех файлов (кроме самого файла) |

## Состояние `docforge/`

- Объявлен workspace из трёх крейтов: `docforge-core`, `docforge-cli`, `docforge-server`.
- `crates/docforge-core`: `Cargo.toml`, `src/lib.rs`, `src/model.rs` (модель `DocumentSpec` + unit-тесты), `src/ingest.rs` (PDFium: страницы, текст, растр + unit-тесты).
- Каталоги `crates/docforge-cli` и `crates/docforge-server` созданы, но пусты — `Cargo.toml` и исходников в них ещё нет. В текущем виде `cargo check`/`cargo test` не запустятся: workspace ссылается на отсутствующие манифесты.
- `Cargo.lock` отсутствует, сборка и тесты ещё не запускались.
- Работа была прервана на исправлении lifetime в `docforge-core/src/ingest.rs`: `load_document` пытается вернуть `PdfDocument<'static>`, хотя `Pdfium` создаётся локально. Функцию нужно убрать/переписать, загружая документ там, где живёт `Pdfium`.
- Версии ключевых PDF-зависимостей зафиксированы в `Cargo.toml`: `pdfium-render = "=0.9.4"`, `pdfium-bundled = "0.2.0"`.

## Окружение Arch Linux на момент передачи

- Нет `cargo`/`rustc`; есть `git`, `node` v26.13.1, `npm`, `python3` 3.14.10.
- Нет `soffice`/`libreoffice`, `tesseract`, `java`, `epubcheck`, `pnpm`.
- Для продолжения работы нужно установить Rust, например: `sudo pacman -S rustup && rustup default stable` (или `sudo pacman -S rust`).

## Дальнейшие шаги по плану

1. Починить `ingest.rs` (владение `Pdfium`).
2. Добавить манифесты/заглушки `docforge-cli` и `docforge-server`, чтобы workspace собирался.
3. Запустить `cargo check` и `cargo test` для `docforge-core`, зафиксировать `Cargo.lock`.
