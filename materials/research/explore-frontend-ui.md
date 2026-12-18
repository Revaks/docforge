I have a complete picture of the UI. Here is the consolidated report.

## Scope
`web/src/ui/` is a standalone SPA (built by `web/vite.ui.config.ts`, entry `web/ui.html` → `web/src/ui/main.ts` → `App.vue`, importing `./styles.css`; `/api` proxied to `PDF2EPUB_API` or `http://127.0.0.1:8765`). The backend is a Python stdlib server (`src/pdf2epub/webui/server.py`) that serves the built `ui/` and dispatches `/api/*` (auth: one-time token in URL traded for an HttpOnly cookie). Note there is also a **separate** dev-viewer app (`web/src/viewer/`, vue-router + pinia + `virtual:book`) used by `pdf2epub dev` — do not confuse it with the UI; the `web/src/viewer/main.ts` wires `/page/:key`, `/render/:key` routes.

## 1. View structure & flow
`web/src/ui/App.vue` is the orchestrator, not a router lib:
- `fromHash()` maps hash head → view (`''`→convert, `conversions`→conversions, `conversions/<id>`→job, `settings`/`setup`); `go()` sets view + `history.pushState` and calls `canLeave()`. `popstate`/`hashchange` re-sync.
- Nav: Convert / Conversions (with running-job badge count) / Settings; a status pill showing LLM state; `SetupWizard` when unconfigured (`store.state.configured === false` forces view `setup`); toast via `store.toast`; footer.

- **ConvertView.vue** (upload + submit):
  - `take()` validates `.pdf`, calls `api.upload(file, onProgress)` (XHR with progress), stores the result in `store.pending` via `toRef(store, 'pending')`; replaces previous upload (removes old via `api.removeUpload`); saves a `sessionStorage` draft (`pdf2epub.convert`) that survives refreshes (restored by `api.getUpload` in `onMounted`).
  - Options reactive (`langs`, `llm`, `review_policy`, `output_name`, `keep_work`, `use_gpu`, `ocr_det_model`, `ocr_engine`, `vector_dpi`) initialized from `store.state.values`, with `LangPicker`, `Switch`, segmented review-policy control, advanced details; submit via `api.convert(file.id, {...options})` → `refreshJobs()` → emits `created(job.id)` → App.vue routes to `#conversions/<id>`.
  - `defaultName` computed from filename; `engines`/`usesPaddle` computed from `store.system.ocr_engines` (same duplicated logic in SettingsView/SetupWizard).

- **ConversionsView.vue**: sorts `jobs.list` desc by `created`; `summary()` (done→file+size, failed→error, preparing→"Downloading/Loading the OCR models", paused/llm-unreachable→"The AI review stopped", interrupted→"Interrupted — open to resume", queued→"Starts when…", else running step `done/total`); each row is `<a href="#conversions/<id>">`; empty state emits `convert`.

- **JobView.vue**: props `id`; finds job from `jobs.list`; renders `<JobCard :job detailed>`; on `removed` → `refreshJobs()` + emit `back`; on `created` (from "Convert again") → `refreshJobs()` + emit `open(id)`; not-found fallback.

- **JobCard.vue** (shared by JobView and presumably everywhere): props `{job, detailed?}`; emits `changed`/`removed`/`created`; `act()` wrapper for `api.cancel/pause/resume/retryReview/retryFrom/removeJob`; `again()` re-submits via `api.convert(job.file.id, job.options)`; `copyPath()` clipboard; paused/failed reason computeds (`pauseReason`, `stuckStep`); `ICONS` map, progress bar `pct`; shows steps list (`showSteps` ref, expanded when `detailed`); each step row has "Retry from here" when `job.retry_steps` includes key; done-state shows download `<a :href="api.epubUrl(job.id)">`, saved path, epubcheck result, attention list, `review_failed` list with retry button.

- **SettingsView.vue**: `useDraft()`; form submit → `d.save()`; sticky `.savebar` (Discard / Save) with `dirty`; `revealInvalid` handler opens collapsed `<details>` on invalid submit; `SystemCheck` section; emits `setup` (re-run first-time setup).

- **SetupWizard.vue**: 4-step wizard (system→mode→llm→defaults) using `useDraft()`; `steps` computed (llm step only when `llm.enabled`); pre-selects `ocr_engine` from `store.system.ocr_engines.recommended`; `finish(skip)` → `d.save([...explicit keys])` → emit `done`.

- **SystemCheck.vue**: Paddle install status — loads `store.system`, `follow()` polls `api.paddleStatus()` every 1s while `running`, auto-starts install when `!paddle && paddle_auto && !paddle_manual && choice.build`; renders ok/warn/err rows + `startInstall()` buttons.

## 2. API client & store patterns (reuse for a new feature)
- **`api.ts`**: all typed access goes through `call<T>(method, path, body?)` → fetch `/api/<path>` with JSON headers; `ApiError(message, status)`; helpers `formatSize`, `formatSeconds`, `hostOf`. `upload()` uses `XMLHttpRequest` (fetch can't report upload progress) with `onProgress(fraction)`. Every type is exported: `State/System/Job/Upload/Step/ConvertOptions/Language/Provider/Values/PaddleInstall/etc.` `api.epubUrl(id)` returns a download URL string. New endpoints: add the method + `Job`-shaped types here.
- **`store.ts`**: single `reactive` store (`state`, `system`, `loadError`, `pending: Upload|null` (survives tab switches), `toast`). `toast(text, kind)` sets `store.toast` and auto-clears after 3s (ok) / 6s (err). `loadState()` (sets `loadError` on failure), `loadSystem()` (swallow errors → null), `errorText()`.
- **`jobs.ts`**: `jobs` reactive (`list: Job[]`, `loaded: bool`); `isActive` (queued/running/pausing/cancelling); `refreshJobs()` — polls every **800ms** while any active, **4000ms** idle; detects status transitions and fires toasts (done→"is ready", failed→"failed" err, llm-unreachable→"paused" err); `statusOf(j)` → `{text, cls}`; `isPreparing(j)` (queued + waiting models/download → "Preparing").
- **`leave.ts`**: `onBeforeRouteLeaveLike(isDirty)` registers a `beforeunload` guard + a guards Set; `canLeave()` used by App.vue `go()` — blocks tab switch when dirty.
- **`draft.ts`** (`useDraft()`): the canonical "editable copy of saved settings" composable — `values` reactive from `store.state.values`, `apiKey`/`clearKey` refs, `json.body/headers` textareas (extra_body/headers) parsed with validation, `changed` computed (JSON diff vs saved), `dirty`/`valid`, `save(keys)` → `api.saveConfig({set, api_key, clear_api_key})` → `reset()`. Reused by SettingsView and SetupWizard.
- **`styles.css`** (global, light/dark CSS vars + components): `.card`, `.btn` (+`.primary/.big/.ghost/.danger`), `.link-btn`, `.badge` (+`.ok/.warn/.err/.accent`), `.notice` (+`.ok/.warn/.err`), `.switch`, `.segmented`, `.details.more > summary`, `.field`/`.hint`/`.grid-2`, `.stack`/`.row.wrap`, `.spinner`, `.bar` (+`.indeterminate`), `.sr-only`. Components keep scoped styles on top of these global classes. `.hint.warn`/`.hint.err` for inline warnings.
- Small shared widgets: `Switch.vue` (checkbox switch, `defineModel<boolean>`), `LangPicker.vue` (chips + add select, `defineModel<string[]>`), `ModelPicker.vue` (combobox with filter/keyboard nav, `defineModel<string>`), `LlmForm.vue` (provider presets + model loading + `checkLlm` test; `defineModel` for baseUrl/model/apiKey/clearKey; debounced model-list load after 600ms; exported `modelsLoaded`). All use `defineModel` (Vue 3.4+) rather than `v-model:x`.

## 3. App router & how to add a top-level view
Pattern (hash-only, no vue-router in the UI app):
1. `App.vue`: extend `type View = ...`; extend `fromHash()` (map head → view, capture id); extend `hashOf()`; add nav `<button>` with `aria-current`; add template branch `<View v-else-if="view === 'x'" @event="go(...)" />`; handle events (emits → `go(...)`).
2. `App.vue` calls `go('view')` on nav click and `window.scrollTo({top:0})`; `popstate`/`hashchange` listeners re-sync (back/forward buttons work).
3. Guards via `onBeforeRouteLeaveLike(() => dirty)` in the view + `canLeave()` in `go()`.
4. Status toasts fire on any page via `jobs.ts` polling from App.vue `onMounted`.
5. Views `emit` events (`settings`, `created`, `setup`, `convert`, `back`, `open`) rather than navigating internally; App.vue centralizes routing.
6. Add the nav entry and a `#hash` — note `hashOf` maps convert → empty string, job → `#conversions/<id>`, others → `#<name>`. Backward-compat rule: `settings`/`setup` are the only two flat routes besides `conversions` and `job`.
7. Build entry `ui.html` + `vite.ui.config.ts` untouched; a new view doesn't need new build config.

## 4. Text/edit-related components or views
There is **no text-editing or document-editing surface** in `web/src/ui/`. Closest text/edit-ish pieces:
- `draft.ts` + `SettingsView.vue` (+ `SetupWizard.vue`): free-text inputs and monospace JSON textareas (`llm.extra_body`/`llm.extra_headers`), output-name input, `out_dir` input — all `v-model.trim`/`v-model.number`.
- `ModelPicker.vue`: free-text model name with filterable list (role=combobox) — the only free-text-with-suggestions pattern.
- `LlmForm.vue`: `base_url`/`model` text inputs with validation hints; debounced model-list fetch.
- `ConvertView.vue`: `output_name` input (with computed default).
- The dev-viewer (`web/src/viewer/PageView.vue`) renders OCR blocks as a read-only table with `b.text` (not editable); `RenderPage.vue` renders pages in bare iframes. No contenteditable/textarea-with-save exists anywhere.
- Backend `settings_api.py` (`state()`, `save()`, `list_models()`, `check_llm()`, `system()`) is the read/write surface; `settings_api.save()` accepts `set`/`unset`/`api_key`/`clear_api_key`.

## Backend quick reference (for a new feature)
`src/pdf2epub/webui/server.py` `_api()` dispatch table is the single point where new routes get wired (currently: state, system, system/paddle (POST/GET), config (PUT), models (POST), llm-check (POST), uploads (POST/GET/DELETE), jobs (GET/POST), jobs/<id>/{cancel,pause,resume,retry-from,retry-review}, jobs/<id> (DELETE), jobs/<id>/epub (GET)). `jobs.py` `JobRunner` provides `submit/pause/resume/cancel/retry_from/retry_review/remove/list/add_upload/remove_upload/restore`; `Job.public()` produces the `Job` JSON consumed by the frontend; uploads are 2 GB max; jobs run in a background thread. The frontend never touches the filesystem directly.

## Reuse checklist for a new feature
- `api.ts`: add typed method + types; keep `call<T>` pattern.
- `store.ts`: add reactive fields to `store`; add `loadX()` if loading; keep `toast()` feedback.
- `jobs.ts`-style polling for long-running tasks (800ms/4000ms).
- `store.pending` pattern (survive tab switch) + `sessionStorage` draft pattern (ConvertView) for input-preserving forms.
- `useDraft()` pattern for editable config with dirty/save.
- `leave.ts` guard for unsaved-changes protection.
- `jobs.ts` + App.vue `go()` emits for navigation.
- New component: keep scoped styles + global classes from `styles.css`; `defineModel`/`defineProps`/`defineEmits`; `<script setup lang="ts">`; Vue 3.5.