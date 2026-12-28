(() => {
  "use strict";

  const app = document.getElementById("app");
  const i18n = window.DocForgeI18n;
  const SUPPORTED_LANGS = i18n ? i18n.supported : ["ru", "en"];
  const initialLanguage = i18n ? i18n.detectLanguage() : "ru";
  const state = {
    lang: initialLanguage,
    authenticated: false,
    busy: false,
    page: "convert",
    data: { settings: { defaultLanguage: "ru,en" }, documents: [], uploads: [], jobs: [] },
    system: null,
    currentDocument: null,
    loadingDocument: null,
    editorPage: 0,
    editorZoom: 100,
    editorPanelOpen: false,
    revisions: [],
    draft: new Map(),
    signatureDrafts: new Map(),
    formatDrafts: new Map(),
    selectedBlock: null,
    sourceView: false,
    splitView: false,
    showOcrReview: true,
    layoutMode: false,
    structureBlock: null,
    structureCell: null,
    undoStack: [],
    redoStack: [],
    structureBusy: false,
    findOpen: false,
    findQuery: "",
    replaceQuery: "",
    findCaseSensitive: false,
    findIndex: -1,
    ocrLanguage: "ru,en",
    ocrEnhance: false,
    ocrWorking: false,
    perspectiveOpen: false,
    perspectivePoints: [],
    inkMode: "off",
    savePromise: null,
    dirty: false,
    saving: false,
    autosaveTimer: null,
    pollTimer: null,
    toastTimer: null,
    eventSources: new Map(),
    lastUpload: null,
    mobileNavOpen: false,
  };

  const pages = { convert: true, digitize: true, compare: true, jobs: true, settings: true };

  function t(key, vars = {}) {
    return i18n ? i18n.translate(state.lang, key, vars) : key;
  }

  function plural(key, count) {
    return i18n ? i18n.plural(state.lang, key, count) : String(count);
  }

  function pageMeta(page) {
    const key = page === "editor" ? "editor" : (Object.hasOwn(pages, page) ? page : "convert");
    return { title: t(`page.${key}.title`), eyebrow: t(`page.${key}.eyebrow`), copy: t(`page.${key}.copy`) };
  }

  function languageSwitch() {
    const escAttr = (value) => String(value ?? "").replace(/[&<>"']/g, (ch) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[ch]);
    return `<div class="lang-switch" role="group" aria-label="${escAttr(t("language.label"))}">${SUPPORTED_LANGS.map((code) => `<button type="button" data-set-lang="${code}" class="${state.lang === code ? "active" : ""}" title="${code === "ru" ? "Русский" : "English"}" aria-pressed="${state.lang === code ? "true" : "false"}">${code.toUpperCase()}</button>`).join("")}</div>`;
  }

  function applyDocumentLanguage() {
    document.documentElement.lang = state.lang;
    document.title = state.lang === "ru" ? "DocForge — локальная работа с документами" : "DocForge — local document studio";
  }

  const esc = (value) => String(value ?? "").replace(/[&<>"']/g, (character) => ({
    "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
  })[character]);
  const safeId = (value) => /^[0-9a-f]{32}$/i.test(String(value || ""));
  const humanDate = (timestamp) => {
    if (!timestamp) return "—";
    try { return new Date(Number(timestamp)).toLocaleString(state.lang === "ru" ? "ru-RU" : "en-US", { dateStyle: "medium", timeStyle: "short" }); }
    catch { return "—"; }
  };
  const prettySize = (bytes) => {
    const value = Number(bytes || 0);
    const units = state.lang === "ru" ? { b: "Б", kb: "КБ", mb: "МБ" } : { b: "B", kb: "KB", mb: "MB" };
    if (value < 1024) return `${value} ${units.b}`;
    if (value < 1024 * 1024) return `${(value / 1024).toFixed(0)} ${units.kb}`;
    return `${(value / 1024 / 1024).toFixed(1)} ${units.mb}`;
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
      const error = new Error(message || t("common.request_failed", { status: response.status }));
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
    state.authenticated = false;
    app.innerHTML = `
      <div class="login-shell">
        <section class="login-intro">
          <div class="login-brand"><span class="brand-mark">D</span><div><strong>DocForge</strong><small>${esc(t("brand.tagline"))}</small></div></div>
          <div class="login-copy"><p class="eyebrow">${esc(t("login.eyebrow"))}</p><h1>${esc(t("login.title"))}</h1><p>${esc(t("login.intro"))}</p><div class="login-features"><span>${esc(t("login.feature_offline"))}</span><span>${esc(t("login.feature_formats"))}</span><span>${esc(t("login.feature_ocr"))}</span></div></div>
          <div class="footer-note" style="color:#8296a7">${esc(t("login.footer"))}</div>
        </section>
        <section class="login-panel"><div class="login-language">${languageSwitch()}</div><form class="login-card" id="login-form">
          <div class="login-lock" aria-hidden="true">⌑</div><h2>${esc(t("login.heading"))}</h2><p>${esc(t("login.hint"))}</p>
          <div class="field"><label for="access-token">${esc(t("login.token_label"))}</label><input class="input" id="access-token" name="token" type="password" autocomplete="current-password" placeholder="${esc(t("login.token_placeholder"))}" required></div>
          <button class="button" type="submit" id="login-submit">${esc(t("login.submit"))} <span class="arrow">→</span></button>
          <div class="login-error${errorText ? " visible" : ""}" id="login-error">${esc(errorText)}</div>
          <hr class="card-rule"><p class="footer-note">${esc(t("login.cookie_note"))}</p>
        </form></section>
      </div>`;
    document.getElementById("login-form").addEventListener("submit", async (event) => {
      event.preventDefault();
      await exchangeToken(document.getElementById("access-token").value.trim());
    });
    if (errorText) document.getElementById("access-token").focus();
  }

  function captureFormState() {
    const values = {};
    ["upload-language", "convert-document", "convert-format", "digitize-upload", "digitize-language", "digitize-dpi", "compare-a", "compare-b", "settings-language"].forEach((id) => {
      const element = document.getElementById(id);
      if (element) values[id] = element.value;
    });
    const settingsLanguage = document.getElementById("settings-language");
    const comparePages = document.getElementById("compare-pages");
    const uploadInput = document.getElementById("upload-file");
    return {
      values,
      settingsDirty: settingsLanguage?.dataset.dirty === "true",
      comparePages: Boolean(comparePages?.checked),
      uploadFile: uploadInput?.files?.[0] || null,
      scrollY: window.scrollY,
    };
  }

  function restoreFormState(snapshot) {
    if (!snapshot) return;
    for (const [id, value] of Object.entries(snapshot.values)) {
      const element = document.getElementById(id);
      if (!element) continue;
      if (element.tagName === "SELECT") {
        if ([...element.options].some((option) => option.value === value)) element.value = value;
      } else {
        element.value = value;
      }
    }
    const settingsLanguage = document.getElementById("settings-language");
    if (settingsLanguage && snapshot.settingsDirty) settingsLanguage.dataset.dirty = "true";
    const comparePages = document.getElementById("compare-pages");
    if (comparePages) comparePages.checked = snapshot.comparePages;
    const uploadInput = document.getElementById("upload-file");
    if (uploadInput && snapshot.uploadFile) {
      try {
        const transfer = new DataTransfer();
        transfer.items.add(snapshot.uploadFile);
        uploadInput.files = transfer.files;
        uploadInput.dispatchEvent(new Event("change", { bubbles: true }));
      } catch { /* File restoration is best-effort across browsers. */ }
    }
    if (snapshot.scrollY) window.scrollTo(0, snapshot.scrollY);
  }

  function switchLanguage(lang) {
    if (!SUPPORTED_LANGS.includes(lang) || lang === state.lang) return;
    const tokenInput = document.getElementById("access-token");
    const tokenValue = tokenInput?.value || "";
    const loginError = document.getElementById("login-error")?.textContent || "";
    const formState = state.authenticated ? captureFormState() : null;
    state.lang = lang;
    try { localStorage.setItem("docforge.lang", lang); } catch { /* preferences may be unavailable */ }
    applyDocumentLanguage();
    if (state.authenticated) {
      render();
      restoreFormState(formState);
    } else {
      renderLogin(loginError);
      const input = document.getElementById("access-token");
      if (input && tokenValue) input.value = tokenValue;
    }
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
      if (error) { error.textContent = cause.message || t("login.token_rejected"); error.classList.add("visible"); }
    }
  }

  async function bootstrap() {
    applyDocumentLanguage();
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
      state.authenticated = false;
      if (error.status === 401) renderLogin();
      else renderLogin(error.message || t("login.connect_error"));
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
    const pageInfo = pageMeta(state.page);
    const route = getRoute();
    const activeCount = activeJobCount();
    document.title = `${pageInfo.title} — DocForge`;
    app.innerHTML = `
      <div class="app-shell${state.page === "editor" && state.currentDocument ? " app-shell-editor" : ""}">
        <aside class="sidebar${state.mobileNavOpen ? " open" : ""}" id="sidebar">
          <a class="brand" href="#convert"><span class="brand-mark small">D</span><span class="brand-copy"><strong>DocForge</strong><span>${esc(t("brand.tagline"))}</span></span></a>
          <div class="nav-label">${esc(t("nav.workspace"))}</div>
          <nav class="nav-list" aria-label="${esc(t("nav.main_aria"))}">
            ${routeLink("convert", t("nav.convert"), "⇄")}
            ${routeLink("digitize", t("nav.digitize"), "⌕")}
            ${routeLink("compare", t("nav.compare"), "≋")}
            ${routeLink("jobs", t("nav.jobs"), "◷", activeCount)}
          </nav>
          <div class="nav-label" style="margin-top:24px">${esc(t("nav.manage"))}</div>
          <nav class="nav-list" aria-label="${esc(t("nav.manage_aria"))}">
            ${route.page === "editor" ? `<a class="nav-link active" href="#editor/${esc(route.id)}"><span class="nav-icon">✎</span><span>${esc(t("nav.editor"))}</span></a>` : ""}
            ${routeLink("settings", t("nav.settings"), "⚙")}
          </nav>
          <div class="sidebar-bottom"><div class="local-card"><div class="local-card-top"><span class="online-dot"></span>${esc(t("shell.local_card"))}</div><p>${esc(t("shell.local_desc"))}</p></div><div class="sidebar-footer">DocForge ${esc(state.data.version || "")} · ${esc(t("shell.private_workspace"))}</div></div>
        </aside>
        <div class="main-column">
          <header class="topbar"><div class="topbar-left"><button class="mobile-menu" id="mobile-menu" aria-label="${esc(t("shell.toggle_nav"))}">☰</button><span class="topbar-title">${esc(pageInfo.title)}</span><span class="breadcrumb-sep">/</span><span class="topbar-context">${esc(pageInfo.eyebrow)}</span></div><div class="topbar-right">${languageSwitch()}<span class="local-badge"><span class="online-dot"></span>${esc(t("shell.local_only"))}</span><span class="avatar" title="${esc(t("shell.avatar_title"))}">DF</span></div></header>
          <main class="page-wrap${state.page === "editor" ? " page-wrap-editor" : ""}" id="page-content">${content}</main>
        </div>
      </div><div class="toast-stack" id="toast-stack" aria-live="polite"></div>`;
    document.getElementById("mobile-menu")?.addEventListener("click", () => {
      state.mobileNavOpen = !state.mobileNavOpen;
      document.getElementById("sidebar")?.classList.toggle("open", state.mobileNavOpen);
    });
    document.querySelectorAll("[data-nav]").forEach((link) => link.addEventListener("click", () => { state.mobileNavOpen = false; }));
  }

  function pageHeader(title, description, action = "") {
    return `<div class="page-heading"><div><p class="eyebrow">${esc(pageMeta(state.page).eyebrow || t("shell.document_workspace"))}</p><h1>${esc(title)}</h1><p class="heading-copy">${esc(description)}</p></div>${action ? `<div class="heading-actions">${action}</div>` : ""}</div>`;
  }

  function emptyState(icon, title, description) {
    return `<div class="empty-state"><span class="empty-icon" aria-hidden="true">${icon}</span><strong>${esc(title)}</strong><span>${esc(description)}</span></div>`;
  }

  function docOptions(selected = "", placeholder = t("common.choose_document")) {
    const options = state.data.documents.map((document) => `<option value="${esc(document.id)}"${document.id === selected ? " selected" : ""}>${esc(document.title || document.name)} · ${esc(document.kind.toUpperCase())}</option>`).join("");
    return `<option value="">${esc(placeholder)}</option>${options}`;
  }

  function uploadPanel(kind = "document") {
    const allowed = ".pdf,.docx,.png,.jpg,.jpeg,.tif,.tiff,.bmp,.webp";
    const heading = t(kind === "scan" ? "upload.scan" : "upload.document");
    return `<form class="card" id="upload-form" enctype="multipart/form-data"><div class="card-header"><div><h2 class="card-title">${esc(heading)}</h2><p class="card-subtitle">${esc(t("upload.subtitle"))}</p></div><span class="pill">${esc(t("upload.max"))}</span></div><div class="card-body"><label class="drop-zone" id="drop-zone"><span><span class="drop-icon">↑</span><strong>${esc(t("upload.choose"))}</strong><p>${esc(t("upload.formats"))}</p><span class="button secondary small">${esc(t("upload.browse"))}</span></span><input id="upload-file" name="file" type="file" accept="${allowed}" required></label><div class="field" style="margin-top:13px"><label for="upload-language">${esc(t("upload.language_label"))}</label><input class="input" id="upload-language" name="language" value="${esc(state.data.settings?.defaultLanguage || "ru,en")}" maxlength="64"><span class="help-text">${esc(t("upload.language_help"))}</span></div><progress class="upload-progress" id="upload-progress" max="100" value="0" hidden></progress><div class="upload-status" id="upload-status" aria-live="polite"></div><div class="form-actions"><button class="button" type="submit">${esc(t("upload.submit"))} <span class="arrow">→</span></button></div></div></form>`;
  }


  function renderConvert() {
    const docs = state.data.documents;
    const totalPages = docs.reduce((total, document) => total + Number(document.pageCount || 0), 0);
    const actions = `<a class="button secondary" href="#digitize">${esc(t("convert.action_digitize"))} <span class="arrow">→</span></a>`;
    return `${pageHeader(t("page.convert.title"), t("page.convert.copy"), actions)}
      <div class="grid three" style="margin-bottom:16px">
        <div class="card stat-card"><span class="stat-icon">▤</span><div class="stat-label">${esc(t("convert.saved_documents"))}</div><div class="stat-value" id="convert-document-count">${docs.length}</div><div class="stat-hint">${esc(t("convert.saved_documents_hint"))}</div></div>
        <div class="card stat-card"><span class="stat-icon">▥</span><div class="stat-label">${esc(t("convert.pages_indexed"))}</div><div class="stat-value" id="convert-page-count">${totalPages}</div><div class="stat-hint">${esc(t("convert.pages_hint"))}</div></div>
        <div class="card stat-card"><span class="stat-icon">◷</span><div class="stat-label">${esc(t("convert.active_jobs"))}</div><div class="stat-value" id="convert-active-job-count">${activeJobCount()}</div><div class="stat-hint">${esc(t("convert.active_jobs_hint"))}</div></div>
      </div>
      <div class="grid main-side">
        <div class="grid">
          <section class="card"><div class="card-header"><div><h2 class="card-title">${esc(t("convert.create"))}</h2><p class="card-subtitle">${esc(t("convert.create_sub"))}</p></div><span class="pill">${esc(t("convert.background_job"))}</span></div><div class="card-body"><div class="form-row"><div class="field"><label for="convert-document">${esc(t("convert.document_label"))}</label><select class="select" id="convert-document">${docOptions()}</select></div><div class="field"><label for="convert-format">${esc(t("convert.format_label"))}</label><select class="select" id="convert-format"><option value="docx">${esc(t("convert.format_docx"))}</option><option value="epub">${esc(t("convert.format_epub"))}</option><option value="pdf">${esc(t("convert.format_pdf"))}</option></select></div></div><div class="form-actions"><button class="button" id="run-convert" ${docs.length ? "" : "disabled"}>${esc(t("convert.start"))} <span class="arrow">→</span></button><a class="button ghost" href="#jobs">${esc(t("common.view_job_activity"))}</a></div><div id="convert-empty-state" style="margin-top:16px" ${docs.length ? "hidden" : ""}>${emptyState("＋", t("convert.empty_title"), t("convert.empty_desc"))}</div></div></section>
          <section class="card"><div class="card-header"><div><h2 class="card-title">${esc(t("convert.library"))}</h2><p class="card-subtitle" id="convert-library-count">${esc(t("convert.library_count", { count: docs.length, word: plural("documents", docs.length) }))}</p></div><a class="link" id="convert-open-latest" href="${docs.length ? `#editor/${esc(docs[0].id)}` : "#convert"}" ${docs.length ? "" : "hidden"}>${esc(t("convert.open_latest"))}</a></div><div class="card-body"><div id="convert-document-list">${renderDocumentList(docs, 5)}</div></div></section>
        </div>
        ${uploadPanel("document")}
      </div>`;
  }


  function renderDigitize() {
    const uploads = state.data.uploads.filter((upload) => upload.extension !== "docx");
    const recent = state.data.jobs.filter((job) => job.kind === "digitize").slice(0, 3);
    return `${pageHeader(t("page.digitize.title"), t("page.digitize.copy"), `<a class="button secondary" href="#jobs">${esc(t("common.open_job_center"))} <span class="arrow">→</span></a>`)}
      <div class="grid main-side">
        <div class="grid">
          <section class="card"><div class="card-header"><div><h2 class="card-title">${esc(t("digitize.settings"))}</h2><p class="card-subtitle">${esc(t("digitize.settings_sub"))}</p></div><span class="pill">${esc(state.system?.ocrEngine === "paddleocr" ? "PaddleOCR" : t("digitize.tesseract"))}</span></div><div class="card-body"><div class="field"><label for="digitize-upload">${esc(t("digitize.source"))}</label><select class="select" id="digitize-upload"><option value="">${esc(uploads.length ? t("digitize.choose_scan") : t("digitize.upload_first"))}</option>${uploads.map((upload) => `<option value="${esc(upload.id)}">${esc(upload.name)} · ${prettySize(upload.size)}</option>`).join("")}</select><span class="help-text">${esc(t("digitize.source_help"))}</span></div><div class="form-row"><div class="field"><label for="digitize-language">${esc(t("digitize.languages"))}</label><input class="input" id="digitize-language" value="${esc(state.data.settings?.defaultLanguage || "ru,en")}" maxlength="64"><span class="help-text">${esc(t("digitize.languages_help"))}</span></div><div class="field"><label for="digitize-dpi">${esc(t("digitize.dpi"))}</label><select class="select" id="digitize-dpi"><option value="150">${esc(t("digitize.dpi_fast"))}</option><option value="200" selected>${esc(t("digitize.dpi_balanced"))}</option><option value="300">${esc(t("digitize.dpi_detailed"))}</option></select></div></div><div class="form-actions"><button class="button" id="run-digitize" ${uploads.length ? "" : "disabled"}>${esc(t("digitize.start"))} <span class="arrow">→</span></button></div><div class="notice warning" style="margin-top:15px">${esc(t(state.system?.ocrEngine === "paddleocr" ? "digitize.paddle_warning" : "digitize.warning"))}</div></div></section>
          <section class="card"><div class="card-header"><div><h2 class="card-title">${esc(t("digitize.recent"))}</h2><p class="card-subtitle">${esc(t("digitize.recent_sub"))}</p></div></div><div class="card-body" id="digitize-job-list">${recentJobList(recent, "⌕", t("digitize.empty_title"), t("digitize.empty_desc"))}</div></section>
        </div>
        ${uploadPanel("scan")}
      </div>`;
  }


  function renderCompare() {
    const docs = state.data.documents;
    const compareJobs = state.data.jobs.filter((job) => job.kind === "compare").slice(0, 3);
    return `${pageHeader(t("page.compare.title"), t("page.compare.copy"), `<a class="button secondary" href="#jobs">${esc(t("common.view_comparisons"))} <span class="arrow">→</span></a>`)}
      <div class="grid main-side">
        <div class="grid">
          <section class="card"><div class="card-header"><div><h2 class="card-title">${esc(t("compare.setup"))}</h2><p class="card-subtitle">${esc(t("compare.setup_sub"))}</p></div><span class="pill">${esc(t("compare.text_diff"))}</span></div><div class="card-body"><div class="form-row"><div class="field"><label for="compare-a">${esc(t("compare.a"))}</label><select class="select" id="compare-a">${docOptions()}</select></div><div class="field"><label for="compare-b">${esc(t("compare.b"))}</label><select class="select" id="compare-b">${docOptions()}</select></div></div><label class="checkbox-row"><input id="compare-pages" type="checkbox"> ${esc(t("compare.pages"))} <span class="help-text">${esc(t("compare.pages_help"))}</span></label><div class="form-actions"><button class="button" id="run-compare" ${docs.length < 2 ? "disabled" : ""}>${esc(t("compare.start"))} <span class="arrow">→</span></button></div><div id="compare-empty-state" style="margin-top:15px" ${docs.length >= 2 ? "hidden" : ""}>${emptyState("≋", t("compare.empty_title"), t("compare.empty_desc"))}</div></div></section>
          <section class="card"><div class="card-header"><div><h2 class="card-title">${esc(t("compare.recent"))}</h2><p class="card-subtitle">${esc(t("compare.recent_sub"))}</p></div></div><div class="card-body" id="compare-job-list">${recentJobList(compareJobs, "≋", t("compare.empty_recent_title"), t("compare.empty_recent_desc"))}</div></section>
        </div>
        ${uploadPanel("document")}
      </div>`;
  }


  function renderDocumentList(documents, limit = 20) {
    if (!documents.length) return emptyState("▤", t("docs.empty_title"), t("docs.empty_desc"));
    return `<div class="list">${documents.slice(0, limit).map((document) => {
      const pages = Number(document.pageCount || 0);
      const blocks = Number(document.blockCount || 0);
      const meta = t("docs.meta", { pages, pages_word: plural("pages", pages), blocks, blocks_word: plural("blocks", blocks), date: humanDate(document.updatedAt) });
      return `<div class="list-row"><span class="file-icon">${esc(document.kind || "DOC")}</span><div class="list-main"><p class="list-title" title="${esc(document.title || document.name)}">${esc(document.title || document.name)}</p><p class="list-meta">${esc(meta)}</p></div><div class="list-actions"><a class="button secondary small" href="#editor/${esc(document.id)}">${esc(t("common.edit"))}</a></div></div>`;
    }).join("")}</div>`;
  }


  function jobStatus(job) {
    const status = ["queued", "running", "done", "failed"].includes(job.status) ? job.status : "failed";
    return `<span class="status-pill ${status}"><span class="status-dot"></span>${esc(t(`status.${status}`))}</span>`;
  }

  function jobLabel(job) {
    const kind = ["convert", "export", "digitize", "compare"].includes(job.kind) ? job.kind : "default";
    return t(`jobs.kind.${kind}`);
  }

  function stageText(job) {
    const raw = String(job.stage || job.status || "queued");
    const keys = {
      "queued": "stage.queued", "starting": "stage.starting", "reading document": "stage.reading_document",
      "building export": "stage.building_export", "saving export": "stage.saving_export", "loading scan": "stage.loading_scan",
      "OCR": "stage.ocr", "saving searchable PDF and DOCX": "stage.saving_searchable", "loading documents": "stage.loading_documents",
      "rendering pages": "stage.rendering_pages", "building reports": "stage.building_reports", "done": "stage.done",
      "failed": "stage.failed", "cancelled": "stage.cancelled", "cancelling": "stage.cancelling",
    };
    return keys[raw] ? t(keys[raw]) : raw;
  }

  function jobFiles(job) {
    if (!Array.isArray(job.files) || !job.files.length) return "";
    return `<div class="job-files">${job.files.map((file) => `<a class="button secondary small" href="/api/jobs/${encodeURIComponent(job.id)}/download?file=${encodeURIComponent(file.name)}" download>${esc(file.name)} <span class="arrow">↓</span></a>`).join("")}</div>`;
  }

  function compareJobResult(job) {
    const diff = job.output?.diff;
    if (!diff?.summary) return "";
    const summary = diff.summary;
    const score = summary.similarity_percent ?? summary.similarityPercent;
    const missingText = score == null || summary.total_before === 0 || summary.total_after === 0;
    const entries = missingText ? [] : (diff.entries || []).slice(0, 5);
    const marker = { added: "+", removed: "−", changed: "~", equal: "·" };
    const rows = entries.map((entry) => `<div class="diff-row ${esc(entry.op)}"><span class="diff-marker">${marker[entry.op] || "·"}</span><div class="diff-cell before">${esc(entry.before || "")}</div><div class="diff-cell after">${esc(entry.after || "")}</div></div>`).join("");
    const pages = Array.isArray(job.output.pages) ? job.output.pages.slice(0, 5).map((page) => `<div class="page-sim-row"><span>${esc(t("compare.page", { page: page.page }))}</span><progress max="100" value="${Math.max(0, Math.min(100, Number(page.similarity || 0)))}"></progress><strong>${esc(Number(page.similarity || 0).toFixed(1))}%</strong></div>`).join("") : "";
    const similarity = missingText ? esc(t("compare.text_unavailable")) : `${esc(Number(score).toFixed(1))}%`;
    const counts = missingText ? "" : ` · ${esc(summary.added)} ${esc(t("compare.added"))} · ${esc(summary.removed)} ${esc(t("compare.removed"))} · ${esc(summary.changed)} ${esc(t("compare.changed"))}`;
    const summaryText = `${esc(t("compare.text_similarity"))} <strong>${similarity}</strong>${counts}`;
    const truncated = !missingText && (diff.entries || []).length > entries.length ? `<span class="help-text">${esc(t("compare.showing", { shown: entries.length, total: diff.entries.length }))}</span>` : "";
    return `<div class="compare-result"><div class="notice">${summaryText}</div>${rows}${truncated}${pages}</div>`;
  }

  function jobRow(job) {
    const percent = Math.max(0, Math.min(100, Number(job.progress || 0)));
    const title = job.input?.target ? t("jobs.export_to", { target: String(job.input.target).toUpperCase() }) : jobLabel(job);
    const digitizedDocument = safeId(job.output?.documentId) ? `<a class="button secondary small" href="#editor/${encodeURIComponent(job.output.documentId)}">${esc(t("jobs.open_ocr"))}</a>` : "";
    const cancel = jobActive(job) ? `<button class="button danger small" data-cancel-job="${esc(job.id)}">${esc(t("jobs.cancel"))}</button>` : "";
    const meta = t("jobs.started", { date: humanDate(job.createdAt), id: String(job.id || "").slice(0, 8) });
    return `<div class="job-card" data-job-card="${esc(job.id)}"><div class="job-top"><div><h3 class="job-name">${esc(title)}</h3><p class="job-stage">${esc(stageText(job))}</p></div>${jobStatus(job)}</div><div class="progress-line"><progress max="100" value="${percent}" aria-label="${esc(t("jobs.progress_aria", { percent }))}"></progress><span class="progress-label">${percent}%</span></div>${job.error ? `<div class="job-error">${esc(job.error)}</div>` : ""}${compareJobResult(job)}${jobFiles(job)}${digitizedDocument}${cancel ? `<div class="form-actions">${cancel}</div>` : ""}<div class="job-meta">${esc(meta)}</div></div>`;
  }

  function renderJobs() {
    const jobs = state.data.jobs;
    const active = jobs.filter(jobActive);
    const finished = jobs.filter((job) => !jobActive(job));
    const content = jobsList(jobs);
    return `${pageHeader(t("page.jobs.title"), t("page.jobs.copy"), `<button class="button secondary" id="refresh-jobs">${esc(t("jobs.refresh"))} <span class="arrow">↻</span></button>`)}
      <div class="grid three" style="margin-bottom:17px"><div class="card stat-card"><span class="stat-icon">◷</span><div class="stat-label">${esc(t("jobs.active"))}</div><div class="stat-value" id="jobs-active-count">${active.length}</div><div class="stat-hint">${esc(t("jobs.active_hint"))}</div></div><div class="card stat-card"><span class="stat-icon">✓</span><div class="stat-label">${esc(t("jobs.finished"))}</div><div class="stat-value" id="jobs-finished-count">${finished.length}</div><div class="stat-hint">${esc(t("jobs.finished_hint"))}</div></div><div class="card stat-card"><span class="stat-icon">↓</span><div class="stat-label">${esc(t("jobs.available_files"))}</div><div class="stat-value" id="jobs-file-count">${jobs.reduce((sum, job) => sum + (job.files?.length || 0), 0)}</div><div class="stat-hint">${esc(t("jobs.available_files_hint"))}</div></div></div>
      <section class="card"><div class="card-header"><div><h2 class="card-title">${esc(t("jobs.recent"))}</h2><p class="card-subtitle">${esc(t("jobs.recent_sub"))}</p></div></div><div class="card-body" id="jobs-list">${content}</div></section>`;
  }

  function jobsList(jobs) {
    return jobs.length
      ? `<div class="grid two">${jobs.map(jobRow).join("")}</div>`
      : emptyState("◷", t("jobs.empty_title"), t("jobs.empty_desc"));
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
      if (count) count.textContent = t("convert.library_count", { count: documents.length, word: plural("documents", documents.length) });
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
        select.innerHTML = `<option value="">${esc(uploads.length ? t("digitize.choose_scan") : t("digitize.upload_first"))}</option>${uploads.map((upload) => `<option value="${esc(upload.id)}">${esc(upload.name)} · ${prettySize(upload.size)}</option>`).join("")}`;
        select.value = uploads.some((upload) => upload.id === selected) ? selected : "";
      }
      const button = document.getElementById("run-digitize");
      if (button) button.disabled = uploads.length === 0;
    }
    if (changed.jobs) {
      const recent = state.data.jobs.filter((job) => job.kind === "digitize").slice(0, 3);
      const list = document.getElementById("digitize-job-list");
      if (list) list.innerHTML = recentJobList(recent, "⌕", t("digitize.empty_title"), t("digitize.empty_desc"));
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
      if (list) list.innerHTML = recentJobList(recent, "≋", t("compare.empty_recent_title"), t("compare.empty_recent_desc"));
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
        list.innerHTML = `${renderToolItem("Tesseract OCR", tools.tesseract)}${renderToolItem("LibreOffice", tools.soffice)}${renderToolItem("EPUBCheck", tools.epubcheck)}${renderToolItem(t("settings.tool.java"), tools.java)}`;
      }
      const font = document.getElementById("settings-font-status");
      if (font) font.innerHTML = renderFontStatus(tools.cyrillicFont);
    }
  }

  function renderToolItem(label, available) {
    return `<div class="tool-item"><span>${esc(label)}</span><span class="tool-state${available ? " available" : ""}">${available ? `<span class="online-dot"></span>${esc(t("common.available"))}` : esc(t("common.not_found"))}</span></div>`;
  }

  function renderFontStatus(font) {
    return font
      ? `<p class="help-text" style="margin-top:12px">${esc(t("settings.font", { path: font }))}</p>`
      : `<div class="notice warning" style="margin-top:12px">${esc(t("settings.font_missing"))}</div>`;
  }

  function renderSettings() {
    const tools = state.system?.tools || {};
    return `${pageHeader(t("page.settings.title"), t("page.settings.copy"))}
      <div class="grid main-side"><section class="card"><div class="card-header"><div><h2 class="card-title">${esc(t("settings.prefs"))}</h2><p class="card-subtitle">${esc(t("settings.prefs_sub"))}</p></div><span class="pill">${esc(t("settings.saved_locally"))}</span></div><div class="card-body"><form id="settings-form"><div class="field"><label for="settings-language">${esc(t("settings.language_label"))}</label><input class="input" id="settings-language" name="defaultLanguage" value="${esc(state.data.settings?.defaultLanguage || "ru,en")}" maxlength="64"><span class="help-text">${esc(t("settings.language_help"))}</span></div><div class="form-actions"><button class="button" type="submit">${esc(t("settings.save"))}</button></div></form><hr class="card-rule"><div class="notice">${esc(t("settings.notice"))}</div></div></section>
      <section class="card"><div class="card-header"><div><h2 class="card-title">${esc(t("settings.tools"))}</h2><p class="card-subtitle">${esc(t("settings.tools_sub"))}</p></div></div><div class="card-body"><div class="tool-list" id="settings-tool-list">${renderToolItem("Tesseract OCR", tools.tesseract)}${renderToolItem("LibreOffice", tools.soffice)}${renderToolItem("EPUBCheck", tools.epubcheck)}${renderToolItem(t("settings.tool.java"), tools.java)}</div><div id="settings-font-status">${renderFontStatus(tools.cyrillicFont)}</div></div></section></div>`;
  }

  function setEditorPage(index) {
    const pages = state.currentDocument?.spec?.pages || [];
    if (!pages.length) return;
    state.editorPage = Math.max(0, Math.min(pages.length - 1, Math.round(Number(index) || 0)));
    state.structureBlock = null;
    state.structureCell = null;
    state.perspectiveOpen = false;
    state.perspectivePoints = [];
    render();
  }

  function setEditorZoom(zoom) {
    const value = Number.isFinite(Number(zoom)) ? Number(zoom) : 100;
    state.editorZoom = Math.max(50, Math.min(250, Math.round(value)));
    render();
  }

  function renderEditorLoading() {
    if (state.loadingDocument) {
      return `${pageHeader(t("editor.loading_title"), t("editor.loading_copy"))}<section class="card"><div class="card-body"><div class="empty-state" role="status"><span class="empty-icon">◌</span><strong>${esc(t("editor.loading_heading"))}</strong><span>${esc(t("editor.loading_desc"))}</span></div></div></section>`;
    }
    return `${pageHeader(t("editor.open_title"), t("editor.open_copy"))}<section class="card"><div class="card-body">${emptyState("✎", t("editor.choose_title"), t("editor.choose_desc"))}<div style="margin-top:18px">${renderDocumentList(state.data.documents, 12)}</div></div></section>`;
  }

  function blockDraft(block) {
    return state.draft.has(block.id) ? state.draft.get(block.id) : block.text;
  }

  function editorPageIndex(document) {
    const pages = document?.spec?.pages || [];
    if (!pages.length) return 0;
    return Math.max(0, Math.min(pages.length - 1, Number(state.editorPage || 0)));
  }

  function displayGrid(block) {
    if (block.table) return block.table;
    if (block.kind !== "table") return null;
    const values = blockDraft(block).split("\n").map((row) => row.split("\t"));
    const columns = values.reduce((max, row) => Math.max(max, row.length), 1);
    if (columns * values.length > 10000) return null;
    const box = block.bbox;
    return {
      columns: Array.from({length: columns + 1}, (_, i) => box.x0 + (box.x1 - box.x0) * i / columns),
      rows: Array.from({length: values.length + 1}, (_, i) => box.y0 + (box.y1 - box.y0) * i / values.length),
      cells: values.flatMap((row, r) => Array.from({length: columns}, (_, c) => ({row:r, column:c, row_span:1, column_span:1, text:row[c] ?? ""}))),
    };
  }

  function tableCells(block) {
    if (!block.table) return displayGrid(block).cells.map((cell) => cell.text);
    return state.draft.get(block.id) ?? block.table.cells.map((cell) => cell.text);
  }

  function blockFormat(block) {
    return {
      bold: !!block.spans?.length && block.spans.every((span) => span.bold),
      italic: !!block.spans?.length && block.spans.every((span) => span.italic),
      ...state.formatDrafts.get(block.id),
    };
  }

  function signatureFor(page, index) {
    return state.signatureDrafts.has(index) ? state.signatureDrafts.get(index) : page.signature ?? null;
  }

  function inkPaths(signature, width, height) {
    return (signature?.strokes || []).map((stroke) => {
      if (!stroke.length) return "";
      const points = (stroke.length === 1 ? [stroke[0], stroke[0]] : stroke)
        .map((point) => `${Number(point.x) * width} ${Number(point.y) * height}`);
      return `<path d="M ${points.join(" L ")}"/>`;
    }).join("");
  }

  const OCR_REVIEW_THRESHOLD = 80;

  function uncertainWords(item) {
    return (item.ocr_words || []).filter((word) => Number.isFinite(word.confidence) && word.confidence >= 0 && word.confidence < OCR_REVIEW_THRESHOLD);
  }

  function reviewClass(item) {
    return state.showOcrReview && uncertainWords(item).length ? " ac-ocr-suspect" : "";
  }

  function reviewTitle(item) {
    const words = state.showOcrReview ? uncertainWords(item) : [];
    return words.length ? ` · ${t("editor.ocr_suspect", { count: words.length })}` : "";
  }

  function pageReviewWords(page) {
    return (page.blocks || []).flatMap((block) => block.table
      ? block.table.cells.flatMap((cell, index) => uncertainWords(cell).map((word) => ({ word, blockId: block.id, index })))
      : uncertainWords(block).map((word) => ({ word, blockId: block.id, index: null })));
  }

  function renderSource(document, page, index, reviewWords) {
    const label = t(page.perspective_corrected ? "editor.corrected_source" : Number.isFinite(page.deskew_angle_deg) ? "editor.show_aligned_source" : "editor.source_image");
    const markers = state.showOcrReview && !state.perspectiveOpen ? reviewWords.map(({ word, blockId, index }) => {
      const box = word.bbox || {};
      const coords = [box.x0, box.y0, box.x1, box.y1];
      if (!coords.every((value) => Number.isFinite(value) && value >= 0 && value <= 1) || box.x1 <= box.x0 || box.y1 <= box.y0) return "";
      const title = t("editor.ocr_word", { word: word.text, confidence: word.confidence.toFixed(0) });
      return `<button type="button" class="ac-ocr-word" data-review-block="${esc(blockId)}" ${index == null ? "" : `data-review-cell="${index}"`} data-review-word="${esc(word.text)}" title="${esc(title)}" aria-label="${esc(title)}" style="left:${box.x0 * 100}%;top:${box.y0 * 100}%;width:${(box.x1 - box.x0) * 100}%;height:${(box.y1 - box.y0) * 100}%"></button>`;
    }).join("") : "";
    const corners = state.perspectiveOpen ? state.perspectivePoints.map((point, index) => `<span class="ac-perspective-point" style="left:${point.x * 100}%;top:${point.y * 100}%">${index + 1}</span>`).join("") : "";
    return `<img class="ac-source${state.perspectiveOpen ? " ac-source-perspective" : ""}" src="/api/documents/${esc(document.id)}/pages/${index}/image?v=${encodeURIComponent(document.updatedAt)}" alt="${esc(label)}" draggable="false">${markers}${corners}`;
  }

  function renderGrid(block, width, height, fontSize) {
    const grid = displayGrid(block);
    const values = tableCells(block);
    const cols = grid.columns;
    const rows = grid.rows;
    const cellHtml = grid.cells.map((cell, index) => {
      const left = cols[cell.column] * width;
      const top = rows[cell.row] * height;
      const w = (cols[cell.column + cell.column_span] - cols[cell.column]) * width;
      const h = (rows[cell.row + cell.row_span] - rows[cell.row]) * height;
      const label = t("editor.cell_aria", { row: cell.row + 1, col: cell.column + 1 });
      const content = grid.borderless ? cell.content_bbox : null;
      const padding = content ? `padding-left:${Math.max(3, Math.min(w * .85, content.x0 * width - left))}px;padding-top:${Math.max(2, Math.min(h * .65, content.y0 * height - top))}px;` : "";
      const maxFont = Math.min(fontSize, Math.max(5, h / 1.2));
      return `<textarea class="ac-cell${grid.borderless ? " ac-cell-borderless" : ""}${reviewClass(cell)}" data-cell-block="${esc(block.id)}" data-cell-index="${index}" data-layout-height="${h}" data-max-font="${maxFont}" aria-label="${esc(label)}" title="${esc(label + reviewTitle(cell))}" style="left:${left}px;top:${top}px;width:${w}px;height:${h}px;font-size:${maxFont}px;${padding}" spellcheck="false">
${esc(values[index])}</textarea>`;
    });
    return cellHtml.join("");
  }

  const STYLE_FONTS = { arial: "Arial", times_new_roman: "Times New Roman", calibri: "Calibri", courier_new: "Courier New", deja_vu_sans: "DejaVu Sans" };

  function renderFontControls(block, originalVisible) {
    const style = block?.style || {};
    const disabled = !block || originalVisible ? "disabled" : "";
    const options = Object.entries(STYLE_FONTS).map(([id, name]) => `<option value="${id}" ${style.font_family === id ? "selected" : ""}>${esc(name)}</option>`).join("");
    return `<div class="ac-font-controls"><select class="select" id="style-font" aria-label="${esc(t("editor.font"))}" ${disabled}><option value="">${esc(t("editor.font_default"))}</option>${options}</select><input id="style-size" type="number" min="4" max="144" step="0.5" value="${esc(style.size_pt ?? "")}" placeholder="pt" aria-label="${esc(t("editor.font_size"))}" ${disabled}><input id="style-color" type="color" value="#${esc(/^[a-f0-9]{6}$/i.test(style.color_rgb || "") ? style.color_rgb : "172536")}" title="${esc(t("editor.font_color"))}" aria-label="${esc(t("editor.font_color"))}" ${disabled}><button class="button secondary small" id="style-apply" ${disabled}>${esc(t("editor.apply"))}</button><button class="button ghost small" id="style-reset" ${disabled}>${esc(t("editor.reset_style"))}</button></div>`;
  }

  function blockFontSize(kind, zoom) {
    const base = 10.5 * (96 / 72) * (zoom / 100);
    if (kind === "title") return base * 1.65;
    if (kind === "heading") return base * 1.3;
    if (kind === "caption" || kind === "footnote") return base * 0.82;
    return base;
  }

  // PDF bounding boxes describe visible glyphs; a textarea uses complete line
  // boxes and padding. Fit with the browser's real font metrics so long
  // paragraphs and narrow headings remain visible at every page size and zoom.
  function fitEditorField(field) {
    const height = Number(field.dataset.layoutHeight);
    const maxFont = Number(field.dataset.maxFont);
    if (!(height > 0) || !(maxFont > 0)) return;
    field.style.height = `${height}px`;
    field.classList.remove("ac-field-overflow");
    const minFont = Math.min(maxFont, Math.max(3, 7 * state.editorZoom / 100));
    const fits = (size) => {
      field.style.fontSize = `${size}px`;
      return field.scrollHeight <= field.clientHeight && field.scrollWidth <= field.clientWidth;
    };
    let overflow = false;
    if (!fits(maxFont)) {
      if (!fits(minFont)) {
        overflow = true;
      } else {
        let low = minFont;
        let high = maxFont;
        // Largest readable size that fits the original block rectangle.
        for (let i = 0; i < 9 && high - low > 0.05; i++) {
          const mid = (low + high) / 2;
          if (fits(mid)) low = mid;
          else high = mid;
        }
        fits(low);
      }
    }
    // Exceptionally dense or edited content stays accessible by scrolling and
    // expands on focus instead of silently vanishing at a fixed field height.
    field.classList.toggle("ac-field-overflow", overflow);
    field.title = overflow ? `${field.dataset.baseTitle} · ${t("editor.overflow_help")}` : field.dataset.baseTitle;
    field.scrollTop = 0;
    field.scrollLeft = 0;
  }

  function expandEditorField(field) {
    const height = Number(field.dataset.layoutHeight);
    const maxHeight = Math.max(height, window.innerHeight * 0.65);
    const borderHeight = field.offsetHeight - field.clientHeight;
    field.style.height = `${Math.min(maxHeight, Math.max(height, field.scrollHeight + borderHeight))}px`;
  }

  function structureSelection(page) {
    return page.blocks.find((block) => block.id === state.structureBlock);
  }

  function renderStructureTools(page, pageCount, pageIndex) {
    if (!state.layoutMode) return "";
    const block = structureSelection(page);
    const box = block?.bbox;
    const percent = (value) => Number((value * 100).toFixed(2));
    const geometry = box ? `<div class="ac-structure-group"><label>${esc(t("editor.x"))}<input type="number" id="struct-x" min="0" max="100" step="0.1" value="${percent(box.x0)}"></label><label>${esc(t("editor.y"))}<input type="number" id="struct-y" min="0" max="100" step="0.1" value="${percent(box.y0)}"></label><label>${esc(t("editor.width"))}<input type="number" id="struct-w" min="1" max="100" step="0.1" value="${percent(box.x1 - box.x0)}"></label><label>${esc(t("editor.height"))}<input type="number" id="struct-h" min="1" max="100" step="0.1" value="${percent(box.y1 - box.y0)}"></label><button class="button secondary small" id="struct-bounds">${esc(t("editor.apply"))}</button></div>` : "";
    const table = block?.table;
    const selected = table?.cells[state.structureCell];
    const tableTools = table ? `<div class="ac-structure-group"><label>${esc(t("editor.rows"))}<input type="number" id="struct-rows" min="1" max="100" value="${table.rows.length - 1}"></label><label>${esc(t("editor.columns"))}<input type="number" id="struct-columns" min="1" max="100" value="${table.columns.length - 1}"></label><button class="button secondary small" id="struct-table-size">${esc(t("editor.resize_table"))}</button><label>${esc(t("editor.merge_row"))}<input type="number" id="struct-merge-row" min="1" max="${table.rows.length - 1}" value="${(selected?.row ?? 0) + 1}"></label><label>${esc(t("editor.merge_column"))}<input type="number" id="struct-merge-column" min="1" max="${table.columns.length - 1}" value="${(selected?.column ?? 0) + 1}"></label><label>${esc(t("editor.row_span"))}<input type="number" id="struct-row-span" min="1" value="1"></label><label>${esc(t("editor.column_span"))}<input type="number" id="struct-column-span" min="1" value="2"></label><button class="button secondary small" id="struct-merge">${esc(t("editor.merge_cells"))}</button><button class="button secondary small" id="struct-split">${esc(t("editor.split_cell"))}</button></div>` : "";
    return `<section class="ac-structure-tools" aria-label="${esc(t("editor.structure"))}"><div class="ac-structure-group"><button class="button secondary small" id="struct-add-text">+ ${esc(t("editor.add_text"))}</button><button class="button secondary small" id="struct-add-heading">+ ${esc(t("editor.add_heading"))}</button><button class="button secondary small" id="struct-add-table">+ ${esc(t("editor.add_table"))}</button><button class="button secondary small" id="struct-add-image">+ ${esc(t("editor.add_image"))}</button><input id="struct-image-input" type="file" accept="image/*" hidden><button class="button danger small" id="struct-delete-block" ${block ? "" : "disabled"}>${esc(t("editor.delete_block"))}</button><span class="help-text">${esc(t("editor.structure_help"))}</span></div>${geometry}${tableTools}<div class="ac-structure-group"><button class="button secondary small" id="struct-page-back" ${pageIndex > 0 ? "" : "disabled"}>${esc(t("editor.move_page_back"))}</button><button class="button secondary small" id="struct-page-forward" ${pageIndex < pageCount - 1 ? "" : "disabled"}>${esc(t("editor.move_page_forward"))}</button><button class="button secondary small" id="struct-page-rotate">${esc(t("editor.rotate_page"))}</button><button class="button danger small" id="struct-page-delete" ${pageCount > 1 ? "" : "disabled"}>${esc(t("editor.delete_page"))}</button></div></section>`;
  }

  function renderGeometry(page) {
    if (!state.layoutMode) return "";
    return page.blocks.map((block, index) => {
      const box = block.bbox;
      if (!box || box.x1 <= box.x0 || box.y1 <= box.y0) return "";
      const label = `${index + 1} · ${block.kind === "table" ? t("editor.add_table") : block.image ? t("editor.add_image") : t("editor.add_text")}`;
      return `<div tabindex="0" role="button" aria-label="${esc(label)}" class="ac-geometry-block${block.id === state.structureBlock ? " selected" : ""}" data-geometry-block="${esc(block.id)}" style="left:${box.x0 * 100}%;top:${box.y0 * 100}%;width:${(box.x1 - box.x0) * 100}%;height:${(box.y1 - box.y0) * 100}%"><span class="ac-geometry-label">${esc(label)}</span><span class="ac-geometry-resize" aria-hidden="true"></span></div>`;
    }).join("");
  }

  function findPattern() {
    if (!state.findQuery) return null;
    const literal = state.findQuery.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    return new RegExp(literal, state.findCaseSensitive ? "gu" : "giu");
  }

  function searchableFields() {
    return (state.currentDocument?.spec.pages || []).flatMap((page, pageIndex) => page.blocks.flatMap((block) => displayGrid(block)
      ? tableCells(block).map((text, cell) => ({ pageIndex, block, cell, text }))
      : [{ pageIndex, block, cell: null, text: blockDraft(block) }]));
  }

  function findMatches() {
    const pattern = findPattern();
    if (!pattern) return [];
    return searchableFields().flatMap((field) => Array.from(field.text.matchAll(pattern), (match) => ({ ...field, start: match.index, length: match[0].length })));
  }

  function updateFindCount() {
    const count = documentElement("find-count");
    if (count) {
      const total = findMatches().length;
      count.textContent = t("editor.find_count", { current: Math.min(total, state.findIndex + 1), total });
    }
  }

  function renderFindTools() {
    if (!state.findOpen) return "";
    const total = findMatches().length;
    return `<section class="ac-find-tools" aria-label="${esc(t("editor.find_replace"))}"><input class="input" id="editor-find-query" type="search" value="${esc(state.findQuery)}" placeholder="${esc(t("editor.find"))}" aria-label="${esc(t("editor.find"))}"><span class="help-text" id="find-count">${esc(t("editor.find_count", { current: Math.min(total, state.findIndex + 1), total }))}</span><button class="button secondary small" id="find-prev" aria-label="${esc(t("editor.find_previous"))}">↑</button><button class="button secondary small" id="find-next" aria-label="${esc(t("editor.find_next"))}">↓</button><label class="checkbox-row"><input type="checkbox" id="find-case" ${state.findCaseSensitive ? "checked" : ""}> ${esc(t("editor.case_sensitive"))}</label><input class="input" id="editor-replace-query" value="${esc(state.replaceQuery)}" placeholder="${esc(t("editor.replace_with"))}" aria-label="${esc(t("editor.replace_with"))}"><button class="button secondary small" id="replace-one">${esc(t("editor.replace"))}</button><button class="button secondary small" id="replace-all">${esc(t("editor.replace_all"))}</button><button class="button ghost small" id="find-close" aria-label="${esc(t("common.cancel"))}">×</button></section>`;
  }

  function showFindMatch(direction = 1) {
    const matches = findMatches();
    if (!matches.length) { state.findIndex = -1; updateFindCount(); return; }
    state.findIndex = state.findIndex < 0 ? (direction < 0 ? matches.length - 1 : 0) : (state.findIndex + direction + matches.length) % matches.length;
    const match = matches[state.findIndex];
    state.editorPage = match.pageIndex;
    state.sourceView = false;
    state.layoutMode = false;
    state.inkMode = "off";
    render();
    const id = CSS.escape(match.block.id);
    const field = document.querySelector(match.cell == null ? `[data-block-id="${id}"]` : `[data-cell-block="${id}"][data-cell-index="${match.cell}"]`);
    if (field) { field.focus(); field.setSelectionRange(match.start, match.start + match.length); }
  }

  function setFieldDraft(field, text) {
    if (field.cell == null) state.draft.set(field.block.id, text);
    else {
      const cells = tableCells(field.block).slice();
      cells[field.cell] = text;
      if (field.block.table) state.draft.set(field.block.id, cells);
      else {
        const columns = displayGrid(field.block).columns.length - 1;
        const rows = [];
        for (let i = 0; i < cells.length; i += columns) rows.push(cells.slice(i, i + columns).map((text) => text.replace(/[\t\r\n]/g, " ")).join("\t"));
        state.draft.set(field.block.id, rows.join("\n"));
      }
    }
  }

  function replaceMatches(all) {
    const matches = findMatches();
    if (!matches.length) return;
    if (all) {
      const pattern = findPattern();
      for (const field of searchableFields()) {
        const changed = field.text.replace(pattern, () => state.replaceQuery);
        if (changed !== field.text) setFieldDraft(field, changed);
      }
      state.findIndex = -1;
    } else {
      const match = matches[Math.max(0, Math.min(matches.length - 1, state.findIndex))];
      setFieldDraft(match, match.text.slice(0, match.start) + state.replaceQuery + match.text.slice(match.start + match.length));
      state.findIndex = -1;
    }
    markEditorDirty();
    render();
  }

  function attachFindHandlers() {
    documentElement("toggle-find")?.addEventListener("click", () => { state.findOpen = !state.findOpen; render(); documentElement("editor-find-query")?.focus(); });
    documentElement("find-close")?.addEventListener("click", () => { state.findOpen = false; render(); });
    documentElement("editor-find-query")?.addEventListener("input", (event) => { state.findQuery = event.target.value; state.findIndex = -1; updateFindCount(); });
    documentElement("editor-find-query")?.addEventListener("keydown", (event) => { if (event.key === "Enter") { event.preventDefault(); showFindMatch(event.shiftKey ? -1 : 1); } });
    documentElement("editor-replace-query")?.addEventListener("input", (event) => { state.replaceQuery = event.target.value; });
    documentElement("find-case")?.addEventListener("change", (event) => { state.findCaseSensitive = event.target.checked; state.findIndex = -1; updateFindCount(); });
    documentElement("find-prev")?.addEventListener("click", () => showFindMatch(-1));
    documentElement("find-next")?.addEventListener("click", () => showFindMatch(1));
    documentElement("replace-one")?.addEventListener("click", () => replaceMatches(false));
    documentElement("replace-all")?.addEventListener("click", () => replaceMatches(true));
  }

  function renderEditor() {
    const document = state.currentDocument;
    if (!document) return renderEditorLoading();
    const spec = document.spec || {};
    const pages = spec.pages || [];
    if (!pages.length) {
      return `${pageHeader(t("page.editor.title"), t("page.editor.copy"), `<a class="button secondary" href="#convert">${esc(t("common.back_to_library"))}</a>`)}<section class="card"><div class="card-body">${emptyState("▤", t("editor.no_pages_title"), t("editor.no_pages_desc"))}</div></section>`;
    }
    const pageIndex = editorPageIndex(document);
    const page = pages[pageIndex];
    const zoom = Math.max(50, Math.min(250, Number(state.editorZoom || 100)));
    const scale = (96 / 72) * (zoom / 100);
    const pageWidthPx = Math.max(220, Number(page.width_pt ?? page.widthPt ?? 595) * scale);
    const pageHeightPx = Math.max(220, Number(page.height_pt ?? page.heightPt ?? 842) * scale);
    const blocks = page.blocks || [];
    const hasSource = !!page.image || (document.kind === "pdf" && !!spec.meta?.source_path);
    const splitVisible = state.splitView && hasSource;
    const originalVisible = state.sourceView && hasSource && !splitVisible;
    const reviewWords = pageReviewWords(page);
    const sourceHtml = hasSource && (splitVisible || originalVisible) ? renderSource(document, page, pageIndex, reviewWords) : "";
    const deskewed = Number.isFinite(page.deskew_angle_deg);
    const hasDeskewedPages = pages.some((item) => Number.isFinite(item.deskew_angle_deg));
    const signature = signatureFor(page, pageIndex);
    const chosen = blocks.find((block) => block.id === state.selectedBlock && block.kind !== "table");
    const chosenFormat = chosen ? blockFormat(chosen) : {};
    const pointWidth = Number(page.width_pt || 595);
    const pointHeight = Number(page.height_pt || 842);
    const revisions = state.revisions;
    const dirtyClass = state.dirty ? " dirty" : " saved";
    const saveLabel = state.saving ? t("editor.saving") : state.dirty ? t("editor.unsaved") : t("editor.saved");
    const blocksHtml = blocks.map((block, index) => {
      if (block.image) {
        const box = block.bbox;
        return `<img class="ac-figure" src="/api/documents/${esc(document.id)}/figures/${encodeURIComponent(block.id)}?v=${encodeURIComponent(document.updatedAt)}" alt="${esc(t("editor.add_image"))}" draggable="false" style="left:${box.x0 * 100}%;top:${box.y0 * 100}%;width:${(box.x1 - box.x0) * 100}%;height:${(box.y1 - box.y0) * 100}%">`;
      }
      if (block.kind === "table" && displayGrid(block)) return renderGrid(block, pageWidthPx, pageHeightPx, blockFontSize("paragraph", zoom));
      const box = block.bbox || {};
      const x0 = Math.max(0, Math.min(1, Number(box.x0 ?? 0)));
      const y0 = Math.max(0, Math.min(1, Number(box.y0 ?? 0)));
      const x1 = Math.max(x0, Math.min(1, Number(box.x1 ?? 1)));
      const y1 = Math.max(y0, Math.min(1, Number(box.y1 ?? 1)));
      const left = x0 * pageWidthPx;
      const top = y0 * pageHeightPx;
      const zoomFactor = zoom / 100;
      const width = Math.max(1, Math.min(pageWidthPx - left, Math.max(10, 12 * zoomFactor, (x1 - x0) * pageWidthPx + 4 * zoomFactor)));
      const height = Math.max(1, Math.min(pageHeightPx - top, Math.max(10, 12 * zoomFactor, (y1 - y0) * pageHeightPx + 4 * zoomFactor)));
      const customSize = Number(block.style?.size_pt);
      const fontSize = customSize >= 4 && customSize <= 144 ? customSize * scale : blockFontSize(block.kind, zoom);
      const font = STYLE_FONTS[block.style?.font_family];
      const color = /^[a-f0-9]{6}$/i.test(block.style?.color_rgb || "") ? `#${block.style.color_rgb}` : "";
      const customCss = `${font ? `font-family:'${font}';` : ""}${color ? `color:${color};` : ""}`;
      const { bold, italic } = blockFormat(block);
      return `<textarea class="ac-block ac-kind-${esc(block.kind || "paragraph")}${reviewClass(block)}" spellcheck="false" data-block-id="${esc(block.id)}" data-layout-height="${height.toFixed(1)}" data-max-font="${fontSize.toFixed(1)}" aria-label="${esc(t("editor.block_aria", { n: index + 1 }))}" title="${esc(block.kind || "paragraph")} · ${esc(block.id + reviewTitle(block))}" style="left:${left.toFixed(1)}px;top:${top.toFixed(1)}px;width:${width.toFixed(1)}px;height:${height.toFixed(1)}px;font-size:${fontSize.toFixed(1)}px;${bold ? "font-weight:bold;" : ""}${italic ? "font-style:italic;" : ""}${customCss}">
${esc(blockDraft(block))}</textarea>`;
    }).join("");
    const emptySheet = blocks.length || originalVisible ? "" : `<div class="ac-empty-sheet">${emptyState("▤", t("editor.no_text_layer"), t("editor.no_text_layer_desc"))}</div>`;
    const thumbs = pages.map((item, index) => {
      const preview = (item.blocks || []).slice(0, 3).map((block) => block.text.trim()).filter(Boolean).join(" ").slice(0, 42);
      return `<button type="button" class="ac-thumb${index === pageIndex ? " active" : ""}" data-editor-page="${index}" title="${esc(t("editor.page", { n: index + 1 }))}"><span class="ac-thumb-sheet"><span class="ac-thumb-number">${index + 1}</span><span class="ac-thumb-preview">${esc(preview || "—")}</span></span><span class="ac-thumb-label">${index + 1}</span></button>`;
    }).join("");
    const revisionsHtml = revisions.length
      ? revisions.slice().reverse().map((revision) => `<div class="revision-row"><div class="revision-copy"><strong>${esc(revision.note || t("editor.revision_default"))}</strong><span>${esc(humanDate(revision.createdAt))} · ${esc(t("editor.changes_count", { count: revision.editsCount }))}</span></div><button class="button secondary small" data-restore-revision="${esc(revision.id)}">${esc(t("editor.restore"))}</button></div>`).join("")
      : `<p class="help-text">${esc(t("editor.no_revisions"))}</p>`;
    const sidePanel = state.editorPanelOpen
      ? `<aside class="ac-side-panel"><div class="ac-panel-head"><h2>${esc(t("editor.revisions"))}</h2><button type="button" class="ac-icon-button" id="toggle-revisions" aria-label="${esc(t("common.cancel"))}">×</button></div><p class="card-subtitle">${esc(t("editor.revisions_sub"))}</p><div class="ac-panel-body">${revisionsHtml}</div></aside>`
      : "";
    return `<div class="ac-workspace">
      <div class="ac-toolbar">
        <div class="ac-toolbar-group ac-toolbar-doc">
          <a class="ac-tool-btn" href="#convert" title="${esc(t("common.back_to_library"))}" aria-label="${esc(t("common.back_to_library"))}">←</a>
          <input class="ac-title-input" id="editor-title" value="${esc(state.draft.get("__title") ?? document.title)}" maxlength="512" aria-label="${esc(t("editor.document_title"))}">
        </div>
        <div class="ac-toolbar-group ac-page-controls">
          <button type="button" class="ac-tool-btn" id="editor-prev-page" ${pageIndex === 0 ? "disabled" : ""} title="${esc(t("editor.prev_page"))}" aria-label="${esc(t("editor.prev_page"))}">‹</button>
          <span class="ac-page-indicator"><input class="ac-page-input" id="editor-page-input" type="number" min="1" max="${pages.length}" value="${pageIndex + 1}" aria-label="${esc(t("editor.page", { n: pageIndex + 1 }))}"> / ${pages.length}</span>
          <button type="button" class="ac-tool-btn" id="editor-next-page" ${pageIndex >= pages.length - 1 ? "disabled" : ""} title="${esc(t("editor.next_page"))}" aria-label="${esc(t("editor.next_page"))}">›</button>
          <span class="ac-divider"></span>
          <button type="button" class="ac-tool-btn" id="editor-zoom-out" title="${esc(t("editor.zoom_out"))}" aria-label="${esc(t("editor.zoom_out"))}">−</button>
          <span class="ac-zoom-label" title="${esc(t("editor.zoom_label"))}">${zoom}%</span>
          <button type="button" class="ac-tool-btn" id="editor-zoom-in" title="${esc(t("editor.zoom_in"))}" aria-label="${esc(t("editor.zoom_in"))}">+</button>
          <button type="button" class="ac-tool-btn text" id="editor-zoom-fit">${esc(t("editor.fit_width"))}</button>
        </div>
        <div class="ac-toolbar-group ac-toolbar-actions">
          <span class="save-state${dirtyClass}" id="save-state">${esc(saveLabel)}</span>
          <button class="button small" id="save-document" ${state.saving ? "disabled" : ""}>${esc(t("editor.save"))}</button>
          <button class="button secondary small" id="undo-edit" ${state.undoStack.length && !state.structureBusy ? "" : "disabled"} title="${esc(t("editor.undo"))}" aria-label="${esc(t("editor.undo"))}">↶</button>
          <button class="button secondary small" id="redo-edit" ${state.redoStack.length && !state.structureBusy ? "" : "disabled"} title="${esc(t("editor.redo"))}" aria-label="${esc(t("editor.redo"))}">↷</button>
          <button class="button secondary small" id="export-docx">${esc(t("editor.export_docx"))}</button>
          <button class="button secondary small" id="export-pdf">${esc(t("editor.export_pdf"))}</button>
          ${hasSource ? `<button class="button secondary small" id="export-scan" title="${esc(t(hasDeskewedPages ? "editor.export_aligned_scan_help" : "editor.export_scan_help"))}">${esc(t(hasDeskewedPages ? "editor.export_aligned_scan" : "editor.export_scan"))}</button>` : ""}
          <button class="button secondary small" id="export-epub">${esc(t("editor.export_epub"))}</button>
          <button class="button ghost small" id="toggle-revisions" aria-expanded="${state.editorPanelOpen ? "true" : "false"}">${esc(t("editor.revisions"))} <span class="ac-count">${revisions.length}</span></button>
        </div>
      </div>
      <div class="ac-edit-tools">
        ${hasSource ? `<div class="ac-ocr-tools"><input class="input" id="editor-ocr-language" value="${esc(state.ocrLanguage)}" aria-label="${esc(t("editor.ocr_language"))}" maxlength="64"><label class="checkbox-row"><input type="checkbox" id="editor-ocr-enhance" ${state.ocrEnhance ? "checked" : ""}> ${esc(t("editor.ocr_enhance"))}</label><button class="button secondary small" id="editor-ocr-page" ${state.structureBusy ? "disabled" : ""}>${esc(t("editor.ocr_page"))}</button><button class="button secondary small" id="editor-ocr-block" ${state.structureBusy || !state.structureBlock || structureSelection(page)?.image ? "disabled" : ""}>${esc(t("editor.ocr_block"))}</button><button class="button secondary small" id="editor-ocr-missing" ${state.structureBusy ? "disabled" : ""}>${esc(t("editor.ocr_missing"))}</button><button class="button secondary small" id="editor-perspective" aria-pressed="${state.perspectiveOpen}" ${state.structureBusy ? "disabled" : ""}>${esc(t("editor.perspective"))}</button>${state.ocrWorking ? `<span class="help-text" role="status">${esc(t("editor.ocr_working"))}</span>` : ""}</div>` : ""}
        ${hasSource ? `<button class="button secondary small" id="toggle-source" aria-pressed="${originalVisible}">${esc(t(originalVisible ? "editor.show_text" : deskewed ? "editor.show_aligned_source" : "editor.show_source"))}</button>` : ""}
        <button class="button secondary small" id="toggle-find" aria-pressed="${state.findOpen}">${esc(t("editor.find_replace"))}</button>
        <button class="button secondary small" id="toggle-structure" aria-pressed="${state.layoutMode}">${esc(t("editor.structure"))}</button>
        ${hasSource ? `<button class="button secondary small" id="toggle-split" aria-pressed="${splitVisible}">${esc(t("editor.split_view"))}</button>` : ""}
        ${reviewWords.length ? `<button class="button secondary small" id="toggle-ocr-review" aria-pressed="${state.showOcrReview}" title="${esc(t("editor.ocr_review_help"))}">${esc(t("editor.ocr_review", { count: reviewWords.length }))}</button>` : ""}
        <button class="button secondary small" id="format-bold" aria-label="${esc(t("editor.bold"))}" aria-pressed="${!!chosenFormat.bold}" ${chosen && !originalVisible ? "" : "disabled"}><strong>B</strong></button>
        <button class="button secondary small" id="format-italic" aria-label="${esc(t("editor.italic"))}" aria-pressed="${!!chosenFormat.italic}" ${chosen && !originalVisible ? "" : "disabled"}><em>I</em></button>
        ${renderFontControls(chosen, originalVisible)}
        <button class="button secondary small" id="ink-draw" aria-pressed="${state.inkMode === "draw"}">✎ ${esc(t("editor.sign"))}</button>
        <button class="button secondary small" id="ink-move" aria-pressed="${state.inkMode === "move"}" ${signature ? "" : "disabled"}>${esc(t("editor.move_ink"))}</button>
        <button class="button secondary small" id="ink-smaller" ${signature ? "" : "disabled"} aria-label="${esc(t("editor.smaller_ink"))}">− ${esc(t("editor.ink_size"))}</button>
        <button class="button secondary small" id="ink-larger" ${signature ? "" : "disabled"} aria-label="${esc(t("editor.larger_ink"))}">+ ${esc(t("editor.ink_size"))}</button>
        <button class="button ghost small" id="ink-undo" ${signature ? "" : "disabled"}>${esc(t("editor.undo_stroke"))}</button>
        <button class="button ghost small" id="ink-clear" ${signature ? "" : "disabled"}>${esc(t("editor.clear_ink"))}</button>
        ${deskewed ? `<span class="help-text" id="deskew-info">${esc(t("editor.deskewed", { angle: Math.abs(page.deskew_angle_deg).toFixed(1) }))}</span>` : ""}
        <span class="help-text" id="ink-hint">${esc(t(state.inkMode === "draw" ? "editor.ink_help" : state.inkMode === "move" ? "editor.ink_move_help" : originalVisible ? deskewed ? "editor.aligned_source_help" : "editor.source_help" : "editor.edit_help"))}</span>
      </div>
      ${renderFindTools()}
      ${state.perspectiveOpen ? `<section class="ac-structure-tools" aria-label="${esc(t("editor.perspective"))}"><span class="help-text">${esc(t("editor.perspective_help", { count: state.perspectivePoints.length }))}</span><button class="button secondary small" id="perspective-reset">${esc(t("editor.reset_points"))}</button><button class="button small" id="perspective-apply" ${state.structureBusy || state.perspectivePoints.length !== 4 ? "disabled" : ""}>${esc(t("editor.apply"))}</button><button class="button ghost small" id="perspective-close">${esc(t("common.cancel"))}</button></section>` : ""}
      ${renderStructureTools(page, pages.length, pageIndex)}
      <div class="ac-body${state.editorPanelOpen ? " panel-open" : ""}">
        <aside class="ac-thumbs" aria-label="${esc(t("editor.pages"))}">${thumbs}</aside>
        <section class="ac-canvas" id="editor-canvas">
          ${splitVisible ? `<div class="ac-pair"><div class="ac-pair-column"><div class="ac-pair-label">${esc(t(page.perspective_corrected ? "editor.corrected_source" : deskewed ? "editor.show_aligned_source" : "editor.source_image"))}</div><div class="ac-reference-sheet" style="width:${pageWidthPx.toFixed(1)}px;height:${pageHeightPx.toFixed(1)}px">${sourceHtml}</div></div><div class="ac-pair-column"><div class="ac-pair-label">${esc(t("editor.editable_text"))}</div>` : ""}
          <div class="ac-sheet" data-page="${pageIndex}" style="width:${pageWidthPx.toFixed(1)}px;height:${pageHeightPx.toFixed(1)}px">
            ${originalVisible ? sourceHtml : blocksHtml}${emptySheet}
            ${!originalVisible ? renderGeometry(page) : ""}
            <svg id="ink-overlay" class="ac-ink ac-ink-${state.inkMode}" viewBox="0 0 ${pointWidth} ${pointHeight}" preserveAspectRatio="none" aria-hidden="true"><g fill="none" stroke="#12254d" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">${inkPaths(signature, pointWidth, pointHeight)}</g></svg>
          </div>
          ${splitVisible ? "</div></div>" : ""}
        </section>
        ${sidePanel}
      </div>
    </div>`;
  }

  function render() {
    if (!state.authenticated) return;
    const route = getRoute();
    state.page = route.page;
    if (route.page !== "editor") {
      state.currentDocument = null;
      state.revisions = [];
      state.draft.clear();
      state.signatureDrafts.clear();
      state.formatDrafts.clear();
      state.selectedBlock = null;
      state.dirty = false;
    }
    const content = route.page === "convert" ? renderConvert()
      : route.page === "digitize" ? renderDigitize()
      : route.page === "compare" ? renderCompare()
      : route.page === "jobs" ? renderJobs()
      : route.page === "settings" ? renderSettings()
      : renderEditor();
    const oldCanvas = documentElement("editor-canvas");
    const oldSheet = oldCanvas?.querySelector(".ac-sheet");
    const scroll = oldSheet?.dataset.page === String(state.editorPage) ? [oldCanvas.scrollLeft, oldCanvas.scrollTop] : null;
    shell(content);
    if (scroll) { const canvas = documentElement("editor-canvas"); if (canvas) { canvas.scrollLeft = scroll[0]; canvas.scrollTop = scroll[1]; } }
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

  function selectedBlock() {
    return state.currentDocument?.spec.pages[editorPageIndex(state.currentDocument)]?.blocks.find((block) => block.id === state.selectedBlock && block.kind !== "table");
  }

  function refreshFormatButtons() {
    const block = selectedBlock();
    for (const style of ["bold", "italic"]) {
      const button = documentElement(`format-${style}`);
      if (button) { button.disabled = !block || state.sourceView; button.setAttribute("aria-pressed", String(!!(block && blockFormat(block)[style]))); }
    }
    const style = block?.style || {};
    const values = { "style-font": style.font_family || "", "style-size": style.size_pt ?? "", "style-color": `#${/^[a-f0-9]{6}$/i.test(style.color_rgb || "") ? style.color_rgb : "172536"}` };
    for (const [id, value] of Object.entries(values)) { const field = documentElement(id); if (field) { field.disabled = !block || state.sourceView; field.value = value; } }
    for (const id of ["style-apply", "style-reset"]) { const button = documentElement(id); if (button) button.disabled = !block || state.sourceView; }
    const ocrBlock = documentElement("editor-ocr-block");
    if (ocrBlock) ocrBlock.disabled = state.structureBusy || !state.structureBlock;
  }

  function attachInkHandlers() {
    const overlay = document.getElementById("ink-overlay");
    if (!overlay || !state.currentDocument) return;
    const index = editorPageIndex(state.currentDocument);
    const page = state.currentDocument.spec.pages[index];
    const current = () => signatureFor(page, index);
    const update = (signature) => {
      state.signatureDrafts.set(index, signature?.strokes.length ? signature : null);
      markEditorDirty();
      render();
    };
    const mode = (value) => { state.inkMode = state.inkMode === value ? "off" : value; state.layoutMode = false; render(); };
    documentElement("ink-draw").addEventListener("click", () => mode("draw"));
    documentElement("ink-move").addEventListener("click", () => mode("move"));
    documentElement("ink-undo").addEventListener("click", () => {
      if (current()) update({ strokes: current().strokes.slice(0, -1) });
    });
    documentElement("ink-clear").addEventListener("click", () => { state.inkMode = "off"; update(null); });
    const clamp = (x) => Math.max(0, Math.min(1, x));
    function bounds(signature) {
      return signature.strokes.flat().reduce((b, p) => ({
        x0: Math.min(b.x0, p.x), y0: Math.min(b.y0, p.y), x1: Math.max(b.x1, p.x), y1: Math.max(b.y1, p.y),
      }), { x0: 1, y0: 1, x1: 0, y1: 0 });
    }
    const transform = (signature, fn) => ({ strokes: signature.strokes.map((stroke) => stroke.map(fn)) });
    function resize(factor) {
      const signature = current(); if (!signature) return;
      const b = bounds(signature);
      const cx = (b.x0 + b.x1) / 2, cy = (b.y0 + b.y1) / 2;
      const limit = Math.min((cx ? cx : 1) / Math.max(0.00001, cx - b.x0), (1-cx) / Math.max(0.00001,b.x1-cx),
        (cy ? cy : 1) / Math.max(0.00001,cy-b.y0), (1-cy) / Math.max(0.00001,b.y1-cy));
      if (factor > 1) factor = Math.min(factor, Math.max(1, limit));
      update(transform(signature, (p) => ({ x: clamp(cx + (p.x-cx)*factor), y: clamp(cy + (p.y-cy)*factor) })));
    }
    documentElement("ink-smaller").addEventListener("click", () => resize(0.85));
    documentElement("ink-larger").addEventListener("click", () => resize(1.15));
    let pointer = null;
    let draft = null;
    let initial = null;
    let origin = null;
    function point(event) {
      const rect = overlay.getBoundingClientRect();
      return { x: clamp((event.clientX - rect.left) / rect.width), y: clamp((event.clientY - rect.top) / rect.height) };
    }
    function preview() {
      overlay.querySelector("g").innerHTML = inkPaths(draft, page.width_pt, page.height_pt);
    }
    overlay.addEventListener("pointerdown", (event) => {
      if (pointer !== null || event.button !== 0 || state.inkMode === "off") return;
      const signature = current();
      if (state.inkMode === "move" && !signature) return;
      if (state.inkMode === "draw" && (signature?.strokes.length >= 200 || (signature?.strokes.flat().length || 0) >= 20000)) return;
      pointer = event.pointerId; origin = point(event); initial = signature;
      draft = state.inkMode === "draw" ? { strokes: [...(signature?.strokes || []), [origin]] } : signature;
      overlay.setPointerCapture(pointer); event.preventDefault(); preview();
    });
    overlay.addEventListener("pointermove", (event) => {
      if (pointer !== event.pointerId) return;
      const p = point(event);
      if (state.inkMode === "draw") {
        const stroke = draft.strokes.at(-1), last = stroke.at(-1);
        const rect = overlay.getBoundingClientRect();
        if (Math.hypot((p.x-last.x)*rect.width, (p.y-last.y)*rect.height) < 1 || draft.strokes.reduce((n,s) => n+s.length,0) >= 20000) return;
        stroke.push(p);
      } else {
        const b = bounds(initial);
        const dx = Math.max(-b.x0, Math.min(1-b.x1,p.x-origin.x));
        const dy = Math.max(-b.y0, Math.min(1-b.y1,p.y-origin.y));
        draft = transform(initial, (p) => ({ x: clamp(p.x+dx), y: clamp(p.y+dy) }));
      }
      preview();
    });
    overlay.addEventListener("pointerup", (event) => {
      if (pointer !== event.pointerId) return;
      pointer = null;
      update(draft);
    });
    overlay.addEventListener("pointercancel", () => { pointer = null; draft = current(); preview(); });
  }

  function attachStructureHandlers() {
    if (!state.currentDocument) return;
    const on = (id, handler) => documentElement(id)?.addEventListener("click", handler);
    on("toggle-structure", () => { state.layoutMode = !state.layoutMode; state.inkMode = "off"; state.sourceView = false; state.perspectiveOpen = false; state.perspectivePoints = []; render(); });
    on("undo-edit", () => undoOrRedo("undo"));
    on("redo-edit", () => undoOrRedo("redo"));
    if (!state.layoutMode) return;
    const index = editorPageIndex(state.currentDocument);
    const page = state.currentDocument.spec.pages[index];
    const block = () => structureSelection(page);
    const number = (id) => Number(documentElement(id)?.value);
    const edit = (action, data, after) => mutateStructure({ action, ...data }, after);
    const blockEdit = (action, data = {}) => { if (block()) edit(action, { blockId: block().id, ...data }); };
    const newBounds = { x0: .15, y0: .15, x1: .85, y1: .23 };
    const selectNew = (document) => { state.structureBlock = document.spec.pages[index].blocks.at(-1)?.id; };
    on("struct-add-text", () => edit("addBlock", { page: index, kind: "paragraph", text: t("editor.new_text"), bbox: newBounds }, selectNew));
    on("struct-add-heading", () => edit("addBlock", { page: index, kind: "heading", text: t("editor.new_heading"), bbox: newBounds }, selectNew));
    on("struct-add-table", () => edit("addTable", { page: index, rows: 3, columns: 3, bbox: { ...newBounds, y1: .45 } }, selectNew));
    on("struct-add-image", () => documentElement("struct-image-input")?.click());
    documentElement("struct-image-input")?.addEventListener("change", async (event) => {
      const file = event.target.files?.[0]; if (!file || !await prepareStructureEdit() || state.structureBusy) return;
      const current = state.currentDocument;
      state.structureBusy = true;
      const form = new FormData(); form.append("file", file, file.name);
      try {
        const response = await api(`/api/documents/${encodeURIComponent(current.id)}/figures?page=${index}&baseUpdatedAt=${current.updatedAt}`, { method: "POST", body: form });
        if (state.currentDocument?.id !== current.id) return;
        state.currentDocument = response.document; recordRevision(response, t("editor.add_image")); selectNew(response.document);
      } catch (error) { notify(error.message, true); }
      finally { state.structureBusy = false; render(); }
    });
    on("struct-delete-block", () => { if (block()) edit("deleteBlock", { blockId: block().id }, () => { state.structureBlock = null; state.structureCell = null; }); });
    on("struct-bounds", () => {
      const x0 = number("struct-x") / 100, y0 = number("struct-y") / 100;
      blockEdit("setBounds", { bbox: { x0, y0, x1: Math.min(1, x0 + number("struct-w") / 100), y1: Math.min(1, y0 + number("struct-h") / 100) } });
    });
    on("struct-table-size", () => {
      const rows = number("struct-rows"), columns = number("struct-columns");
      if ((rows < block().table.rows.length - 1 || columns < block().table.columns.length - 1) && !window.confirm(t("editor.confirm_table_shrink"))) return;
      blockEdit("resizeTable", { rows, columns });
    });
    on("struct-merge", () => blockEdit("mergeCells", { row: number("struct-merge-row") - 1, column: number("struct-merge-column") - 1, rowSpan: number("struct-row-span"), columnSpan: number("struct-column-span") }));
    on("struct-split", () => blockEdit("splitCell", { row: number("struct-merge-row") - 1, column: number("struct-merge-column") - 1 }));
    on("struct-page-back", () => edit("movePage", { from: index, to: index - 1 }, () => { state.editorPage = index - 1; }));
    on("struct-page-forward", () => edit("movePage", { from: index, to: index + 1 }, () => { state.editorPage = index + 1; }));
    on("struct-page-rotate", () => edit("rotatePage", { page: index }));
    on("struct-page-delete", () => { if (window.confirm(t("editor.confirm_page_delete"))) edit("deletePage", { page: index }, () => { state.structureBlock = null; state.structureCell = null; }); });
    document.querySelectorAll("[data-geometry-block]").forEach((element) => {
      const target = page.blocks.find((block) => block.id === element.dataset.geometryBlock);
      let drag = null;
      const select = () => { state.structureBlock = target.id; state.structureCell = null; };
      element.addEventListener("keydown", (event) => { if (event.key === "Enter" || event.key === " ") { event.preventDefault(); select(); render(); } });
      element.addEventListener("pointerdown", (event) => {
        if (event.button !== 0 || state.structureBusy) return;
        select();
        drag = { startX: event.clientX, startY: event.clientY, rect: element.closest(".ac-sheet").getBoundingClientRect(), resize: event.target.classList.contains("ac-geometry-resize"), pointer: event.pointerId, bbox: target.bbox, moved: false };
        element.setPointerCapture(event.pointerId);
        event.preventDefault();
      });
      element.addEventListener("pointermove", (event) => {
        if (!drag || drag.pointer !== event.pointerId) return;
        const dx = (event.clientX - drag.startX) / drag.rect.width, dy = (event.clientY - drag.startY) / drag.rect.height;
        const box = target.bbox;
        if (Math.abs(dx) + Math.abs(dy) > .005) drag.moved = true;
        if (drag.resize) drag.bbox = { ...box, x1: Math.min(1, Math.max(box.x0 + .005, box.x1 + dx)), y1: Math.min(1, Math.max(box.y0 + .005, box.y1 + dy)) };
        else {
          const x = Math.max(-box.x0, Math.min(1 - box.x1, dx)), y = Math.max(-box.y0, Math.min(1 - box.y1, dy));
          drag.bbox = { x0: box.x0 + x, y0: box.y0 + y, x1: box.x1 + x, y1: box.y1 + y };
        }
        const moved = drag.bbox;
        Object.assign(element.style, { left: `${moved.x0 * 100}%`, top: `${moved.y0 * 100}%`, width: `${(moved.x1 - moved.x0) * 100}%`, height: `${(moved.y1 - moved.y0) * 100}%` });
      });
      element.addEventListener("pointerup", (event) => {
        if (!drag || drag.pointer !== event.pointerId) return;
        const done = drag; drag = null;
        if (done.moved) edit("setBounds", { blockId: target.id, bbox: done.bbox });
        else render();
      });
      element.addEventListener("pointercancel", () => { drag = null; render(); });
    });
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
      if (file && status) status.textContent = t("upload.selected", { name: file.name, size: prettySize(file.size) });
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
    document.querySelectorAll("[data-block-id]").forEach((element) => element.addEventListener("input", () => {
      state.draft.set(element.dataset.blockId, element.value);
      markEditorDirty();
    }));
    document.querySelectorAll("[data-cell-block]").forEach((element) => element.addEventListener("input", () => {
      const page = state.currentDocument.spec.pages[editorPageIndex(state.currentDocument)];
      const block = page.blocks.find((block) => block.id === element.dataset.cellBlock);
      setFieldDraft({ block, cell: Number(element.dataset.cellIndex) }, element.value);
      markEditorDirty();
    }));
    document.querySelectorAll(".ac-block, .ac-cell").forEach((element) => {
      element.dataset.baseTitle = element.title;
      fitEditorField(element);
      element.addEventListener("focus", () => expandEditorField(element));
      element.addEventListener("input", () => expandEditorField(element));
      element.addEventListener("blur", () => fitEditorField(element));
    });
    document.querySelectorAll("[data-block-id]").forEach((input) => input.addEventListener("focus", () => {
      state.selectedBlock = input.dataset.blockId;
      state.structureBlock = input.dataset.blockId;
      state.structureCell = null;
      refreshFormatButtons();
    }));
    document.querySelectorAll("[data-cell-block]").forEach((input) => input.addEventListener("focus", () => {
      state.selectedBlock = null;
      state.structureBlock = input.dataset.cellBlock;
      state.structureCell = Number(input.dataset.cellIndex);
      refreshFormatButtons();
    }));
    for (const style of ["bold", "italic"]) {
      const button = documentElement(`format-${style}`);
      button?.addEventListener("mousedown", (event) => event.preventDefault());
      button?.addEventListener("click", () => {
        const block = selectedBlock(); if (!block) return;
        const format = blockFormat(block); const updated = {...format, [style]: !format[style]};
        state.formatDrafts.set(block.id, { ...state.formatDrafts.get(block.id), [style]: updated[style] });
        const field = document.querySelector(`[data-block-id="${CSS.escape(block.id)}"]`);
        if (field) {
          field.style.fontWeight = updated.bold ? "bold" : "normal";
          field.style.fontStyle = updated.italic ? "italic" : "normal";
          if (document.activeElement === field) expandEditorField(field);
          else fitEditorField(field);
        }
        refreshFormatButtons(); markEditorDirty();
      });
    }
    documentElement("style-apply")?.addEventListener("click", () => {
      const block = selectedBlock(); if (!block) return;
      const family = documentElement("style-font").value || null;
      const size = documentElement("style-size").value;
      const color = documentElement("style-color").value.slice(1);
      mutateStructure({ action: "setStyle", blockId: block.id, style: { font_family: family, size_pt: size ? Number(size) : null, color_rgb: color } });
    });
    documentElement("style-reset")?.addEventListener("click", () => { const block = selectedBlock(); if (block) mutateStructure({ action: "setStyle", blockId: block.id, style: null }); });
    attachInkHandlers();
    attachStructureHandlers();
    attachFindHandlers();
    documentElement("editor-ocr-language")?.addEventListener("input", (event) => { state.ocrLanguage = event.target.value; });
    documentElement("editor-ocr-enhance")?.addEventListener("change", (event) => { state.ocrEnhance = event.target.checked; });
    documentElement("editor-ocr-page")?.addEventListener("click", () => runEditorOcr("page"));
    documentElement("editor-ocr-block")?.addEventListener("click", () => runEditorOcr("block"));
    documentElement("editor-ocr-missing")?.addEventListener("click", () => runEditorOcr("missing"));
    documentElement("editor-perspective")?.addEventListener("click", () => {
      state.perspectiveOpen = !state.perspectiveOpen;
      state.perspectivePoints = [];
      state.sourceView = state.perspectiveOpen; state.splitView = false; state.layoutMode = false; state.inkMode = "off"; render();
    });
    documentElement("perspective-reset")?.addEventListener("click", () => { state.perspectivePoints = []; render(); });
    documentElement("perspective-close")?.addEventListener("click", () => { state.perspectiveOpen = false; state.perspectivePoints = []; render(); });
    documentElement("perspective-apply")?.addEventListener("click", () => runEditorOcr("perspective"));
    if (state.perspectiveOpen) document.querySelector(".ac-source-perspective")?.addEventListener("click", (event) => {
      if (state.perspectivePoints.length >= 4) return;
      const rect = event.currentTarget.getBoundingClientRect();
      state.perspectivePoints.push({ x: Math.max(0, Math.min(1, (event.clientX - rect.left) / rect.width)), y: Math.max(0, Math.min(1, (event.clientY - rect.top) / rect.height)) });
      render();
    });
    document.getElementById("toggle-source")?.addEventListener("click", () => { state.sourceView = !state.sourceView; state.splitView = false; state.perspectiveOpen = false; state.perspectivePoints = []; if (state.sourceView) state.layoutMode = false; render(); });
    document.getElementById("toggle-split")?.addEventListener("click", () => { state.splitView = !state.splitView; state.sourceView = false; state.perspectiveOpen = false; state.perspectivePoints = []; render(); });
    document.getElementById("toggle-ocr-review")?.addEventListener("click", () => { state.showOcrReview = !state.showOcrReview; render(); });
    document.querySelectorAll("[data-review-block]").forEach((marker) => marker.addEventListener("click", () => {
      const { reviewBlock, reviewCell, reviewWord } = marker.dataset;
      if (state.sourceView) { state.sourceView = false; state.splitView = true; render(); }
      const id = CSS.escape(reviewBlock);
      const field = document.querySelector(reviewCell === undefined ? `[data-block-id="${id}"]` : `[data-cell-block="${id}"][data-cell-index="${reviewCell}"]`);
      if (!field) return;
      field.focus();
      const start = field.value.indexOf(reviewWord);
      if (start >= 0) field.setSelectionRange(start, start + reviewWord.length);
    }));
    document.getElementById("export-scan")?.addEventListener("click", () => exportDocument("pdf_scan"));
    document.querySelectorAll("[data-restore-revision]").forEach((button) => button.addEventListener("click", () => restoreRevision(button.dataset.restoreRevision)));
    document.getElementById("export-docx")?.addEventListener("click", () => exportDocument("docx"));
    document.getElementById("export-pdf")?.addEventListener("click", () => exportDocument("pdf"));
    document.getElementById("export-epub")?.addEventListener("click", () => exportDocument("epub"));
    document.getElementById("editor-prev-page")?.addEventListener("click", () => setEditorPage(editorPageIndex(state.currentDocument) - 1));
    document.getElementById("editor-next-page")?.addEventListener("click", () => setEditorPage(editorPageIndex(state.currentDocument) + 1));
    document.getElementById("editor-page-input")?.addEventListener("change", (event) => {
      const value = Number(event.currentTarget.value);
      if (Number.isFinite(value)) setEditorPage(Math.round(value) - 1);
    });
    document.getElementById("editor-zoom-out")?.addEventListener("click", () => setEditorZoom(Number(state.editorZoom || 100) - 10));
    document.getElementById("editor-zoom-in")?.addEventListener("click", () => setEditorZoom(Number(state.editorZoom || 100) + 10));
    document.getElementById("editor-zoom-fit")?.addEventListener("click", () => {
      const canvas = document.getElementById("editor-canvas");
      const pages = state.currentDocument?.spec?.pages || [];
      const page = pages[editorPageIndex(state.currentDocument)];
      if (!canvas || !page) return;
      const base = Number(page.width_pt ?? page.widthPt ?? 595) * (96 / 72);
      const available = state.splitView && document.querySelector(".ac-pair") ? (canvas.clientWidth - 88) / 2 : canvas.clientWidth - 64;
      if (base > 0) setEditorZoom(Math.floor((available / base) * 100));
    });
    document.querySelectorAll("#toggle-revisions").forEach((button) => button.addEventListener("click", () => {
      state.editorPanelOpen = !state.editorPanelOpen;
      render();
    }));
    document.querySelectorAll("[data-editor-page]").forEach((button) => button.addEventListener("click", () => {
      setEditorPage(Number(button.dataset.editorPage));
    }));
  }

  async function uploadSelectedFile() {
    const input = document.getElementById("upload-file");
    const file = input?.files?.[0];
    if (!file) { notify(t("upload.no_file"), true); return; }
    if (file.size > 64 * 1024 * 1024) { notify(t("upload.too_large"), true); return; }
    const status = document.getElementById("upload-status");
    const progress = document.getElementById("upload-progress");
    const form = new FormData();
    form.append("file", file, file.name);
    form.append("language", document.getElementById("upload-language")?.value || "ru,en");
    if (status) status.textContent = t("upload.uploading");
    if (progress) { progress.hidden = false; progress.value = 0; }
    const xhr = new XMLHttpRequest();
    xhr.open("POST", "/api/uploads");
    xhr.withCredentials = true;
    xhr.upload.onprogress = (event) => {
      if (progress && event.lengthComputable) progress.value = Math.round(event.loaded / event.total * 100);
      if (status && event.lengthComputable) status.textContent = t("upload.uploading_percent", { percent: Math.round(event.loaded / event.total * 100) });
    };
    xhr.onerror = () => { if (status) status.textContent = t("upload.failed_status"); notify(t("upload.request_failed"), true); };
    xhr.onload = async () => {
      let value;
      try { value = JSON.parse(xhr.responseText); } catch { value = {}; }
      if (xhr.status < 200 || xhr.status >= 300) {
        if (status) status.textContent = value.error || t("upload.failed_code", { status: xhr.status });
        notify(value.error || t("upload.failed"), true);
        return;
      }
      state.lastUpload = value.upload;
      if (status) status.textContent = t("upload.added", { name: value.upload.name });
      notify(t("upload.uploaded", { name: value.upload.name }));
      if (input) input.value = "";
      try { await refreshData(); } catch { /* Existing page remains usable if the refresh races. */ }
    };
    xhr.send(form);
  }

  async function runConvert() {
    const documentId = document.getElementById("convert-document")?.value;
    const target = document.getElementById("convert-format")?.value;
    if (!safeId(documentId)) { notify(t("convert.idle"), true); return; }
    await createJob({ kind: "convert", documentId, target });
  }

  async function runDigitize() {
    const uploadId = document.getElementById("digitize-upload")?.value;
    const language = document.getElementById("digitize-language")?.value || "ru,en";
    const dpi = Number(document.getElementById("digitize-dpi")?.value || 200);
    if (!safeId(uploadId)) { notify(t("digitize.idle"), true); return; }
    await createJob({ kind: "digitize", uploadId, language, dpi });
  }

  async function runCompare() {
    const aId = document.getElementById("compare-a")?.value;
    const bId = document.getElementById("compare-b")?.value;
    const pages = !!document.getElementById("compare-pages")?.checked;
    if (!safeId(aId) || !safeId(bId) || aId === bId) { notify(t("compare.idle"), true); return; }
    await createJob({ kind: "compare", aId, bId, pages });
  }

  async function createJob(body) {
    try {
      const response = await api("/api/jobs", { method: "POST", body });
      notify(t("convert.queued", { label: jobLabel(response.job) }));
      await refreshData();
      location.hash = "#jobs";
    } catch (error) { notify(error.message || t("convert.create_failed"), true); }
  }

  async function cancelJob(id) {
    if (!safeId(id)) return;
    try {
      await api(`/api/jobs/${encodeURIComponent(id)}/cancel`, { method: "POST" });
      notify(t("jobs.cancel_requested"));
      await refreshData();
    } catch (error) { notify(error.message || t("jobs.cancel_failed"), true); }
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
      notify(t("settings.saved"));
    } catch (error) { notify(error.message || t("settings.save_failed"), true); }
  }

  async function loadEditor(id) {
    if (!safeId(id) || state.loadingDocument === id) return;
    state.loadingDocument = id;
    state.currentDocument = null;
    state.editorPage = 0;
    state.editorZoom = 100;
    state.editorPanelOpen = false;
    state.inkMode = "off";
    state.sourceView = false;
    state.splitView = false;
    state.showOcrReview = true;
    state.layoutMode = false;
    state.structureBlock = null;
    state.structureCell = null;
    state.undoStack = [];
    state.redoStack = [];
    state.findOpen = false;
    state.findQuery = "";
    state.replaceQuery = "";
    state.findIndex = -1;
    state.perspectiveOpen = false;
    state.perspectivePoints = [];
    render();
    try {
      const [{ document }, revisions] = await Promise.all([
        api(`/api/documents/${encodeURIComponent(id)}`),
        api(`/api/documents/${encodeURIComponent(id)}/revisions`),
      ]);
      if (getRoute().id !== id) return;
      state.currentDocument = document;
      state.ocrLanguage = document.language && document.language !== "und" ? document.language : state.data.settings?.defaultLanguage || "ru,en";
      state.ocrEnhance = false;
      state.revisions = revisions.revisions || [];
      state.draft.clear();
      state.signatureDrafts.clear();
      state.formatDrafts.clear();
      state.selectedBlock = null;
      state.dirty = false;
      render();
    } catch (error) {
      state.currentDocument = null;
      render();
      notify(error.message || t("editor.load_failed"), true);
    } finally {
      if (state.loadingDocument === id) {
        state.loadingDocument = null;
        if (getRoute().id === id && !state.currentDocument) render();
      }
    }
  }

  function markEditorDirty() {
    state.dirty = true;
    if (state.findOpen) updateFindCount();
    const label = document.getElementById("save-state");
    if (label) { label.textContent = t("editor.unsaved"); label.className = "save-state dirty"; }
    clearTimeout(state.autosaveTimer);
    state.autosaveTimer = setTimeout(() => saveDocument(true), 1100);
  }

  async function saveDocument(automatic = false, note = t("editor.autosave_note")) {
    if (state.savePromise) {
      await state.savePromise;
      if (state.dirty) return saveDocument(automatic, note);
      return;
    }
    const current = state.currentDocument;
    if (!current) return;
    const submitted = new Map(state.draft);
    const inkSubmitted = new Map(state.signatureDrafts);
    const formatSubmitted = new Map(state.formatDrafts);
    const newTitle = submitted.get("__title") ?? current.title;
    const edits = [];
    for (const page of current.spec.pages || []) {
      for (const block of page.blocks || []) {
        const edit = { blockId: block.id };
        if (submitted.has(block.id)) {
          const value = submitted.get(block.id);
          if (block.table) {
            if (!sameJson(value, block.table.cells.map((cell) => cell.text))) edit.cells = value;
          } else if (value !== block.text) edit.text = value;
        }
        if (formatSubmitted.has(block.id)) Object.assign(edit, formatSubmitted.get(block.id));
        if (Object.keys(edit).length > 1) edits.push(edit);
      }
    }
    const signatures = Array.from(inkSubmitted, ([page, signature]) => ({ page, signature }));
    const acknowledge = () => {
      for (const [key, value] of submitted) if (state.draft.get(key) === value) state.draft.delete(key);
      for (const [key, value] of inkSubmitted) if (state.signatureDrafts.get(key) === value) state.signatureDrafts.delete(key);
      for (const [key, value] of formatSubmitted) if (state.formatDrafts.get(key) === value) state.formatDrafts.delete(key);
      state.dirty = state.draft.size > 0 || state.signatureDrafts.size > 0 || state.formatDrafts.size > 0;
    };
    const status = (message) => {
      const label = documentElement("save-state");
      if (label) { label.textContent = message; label.className = `save-state ${state.dirty ? "dirty" : "saved"}`; }
    };
    if (!edits.length && !signatures.length && newTitle === current.title) {
      acknowledge(); status(t("editor.saved")); return;
    }
    state.saving = true;
    status(t("editor.saving_changes"));
    state.savePromise = (async () => {
      try {
        const response = await api(`/api/documents/${encodeURIComponent(current.id)}`, {
          method: "PATCH", body: { baseUpdatedAt: current.updatedAt, edits, signatures, title: newTitle, note },
        });
        if (state.currentDocument?.id !== current.id) return;
        state.currentDocument = response.document;
        if (response.revisionId) recordRevision(response, note);
        acknowledge();
        status(t(state.dirty ? "editor.unsaved" : "editor.saved"));
        const count = document.querySelector("#toggle-revisions .ac-count");
        if (count) count.textContent = state.revisions.length;
        if (!automatic) notify(t("editor.changes_saved"));
        if (state.dirty) {
          clearTimeout(state.autosaveTimer);
          state.autosaveTimer = setTimeout(() => saveDocument(true), 1100);
        }
      } catch (error) {
        if (state.currentDocument?.id === current.id) { state.dirty = true; status(error.message || t("editor.save_failed")); }
        notify(error.message || t("editor.save_edits_failed"), true);
      } finally {
        state.saving = false; state.savePromise = null;
        const button = documentElement("save-document"); if (button) button.disabled = false;
      }
    })();
    return state.savePromise;
  }

  function documentElement(id) { return document.getElementById(id); }

  function refreshUndoButtons() {
    const undo = documentElement("undo-edit");
    const redo = documentElement("redo-edit");
    if (undo) undo.disabled = !state.undoStack.length || state.structureBusy;
    if (redo) redo.disabled = !state.redoStack.length || state.structureBusy;
  }

  function recordRevision(response, note, mode = "normal") {
    if (!response.revisionId) return;
    state.revisions.push({ id: response.revisionId, createdAt: response.document.updatedAt, note, editsCount: response.applied });
    if (mode === "undo") state.redoStack.push(response.revisionId);
    else if (mode === "redo") state.undoStack.push(response.revisionId);
    else { state.undoStack.push(response.revisionId); state.redoStack = []; }
    refreshUndoButtons();
  }

  async function prepareStructureEdit() {
    if (state.structureBusy || !state.currentDocument) return false;
    const id = state.currentDocument.id;
    if (state.dirty || state.savePromise) await saveDocument(false);
    return !state.dirty && state.currentDocument?.id === id && !state.structureBusy;
  }

  async function mutateStructure(edit, after) {
    if (!await prepareStructureEdit() || state.structureBusy) return;
    const current = state.currentDocument;
    state.structureBusy = true;
    refreshUndoButtons();
    try {
      const response = await api(`/api/documents/${encodeURIComponent(current.id)}/structure`, { method: "POST", body: { baseUpdatedAt: current.updatedAt, ...edit } });
      if (state.currentDocument?.id !== current.id) return;
      state.currentDocument = response.document;
      recordRevision(response, t("editor.structure"));
      if (after) after(response.document);
      state.editorPage = editorPageIndex(response.document);
    } catch (error) { notify(error.message, true); }
    finally { state.structureBusy = false; render(); }
  }

  async function runEditorOcr(mode) {
    if (mode !== "missing" && !window.confirm(t("editor.ocr_confirm"))) return;
    if (!await prepareStructureEdit() || state.structureBusy) return;
    const current = state.currentDocument;
    const page = editorPageIndex(current);
    const blockId = mode === "block" ? state.structureBlock : null;
    const corners = mode === "perspective" ? state.perspectivePoints.slice() : null;
    if ((mode === "block" && !blockId) || (corners && corners.length !== 4)) return;
    state.structureBusy = true; state.ocrWorking = true; render();
    try {
      const response = await api(`/api/documents/${encodeURIComponent(current.id)}/ocr`, { method: "POST", body: { baseUpdatedAt: current.updatedAt, page, blockId, missingOnly: mode === "missing", enhance: state.ocrEnhance, language: state.ocrLanguage, corners } });
      if (state.currentDocument?.id !== current.id) return;
      state.currentDocument = response.document;
      recordRevision(response, t("editor.ocr_page"));
      state.structureBlock = null; state.structureCell = null; state.selectedBlock = null;
      if (mode === "perspective") { state.perspectiveOpen = false; state.perspectivePoints = []; }
      notify(t("editor.ocr_finished"));
    } catch (error) { notify(error.message, true); }
    finally { state.structureBusy = false; state.ocrWorking = false; render(); }
  }

  async function restoreRevision(revisionId, mode = "normal") {
    if (!safeId(revisionId) || !await prepareStructureEdit() || state.structureBusy) return;
    const current = state.currentDocument;
    state.structureBusy = true;
    refreshUndoButtons();
    try {
      const response = await api(`/api/documents/${encodeURIComponent(current.id)}/revisions/${encodeURIComponent(revisionId)}/restore`, { method: "POST", body: { baseUpdatedAt: current.updatedAt } });
      if (state.currentDocument?.id !== current.id) return;
      state.currentDocument = response.document;
      if (mode === "undo") state.undoStack.pop();
      if (mode === "redo") state.redoStack.pop();
      recordRevision(response, t("editor.revision_loaded"), mode);
      state.editorPage = editorPageIndex(response.document);
      state.structureBlock = null;
      state.structureCell = null;
      notify(t("editor.revision_loaded"));
    } catch (error) { notify(error.message || t("editor.revision_failed"), true); }
    finally { state.structureBusy = false; render(); }
  }

  async function undoOrRedo(mode) {
    if (!await prepareStructureEdit()) return;
    const stack = mode === "undo" ? state.undoStack : state.redoStack;
    if (stack.length) await restoreRevision(stack.at(-1), mode);
  }

  async function exportDocument(format) {
    const current = state.currentDocument;
    if (!current) return;
    if (state.dirty || state.savePromise) {
      await saveDocument(false, t("editor.saved_before_export"));
      if (state.dirty) return;
    }
    try {
      const response = await api(`/api/documents/${encodeURIComponent(current.id)}/export`, { method: "POST", body: { format } });
      notify(t("editor.export_queued", { format: format === "pdf_scan" ? "PDF" : format.toUpperCase() }));
      await refreshData();
      location.hash = "#jobs";
    } catch (error) { notify(error.message || t("editor.export_failed"), true); }
  }

  function attachHashChange() {
    app.addEventListener("click", (event) => {
      const languageButton = event.target instanceof Element ? event.target.closest("[data-set-lang]") : null;
      if (languageButton) {
        switchLanguage(languageButton.dataset.setLang);
        return;
      }
      const target = event.target instanceof Element ? event.target.closest("[data-cancel-job]") : null;
      if (target) cancelJob(target.dataset.cancelJob);
    });
    window.addEventListener("hashchange", async () => {
      if (state.dirty && !window.confirm(t("editor.confirm_leave"))) {
        history.pushState(null, "", `#editor/${state.currentDocument?.id || ""}`);
        return;
      }
      clearTimeout(state.autosaveTimer);
      state.draft.clear();
      state.signatureDrafts.clear();
      state.formatDrafts.clear();
      state.selectedBlock = null;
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
    window.addEventListener("keydown", (event) => {
      if (state.currentDocument && (event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") {
        event.preventDefault(); saveDocument();
      }
      if (state.currentDocument && (event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f") {
        event.preventDefault(); state.findOpen = true; render(); documentElement("editor-find-query")?.focus();
      }
      if (state.currentDocument && (event.ctrlKey || event.metaKey) && !event.target.matches?.("input, textarea, [contenteditable]")) {
        const key = event.key.toLowerCase();
        if (key === "z" || key === "y") { event.preventDefault(); undoOrRedo(key === "y" || event.shiftKey ? "redo" : "undo"); }
      }
    });
    window.addEventListener("beforeunload", (event) => {
      if (state.dirty) { event.preventDefault(); event.returnValue = ""; }
    });
  }

  attachHashChange();
  bootstrap();
})();
