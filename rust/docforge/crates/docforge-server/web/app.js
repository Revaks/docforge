(() => {
  "use strict";

  const app = document.getElementById("app");
  const state = {
    authenticated: false,
    busy: false,
    page: "convert",
    data: { settings: { defaultLanguage: "ru,en" }, documents: [], uploads: [], jobs: [] },
    system: null,
    currentDocument: null,
    loadingDocument: null,
    revisions: [],
    draft: new Map(),
    dirty: false,
    saving: false,
    autosaveTimer: null,
    pollTimer: null,
    toastTimer: null,
    eventSources: new Map(),
    lastUpload: null,
    mobileNavOpen: false,
  };

  const pages = {
    convert: { title: "Convert", eyebrow: "Document workflow", copy: "Turn text-based PDFs and DOCX files into clean, editable formats." },
    digitize: { title: "Digitize", eyebrow: "OCR workspace", copy: "Recognize scanned pages and create searchable PDF and editable DOCX outputs." },
    compare: { title: "Compare", eyebrow: "Review changes", copy: "Compare document text and, optionally, page images side by side." },
    jobs: { title: "Jobs", eyebrow: "Activity center", copy: "Track background work, progress, results and downloadable files." },
    settings: { title: "Settings", eyebrow: "Local preferences", copy: "Tune defaults and review which optional tools are available on this computer." },
  };

  const esc = (value) => String(value ?? "").replace(/[&<>"']/g, (character) => ({
    "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
  })[character]);
  const safeId = (value) => /^[0-9a-f]{32}$/i.test(String(value || ""));
  const humanDate = (timestamp) => {
    if (!timestamp) return "—";
    try { return new Date(Number(timestamp)).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }); }
    catch { return "—"; }
  };
  const prettySize = (bytes) => {
    const value = Number(bytes || 0);
    if (value < 1024) return `${value} B`;
    if (value < 1024 * 1024) return `${(value / 1024).toFixed(0)} KB`;
    return `${(value / 1024 / 1024).toFixed(1)} MB`;
  };
  const docById = (id) => state.data.documents.find((document) => document.id === id);
  const jobActive = (job) => job && (job.status === "queued" || job.status === "running");
  const activeJobCount = () => state.data.jobs.filter(jobActive).length;
  const sameJson = (left, right) => JSON.stringify(left) === JSON.stringify(right);

  async function api(path, options = {}) {
    const headers = new Headers(options.headers || {});
    let body = options.body;
    if (body !== undefined && !(body instanceof FormData) && typeof body !== "string") {
      body = JSON.stringify(body);
      headers.set("Content-Type", "application/json");
    }
    const response = await fetch(path, {
      ...options,
      body,
      headers,
      credentials: "same-origin",
      cache: "no-store",
    });
    if (response.status === 204) return null;
    const contentType = response.headers.get("content-type") || "";
    const value = contentType.includes("application/json") ? await response.json() : await response.text();
    if (!response.ok) {
      const message = value && typeof value === "object" ? value.error : String(value || response.statusText);
      const error = new Error(message || `Request failed (${response.status})`);
      error.status = response.status;
      throw error;
    }
    return value;
  }

  function getRoute() {
    const fragment = decodeURIComponent(location.hash.replace(/^#/, "") || "convert");
    const [page, ...parts] = fragment.split("/");
    if (page === "editor" && safeId(parts[0])) return { page: "editor", id: parts[0] };
    return { page: Object.hasOwn(pages, page) ? page : "convert", id: null };
  }

  function routeLink(page, label, icon, count = null) {
    const active = state.page === page ? " active" : "";
    return `<a class="nav-link${active}" href="#${page}" data-nav="${page}"><span class="nav-icon" aria-hidden="true">${icon}</span><span>${label}</span>${count !== null && count > 0 ? `<span class="nav-count">${count > 99 ? "99+" : count}</span>` : ""}</a>`;
  }

  function renderLogin(errorText = "") {
    app.innerHTML = `
      <div class="login-shell">
        <section class="login-intro">
          <div class="login-brand"><span class="brand-mark">D</span><div><strong>DocForge</strong><small>Local document studio</small></div></div>
          <div class="login-copy"><p class="eyebrow">Private by design</p><h1>Your documents stay on this computer.</h1><p>Convert, digitize, compare and edit files in a focused workspace. DocForge runs locally and does not upload your documents to a cloud service.</p><div class="login-features"><span>Offline-first</span><span>PDF · DOCX · EPUB</span><span>Local OCR</span></div></div>
          <div class="footer-note" style="color:#8296a7">The web interface is served by your local DocForge process.</div>
        </section>
        <section class="login-panel"><form class="login-card" id="login-form">
          <div class="login-lock" aria-hidden="true">⌑</div><h2>Unlock your workspace</h2><p>Paste the local access token printed by <code>docforge ui</code>. When launched from a token link, this step completes automatically.</p>
          <div class="field"><label for="access-token">Local access token</label><input class="input" id="access-token" name="token" type="password" autocomplete="current-password" placeholder="Paste token" required></div>
          <button class="button" type="submit" id="login-submit">Continue <span class="arrow">→</span></button>
          <div class="login-error${errorText ? " visible" : ""}" id="login-error">${esc(errorText)}</div>
          <hr class="card-rule"><p class="footer-note">This token is exchanged for an HttpOnly cookie. It is not stored in browser local storage.</p>
        </form></section>
      </div>`;
    const form = document.getElementById("login-form");
    form.addEventListener("submit", async (event) => {
      event.preventDefault();
      await exchangeToken(document.getElementById("access-token").value.trim());
    });
    if (errorText) document.getElementById("access-token").focus();
  }

  function safeInitialRoute(value) {
    const route = String(value || "convert");
    if (route.startsWith("editor/")) {
      const id = route.slice("editor/".length);
      return safeId(id) ? `editor/${id}` : "convert";
    }
    return Object.hasOwn(pages, route) ? route : "convert";
  }

  async function exchangeToken(token, nextRoute = "convert") {
    if (!token) return;
    const button = document.getElementById("login-submit");
    const error = document.getElementById("login-error");
    if (button) button.disabled = true;
    if (error) { error.textContent = ""; error.classList.remove("visible"); }
    try {
      await api("/api/session", { method: "POST", body: { token } });
      history.replaceState(null, "", `${location.pathname}${location.search}#${safeInitialRoute(nextRoute)}`);
      await bootstrapAuthenticated();
    } catch (cause) {
      if (button) button.disabled = false;
      if (error) { error.textContent = cause.message || "Token was not accepted."; error.classList.add("visible"); }
    }
  }

  async function bootstrap() {
    const fragment = location.hash.replace(/^#/, "");
    if (fragment.startsWith("token=")) {
      const params = new URLSearchParams(fragment);
      const token = params.get("token") || "";
      const nextRoute = params.get("route") || "convert";
      history.replaceState(null, "", `${location.pathname}${location.search}#convert`);
      renderLogin();
      await exchangeToken(token, nextRoute);
      return;
    }
    try {
      await bootstrapAuthenticated();
    } catch (error) {
      if (error.status === 401) renderLogin();
      else renderLogin(error.message || "Could not connect to the local server.");
    }
  }

  async function bootstrapAuthenticated() {
    state.authenticated = true;
    await refreshData();
    const route = getRoute();
    state.page = route.page;
    render();
    startPollLoop();
    updateEventSources();
  }

  async function refreshData() {
    const [appData, documents, uploads, jobs, system] = await Promise.all([
      api("/api/state"),
      api("/api/documents"),
      api("/api/uploads"),
      api("/api/jobs"),
      api("/api/system"),
    ]);
    const nextData = {
      ...state.data,
      ...appData,
      documents: documents.documents || [],
      uploads: uploads.uploads || [],
      jobs: jobs.jobs || [],
    };
    const changed = {
      documents: !sameJson(state.data.documents, nextData.documents),
      uploads: !sameJson(state.data.uploads, nextData.uploads),
      jobs: !sameJson(state.data.jobs, nextData.jobs),
      settings: !sameJson(state.data.settings, nextData.settings),
      system: !sameJson(state.system, system),
    };
    state.data = nextData;
    state.system = system;
    if (changed.jobs) updateEventSources();
    if (state.authenticated) syncVisiblePage(changed);
  }

  function updateNavBadge() {
    const link = document.querySelector('[data-nav="jobs"]');
    if (!link) return;
    let badge = link.querySelector(".nav-count");
    if (activeJobCount() === 0) { badge?.remove(); return; }
    if (!badge) {
      badge = document.createElement("span");
      badge.className = "nav-count";
      link.appendChild(badge);
    }
    badge.textContent = activeJobCount() > 99 ? "99+" : String(activeJobCount());
  }

  function syncVisiblePage(changed) {
    if (changed.jobs) updateNavBadge();
    const page = getRoute().page;
    if (page === "convert" && (changed.documents || changed.jobs)) syncConvertPage(changed);
    if (page === "digitize" && (changed.uploads || changed.jobs)) syncDigitizePage(changed);
    if (page === "compare" && (changed.documents || changed.jobs)) syncComparePage(changed);
    if (page === "jobs" && changed.jobs) syncJobsPage();
    if (page === "settings" && (changed.settings || changed.system)) syncSettingsPage(changed);
  }

  function startPollLoop() {
    clearTimeout(state.pollTimer);
    const poll = async () => {
      if (!state.authenticated) return;
      try { await refreshData(); }
      catch (error) {
        if (error.status === 401) { state.authenticated = false; renderLogin(); return; }
      }
      state.pollTimer = setTimeout(poll, activeJobCount() ? 1100 : 4500);
    };
    state.pollTimer = setTimeout(poll, activeJobCount() ? 900 : 4500);
  }

  function updateEventSources() {
    if (!state.authenticated) return;
    const activeIds = new Set(state.data.jobs.filter(jobActive).map((job) => job.id));
    for (const [id, source] of state.eventSources) {
      if (!activeIds.has(id)) { source.close(); state.eventSources.delete(id); }
    }
    for (const id of activeIds) {
      if (state.eventSources.has(id) || !safeId(id)) continue;
      const source = new EventSource(`/api/jobs/${id}/events`);
      source.addEventListener("job", (event) => {
        try {
          const job = JSON.parse(event.data);
          const current = state.data.jobs.find((item) => item.id === job.id);
          if (sameJson(current, job)) return;
          state.data.jobs = [...state.data.jobs.filter((item) => item.id !== job.id), job]
            .sort((left, right) => Number(right.createdAt || 0) - Number(left.createdAt || 0));
          syncVisiblePage({ jobs: true });
          updateEventSources();
        } catch { /* A malformed event is ignored; polling will refresh the job. */ }
      });
      source.onerror = () => {
        source.close();
        state.eventSources.delete(id);
      };
      state.eventSources.set(id, source);
    }
  }

  function shell(content) {
    const pageInfo = state.page === "editor" ? { title: "Editor", eyebrow: "Document workspace", copy: "Edit paragraphs, review changes and export your document." } : pages[state.page] || pages.convert;
    const route = getRoute();
    const activeCount = activeJobCount();
    app.innerHTML = `
      <div class="app-shell">
        <aside class="sidebar${state.mobileNavOpen ? " open" : ""}" id="sidebar">
          <a class="brand" href="#convert"><span class="brand-mark small">D</span><span class="brand-copy"><strong>DocForge</strong><span>Local document studio</span></span></a>
          <div class="nav-label">Workspace</div>
          <nav class="nav-list" aria-label="Main navigation">
            ${routeLink("convert", "Convert", "⇄")}
            ${routeLink("digitize", "Digitize", "⌕")}
            ${routeLink("compare", "Compare", "≋")}
            ${routeLink("jobs", "Jobs", "◷", activeCount)}
          </nav>
          <div class="nav-label" style="margin-top:24px">Manage</div>
          <nav class="nav-list" aria-label="Management">
            ${route.page === "editor" ? `<a class="nav-link active" href="#editor/${esc(route.id)}"><span class="nav-icon">✎</span><span>Editor</span></a>` : ""}
            ${routeLink("settings", "Settings", "⚙")}
          </nav>
          <div class="sidebar-bottom"><div class="local-card"><div class="local-card-top"><span class="online-dot"></span>Running locally</div><p>Your files stay in the DocForge data directory on this computer.</p></div><div class="sidebar-footer">DocForge ${esc(state.data.version || "")} · Private workspace</div></div>
        </aside>
        <div class="main-column">
          <header class="topbar"><div class="topbar-left"><button class="mobile-menu" id="mobile-menu" aria-label="Toggle navigation">☰</button><span class="topbar-title">${esc(pageInfo.title)}</span><span class="breadcrumb-sep">/</span><span class="topbar-context">${esc(pageInfo.eyebrow)}</span></div><div class="topbar-right"><span class="local-badge"><span class="online-dot"></span>LOCAL ONLY</span><span class="avatar" title="Single-user local workspace">DF</span></div></header>
          <main class="page-wrap" id="page-content">${content}</main>
        </div>
      </div><div class="toast-stack" id="toast-stack" aria-live="polite"></div>`;
    document.getElementById("mobile-menu")?.addEventListener("click", () => {
      state.mobileNavOpen = !state.mobileNavOpen;
      document.getElementById("sidebar")?.classList.toggle("open", state.mobileNavOpen);
    });
    document.querySelectorAll("[data-nav]").forEach((link) => link.addEventListener("click", () => { state.mobileNavOpen = false; }));
  }

  function pageHeader(title, description, action = "") {
    return `<div class="page-heading"><div><p class="eyebrow">${esc(pages[state.page]?.eyebrow || "Document workspace")}</p><h1>${esc(title)}</h1><p class="heading-copy">${esc(description)}</p></div>${action ? `<div class="heading-actions">${action}</div>` : ""}</div>`;
  }

  function emptyState(icon, title, description) {
    return `<div class="empty-state"><span class="empty-icon" aria-hidden="true">${icon}</span><strong>${esc(title)}</strong><span>${esc(description)}</span></div>`;
  }

  function docOptions(selected = "", placeholder = "Choose a document") {
    const options = state.data.documents.map((document) => `<option value="${esc(document.id)}"${document.id === selected ? " selected" : ""}>${esc(document.title || document.name)} · ${esc(document.kind.toUpperCase())}</option>`).join("");
    return `<option value="">${esc(placeholder)}</option>${options}`;
  }

  function uploadPanel(kind = "document") {
    const allowed = ".pdf,.docx,.png,.jpg,.jpeg,.tif,.tiff,.bmp,.webp";
    return `<form class="card" id="upload-form" enctype="multipart/form-data"><div class="card-header"><div><h2 class="card-title">Add a ${kind}</h2><p class="card-subtitle">Files are parsed and stored in your local data directory.</p></div><span class="pill">64 MiB max</span></div><div class="card-body"><label class="drop-zone" id="drop-zone"><span><span class="drop-icon">↑</span><strong>Choose a file or drop it here</strong><p>PDF, DOCX, PNG, JPEG, TIFF, BMP or WebP</p><span class="button secondary small">Browse files</span></span><input id="upload-file" name="file" type="file" accept="${allowed}" required></label><div class="field" style="margin-top:13px"><label for="upload-language">Document language</label><input class="input" id="upload-language" name="language" value="${esc(state.data.settings?.defaultLanguage || "ru,en")}" maxlength="64"><span class="help-text">Used as document metadata; OCR language models are configured separately by Tesseract.</span></div><progress class="upload-progress" id="upload-progress" max="100" value="0" hidden></progress><div class="upload-status" id="upload-status" aria-live="polite"></div><div class="form-actions"><button class="button" type="submit">Upload and parse <span class="arrow">→</span></button></div></div></form>`;
  }

  function renderConvert() {
    const docs = state.data.documents;
    const totalPages = docs.reduce((total, document) => total + Number(document.pageCount || 0), 0);
    const actions = `<a class="button secondary" href="#digitize">Digitize a scan <span class="arrow">→</span></a>`;
    return `${pageHeader("Convert with confidence", "A calm workspace for turning text-based PDFs into editable documents, or exporting an edited document to another format.", actions)}
      <div class="grid three" style="margin-bottom:16px">
        <div class="card stat-card"><span class="stat-icon">▤</span><div class="stat-label">Saved documents</div><div class="stat-value" id="convert-document-count">${docs.length}</div><div class="stat-hint">Available in your local library</div></div>
        <div class="card stat-card"><span class="stat-icon">▥</span><div class="stat-label">Pages indexed</div><div class="stat-value" id="convert-page-count">${totalPages}</div><div class="stat-hint">Text layer and metadata preserved</div></div>
        <div class="card stat-card"><span class="stat-icon">◷</span><div class="stat-label">Active jobs</div><div class="stat-value" id="convert-active-job-count">${activeJobCount()}</div><div class="stat-hint">Progress continues in the background</div></div>
      </div>
      <div class="grid main-side">
        <div class="grid">
          <section class="card"><div class="card-header"><div><h2 class="card-title">Create a conversion</h2><p class="card-subtitle">Export a saved document to DOCX, EPUB or PDF.</p></div><span class="pill">Background job</span></div><div class="card-body"><div class="form-row"><div class="field"><label for="convert-document">Document</label><select class="select" id="convert-document">${docOptions()}</select></div><div class="field"><label for="convert-format">Export format</label><select class="select" id="convert-format"><option value="docx">DOCX · editable Word document</option><option value="epub">EPUB · e-reader format</option><option value="pdf">PDF · requires LibreOffice</option></select></div></div><div class="form-actions"><button class="button" id="run-convert" ${docs.length ? "" : "disabled"}>Start conversion <span class="arrow">→</span></button><a class="button ghost" href="#jobs">View job activity</a></div><div id="convert-empty-state" style="margin-top:16px" ${docs.length ? "hidden" : ""}>${emptyState("＋", "Start by adding a document", "Upload a PDF or DOCX below. Your document will appear here and in the editor.")}</div></div></section>
          <section class="card"><div class="card-header"><div><h2 class="card-title">Your document library</h2><p class="card-subtitle" id="convert-library-count">${docs.length} ${docs.length === 1 ? "document" : "documents"} stored locally.</p></div><a class="link" id="convert-open-latest" href="${docs.length ? `#editor/${esc(docs[0].id)}` : "#convert"}" ${docs.length ? "" : "hidden"}>Open latest</a></div><div class="card-body"><div id="convert-document-list">${renderDocumentList(docs, 5)}</div></div></section>
        </div>
        ${uploadPanel("document")}
      </div>`;
  }

  function renderDigitize() {
    const uploads = state.data.uploads.filter((upload) => upload.extension !== "docx");
    const recent = state.data.jobs.filter((job) => job.kind === "digitize").slice(0, 3);
    return `${pageHeader("Bring scans to life", "Run OCR against scanned PDFs or images, then download a searchable PDF and an editable DOCX.", `<a class="button secondary" href="#jobs">Open job center <span class="arrow">→</span></a>`)}
      <div class="grid main-side">
        <div class="grid">
          <section class="card"><div class="card-header"><div><h2 class="card-title">Digitization settings</h2><p class="card-subtitle">Choose an uploaded scan and OCR language hints.</p></div><span class="pill">Tesseract OCR</span></div><div class="card-body"><div class="field"><label for="digitize-upload">Source scan</label><select class="select" id="digitize-upload"><option value="">${uploads.length ? "Choose a scan" : "Upload a scan first"}</option>${uploads.map((upload) => `<option value="${esc(upload.id)}">${esc(upload.name)} · ${prettySize(upload.size)}</option>`).join("")}</select><span class="help-text">The upload is also added to your document library for review.</span></div><div class="form-row"><div class="field"><label for="digitize-language">OCR languages</label><input class="input" id="digitize-language" value="${esc(state.data.settings?.defaultLanguage || "ru,en")}" maxlength="64"><span class="help-text">For example: ru,en</span></div><div class="field"><label for="digitize-dpi">Render resolution</label><select class="select" id="digitize-dpi"><option value="150">150 DPI · faster</option><option value="200" selected>200 DPI · balanced</option><option value="300">300 DPI · detailed</option></select></div></div><div class="form-actions"><button class="button" id="run-digitize" ${uploads.length ? "" : "disabled"}>Start OCR <span class="arrow">→</span></button></div><div class="notice warning" style="margin-top:15px">Tesseract and the requested language packs must already be installed. DocForge does not download OCR tools or models.</div></div></section>
          <section class="card"><div class="card-header"><div><h2 class="card-title">Recent digitization jobs</h2><p class="card-subtitle">Searchable PDF and DOCX exports appear when a job completes.</p></div></div><div class="card-body" id="digitize-job-list">${recentJobList(recent, "⌕", "No OCR jobs yet", "Upload a scan and start a digitization job to see progress here.")}</div></section>
        </div>
        ${uploadPanel("scan")}
      </div>`;
  }

  function renderCompare() {
    const docs = state.data.documents;
    const compareJobs = state.data.jobs.filter((job) => job.kind === "compare").slice(0, 3);
    return `${pageHeader("Compare documents", "Review paragraph-level differences and optionally compare corresponding rasterized pages.", `<a class="button secondary" href="#jobs">View comparisons <span class="arrow">→</span></a>`)}
      <div class="grid main-side">
        <div class="grid">
          <section class="card"><div class="card-header"><div><h2 class="card-title">Set up a comparison</h2><p class="card-subtitle">Choose two documents already in your library.</p></div><span class="pill">Text diff</span></div><div class="card-body"><div class="form-row"><div class="field"><label for="compare-a">Document A · before</label><select class="select" id="compare-a">${docOptions()}</select></div><div class="field"><label for="compare-b">Document B · after</label><select class="select" id="compare-b">${docOptions()}</select></div></div><label class="checkbox-row"><input id="compare-pages" type="checkbox"> Include page image similarity <span class="help-text">PDFs use PDFium; DOCX page render requires LibreOffice.</span></label><div class="form-actions"><button class="button" id="run-compare" ${docs.length < 2 ? "disabled" : ""}>Compare documents <span class="arrow">→</span></button></div><div id="compare-empty-state" style="margin-top:15px" ${docs.length >= 2 ? "hidden" : ""}>${emptyState("≋", "Add two documents to compare", "Upload two files using the panel to the right. Text comparison does not require OCR.")}</div></div></section>
          <section class="card"><div class="card-header"><div><h2 class="card-title">Recent comparisons</h2><p class="card-subtitle">Each comparison produces a JSON and a self-contained HTML report.</p></div></div><div class="card-body" id="compare-job-list">${recentJobList(compareJobs, "≋", "No comparisons yet", "Your comparison reports will be available here and in Jobs.")}</div></section>
        </div>
        ${uploadPanel("document")}
      </div>`;
  }

  function renderDocumentList(documents, limit = 20) {
    if (!documents.length) return emptyState("▤", "Your library is empty", "Upload a PDF, DOCX or image to create your first local document.");
    return `<div class="list">${documents.slice(0, limit).map((document) => `<div class="list-row"><span class="file-icon">${esc(document.kind || "DOC")}</span><div class="list-main"><p class="list-title" title="${esc(document.title || document.name)}">${esc(document.title || document.name)}</p><p class="list-meta">${esc(document.pageCount || 0)} pages · ${esc(document.blockCount || 0)} blocks · updated ${esc(humanDate(document.updatedAt))}</p></div><div class="list-actions"><a class="button secondary small" href="#editor/${esc(document.id)}">Edit</a></div></div>`).join("")}</div>`;
  }

  function jobStatus(job) {
    const status = ["queued", "running", "done", "failed"].includes(job.status) ? job.status : "failed";
    return `<span class="status-pill ${status}"><span class="status-dot"></span>${esc(status)}</span>`;
  }

  function jobLabel(job) {
    const labels = { convert: "Conversion", export: "Export", digitize: "Digitization", compare: "Comparison" };
    return labels[job.kind] || "Document task";
  }

  function jobFiles(job) {
    if (!Array.isArray(job.files) || !job.files.length) return "";
    return `<div class="job-files">${job.files.map((file) => `<a class="button secondary small" href="/api/jobs/${encodeURIComponent(job.id)}/download?file=${encodeURIComponent(file.name)}" download>${esc(file.name)} <span class="arrow">↓</span></a>`).join("")}</div>`;
  }

  function compareJobResult(job) {
    const diff = job.output?.diff;
    if (!diff?.summary) return "";
    const summary = diff.summary;
    const entries = (diff.entries || []).slice(0, 5);
    const marker = { added: "+", removed: "−", changed: "~", equal: "·" };
    const rows = entries.map((entry) => `<div class="diff-row ${esc(entry.op)}"><span class="diff-marker">${marker[entry.op] || "·"}</span><div class="diff-cell before">${esc(entry.before || "")}</div><div class="diff-cell after">${esc(entry.after || "")}</div></div>`).join("");
    const pages = Array.isArray(job.output.pages) ? job.output.pages.slice(0, 5).map((page) => `<div class="page-sim-row"><span>Page ${esc(page.page)}</span><progress max="100" value="${Math.max(0, Math.min(100, Number(page.similarity || 0)))}"></progress><strong>${esc(Number(page.similarity || 0).toFixed(1))}%</strong></div>`).join("") : "";
    return `<div class="compare-result"><div class="notice">Text similarity <strong>${esc(Number(summary.similarity_percent ?? summary.similarityPercent ?? 0).toFixed(1))}%</strong> · ${esc(summary.added)} added · ${esc(summary.removed)} removed · ${esc(summary.changed)} changed</div>${rows}${(diff.entries || []).length > entries.length ? `<span class="help-text">Showing ${entries.length} of ${diff.entries.length} diff rows. Download the reports for the full comparison.</span>` : ""}${pages}</div>`;
  }

  function jobRow(job) {
    const percent = Math.max(0, Math.min(100, Number(job.progress || 0)));
    const title = job.input?.target ? `Export to ${String(job.input.target).toUpperCase()}` : jobLabel(job);
    const digitizedDocument = safeId(job.output?.documentId) ? `<a class="button secondary small" href="#editor/${encodeURIComponent(job.output.documentId)}">Open OCR document</a>` : "";
    const cancel = jobActive(job) ? `<button class="button danger small" data-cancel-job="${esc(job.id)}">Cancel</button>` : "";
    return `<div class="job-card" data-job-card="${esc(job.id)}"><div class="job-top"><div><h3 class="job-name">${esc(title)}</h3><p class="job-stage">${esc(job.stage || job.status || "Queued")}</p></div>${jobStatus(job)}</div><div class="progress-line"><progress max="100" value="${percent}" aria-label="${percent}% complete"></progress><span class="progress-label">${percent}%</span></div>${job.error ? `<div class="job-error">${esc(job.error)}</div>` : ""}${compareJobResult(job)}${jobFiles(job)}${digitizedDocument}${cancel ? `<div class="form-actions">${cancel}</div>` : ""}<div class="job-meta">Started ${esc(humanDate(job.createdAt))} · ID ${esc(String(job.id || "").slice(0, 8))}</div></div>`;
  }

  function renderJobs() {
    const jobs = state.data.jobs;
    const active = jobs.filter(jobActive);
    const finished = jobs.filter((job) => !jobActive(job));
    const content = jobsList(jobs);
    return `${pageHeader("Work in progress", "Every conversion, OCR run and comparison is stored locally and can be checked here.", `<button class="button secondary" id="refresh-jobs">Refresh activity <span class="arrow">↻</span></button>`)}
      <div class="grid three" style="margin-bottom:17px"><div class="card stat-card"><span class="stat-icon">◷</span><div class="stat-label">Active</div><div class="stat-value" id="jobs-active-count">${active.length}</div><div class="stat-hint">Queued or running now</div></div><div class="card stat-card"><span class="stat-icon">✓</span><div class="stat-label">Finished</div><div class="stat-value" id="jobs-finished-count">${finished.length}</div><div class="stat-hint">Completed or failed</div></div><div class="card stat-card"><span class="stat-icon">↓</span><div class="stat-label">Available files</div><div class="stat-value" id="jobs-file-count">${jobs.reduce((sum, job) => sum + (job.files?.length || 0), 0)}</div><div class="stat-hint">Download results from each job</div></div></div>
      <section class="card"><div class="card-header"><div><h2 class="card-title">Recent activity</h2><p class="card-subtitle">Live updates use server-sent events, with a lightweight status refresh as fallback.</p></div></div><div class="card-body" id="jobs-list">${content}</div></section>`;
  }

  function jobsList(jobs) {
    return jobs.length
      ? `<div class="grid two">${jobs.map(jobRow).join("")}</div>`
      : emptyState("◷", "No jobs yet", "Conversions, OCR runs and comparisons will appear here with progress and downloads.");
  }

  function recentJobList(jobs, icon, title, description) {
    return jobs.length
      ? `<div class="list">${jobs.map(jobRow).join("")}</div>`
      : emptyState(icon, title, description);
  }

  function setText(id, value) {
    const element = document.getElementById(id);
    if (element) element.textContent = String(value);
  }

  function updateDocumentSelect(id) {
    const select = document.getElementById(id);
    if (!select) return;
    const selected = select.value;
    select.innerHTML = docOptions();
    select.value = state.data.documents.some((document) => document.id === selected) ? selected : "";
  }

  function syncConvertPage(changed) {
    if (changed.documents) {
      const documents = state.data.documents;
      setText("convert-document-count", documents.length);
      setText("convert-page-count", documents.reduce((total, item) => total + Number(item.pageCount || 0), 0));
      updateDocumentSelect("convert-document");
      const button = document.getElementById("run-convert");
      if (button) button.disabled = documents.length === 0;
      const empty = document.getElementById("convert-empty-state");
      if (empty) empty.hidden = documents.length > 0;
      const count = document.getElementById("convert-library-count");
      if (count) count.textContent = `${documents.length} ${documents.length === 1 ? "document" : "documents"} stored locally.`;
      const list = document.getElementById("convert-document-list");
      if (list) list.innerHTML = renderDocumentList(documents, 5);
      const latest = document.getElementById("convert-open-latest");
      if (latest) {
        latest.hidden = documents.length === 0;
        latest.href = documents.length ? `#editor/${encodeURIComponent(documents[0].id)}` : "#convert";
      }
    }
    if (changed.jobs) setText("convert-active-job-count", activeJobCount());
  }

  function syncDigitizePage(changed) {
    if (changed.uploads) {
      const uploads = state.data.uploads.filter((upload) => upload.extension !== "docx");
      const select = document.getElementById("digitize-upload");
      if (select) {
        const selected = select.value;
        select.innerHTML = `<option value="">${uploads.length ? "Choose a scan" : "Upload a scan first"}</option>${uploads.map((upload) => `<option value="${esc(upload.id)}">${esc(upload.name)} · ${prettySize(upload.size)}</option>`).join("")}`;
        select.value = uploads.some((upload) => upload.id === selected) ? selected : "";
      }
      const button = document.getElementById("run-digitize");
      if (button) button.disabled = uploads.length === 0;
    }
    if (changed.jobs) {
      const recent = state.data.jobs.filter((job) => job.kind === "digitize").slice(0, 3);
      const list = document.getElementById("digitize-job-list");
      if (list) list.innerHTML = recentJobList(recent, "⌕", "No OCR jobs yet", "Upload a scan and start a digitization job to see progress here.");
    }
  }

  function syncComparePage(changed) {
    if (changed.documents) {
      updateDocumentSelect("compare-a");
      updateDocumentSelect("compare-b");
      const button = document.getElementById("run-compare");
      if (button) button.disabled = state.data.documents.length < 2;
      const empty = document.getElementById("compare-empty-state");
      if (empty) empty.hidden = state.data.documents.length >= 2;
    }
    if (changed.jobs) {
      const recent = state.data.jobs.filter((job) => job.kind === "compare").slice(0, 3);
      const list = document.getElementById("compare-job-list");
      if (list) list.innerHTML = recentJobList(recent, "≋", "No comparisons yet", "Your comparison reports will be available here and in Jobs.");
    }
  }

  function syncJobsPage() {
    const jobs = state.data.jobs;
    setText("jobs-active-count", jobs.filter(jobActive).length);
    setText("jobs-finished-count", jobs.filter((job) => !jobActive(job)).length);
    setText("jobs-file-count", jobs.reduce((sum, job) => sum + (job.files?.length || 0), 0));
    const list = document.getElementById("jobs-list");
    if (list) list.innerHTML = jobsList(jobs);
  }

  function syncSettingsPage(changed) {
    const language = document.getElementById("settings-language");
    if (changed.settings && language && language.dataset.dirty !== "true") {
      language.value = state.data.settings?.defaultLanguage || "ru,en";
    }
    if (changed.system) {
      const tools = state.system?.tools || {};
      const list = document.getElementById("settings-tool-list");
      if (list) {
        list.innerHTML = `${renderToolItem("Tesseract OCR", tools.tesseract)}${renderToolItem("LibreOffice", tools.soffice)}${renderToolItem("EPUBCheck", tools.epubcheck)}${renderToolItem("Java runtime", tools.java)}`;
      }
      const font = document.getElementById("settings-font-status");
      if (font) font.innerHTML = renderFontStatus(tools.cyrillicFont);
    }
  }

  function renderToolItem(label, available) {
    return `<div class="tool-item"><span>${esc(label)}</span><span class="tool-state${available ? " available" : ""}">${available ? `<span class="online-dot"></span>Available` : "Not found"}</span></div>`;
  }

  function renderFontStatus(font) {
    return font
      ? `<p class="help-text" style="margin-top:12px">Searchable PDF font: ${esc(font)}</p>`
      : `<div class="notice warning" style="margin-top:12px">No common Cyrillic TrueType font was detected. Searchable PDF export may need DOCFORGE_FONT_PATH.</div>`;
  }

  function renderSettings() {
    const tools = state.system?.tools || {};
    return `${pageHeader("Your local defaults", "Preferences and diagnostics are kept with your local DocForge installation.")}
      <div class="grid main-side"><section class="card"><div class="card-header"><div><h2 class="card-title">Document preferences</h2><p class="card-subtitle">These defaults are used for new documents and OCR jobs.</p></div><span class="pill">Saved locally</span></div><div class="card-body"><form id="settings-form"><div class="field"><label for="settings-language">Default language hints</label><input class="input" id="settings-language" name="defaultLanguage" value="${esc(state.data.settings?.defaultLanguage || "ru,en")}" maxlength="64"><span class="help-text">A short BCP-47 list such as ru,en. OCR language packs still need to be installed separately.</span></div><div class="form-actions"><button class="button" type="submit">Save preferences</button></div></form><hr class="card-rule"><div class="notice">DocForge listens on 127.0.0.1 and keeps documents in its local data directory. No remote service or cloud storage is used.</div></div></section>
      <section class="card"><div class="card-header"><div><h2 class="card-title">Optional tools</h2><p class="card-subtitle">Unavailable tools disable only the features that need them.</p></div></div><div class="card-body"><div class="tool-list" id="settings-tool-list">${renderToolItem("Tesseract OCR", tools.tesseract)}${renderToolItem("LibreOffice", tools.soffice)}${renderToolItem("EPUBCheck", tools.epubcheck)}${renderToolItem("Java runtime", tools.java)}</div><div id="settings-font-status">${renderFontStatus(tools.cyrillicFont)}</div></div></section></div>`;
  }

  function renderEditorLoading() {
    if (state.loadingDocument) {
      return `${pageHeader("Opening document", "Loading the saved document and revision history.")}<section class="card"><div class="card-body"><div class="empty-state" role="status"><span class="empty-icon">◌</span><strong>Loading editor…</strong><span>Reading the document from your local workspace.</span></div></div></section>`;
    }
    return `${pageHeader("Open a document", "Select a saved file from Convert or upload one to begin editing.")}<section class="card"><div class="card-body">${emptyState("✎", "Choose a document to edit", "Your editable paragraphs and revision history live in your local document library.")}<div style="margin-top:18px">${renderDocumentList(state.data.documents, 12)}</div></div></section>`;
  }

  function blockDraft(block) {
    return state.draft.has(block.id) ? state.draft.get(block.id) : block.text;
  }

  function renderEditor() {
    const document = state.currentDocument;
    if (!document) return renderEditorLoading();
    const spec = document.spec || {};
    const pagesHtml = (spec.pages || []).map((page, pageIndex) => {
      const blocks = page.blocks || [];
      return `<section class="editor-page"><div class="editor-page-head"><strong>Page ${Number(page.index ?? pageIndex) + 1}</strong><span>${blocks.length} ${blocks.length === 1 ? "block" : "blocks"}</span></div>${blocks.length ? blocks.map((block, index) => `<div class="block-editor"><span class="block-number">${String(index + 1).padStart(2, "0")}</span><div class="block-content"><div class="block-meta"><span class="block-kind">${esc(block.kind || "paragraph")}</span><span class="block-id">${esc(block.id)}</span></div><textarea class="block-text" data-block-id="${esc(block.id)}" aria-label="Edit paragraph ${index + 1}">${esc(blockDraft(block))}</textarea></div></div>`).join("") : `<div class="card-body">${emptyState("∅", "No text blocks on this page", "This page may be a scan. Use Digitize to recognize text.")}</div>`}</section>`;
    }).join("");
    const revisions = state.revisions;
    const dirtyClass = state.dirty ? " dirty" : " saved";
    const saveLabel = state.saving ? "Saving…" : state.dirty ? "Unsaved changes" : "All changes saved";
    return `${pageHeader("Edit your document", "Make paragraph-level text changes without moving the original block geometry.", `<a class="button secondary" href="#convert">Back to library</a>`)}
      <div class="grid main-side"><div><div class="card" style="margin-bottom:15px"><div class="card-body"><div class="editor-toolbar"><div class="editor-toolbar-left"><span class="pill">${esc(document.kind.toUpperCase())}</span><span class="save-state${dirtyClass}" id="save-state">${esc(saveLabel)}</span></div><div class="editor-toolbar-right"><button class="button secondary small" id="export-docx">Export DOCX</button><button class="button secondary small" id="export-pdf">Export PDF</button><button class="button small" id="save-document" ${state.saving ? "disabled" : ""}>Save changes</button></div></div><div class="field"><label for="editor-title">Document title</label><input class="input" id="editor-title" value="${esc(state.draft.get("__title") ?? document.title)}" maxlength="512"></div><div class="help-text">${esc(document.pageCount)} pages · ${esc(document.blockCount)} editable blocks · autosave is enabled</div></div></div>${pagesHtml || emptyState("▤", "No pages available", "This document has no parsed pages to edit.")}</div>
      <aside class="grid"><section class="card"><div class="card-header"><div><h2 class="card-title">Revision history</h2><p class="card-subtitle">Each save stores a snapshot you can restore.</p></div><span class="pill">${revisions.length} saved</span></div><div class="card-body">${revisions.length ? revisions.slice().reverse().map((revision) => `<div class="revision-row"><div class="revision-copy"><strong>${esc(revision.note || "Editor update")}</strong><span>${esc(humanDate(revision.createdAt))} · ${esc(revision.editsCount)} changes</span></div><button class="button secondary small" data-restore-revision="${esc(revision.id)}">Restore</button></div>`).join("") : `<p class="help-text">No revisions yet. Your first save will create a snapshot.</p>`}</div></section>
      <section class="card"><div class="card-header"><div><h2 class="card-title">Export options</h2><p class="card-subtitle">Create a downloadable file from the current saved version.</p></div></div><div class="card-body"><p class="help-text">DOCX and EPUB are generated locally. PDF export requires LibreOffice on this computer.</p><div class="form-actions"><button class="button secondary small" id="export-epub">Export EPUB</button></div></div></section></aside></div>`;
  }

  function render() {
    if (!state.authenticated) return;
    const route = getRoute();
    state.page = route.page;
    if (route.page !== "editor") {
      state.currentDocument = null;
      state.revisions = [];
      state.draft.clear();
      state.dirty = false;
    }
    const content = route.page === "convert" ? renderConvert()
      : route.page === "digitize" ? renderDigitize()
      : route.page === "compare" ? renderCompare()
      : route.page === "jobs" ? renderJobs()
      : route.page === "settings" ? renderSettings()
      : renderEditor();
    shell(content);
    attachHandlers();
    if (route.page === "editor" && route.id && state.currentDocument?.id !== route.id) loadEditor(route.id);
  }

  function notify(message, isError = false) {
    let stack = document.getElementById("toast-stack");
    if (!stack) {
      stack = document.createElement("div");
      stack.id = "toast-stack";
      stack.className = "toast-stack";
      stack.setAttribute("aria-live", "polite");
      app.appendChild(stack);
    }
    const toast = document.createElement("div");
    toast.className = `toast${isError ? " error" : ""}`;
    toast.innerHTML = `<span class="toast-icon">${isError ? "!" : "✓"}</span><span>${esc(message)}</span>`;
    stack.appendChild(toast);
    setTimeout(() => toast.remove(), 4200);
  }

  function attachHandlers() {
    document.getElementById("upload-form")?.addEventListener("submit", (event) => {
      event.preventDefault();
      uploadSelectedFile();
    });
    const input = document.getElementById("upload-file");
    input?.addEventListener("change", () => {
      const file = input.files?.[0];
      const status = document.getElementById("upload-status");
      if (file && status) status.textContent = `${file.name} · ${prettySize(file.size)} selected`;
    });
    const dropZone = document.getElementById("drop-zone");
    dropZone?.addEventListener("dragover", (event) => { event.preventDefault(); dropZone.classList.add("dragover"); });
    dropZone?.addEventListener("dragleave", () => dropZone.classList.remove("dragover"));
    dropZone?.addEventListener("drop", (event) => {
      event.preventDefault();
      dropZone.classList.remove("dragover");
      if (event.dataTransfer?.files?.length && input) {
        input.files = event.dataTransfer.files;
        input.dispatchEvent(new Event("change"));
      }
    });
    document.getElementById("run-convert")?.addEventListener("click", runConvert);
    document.getElementById("run-digitize")?.addEventListener("click", runDigitize);
    document.getElementById("run-compare")?.addEventListener("click", runCompare);
    document.getElementById("refresh-jobs")?.addEventListener("click", () => refreshData().catch((error) => notify(error.message, true)));
    document.getElementById("settings-language")?.addEventListener("input", (event) => {
      event.currentTarget.dataset.dirty = "true";
    });
    document.getElementById("settings-form")?.addEventListener("submit", saveSettings);
    document.getElementById("save-document")?.addEventListener("click", () => saveDocument());
    document.getElementById("editor-title")?.addEventListener("input", () => {
      state.draft.set("__title", document.getElementById("editor-title").value);
      markEditorDirty();
    });
    document.querySelectorAll("[data-block-id]").forEach((textarea) => textarea.addEventListener("input", () => {
      state.draft.set(textarea.dataset.blockId, textarea.value);
      markEditorDirty();
    }));
    document.querySelectorAll("[data-restore-revision]").forEach((button) => button.addEventListener("click", () => restoreRevision(button.dataset.restoreRevision)));
    document.getElementById("export-docx")?.addEventListener("click", () => exportDocument("docx"));
    document.getElementById("export-pdf")?.addEventListener("click", () => exportDocument("pdf"));
    document.getElementById("export-epub")?.addEventListener("click", () => exportDocument("epub"));
  }

  async function uploadSelectedFile() {
    const input = document.getElementById("upload-file");
    const file = input?.files?.[0];
    if (!file) { notify("Choose a file to upload first.", true); return; }
    if (file.size > 64 * 1024 * 1024) { notify("This file is larger than the 64 MiB limit.", true); return; }
    const status = document.getElementById("upload-status");
    const progress = document.getElementById("upload-progress");
    const form = new FormData();
    form.append("file", file, file.name);
    form.append("language", document.getElementById("upload-language")?.value || "ru,en");
    if (status) status.textContent = "Uploading and parsing locally…";
    if (progress) { progress.hidden = false; progress.value = 0; }
    const xhr = new XMLHttpRequest();
    xhr.open("POST", "/api/uploads");
    xhr.withCredentials = true;
    xhr.upload.onprogress = (event) => {
      if (progress && event.lengthComputable) progress.value = Math.round(event.loaded / event.total * 100);
      if (status && event.lengthComputable) status.textContent = `Uploading ${Math.round(event.loaded / event.total * 100)}%…`;
    };
    xhr.onerror = () => { if (status) status.textContent = "Upload failed. Check that the local server is still running."; notify("Upload request failed.", true); };
    xhr.onload = async () => {
      let value;
      try { value = JSON.parse(xhr.responseText); } catch { value = {}; }
      if (xhr.status < 200 || xhr.status >= 300) {
        if (status) status.textContent = value.error || `Upload failed (${xhr.status}).`;
        notify(value.error || "Upload failed.", true);
        return;
      }
      state.lastUpload = value.upload;
      if (status) status.textContent = `${value.upload.name} added to your local library.`;
      notify(`${value.upload.name} uploaded and parsed.`);
      if (input) input.value = "";
      try { await refreshData(); } catch { /* Existing page remains usable if the refresh races. */ }
    };
    xhr.send(form);
  }

  async function runConvert() {
    const documentId = document.getElementById("convert-document")?.value;
    const target = document.getElementById("convert-format")?.value;
    if (!safeId(documentId)) { notify("Choose a document to convert.", true); return; }
    await createJob({ kind: "convert", documentId, target });
  }

  async function runDigitize() {
    const uploadId = document.getElementById("digitize-upload")?.value;
    const language = document.getElementById("digitize-language")?.value || "ru,en";
    const dpi = Number(document.getElementById("digitize-dpi")?.value || 200);
    if (!safeId(uploadId)) { notify("Upload or select a scan first.", true); return; }
    await createJob({ kind: "digitize", uploadId, language, dpi });
  }

  async function runCompare() {
    const aId = document.getElementById("compare-a")?.value;
    const bId = document.getElementById("compare-b")?.value;
    const pages = !!document.getElementById("compare-pages")?.checked;
    if (!safeId(aId) || !safeId(bId) || aId === bId) { notify("Choose two different documents.", true); return; }
    await createJob({ kind: "compare", aId, bId, pages });
  }

  async function createJob(body) {
    try {
      const response = await api("/api/jobs", { method: "POST", body });
      notify(`${jobLabel(response.job)} queued.`);
      await refreshData();
      location.hash = "#jobs";
    } catch (error) { notify(error.message || "Could not create job.", true); }
  }

  async function cancelJob(id) {
    if (!safeId(id)) return;
    try {
      await api(`/api/jobs/${encodeURIComponent(id)}/cancel`, { method: "POST" });
      notify("Cancellation requested.");
      await refreshData();
    } catch (error) { notify(error.message || "Could not cancel job.", true); }
  }

  async function saveSettings(event) {
    event.preventDefault();
    const defaultLanguage = document.getElementById("settings-language")?.value?.trim() || "";
    try {
      const response = await api("/api/settings", { method: "PATCH", body: { defaultLanguage } });
      state.data.settings = response.settings;
      const languageInput = document.getElementById("settings-language");
      if (languageInput && languageInput.value === defaultLanguage) {
        delete languageInput.dataset.dirty;
      }
      notify("Preferences saved to your local data directory.");
    } catch (error) { notify(error.message || "Could not save settings.", true); }
  }

  async function loadEditor(id) {
    if (!safeId(id) || state.loadingDocument === id) return;
    state.loadingDocument = id;
    state.currentDocument = null;
    render();
    try {
      const [{ document }, revisions] = await Promise.all([
        api(`/api/documents/${encodeURIComponent(id)}`),
        api(`/api/documents/${encodeURIComponent(id)}/revisions`),
      ]);
      if (getRoute().id !== id) return;
      state.currentDocument = document;
      state.revisions = revisions.revisions || [];
      state.draft.clear();
      state.dirty = false;
      render();
    } catch (error) {
      state.currentDocument = null;
      render();
      notify(error.message || "Could not load this document.", true);
    } finally {
      if (state.loadingDocument === id) {
        state.loadingDocument = null;
        if (getRoute().id === id && !state.currentDocument) render();
      }
    }
  }

  function markEditorDirty() {
    state.dirty = true;
    const label = document.getElementById("save-state");
    if (label) { label.textContent = "Unsaved changes"; label.className = "save-state dirty"; }
    clearTimeout(state.autosaveTimer);
    state.autosaveTimer = setTimeout(() => saveDocument(true), 1100);
  }

  async function saveDocument(automatic = false, note = "Editor autosave") {
    const current = state.currentDocument;
    if (!current || state.saving) return;
    const titleInput = documentElement("editor-title");
    const newTitle = state.draft.has("__title") ? state.draft.get("__title") : titleInput?.value ?? current.title;
    const edits = [];
    for (const page of current.spec.pages || []) {
      for (const block of page.blocks || []) {
        const input = document.querySelector(`[data-block-id="${CSS.escape(block.id)}"]`);
        const text = input ? input.value : block.text;
        if (text !== block.text) edits.push({ blockId: block.id, text });
      }
    }
    if (!edits.length && newTitle === current.title) {
      state.dirty = false;
      const label = documentElement("save-state");
      if (label) { label.textContent = "All changes saved"; label.className = "save-state saved"; }
      return;
    }
    state.saving = true;
    const saveButton = documentElement("save-document");
    const label = documentElement("save-state");
    const editorInputs = [...document.querySelectorAll("#editor-title, [data-block-id]")];
    editorInputs.forEach((input) => { input.disabled = true; });
    if (saveButton) { saveButton.disabled = true; saveButton.textContent = "Saving…"; }
    if (label) { label.textContent = "Saving changes…"; label.className = "save-state"; }
    try {
      const response = await api(`/api/documents/${encodeURIComponent(current.id)}`, {
        method: "PATCH",
        body: { edits, title: newTitle, note },
      });
      state.currentDocument = response.document;
      state.revisions = response.revisionId ? [{ id: response.revisionId, createdAt: Date.now(), note, editsCount: response.applied }, ...state.revisions] : state.revisions;
      state.draft.clear();
      state.dirty = false;
      state.saving = false;
      if (automatic) {
        render();
        notify("Draft saved and revision recorded.");
      } else {
        render();
        notify("Changes saved and added to revision history.");
      }
    } catch (error) {
      state.saving = false;
      state.dirty = true;
      editorInputs.forEach((input) => { input.disabled = false; });
      if (label) { label.textContent = error.message || "Save failed"; label.className = "save-state dirty"; }
      if (saveButton) { saveButton.disabled = false; saveButton.textContent = "Retry save"; }
      notify(error.message || "Could not save edits.", true);
    }
  }

  function documentElement(id) { return document.getElementById(id); }

  async function restoreRevision(revisionId) {
    const current = state.currentDocument;
    if (!current || !safeId(revisionId)) return;
    if (state.dirty && !window.confirm("Discard the unsaved draft and restore this revision?")) return;
    try {
      const response = await api(`/api/documents/${encodeURIComponent(current.id)}/revisions/${encodeURIComponent(revisionId)}`);
      const snapshot = response.revision.snapshot;
      const before = new Map();
      for (const page of snapshot.spec.pages || []) for (const block of page.blocks || []) before.set(block.id, block.text);
      for (const page of current.spec.pages || []) for (const block of page.blocks || []) {
        const text = before.get(block.id);
        if (text !== undefined) state.draft.set(block.id, text);
      }
      state.draft.set("__title", snapshot.title);
      state.dirty = true;
      render();
      notify("Revision loaded into the editor draft. Save to apply it.");
    } catch (error) { notify(error.message || "Could not load this revision.", true); }
  }

  async function exportDocument(format) {
    const current = state.currentDocument;
    if (!current) return;
    if (state.dirty) {
      await saveDocument(false, "Saved before export");
      if (state.dirty) return;
    }
    try {
      const response = await api(`/api/documents/${encodeURIComponent(current.id)}/export`, { method: "POST", body: { format } });
      notify(`${format.toUpperCase()} export queued.`);
      await refreshData();
      location.hash = "#jobs";
    } catch (error) { notify(error.message || "Could not start export.", true); }
  }

  function attachHashChange() {
    app.addEventListener("click", (event) => {
      const target = event.target instanceof Element ? event.target.closest("[data-cancel-job]") : null;
      if (target) cancelJob(target.dataset.cancelJob);
    });
    window.addEventListener("hashchange", async () => {
      if (state.dirty && !window.confirm("You have unsaved edits. Leave this document?")) {
        history.pushState(null, "", `#editor/${state.currentDocument?.id || ""}`);
        return;
      }
      state.dirty = false;
      const route = getRoute();
      state.page = route.page;
      if (route.page === "editor" && route.id) {
        state.currentDocument = null;
        render();
      } else {
        state.currentDocument = null;
        render();
      }
    });
    window.addEventListener("beforeunload", (event) => {
      if (state.dirty) { event.preventDefault(); event.returnValue = ""; }
    });
  }

  attachHashChange();
  bootstrap();
})();
