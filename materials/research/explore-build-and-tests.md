I have enough to report. Here is the full picture of the repo at `/home/UCBerkeley/.zcode/workspace/draft-d325ecdd-f548-4c70-97e8-f5d6aee58258/pdf2epub-ai`.

## (1) Python tests — `tests/`

Pytest, `testpaths = ["tests"]` in `pyproject.toml` (lines 94-104). Config: `asyncio_default_fixture_loop_scope = "fixture-scope"` (pytest-asyncio), plus `filterwarnings = ["error::EncodingWarning", ...]` so text I/O without explicit encoding fails tests (with third-party cv2/paddle/regex exempt). Ruff is configured separately.

`tests/conftest.py` (7 lines): only one autouse fixture — `_no_llm_waits`, which `monkeypatch`es `pdf2epub.llm.client.TRANSIENT_WAITS` to `(0.0, 0.0, 0.0)` so LLM retries don't slow tests. **No sample-PDF fixtures**: no conftest-provided PDFs; `tests/helpers.py` provides IR-building helpers (`block(bid, ...)`, `page(index, blocks, ...)` using `pdf2epub.ir`), not sample files. `tests/__init__.py` is empty.

What the test files cover:
- `test_e2e.py` — synthetic 4-page vector PDF built with pymupdf (incl. Arabic line, spread picture, footnote), a `FakeLayout` (no Paddle), full pipeline → Vue pages → `vite build --mode epub` → epubcheck (skipped without web/node_modules + Java + epubcheck jar). Uses `ARABIC_FONT_CANDIDATES` (DejaVu on CI/Fedora, `.cache/fonts/Amiri-Regular.ttf`, macOS fonts) and `pytestmark` skipif if no Arabic font.
- `test_spreads.py` — OpenCV/numpy synthetic pictures + `register`/`stitch` (also exports `synthetic_picture`, imported by test_e2e).
- `test_text.py`, `test_pdf_text_hyphenation.py`, `test_running_order.py` — text-layer/line-joining logic, footnote splitting, running-element detection, reading order (`xycut`, `link_footnotes`).
- `test_glyphs.py` — font/glyph matching (needs DejaVu/Amiri fonts; CI downloads Amiri).
- `test_codegen.py` — Vue page writer, escaping, hand-edit detection (`pdf2epub/codegen/`).
- `test_ops.py` — LLM `OpApplier` ops on IR.
- `test_llm_client.py` — JSON extraction from LLM responses (373 lines, largest unit-test file).
- `test_review_requests.py` — page-review request builders (defaults byte-identical).
- `test_resume.py` (567 lines) — crash-safe pause/resume, per-page progress, run manifest, web jobs recovery.
- `test_webui.py` — `pdf2epub ui` backend (settings API, job options, access control, uploads) without models.
- `test_installed_layout.py` — installed-tool layout (no repo): user config/cache dirs, init wizard, config commands; runs subprocesses.
- `test_cleanup.py`, `test_config_store.py` — book cleanup rules; TOML config writes preserving comments/layout.
- `test_evaluate.py` — phrase-found tolerance + regressions.
- `test_engines_apple.py` — Apple Vision path (macOS-gated).
- `test_java.py` — Java detection incl. macOS stub.
- `test_paddle_install.py` — hardware probe parsing + Paddle build selection/install fallback (no real installs).
- `test_process_group.py` — `pdf2epub dev` vite process-tree kill on all OSes.
- `test_windows_paths.py` — POSIX paths in IR; npm resolved to full path.

## (2) Web tests — `web/tests/`

- Single file: `web/tests/chapters.test.ts` (19 lines) — tests `toChapters` in `web/plugins/epub/chapters.ts` (fragment-link rewriting across chapter boundaries).
- No dedicated `vitest.config.ts`: vitest runs with defaults (Node environment), picked up from `web/` root; `web/package.json` has `"test": "vitest run"`. `happy-dom` is a devDependency but unused by the only test. `web/tsconfig.json` includes `tests/**/*.ts`.
- CI runs `npm run typecheck` (vue-tsc --noEmit) then `npm test`, then `npm run build:ui`.

## (3) Web app build/serve

- Entries: `web/ui.html` → `/src/ui/main.ts` (the `pdf2epub ui` app; `App.vue` imported in `web/src/ui/main.ts`). `web/index.html` → `/src/viewer/main.ts` (book workbench).
- Builds (`web/package.json` scripts): `build:epub` = `vite build --mode epub` (book/EPUB pipeline, driven by Python CLI via `PDF2EPUB_BOOK_DIR`/`PDF2EPUB_EPUB_OUT` env in `web/vite.config.ts`; aliases `@book-pages`, `@book`; uses `vite-plugin-book` and `vite-plugin-epub`). `build:pages`, `build:ui` = `vite build --config vite.ui.config.ts`, `dev`/`dev:ui` = `vite` / `vite --config vite.ui.config.ts --open /ui.html`.
- `web/vite.ui.config.ts`: rollup input `ui.html`; `dev:ui` proxies `/api` to `http://127.0.0.1:8765` (`PDF2EPUB_API`).
- Python serves the built UI: `src/pdf2epub/webui/server.py` `ensure_ui()` — uses packaged `pdf2epub/webui/dist` if present (built into wheel), otherwise builds from shipped sources (`_ui_sources` hashes `ui.html`, `vite.ui.config.ts`, `package-lock.json`, `src/ui/**`) into `settings.cache_dir / "ui"` via `npm run build:ui -- --outDir ... --emptyOutDir` when missing/stale; hash stamp `.pdf2epub-src`. `App` class in `server.py` serves static + `/api` (`_static`, `_api`, `_download`); `make_server` builds a `ThreadingHTTPServer`. `ensure_node_modules` (`app.py`) delegates to `pdf2epub.runtime.ensure_web`.

## (4) CI — `.github/workflows/ci.yml`

On push to main / PRs / dispatch; concurrency cancels superseded PRs. `EPUBCHECK_VERSION: 5.4.0`.

- Python job (ubuntu-latest, 30 min): actions/checkout, astral-sh/setup-uv, setup-node 22 (npm cache on `web/package-lock.json`), setup-java temurin 21 (for epubcheck). `uv sync --frozen` (no Paddle; tests don't need it), `npm ci` in `web/`, download+unzip epubcheck to `.cache/epubcheck`, install `fonts-dejavu-core` + download Amiri-Regular.ttf to `.cache/fonts/` (glyph tests). Then `ruff check src tests` + `ruff format --check src tests`, then `pytest -q -rs` with `PYTHONWARNDEFAULTENCODING: "1"` (encoding-warning enforcement).
- Web job (ubuntu-latest, 15 min, `working-directory: web`): checkout, setup-node 22, `npm ci`, `npm run typecheck`, `npm test`, `npm run build:ui`.

## (5) Package build — hatchling

`pyproject.toml` `[build-system]` = hatchling; `[tool.hatch.build.targets.wheel] packages = ["src/pdf2epub"]`. `hatch_build.py` (wheel hook `WebUiBuildHook`): if `npm` available and `web/package.json` exists, runs `npm ci` (if `node_modules/.package-lock.json` missing) then `npm run --silent build:ui -- --outDir web/dist-ui --emptyOutDir`, and force-includes `web/dist-ui` → `pdf2epub/webui/dist` (built UI shipped in the wheel). Without Node, warns and continues (`pdf2epub ui` builds on first start); `PDF2EPUB_REQUIRE_UI_BUILD=1` makes it an error. `force-include` in pyproject also ships `web/src`, `web/plugins`, `web/index.html`, `web/ui.html`, `web/vite.ui.config.ts`, `web/env.d.ts`, `web/package.json`, `web/package-lock.json`, `web/tsconfig.json`, `web/vite.config.ts` → `pdf2epub/_web/` (sources ship inside the package; node deps install into user cache on first use). Wheel requires Python `>=3.11,<3.12`. Optional extras: `cpu` (paddlepaddle 3.3.1) / `gpu` (paddlepaddle-gpu 3.4.0 from `paddle-cu129` index); uv `conflicts` forbids both.

## (6) Third-party dependencies (what each is for)

- `pymupdf` (>=1.28.2): PDF ingest/rasterize/text-layer/rect detection/image extraction — `src/pdf2epub/ingest.py`, `stages/rasterize.py`, `stages/figures.py`. Also used to build synthetic PDFs in tests.
- `pyobjc-framework-Vision` (darwin only): Apple Vision text detection/recognition (`src/pdf2epub/engines.py`, `AppleVisionOcr`, `apple_vision_available`).
- `opencv-python-headless` (+ numpy): image processing/alignment in `stages/spreads.py` (resize/blur/rotate/register).
- `paddleocr` 3.7.0 (+ `paddlepaddle` 3.3.1 CPU / `paddlepaddle-gpu` 3.4.0 GPU, optional extras): default layout/OCR/engines where Apple Vision isn't available (`engines.py`, `paddle_install.py`, `hardware.py`); lazy-loaded models.
- `playwright`: `screenshot.py` (async screenshots via chromium-headless-shell) and `runtime.py` install command; config sets `PLAYWRIGHT_BROWSERS_PATH=ms-playwright` (user cache).
- `keyring`: stores LLM API keys per-endpoint (`config.py`, `config_store.py`); `PDF2EPUB_NO_KEYRING=1` bypasses.
- `httpx`: LLM HTTP client (`llm/`).
- `openai`: LLM client SDK (`llm/client.py`, `llm/servers.py`).
- `pydantic` / `pydantic-settings`: settings model (`config.py`) and validation.
- `pillow`, `numpy`, `wordfreq` (spelling/word-frequency checks for text), `rich` (CLI output), `typer` (CLI), `platformdirs` (user cache/config dirs — `paths.py`), `tomli-w`/`tomlkit` (TOML config writes — `config_store.py`, `setup_wizard.py`).

Tooling: `hatchling` (build), `uv` (dependency mgmt; `uv sync --frozen`), `ruff` (lint + format, line-length 120, py311), `pytest` + `pytest-asyncio` + `basedpyright` (dev group), `node >=22.12.0` (vite 8) for the web app; `vue-tsc` for typecheck.

Key files: `tests/conftest.py`, `tests/helpers.py`, `web/package.json`, `web/vite.ui.config.ts`, `web/vite.config.ts`, `web/ui.html`, `src/pdf2epub/webui/server.py` (UI serving), `.github/workflows/ci.yml`, `hatch_build.py`, `pyproject.toml`, `src/pdf2epub/engines.py`, `src/pdf2epub/paddle_install.py`, `src/pdf2epub/runtime.py`, `src/pdf2epub/app.py` (build/epubcheck/`ensure_node_modules`).