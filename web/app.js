const TOKEN_KEY = "openlist-descargas-token";
const state = {
  token: localStorage.getItem(TOKEN_KEY) || "",
  tab: "colas",
  queues: [],
  nasPath: "",
  nasQuery: "",
  nasSelected: new Set(),
  nas: null,
  nasView: localStorage.getItem("kitsu-view") || "list",
  nasSort: localStorage.getItem("kitsu-sort") || "name",
  nasSortDir: localStorage.getItem("kitsu-sort-dir") || "asc",
  nasSelecting: false,
  clipboard: loadClipboard(),
  fsJobId: "",
  fsJobTimer: null,
  actionReturn: null,
  historyReady: false,
  tvMode: false,
  lastFocusGroup: "",
  playerHudBackAt: 0,
  subStyle: loadSubStyle(),
  pickerPath: null,
  pickerTarget: null,
  pickerAbsolute: false,
  extractJobs: [],
  extractQueue: { max_concurrent: 1, active_count: 0, queued_count: 0, jobs: [] },
  extractPoll: null,
  extractBannerTimer: null,
  activityPane: "copias",
  fsQueue: { active_count: 0, queued_count: 0, jobs: [] },
  fsPoll: null,
  fsExpanded: new Set(),
  playerPath: "",
  playerName: "",
  playerTracks: null,
  playerStart: 0,
  playerStarted: false,
  playerSeeking: false,
  playerTick: null,
  playerHudTimer: null,
  playerCssFullscreen: false,
  playerCues: [],
  playerSubGen: 0,
  playerSubTick: null,
  playerSubFrame: null,
  playerSubFrameVideo: false,
  playerSubHtml: "",
  playerSubPrefetch: null,
  playerStarting: false,
  playerBuffering: false,
  userPaused: false,
  playerWatchdog: null,
  playerRetryTimer: null,
  playerRetryCount: 0,
  playerRecovering: false,
  playerStreamLoading: false,
  preparingSubtitles: false,
  playerHlsPlaybackStarted: false,
  preplayOpenedAt: 0,
  webosLastValidTime: 0,
  webosResumeCount: 0,
  webosRemuxResume: false,
  webosRecovering: false,
  playerSmoothSince: 0,
  playerLastBufferedEnd: 0,
  playerFinished: false,
  uploadXhr: null,
  fichaOpen: false,
  panelFichaOpen: false,
  playerBackAt: 0,
  playerHudLockUntil: 0,
  driveTelemetryTimer: null,
  playerTapTimer: null,
  playerLastTap: 0,
  playerLastTapX: 0,
  playerLastTouchAt: 0,
  playerSuppressHudClickUntil: 0,
  pendingPairs: [],
  pairTimer: null,
  castPath: "",
  castName: "",
  castDevices: [],
  castStatus: null,
  drives: { source: "openlist", path: "/", mode: "files", entries: [], folderEntries: [], searchEntries: [], selected: new Set(), crumbs: [{ path: "/", name: "Inicio" }], browseError: "", query: "", link: "", searchOpen: false, searchTimer: null },
  cloudLevel: "providers",
  cloudEdit: "",
  cloudAccountId: "",
  cloudAdding: false,
  cloudEditReturn: "providers",
  cloudPlace: null,
  cloudScroll: 0,
  nasNav: { stack: [""], index: 0 },
  queueDetailId: "",
  queueDetailTab: "resumen",
  queueDetailPath: "",
  queueEdit: "",
  queueSpeed: {},
  activityDetail: null,
  castPick: "",
  castScanned: false,
  pretranscodeId: "",
  pretranscodeTimer: null,
  hlsSession: "",
  seekAccum: 0,
  seekTimer: null,
  audioLang: localStorage.getItem("kitsu-audio-lang") || "",
  subLang: localStorage.getItem("kitsu-sub-lang") || "",
  providers: null,
  settings: null,
  passwords: [],
  poll: null,
  updateInfo: null,
  updateBusy: false,
  updateStatus: "",
};

const $ = (id) => document.getElementById(id);

function toast(msg) {
  const el = $("toast");
  el.textContent = msg;
  el.classList.remove("hidden");
  clearTimeout(toast._t);
  toast._t = setTimeout(() => el.classList.add("hidden"), 2800);
}

function fmtBytes(n) {
  const v = Number(n) || 0;
  if (v < 1024) return `${v} B`;
  const u = ["KiB", "MiB", "GiB", "TiB"];
  let x = v / 1024, i = 0;
  while (x >= 1024 && i < u.length - 1) { x /= 1024; i += 1; }
  return `${x.toFixed(x >= 10 ? 0 : 1)} ${u[i]}`;
}

function fmtSpeed(bps) {
  const value = Number(bps) || 0;
  const mb = value / 1e6;
  if (mb >= 100) return `${mb.toFixed(0)} MB/s`;
  if (mb >= 10) return `${mb.toFixed(1)} MB/s`;
  if (mb >= 1) return `${mb.toFixed(1)} MB/s`;
  const kb = value / 1e3;
  if (kb >= 1) return `${kb.toFixed(0)} KB/s`;
  return `${Math.round(value)} B/s`;
}

function fmtEta(remaining, speed) {
  if (!speed || speed <= 0) return "—";
  const s = Math.round(remaining / speed);
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.round(s / 60)} min`;
  return `${(s / 3600).toFixed(1)} h`;
}

async function api(path, opts = {}) {
  const headers = Object.assign({ Authorization: `Bearer ${state.token}` }, opts.headers || {});
  if (opts.json) {
    headers["Content-Type"] = "application/json";
    opts.body = JSON.stringify(opts.json);
  }
  const res = await fetch(path, Object.assign({}, opts, { headers }));
  if (res.status === 401) {
    logout();
    throw new Error("Token inválido");
  }
  const type = res.headers.get("content-type") || "";
  const data = type.includes("application/json") ? await res.json() : await res.text();
  if (!res.ok) {
    const msg = data && data.error ? data.error : `Error ${res.status}`;
    throw new Error(msg);
  }
  return data;
}

function mediaUrl(path, download) {
  const q = new URLSearchParams({ path, token: state.token });
  if (download) q.set("download", "1");
  return `/api/v1/nas/file?${q}`;
}

function showApp() {
  $("gate").classList.add("hidden");
  $("app").classList.remove("hidden");
}

function logout() {
  state.token = "";
  localStorage.removeItem(TOKEN_KEY);
  $("app").classList.add("hidden");
  $("gate").classList.remove("hidden");
}

function setTab(tab, fromHistory) {
  if (tab === "extracciones") {
    state.activityPane = "extracciones";
    tab = "actividad";
  } else if (tab === "copias") {
    state.activityPane = "copias";
    tab = "actividad";
  }
  if (tab !== "ajustes") {
    closeSystemStatus(false);
    closeLiveUsers(false);
  }
  if (tab !== "colas") state.queueEdit = "";
  if (tab !== "nas") {
    state.nasSelected = new Set();
    state.nasSelecting = false;
    if ($("select-bar")) $("select-bar").classList.add("hidden");
    const topbar = document.querySelector(".topbar");
    if (topbar) topbar.classList.remove("hidden");
  }
  if (state.tab === "drives" && tab !== "drives") rememberCloudPlace();
  if (tab === "drives" && state.tab !== "drives") restoreCloudPlace();
  state.tab = tab;
  document.querySelectorAll(".tab").forEach((el) => el.classList.toggle("active", el.id === `tab-${tab}`));
  document.querySelectorAll(".nav-btn").forEach((el) => el.classList.toggle("active", el.dataset.tab === tab));
  const titles = { nas: "Archivos", historial: "Historial", drives: "Cloud", colas: "Descargas", actividad: "Actividad", extracciones: "Actividad", ajustes: "Ajustes" };
  if ($("top-title")) $("top-title").textContent = titles[tab] || "kitsuDrive";
  $("view-toggle").classList.add("hidden");
  $("sort-toggle").classList.toggle("hidden", tab !== "nas" || !state.nasPath);
  const cloudBrowse = tab === "drives" && state.cloudLevel === "browse";
  if ($("cloud-search-btn")) $("cloud-search-btn").classList.toggle("hidden", !cloudBrowse);
  if ($("cloud-link-btn")) $("cloud-link-btn").classList.toggle("hidden", !cloudBrowse);
  render();
  if (tab === "drives") restoreCloudScroll();
  if (tab !== "drives") syncDriveSelectBar();
  sendPresenceHeartbeat();
  if (tab === "historial") {
    refreshUserHistory().then(() => {
      if (state.tab === "historial") renderHistorial();
    }).catch(() => {});
  }
  if (!fromHistory) pushAppHistory({ tab, path: state.nasPath || "" });
}

async function boot() {
  if ("serviceWorker" in navigator) {
    navigator.serviceWorker.register("/sw.js").catch(() => {});
  }
  $("gate-form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    state.token = $("token-input").value.trim();
    try {
      await api("/api/v1/queues");
      localStorage.setItem(TOKEN_KEY, state.token);
      $("gate-error").hidden = true;
      showApp();
      ensureHistorySentinel();
      await refreshAll();
      try { await startUserSession(); } catch (_) {}
      startPoll();
    } catch (err) {
      $("gate-error").hidden = false;
      $("gate-error").textContent = err.message;
    }
  });
  document.querySelectorAll(".nav-btn").forEach((btn) => btn.addEventListener("click", () => setTab(btn.dataset.tab)));
  if ($("extract-banner-open")) $("extract-banner-open").addEventListener("click", () => {
    hideExtractBanner();
    setTab("extracciones");
  });
  if ($("job-open")) $("job-open").addEventListener("click", () => {
    const jobs = (state.fsQueue && state.fsQueue.jobs) || [];
    const live = jobs.find((job) => job.status === "running") || jobs.find((job) => job.status === "queued");
    if (live) state.fsExpanded.add(live.id || live.job_id);
    setTab("copias");
  });
  if ($("extract-banner-close")) $("extract-banner-close").addEventListener("click", hideExtractBanner);
  $("player-close").addEventListener("click", closePlayer);
  $("player-stage-close").addEventListener("click", closePlayer);
  $("player-cast").addEventListener("click", () => openCast(state.playerPath, state.playerName));
  if ($("player-cast-stage")) $("player-cast-stage").addEventListener("click", () => openCast(state.playerPath, state.playerName));
  if ($("player-subs-btn")) $("player-subs-btn").addEventListener("click", () => openPlayerStylePanel());
  if ($("player-hide-hud")) $("player-hide-hud").addEventListener("click", () => hidePlayerHudForced());
  if ($("player-ficha-toggle")) $("player-ficha-toggle").addEventListener("click", () => {
    state.fichaOpen = !state.fichaOpen;
    renderMediaMeta();
  });
  if ($("player-panel-ficha-toggle")) $("player-panel-ficha-toggle").addEventListener("click", () => {
    state.panelFichaOpen = !state.panelFichaOpen;
    renderMediaMeta();
  });
  if ($("player-sub-style-btn")) $("player-sub-style-btn").addEventListener("click", () => openPlayerStylePanel());
  if ($("player-style-close")) $("player-style-close").addEventListener("click", () => {
    closePlayerStylePanel();
    closePlayerTracksPanel();
    showPlayerHud();
  });
  if ($("player-panel-goto-btn")) $("player-panel-goto-btn").addEventListener("click", () => {
    $("player-goto").value = $("player-panel-goto").value;
    gotoPlayerTime();
  });
  bindSubtitleStyleControls();
  bindShellControls();
  bindProfileGate();
  detectTvMode();
  hardenPlayerVideo();
  applySubtitleStyle();
  $("pair-start").addEventListener("click", startPairFromGate);
  $("pair-alert").addEventListener("click", () => setTab("ajustes"));
  $("player-play").addEventListener("click", () => {
    requestAppFullscreen();
    startPlaybackWhenReady(selectedPlayerStart());
    setTimeout(() => sendPresenceHeartbeat(), 700);
  });
  $("player-toggle").addEventListener("click", togglePlayerPlayback);
  $("player-center-back").addEventListener("click", () => queueSkipPlayer(-10));
  $("player-center-fwd").addEventListener("click", () => queueSkipPlayer(10));
  if ($("player-problems")) $("player-problems").addEventListener("click", () => $("player-problem-box").classList.toggle("hidden"));
  if ($("player-live-transcode")) $("player-live-transcode").addEventListener("click", () => {
    $("player-mode").value = "vaapi";
    $("player-stage-mode").value = "vaapi";
    requestAppFullscreen();
    startPlaybackWhenReady(selectedPlayerStart());
  });
  if ($("player-pretranscode")) $("player-pretranscode").addEventListener("click", startPretranscode);
  if ($("player-pretranscode-cancel")) $("player-pretranscode-cancel").addEventListener("click", cancelPretranscode);
  $("player-goto-toggle").addEventListener("click", togglePlayerGoto);
  $("player-goto-btn").addEventListener("click", gotoPlayerTime);
  $("player-goto").addEventListener("keydown", (ev) => {
    if (ev.key === "Enter") {
      ev.preventDefault();
      gotoPlayerTime();
    }
  });
  $("player-setup-goto-btn").addEventListener("click", gotoSetupPlayerTime);
  $("player-setup-goto").addEventListener("keydown", (ev) => {
    if (ev.key === "Enter") {
      ev.preventDefault();
      gotoSetupPlayerTime();
    }
  });
  $("player-fullscreen").addEventListener("click", togglePlayerFullscreen);
  bindPlayerSeekBar($("player-seek-bar"));
  bindPlayerSeekBar($("player-setup-bar"));
  $("player-tracks-btn").addEventListener("click", togglePlayerTracksPanel);
  $("player-tracks-close").addEventListener("click", closePlayerTracksPanel);
  $("player-mute").addEventListener("click", togglePlayerMute);
  $("player-volume").addEventListener("input", setPlayerVolume);
  $("player-audio").addEventListener("change", () => syncPlayerTrackSelects("audio"));
  $("player-subs").addEventListener("change", () => syncPlayerTrackSelects("subs"));
  $("player-mode").addEventListener("change", () => syncPlayerTrackSelects("mode"));
  $("player-stage-audio").addEventListener("change", () => {
    syncPlayerTrackSelects("stage-audio");
    if (state.playerStarted) {
      cancelPlayerRetry();
      loadPlayerStream(playerRealTime());
      applySubtitle();
    }
  });
  $("player-stage-mode").addEventListener("change", () => {
    syncPlayerTrackSelects("stage-mode");
    renderMediaMeta();
    if (state.playerStarted) {
      cancelPlayerRetry();
      loadPlayerStream(playerRealTime());
    }
  });
  $("player-stage-subs").addEventListener("change", () => {
    syncPlayerTrackSelects("stage-subs");
    prewarmSelectedSubtitle();
    if (state.playerStarted) applySubtitle();
  });
  bindPlayerStageEvents();
  document.addEventListener("keydown", onPlayerBackCapture, true);
  document.addEventListener("keydown", onAppKeydown);
  window.addEventListener("popstate", onAppPopState);
  window.addEventListener("resize", syncPreplayFicha);
  bindPlayerMediaSession();
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden && state.token) {
      refreshExtractJobs(true);
      refreshFsJobs(true);
    }
  });
  document.addEventListener("cursorStateChange", onCursorStateChange);
  document.addEventListener("fullscreenchange", () => {
    syncPlayerFullscreenButton();
    syncPlayerEscapeLock();
  });
  document.addEventListener("webkitfullscreenchange", () => {
    syncPlayerFullscreenButton();
    syncPlayerEscapeLock();
  });
  $("extract-cancel").addEventListener("click", closeExtract);
  $("extract-form").addEventListener("submit", submitExtract);
  if ($("download-cancel")) $("download-cancel").addEventListener("click", closeCloudDownload);
  if ($("download-cancel-btn")) $("download-cancel-btn").addEventListener("click", closeCloudDownload);
  if ($("download-form")) $("download-form").addEventListener("submit", submitCloudDownload);
  if ($("download-queue")) $("download-queue").addEventListener("change", updateDownloadSpace);
  $("extract-subfolder").addEventListener("change", () => {
    setExtractCreateSubfolderPref($("extract-subfolder").checked);
  });
  $("extract-browse").addEventListener("click", () => openPicker("extract-dest", false));
  $("move-cancel").addEventListener("click", () => $("move-modal").classList.add("hidden"));
  $("move-browse").addEventListener("click", () => openPicker("move-dest", false));
  $("move-form").addEventListener("submit", submitMove);
  $("picker-cancel").addEventListener("click", closePicker);
  $("picker-use").addEventListener("click", usePickerFolder);
  $("picker-up").addEventListener("click", () => {
    if (state.pickerPath === null) return;
    const parts = String(state.pickerPath).split("/").filter(Boolean);
    if (parts.length <= 1) {
      openPickerPath(null);
      return;
    }
    parts.pop();
    openPickerPath(parts.join("/"));
  });
  $("picker-mkdir").addEventListener("click", pickerMkdir);
  $("cast-close").addEventListener("click", closeCast);
  $("cast-scan").addEventListener("click", scanCastDevices);
  $("cast-manual").addEventListener("click", playCastManual);
  document.querySelectorAll("[data-cast-pick]").forEach((btn) => {
    btn.addEventListener("click", () => pickCastType(btn.dataset.castPick));
  });
  if ($("cloud-search-btn")) $("cloud-search-btn").addEventListener("click", openCloudSearch);
  if ($("cloud-link-btn")) $("cloud-link-btn").addEventListener("click", openCloudLinkPrompt);
  $("cast-play").addEventListener("click", () => castControl("play"));
  $("cast-pause").addEventListener("click", () => castControl("pause"));
  $("cast-stop").addEventListener("click", () => castControl("stop"));
  $("cast-seek").addEventListener("change", () => {
    const status = state.castStatus || {};
    const duration = Number(status.duration) || 0;
    const seconds = duration > 0 ? (Number($("cast-seek").value) / 100) * duration : Number($("cast-seek").value);
    castControl("seek", { seek: seconds });
  });
  $("cast-volume").addEventListener("change", () => castControl("volume", { volume: Number($("cast-volume").value) }));
  if (state.token) {
    try {
      await api("/api/v1/queues");
      showApp();
      ensureHistorySentinel();
      await refreshAll();
      try { await startUserSession(); } catch (_) {}
      startPoll();
    } catch {
      logout();
    }
  } else {
    $("gate").classList.remove("hidden");
  }
}

function startPoll() {
  clearInterval(state.poll);
  state.poll = setInterval(() => {
    if (state.tab === "colas" || state.tab === "drives") refreshQueues(true);
    if (fsBusyCount() > 0) renderTransferBanner();
    if (!$("cast-modal").classList.contains("hidden") && state.castStatus && state.castStatus.active) {
      refreshCastStatus(true);
    }
    refreshPairs(true);
  }, 1000);
}

async function refreshAll() {
  await Promise.all([refreshQueues(), refreshNas(), refreshProviders(), refreshSettings(), refreshExtractJobs(true), refreshFsJobs(true), refreshPairs(true)]);
  render();
  renderRailDrives();
  renderClipboardBanner();
}

async function refreshQueues(silent) {
  try {
    state.queues = (await api("/api/v1/queues")).queues || [];
    recordQueueSpeeds();
    if (state.tab === "colas") renderQueueList();
    if (state.tab === "drives") syncDriveSelectBar();
  } catch (err) {
    if (!silent) toast(err.message);
  }
}

function offlineNasParts(path) {
  const raw = path || "";
  if (!raw.startsWith("offline/")) return null;
  const rest = raw.slice("offline/".length);
  const slash = rest.indexOf("/");
  if (slash < 0) return { serial: rest, rel: "" };
  return { serial: rest.slice(0, slash), rel: rest.slice(slash + 1) };
}

function nasIsOffline() {
  return !!offlineNasParts(state.nasPath);
}

async function refreshNas() {
  const offline = offlineNasParts(state.nasPath);
  if (offline) {
    const listed = await api(`/api/v1/nas/catalog/${encodeURIComponent(offline.serial)}/list?path=${encodeURIComponent(offline.rel)}`);
    state.nas = {
      path: state.nasPath,
      offline: true,
      serial: offline.serial,
      model: listed.model || "",
      label: listed.label || offline.serial,
      drives: (state.nas && state.nas.drives) || [],
      entries: (listed.entries || []).map((entry) => ({
        ...entry,
        path: `offline/${offline.serial}/${entry.path}`,
      })),
    };
    return;
  }
  state.nas = await api(`/api/v1/nas/list?path=${encodeURIComponent(state.nasPath)}`);
  try {
    state.catalog = await api("/api/v1/nas/catalog");
  } catch (_) {
    state.catalog = state.catalog || { drives: [] };
  }
  scheduleDriveTelemetryRefresh();
}

function scheduleDriveTelemetryRefresh() {
  clearTimeout(state.driveTelemetryTimer);
  state.driveTelemetryTimer = setTimeout(async () => {
    try {
      const data = await api("/api/v1/nas/drives");
      if (!state.nas) return;
      state.nas.drives = data.drives || [];
      renderRailDrives();
      if (state.tab === "nas" && !state.nasPath) renderNas();
    } catch (_) {}
  }, 1800);
}

function extractBusyCount(queue) {
  const data = queue || state.extractQueue || {};
  return Number(data.active_count || 0) + Number(data.queued_count || 0);
}

function scheduleExtractPoll() {
  clearTimeout(state.extractPoll);
  const busy = extractBusyCount() > 0;
  const delay = busy ? 1200 : (document.hidden ? 8000 : 5000);
  state.extractPoll = setTimeout(() => refreshExtractJobs(true), delay);
}

async function refreshExtractJobs(silent) {
  try {
    const queue = await api("/api/v1/extractions");
    const jobs = queue.jobs || [];
    const doneBefore = (state.extractJobs || []).filter((job) => job.status === "completed" || job.status === "done").length;
    const doneNow = jobs.filter((job) => job.status === "completed" || job.status === "done").length;
    state.extractQueue = queue;
    state.extractJobs = jobs;
    renderExtractBadge();
    if (state.tab === "actividad" || state.tab === "extracciones") renderActividad();
    if (state.tab === "nas") renderExtractJobs();
    if (state.tab === "nas" && doneNow > doneBefore) {
      await refreshNas();
      renderNasList();
    }
  } catch (err) {
    if (!silent) toast(err.message);
  } finally {
    scheduleExtractPoll();
  }
}

function fsBusyCount(queue) {
  const data = queue || state.fsQueue || {};
  return Number(data.active_count || 0) + Number(data.queued_count || 0);
}

function renderExtractBadge() {
  renderActivityBadge();
}

function renderActivityBadge() {
  const count = extractBusyCount() + fsBusyCount();
  document.querySelectorAll("[data-activity-badge], [data-extract-badge]").forEach((badge) => {
    badge.textContent = String(count);
    badge.classList.toggle("hidden", count <= 0);
  });
}

function scheduleFsPoll() {
  clearTimeout(state.fsPoll);
  const busy = fsBusyCount() > 0;
  const delay = busy ? 1000 : (document.hidden ? 8000 : 5000);
  state.fsPoll = setTimeout(() => refreshFsJobs(true), delay);
}

async function refreshFsJobs(silent) {
  try {
    const queue = await api("/api/v1/nas/jobs");
    const jobs = queue.jobs || [];
    const doneBefore = (state.fsQueue.jobs || []).filter((job) => jobDone(job)).length;
    const doneNow = jobs.filter((job) => jobDone(job)).length;
    state.fsQueue = queue;
    renderActivityBadge();
    renderTransferBanner();
    if (state.tab === "actividad") renderActividad();
    if (state.tab === "nas" && doneNow > doneBefore) {
      await refreshNas();
      renderNasList();
    }
  } catch (err) {
    if (!silent) toast(err.message);
  } finally {
    scheduleFsPoll();
  }
}

function jobDone(job) {
  return ["completed", "failed", "canceled", "done", "error", "cancelled"].includes(job.status);
}

function jobRunning(job) {
  return job.status === "running" || job.status === "queued";
}

function showExtractBanner(count) {
  if (state.tab === "nas" && state.nasPath) return;
  const banner = $("extract-banner");
  if (!banner) return;
  $("extract-banner-title").textContent = count > 1 ? `${count} descompresiones en cola` : "Descompresión en cola";
  $("extract-banner-detail").textContent = "1 extracción a la vez · Cola secuencial";
  banner.classList.remove("hidden");
  clearTimeout(state.extractBannerTimer);
  state.extractBannerTimer = setTimeout(hideExtractBanner, 6000);
}

function hideExtractBanner() {
  const banner = $("extract-banner");
  if (banner) banner.classList.add("hidden");
}

async function refreshProviders() {
  state.providers = await api("/api/v1/providers");
}

async function refreshSettings() {
  state.settings = await api("/api/v1/settings");
  state.passwords = (await api("/api/v1/archive-passwords")).passwords || [];
}

function render() {
  if (state.tab === "colas") renderQueues();
  if (state.tab === "drives") renderDrives();
  if (state.tab === "nas") renderNas();
  if (state.tab === "historial") renderHistorial();
  if (state.tab === "actividad" || state.tab === "extracciones") renderActividad();
  if (state.tab === "ajustes") {
    renderSettings();
    refreshSystemStatusGlance();
    refreshLiveUsersGlance();
    startLiveUsersGlancePoll();
  } else {
    closeSystemStatus(false);
    closeLiveUsers(false);
    stopSystemStatusPoll();
    stopLiveUsersGlancePoll();
  }
}

function bar(used, total, level) {
  const pct = total > 0 ? Math.min(100, Math.round((used / total) * 100)) : 0;
  const cls = level === "full" ? "full" : level === "tight" ? "warn" : "";
  return `<div class="bar ${cls}"><span style="width:${pct}%"></span></div>`;
}

function recordQueueSpeeds() {
  const now = Date.now();
  (state.queues || []).forEach((q) => {
    const samples = state.queueSpeed[q.id] || [];
    samples.push({ t: now, bps: q.speed_bps || 0 });
    state.queueSpeed[q.id] = samples.slice(-60);
  });
}

function renderQueues() {
  const root = $("tab-colas");
  if (state.queueEdit) {
    renderQueueEditor();
    return;
  }
  if (state.queueDetailId) {
    renderQueueDetail();
    return;
  }
  root.innerHTML = `
    <div class="row" style="justify-content:space-between;margin-bottom:10px">
      <h2>Descargas</h2>
      <button class="btn" id="new-queue">Nueva cola</button>
    </div>
    <div class="stack" id="queue-list"></div>
  `;
  $("new-queue").onclick = () => editQueue(null);
  renderQueueList();
}

function renderQueueList() {
  if (state.queueEdit) return;
  if (state.queueDetailId) {
    renderQueueDetail();
    return;
  }
  const list = $("queue-list");
  if (!list) return;
  const scroller = document.querySelector("main");
  const scrollTop = scroller ? scroller.scrollTop : 0;
  const queues = state.queues || [];
  if (!queues.length) {
    list.innerHTML = `<div class="card muted">No hay colas. Crea una para empezar a descargar.</div>`;
    return;
  }
  list.innerHTML = queues.map(queueCard).join("");
  queues.forEach((q) => bindQueue(q));
  if (scroller) scroller.scrollTop = scrollTop;
}

function queueModeLabel(q) {
  const mode = q.start_mode || "auto";
  if (mode === "manual") return q.paused ? "En pausa (manual)" : "Manual";
  if (mode === "scheduled") {
    const window = q.schedule_window_label || `${q.schedule_start || "00:00"}–${q.schedule_end || "07:00"}`;
    let state = q.next_window_label || "Esperando";
    if (q.schedule_override) state = "En marcha";
    else if (q.schedule_active) state = q.paused ? "En pausa" : "En horario";
    return `Horario · ${window} · ${state}`;
  }
  return q.paused ? "Al recibir · Pausada" : "Al recibir";
}

function queueLimitLabel(q) {
  const kbps = Number(q && q.speed_limit_kbps) || 0;
  if (kbps <= 0) return "";
  const mb = kbps / 1000;
  const text = mb >= 10 || Number.isInteger(mb) ? String(mb >= 10 ? Math.round(mb) : mb) : mb.toFixed(1);
  return `Máx ${text} MB/s`;
}

function queueLimitMbpsValue(q) {
  const kbps = Number(q && q.speed_limit_kbps) || 0;
  if (kbps <= 0) return "";
  const mb = kbps / 1000;
  return Number.isInteger(mb) ? String(mb) : String(Math.round(mb * 10) / 10);
}

function queueBadges(q) {
  const limit = queueLimitLabel(q);
  return `<div class="queue-badges">
    <div class="queue-mode-pill">${esc(queueModeLabel(q))}</div>
    ${limit ? `<div class="queue-limit-pill">${esc(limit)}</div>` : ""}
  </div>`;
}

function queueToggleLabel(q) {
  if (!q.paused) return "Pausar";
  return (q.start_mode || "auto") === "manual" ? "Iniciar" : "Continuar";
}

function queueCard(q) {
  const remaining = Math.max(0, (q.total_bytes || 0) - (q.downloaded_bytes || 0));
  const running = !q.paused;
  const toggle = queueToggleLabel(q);
  return `<article class="card compact-job" data-qid="${q.id}">
    <div class="row" style="justify-content:space-between">
      <div>
        <strong>${esc(q.name)}</strong>
        ${queueBadges(q)}
        <div class="muted">${running ? "Activa" : "Pausada"} · ${fmtSpeed(q.speed_bps)} · ETA ${fmtEta(remaining, q.speed_bps)}</div>
      </div>
      <div class="row">
        <button type="button" class="btn small" data-act="toggle" aria-label="${toggle}" title="${toggle}"><span class="material-symbols-rounded">${running ? "pause" : "play_arrow"}</span>${toggle}</button>
        <button type="button" class="icon-btn" data-act="edit" aria-label="Editar" title="Editar"><span class="material-symbols-rounded">edit</span></button>
        <button type="button" class="icon-btn" data-act="clear" aria-label="Limpiar" title="Limpiar"><span class="material-symbols-rounded">cleaning_services</span></button>
        <button type="button" class="icon-btn" data-act="delete" aria-label="Eliminar" title="Eliminar"><span class="material-symbols-rounded">delete</span></button>
      </div>
    </div>
    ${bar(q.downloaded_bytes, q.total_bytes)}
    <div class="muted">${fmtBytes(q.downloaded_bytes)} / ${fmtBytes(q.total_bytes)}</div>
  </article>`;
}

function queueTaskRel(task) {
  return String((task && (task.relative_path || task.file_name)) || "").replace(/^\/+/, "");
}

function queueFolderStats(tasks) {
  const list = tasks || [];
  const size = list.reduce((sum, task) => sum + (Number(task.size) || 0), 0);
  const downloaded = list.reduce((sum, task) => sum + (Number(task.downloaded) || 0), 0);
  const active = list.find((task) => task.status === "downloading" || task.status === "resolving");
  const failed = list.find((task) => task.status === "failed");
  const pending = list.find((task) => task.status === "pending" || task.status === "paused");
  const status = active || failed || pending || list[0] || {};
  return {
    count: list.length,
    size,
    downloaded,
    status_label: status.status_label || "",
  };
}

function queueListLevel(tasks, prefix) {
  const clean = String(prefix || "").replace(/^\/+|\/+$/g, "");
  const base = clean ? `${clean}/` : "";
  const folders = new Map();
  const files = [];
  (tasks || []).forEach((task) => {
    const rel = queueTaskRel(task);
    if (!rel) return;
    if (clean && rel !== clean && !rel.startsWith(base)) return;
    const rest = clean ? rel.slice(base.length) : rel;
    if (!rest) return;
    const slash = rest.indexOf("/");
    if (slash >= 0) {
      const name = rest.slice(0, slash);
      const path = clean ? `${clean}/${name}` : name;
      if (!folders.has(path)) folders.set(path, { name, path, tasks: [] });
      folders.get(path).tasks.push(task);
    } else {
      files.push(task);
    }
  });
  return {
    folders: [...folders.values()].sort((a, b) => a.name.localeCompare(b.name, "es")),
    files: files.sort((a, b) => queueTaskRel(a).localeCompare(queueTaskRel(b), "es")),
  };
}

function queueFolderRow(folder) {
  const stats = queueFolderStats(folder.tasks);
  const filesLabel = stats.count === 1 ? "1 archivo" : `${stats.count} archivos`;
  return `<button type="button" class="queue-folder-row" data-qfolder="${esc(folder.path)}">
    <span class="file-icon" aria-hidden="true"><span class="material-symbols-rounded">folder</span></span>
    <span class="queue-file-copy">
      <strong class="file-name">${esc(folder.name)}</strong>
      <span class="muted">${filesLabel} · ${fmtBytes(stats.downloaded)} / ${fmtBytes(stats.size)}${stats.status_label ? " · " + esc(stats.status_label) : ""}</span>
      ${bar(stats.downloaded, stats.size)}
    </span>
    <span class="material-symbols-rounded queue-folder-go">chevron_right</span>
  </button>`;
}

function queueFileRow(task) {
  const remaining = Math.max(0, (task.size || 0) - (task.downloaded || 0));
  const extract = task.extract_label ? `<div class="${task.extract_status === "needs_password" || task.extract_status === "failed" ? "error" : "muted"}">${esc(task.extract_label)}${task.extract_error && task.extract_status !== "needs_password" ? " · " + esc(task.extract_error) : ""}</div>` : "";
  const retryExtract = (task.extract_status === "needs_password" || task.extract_status === "failed")
    ? `<button type="button" class="icon-btn" data-extract="${task.id}" aria-label="Reintentar descompresión"><span class="material-symbols-rounded">folder_zip</span></button>` : "";
  return `<div class="queue-file-row">
    <span class="file-icon" aria-hidden="true"><span class="material-symbols-rounded">${mediaKind(task.file_name) === "video" ? "movie" : "draft"}</span></span>
    <div class="queue-file-copy">
      <strong class="file-name">${esc(task.file_name)}</strong>
      <div class="muted">${esc(task.status_label)} · ${fmtBytes(task.downloaded)} / ${fmtBytes(task.size)}${task.speed_bps ? ` · ${fmtSpeed(task.speed_bps)} · ETA ${fmtEta(remaining, task.speed_bps)}` : ""}</div>
      ${bar(task.downloaded, task.size)}
      ${task.error ? `<div class="error">${esc(task.error)}</div>` : ""}
      ${extract}
    </div>
    <div class="queue-file-actions">
      ${retryExtract}
      <button type="button" class="icon-btn" data-del-task="${task.id}" aria-label="Quitar"><span class="material-symbols-rounded">close</span></button>
    </div>
  </div>`;
}

function queueListHtml(q) {
  const path = state.queueDetailPath || "";
  const level = queueListLevel(q.tasks || [], path);
  const crumbs = path ? path.split("/").filter(Boolean) : [];
  const crumbHtml = crumbs.map((part, index) => {
    const target = crumbs.slice(0, index + 1).join("/");
    return `<button type="button" data-qpath="${esc(target)}">${esc(part)}</button>`;
  }).join(`<span>›</span>`);
  const rows = [
    ...level.folders.map(queueFolderRow),
    ...level.files.map(queueFileRow),
  ].join("") || `<div class="muted">Sin tareas en esta carpeta</div>`;
  return `
    <div class="row">
      <button type="button" class="btn small ghost" id="queue-retry">Reintentar</button>
    </div>
    ${path ? `<div class="queue-list-nav">
      <button type="button" class="icon-btn" id="queue-list-up" aria-label="Subir"><span class="material-symbols-rounded">arrow_back</span></button>
      <div class="crumbs"><button type="button" data-qpath="">Cola</button><span>›</span>${crumbHtml}</div>
    </div>` : ""}
    <div class="queue-list">${rows}</div>`;
}

function closeQueueDetail() {
  state.queueDetailId = "";
  state.queueDetailTab = "resumen";
  state.queueDetailPath = "";
  renderQueues();
}

function queueDetailGoUp() {
  const parts = String(state.queueDetailPath || "").split("/").filter(Boolean);
  parts.pop();
  state.queueDetailPath = parts.join("/");
  renderQueueDetail();
}

function renderQueueDetail() {
  const root = $("tab-colas");
  const q = (state.queues || []).find((item) => item.id === state.queueDetailId);
  if (!q) {
    closeQueueDetail();
    return;
  }
  const remaining = Math.max(0, (q.total_bytes || 0) - (q.downloaded_bytes || 0));
  const disk = q.disk || {};
  const used = (disk.total_bytes || 0) - (disk.free_bytes || 0);
  const tab = state.queueDetailTab === "cola" ? "cola" : "resumen";
  const samples = state.queueSpeed[q.id] || [];
  root.innerHTML = `
    <div class="job-detail-screen">
      <div class="row">
        <button type="button" class="icon-btn" id="queue-detail-back" aria-label="Volver"><span class="material-symbols-rounded">arrow_back</span></button>
        <h2 style="flex:1;margin:0">${esc(q.name)}</h2>
      </div>
      <div class="detail-tabs">
        <button type="button" class="btn small ${tab === "resumen" ? "" : "ghost"}" data-qtab="resumen">Resumen</button>
        <button type="button" class="btn small ${tab === "cola" ? "" : "ghost"}" data-qtab="cola">Cola en lista</button>
      </div>
      ${tab === "resumen" ? `
        ${speedGraphSvg({ id: q.id, speed_history: samples, current_speed_bps: q.speed_bps, peak_speed_bps: Math.max(q.speed_bps || 0, ...samples.map((s) => s.bps || 0)) })}
        <div class="card">
          ${bar(q.downloaded_bytes, q.total_bytes)}
          <div class="muted">${fmtBytes(q.downloaded_bytes)} / ${fmtBytes(q.total_bytes)} · ${fmtSpeed(q.speed_bps)} · ETA ${fmtEta(remaining, q.speed_bps)}</div>
          ${queueBadges(q)}
          <div class="muted">${esc(q.dest_dir)} · ${q.max_parallel} en paralelo · ${q.paused ? "Pausada" : "Activa"}</div>
          <div class="row"><button type="button" class="btn small" data-act="toggle">${queueToggleLabel(q)}</button></div>
          <div class="muted">Disco: libre ${fmtBytes(disk.free_bytes)} de ${fmtBytes(disk.total_bytes)}${disk.summary ? " · " + esc(disk.summary) : ""}</div>
          ${bar(used, disk.total_bytes, disk.level)}
        </div>` : queueListHtml(q)}
    </div>`;
  $("queue-detail-back").onclick = () => {
    if (tab === "cola" && state.queueDetailPath) {
      queueDetailGoUp();
      return;
    }
    closeQueueDetail();
  };
  root.querySelectorAll("[data-qtab]").forEach((btn) => {
    btn.onclick = (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      state.queueDetailTab = btn.dataset.qtab === "cola" ? "cola" : "resumen";
      renderQueueDetail();
    };
  });
  const toggle = root.querySelector('[data-act="toggle"]');
  if (toggle) toggle.onclick = async () => {
    await api(`/api/v1/queues/${q.id}/${q.paused ? "resume" : "pause"}`, { method: "POST" });
    refreshQueues();
  };
  if ($("queue-retry")) $("queue-retry").onclick = async () => {
    await api(`/api/v1/queues/${q.id}/retry`, { method: "POST" });
    refreshQueues();
  };
  if ($("queue-list-up")) $("queue-list-up").onclick = queueDetailGoUp;
  root.querySelectorAll("[data-qfolder]").forEach((btn) => {
    btn.onclick = () => {
      state.queueDetailTab = "cola";
      state.queueDetailPath = btn.dataset.qfolder;
      renderQueueDetail();
    };
  });
  root.querySelectorAll("[data-qpath]").forEach((btn) => {
    btn.onclick = () => {
      state.queueDetailPath = btn.dataset.qpath || "";
      renderQueueDetail();
    };
  });
  root.querySelectorAll("[data-del-task]").forEach((btn) => {
    btn.onclick = async () => {
      await api(`/api/v1/queues/${q.id}/tasks/${btn.dataset.delTask}`, { method: "DELETE" });
      refreshQueues();
    };
  });
  root.querySelectorAll("[data-extract]").forEach((btn) => {
    btn.onclick = async () => {
      await api(`/api/v1/queues/${q.id}/tasks/${btn.dataset.extract}/retry-extract`, { method: "POST" });
      refreshQueues();
    };
  });
}

function taskRow(t) {
  const remaining = Math.max(0, (t.size || 0) - (t.downloaded || 0));
  const extract = t.extract_label ? `<div class="${t.extract_status === "needs_password" || t.extract_status === "failed" ? "error" : "muted"}">${esc(t.extract_label)}${t.extract_error && t.extract_status !== "needs_password" ? " · " + esc(t.extract_error) : ""}</div>` : "";
  const retryExtract = (t.extract_status === "needs_password" || t.extract_status === "failed")
    ? `<button class="btn small ghost" data-extract="${t.id}">Reintentar descompresión</button>` : "";
  return `<div class="item">
    <div>
      <strong>${esc(t.file_name)}</strong>
      <div class="muted">${esc(t.status_label)} · ${fmtBytes(t.downloaded)} / ${fmtBytes(t.size)} · ${fmtSpeed(t.speed_bps)} · ETA ${fmtEta(remaining, t.speed_bps)}</div>
      ${bar(t.downloaded, t.size)}
      ${t.error ? `<div class="error">${esc(t.error)}</div>` : ""}
      ${extract}
    </div>
    <div class="row">
      ${retryExtract}
      <button class="btn small danger" data-del-task="${t.id}">Quitar</button>
    </div>
  </div>`;
}

function bindQueue(q) {
  const card = document.querySelector(`[data-qid="${q.id}"]`);
  if (!card) return;
  card.onclick = (ev) => {
    if (ev.target.closest("[data-act], [data-del-task], [data-extract]")) return;
    state.queueDetailId = q.id;
    state.queueDetailTab = "resumen";
    state.queueDetailPath = "";
    renderQueues();
  };
  const toggle = card.querySelector('[data-act="toggle"]');
  if (toggle) toggle.onclick = async (ev) => {
    ev.stopPropagation();
    await api(`/api/v1/queues/${q.id}/${q.paused ? "resume" : "pause"}`, { method: "POST" });
    refreshQueues();
  };
  const edit = card.querySelector('[data-act="edit"]');
  if (edit) edit.onclick = (ev) => { ev.stopPropagation(); editQueue(q); };
  const clear = card.querySelector('[data-act="clear"]');
  if (clear) clear.onclick = async (ev) => {
    ev.stopPropagation();
    await api(`/api/v1/queues/${q.id}/clear`, { method: "POST" });
    refreshQueues();
  };
  const retry = card.querySelector('[data-act="retry"]');
  if (retry) retry.onclick = async (ev) => {
    ev.stopPropagation();
    await api(`/api/v1/queues/${q.id}/retry`, { method: "POST" });
    refreshQueues();
  };
  const del = card.querySelector('[data-act="delete"]');
  if (del) del.onclick = async (ev) => {
    ev.stopPropagation();
    if (!(await askConfirm("Eliminar cola", "¿Eliminar esta cola?"))) return;
    await api(`/api/v1/queues/${q.id}`, { method: "DELETE" });
    state.queueDetailId = "";
    refreshQueues();
  };
  card.querySelectorAll("[data-del-task]").forEach((btn) => {
    btn.onclick = async () => {
      await api(`/api/v1/queues/${q.id}/tasks/${btn.dataset.delTask}`, { method: "DELETE" });
      refreshQueues();
    };
  });
  card.querySelectorAll("[data-extract]").forEach((btn) => {
    btn.onclick = async () => {
      await api(`/api/v1/queues/${q.id}/tasks/${btn.dataset.extract}/retry-extract`, { method: "POST" });
      refreshQueues();
    };
  });
}

function closeQueueEditor() {
  state.queueEdit = "";
  renderQueues();
}

function editQueue(q) {
  state.queueDetailId = "";
  state.queueEdit = q && q.id ? q.id : "new";
  renderQueues();
}

function renderQueueEditor() {
  const root = $("tab-colas");
  const q = state.queueEdit && state.queueEdit !== "new"
    ? (state.queues || []).find((item) => item.id === state.queueEdit)
    : null;
  if (state.queueEdit !== "new" && !q) {
    state.queueEdit = "";
    renderQueues();
    return;
  }
  const settings = state.settings || {};
  const mode = (q && q.start_mode) || "auto";
  const days = new Set((q && q.schedule_days && q.schedule_days.length ? q.schedule_days : [1, 2, 3, 4, 5, 6, 7]).map(Number));
  const dayButtons = [["L", 1], ["M", 2], ["X", 3], ["J", 4], ["V", 5], ["S", 6], ["D", 7]]
    .map(([label, day]) => `<button type="button" class="day-pill ${days.has(day) ? "active" : ""}" data-day="${day}">${label}</button>`)
    .join("");
  root.innerHTML = `<form class="queue-edit-screen" id="queue-form">
    <div class="queue-edit-bar">
      <button type="button" class="icon-btn" id="qf-back" aria-label="Volver"><span class="material-symbols-rounded">arrow_back</span></button>
      <h2>${q ? "Editar cola" : "Nueva cola"}</h2>
    </div>
    <section class="card queue-edit-section">
      <h3>General</h3>
      <label>Nombre<input class="field" id="qf-name" value="${esc(q ? q.name : "Cola principal")}"></label>
      <label>Carpeta de destino</label>
      <div class="row"><input class="field" id="qf-dest" value="${esc(q ? q.dest_dir : (settings.default_download_dir || "/srv/hdds"))}"><button class="btn ghost" type="button" id="qf-dest-browse">Explorar...</button></div>
      <label>Descargas paralelas<input class="field" id="qf-parallel" type="number" min="1" max="32" value="${q ? q.max_parallel : (settings.default_parallel || 3)}"></label>
    </section>
    <section class="card queue-edit-section">
      <h3>Programación y velocidad</h3>
      <div class="queue-mode-field">
        <span>Inicio de descargas</span>
        <div class="segment" id="qf-mode" role="group" aria-label="Modo de la cola">
          <button type="button" data-mode="auto" class="${mode === "auto" ? "active" : ""}">Al recibir</button>
          <button type="button" data-mode="manual" class="${mode === "manual" ? "active" : ""}">Manual</button>
          <button type="button" data-mode="scheduled" class="${mode === "scheduled" ? "active" : ""}">Horario</button>
        </div>
      </div>
      <div id="qf-schedule" class="${mode === "scheduled" ? "" : "hidden"}">
        <div class="schedule-times">
          <label>Inicio<input class="field" id="qf-start" type="time" value="${esc((q && q.schedule_start) || "00:00")}"></label>
          <label>Fin<input class="field" id="qf-end" type="time" value="${esc((q && q.schedule_end) || "07:00")}"></label>
        </div>
        <div class="day-pills" id="qf-days" aria-label="Días">${dayButtons}</div>
      </div>
      <div class="queue-mode-field">
        <label>Límite de velocidad (MB/s)<input class="field" id="qf-limit" type="number" min="0" step="0.1" inputmode="decimal" placeholder="Sin límite" value="${esc(queueLimitMbpsValue(q))}"></label>
        <div class="limit-presets" id="qf-limit-presets">
          <button type="button" class="day-pill ${!queueLimitLabel(q) ? "active" : ""}" data-limit="0">Sin límite</button>
          <button type="button" class="day-pill ${queueLimitMbpsValue(q) === "1" ? "active" : ""}" data-limit="1">1 MB/s</button>
          <button type="button" class="day-pill ${queueLimitMbpsValue(q) === "5" ? "active" : ""}" data-limit="5">5 MB/s</button>
          <button type="button" class="day-pill ${queueLimitMbpsValue(q) === "10" ? "active" : ""}" data-limit="10">10 MB/s</button>
          <button type="button" class="day-pill ${queueLimitMbpsValue(q) === "25" ? "active" : ""}" data-limit="25">25 MB/s</button>
        </div>
      </div>
    </section>
    <section class="card queue-edit-section">
      <h3>Descompresión automática</h3>
      <label class="check"><input type="checkbox" id="qf-auto" ${((q ? q.auto_extract : settings.default_auto_extract) ? "checked" : "")}> Descomprimir ZIP/RAR al terminar</label>
      <label>Carpeta de descompresión</label>
      <div class="row"><input class="field" id="qf-extract" placeholder="Vacío = junto al archivo" value="${esc(q && q.extract_dir ? q.extract_dir : (settings.default_extract_dir || ""))}"><button class="btn ghost" type="button" id="qf-extract-browse">Explorar...</button></div>
      <label class="check"><input type="checkbox" id="qf-del" ${((q ? q.delete_archive_after_extract : settings.default_delete_archive_after_extract) ? "checked" : "")}> Borrar el comprimido después</label>
    </section>
    <div class="queue-edit-footer">
      <button class="btn ghost" type="button" id="qf-cancel">Cancelar</button>
      <button class="btn" type="submit">${q ? "Guardar cambios" : "Crear cola"}</button>
    </div>
  </form>`;
  let selectedMode = mode;
  $("qf-mode").querySelectorAll("[data-mode]").forEach((btn) => {
    btn.onclick = () => {
      selectedMode = btn.dataset.mode;
      $("qf-mode").querySelectorAll("[data-mode]").forEach((item) => item.classList.toggle("active", item === btn));
      $("qf-schedule").classList.toggle("hidden", selectedMode !== "scheduled");
    };
  });
  $("qf-days").querySelectorAll("[data-day]").forEach((btn) => {
    btn.onclick = () => btn.classList.toggle("active");
  });
  const syncLimitPresets = () => {
    const raw = ($("qf-limit") && $("qf-limit").value.trim()) || "";
    const current = raw === "" ? "0" : String(Number(raw));
    $("qf-limit-presets").querySelectorAll("[data-limit]").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.limit === current || (btn.dataset.limit === "0" && (current === "0" || current === "NaN")));
    });
  };
  $("qf-limit-presets").querySelectorAll("[data-limit]").forEach((btn) => {
    btn.onclick = () => {
      $("qf-limit").value = btn.dataset.limit === "0" ? "" : btn.dataset.limit;
      syncLimitPresets();
    };
  });
  $("qf-limit").oninput = syncLimitPresets;
  $("qf-back").onclick = closeQueueEditor;
  $("qf-cancel").onclick = closeQueueEditor;
  $("qf-dest-browse").onclick = () => openPicker("qf-dest", true);
  $("qf-extract-browse").onclick = () => openPicker("qf-extract", true);
  $("queue-form").onsubmit = async (ev) => {
    ev.preventDefault();
    const selectedDays = [...$("qf-days").querySelectorAll("[data-day].active")].map((btn) => Number(btn.dataset.day));
    const body = {
      name: $("qf-name").value.trim(),
      dest_dir: $("qf-dest").value.trim(),
      max_parallel: Number($("qf-parallel").value) || 3,
      auto_extract: $("qf-auto").checked,
      extract_dir: $("qf-extract").value.trim() || null,
      delete_archive_after_extract: $("qf-del").checked,
      start_mode: selectedMode,
      schedule_start: ($("qf-start") && $("qf-start").value) || "00:00",
      schedule_end: ($("qf-end") && $("qf-end").value) || "07:00",
      schedule_days: selectedDays.length ? selectedDays : [1, 2, 3, 4, 5, 6, 7],
      speed_limit_mbps: (() => {
        const raw = ($("qf-limit") && $("qf-limit").value.trim()) || "";
        const mb = Number(raw);
        return !raw || !Number.isFinite(mb) || mb <= 0 ? 0 : mb;
      })(),
    };
    try {
      if (q) await api(`/api/v1/queues/${q.id}`, { method: "PATCH", json: body });
      else await api("/api/v1/queues", { method: "POST", json: body });
      state.queueEdit = "";
      await refreshQueues();
      renderQueues();
    } catch (err) {
      toast(err.message);
    }
  };
}

function isArchiveName(name) {
  const n = name.toLowerCase();
  if (/\.(zip|rar|7z)$/.test(n) && !/\.part([2-9]|\d{2,})\.rar$/.test(n) && !/\.r\d\d$/.test(n)) {
    if (/\.part0*1\.rar$/.test(n) || !/\.part\d+\.rar$/.test(n)) return true;
  }
  return /\.part0*1\.rar$/.test(n);
}

function extractCreateSubfolderPref() {
  const raw = localStorage.getItem("kitsudrive.extractCreateSubfolder");
  if (raw === "0" || raw === "false") return false;
  return true;
}

function setExtractCreateSubfolderPref(on) {
  localStorage.setItem("kitsudrive.extractCreateSubfolder", on ? "1" : "0");
}

function syncExtractSubfolderToggle() {
  const toggle = $("extract-subfolder");
  if (toggle) toggle.checked = extractCreateSubfolderPref();
}

function extractSubfolderLabel(job) {
  return job.create_subfolder === false ? "Directo en la carpeta destino" : "Subcarpeta por archivo";
}

function defaultExtractDest() {
  const configured = (state.settings && state.settings.default_extract_dir) || "";
  const root = (state.settings && state.settings.nas_root) || "";
  if (configured) {
    if (root && configured.startsWith(root)) {
      return configured.slice(root.length).replace(/^\/+/, "") || state.nasPath || "";
    }
    return configured;
  }
  return state.nasPath || "";
}

function renderExtractJobs() {
  const box = $("nas-jobs");
  if (!box) return;
  const busy = extractBusyCount();
  const jobs = state.extractJobs || [];
  const latest = jobs.find((job) => job.status === "running") || jobs.find((job) => job.status === "queued") || jobs[0];
  box.innerHTML = `
    <div class="job-line">
      <strong>${busy ? `${busy} en cola o en curso` : "Sin extracciones activas"}</strong>
      <div class="muted">${latest ? `${esc(latest.archive_name || latest.path || "")} · ${esc(extractStatusLabel(latest))}` : "Las descompresiones se hacen de una en una."}</div>
    </div>
    <button type="button" class="btn small" id="nas-open-extractions">Ver Extracciones</button>`;
  if ($("nas-open-extractions")) $("nas-open-extractions").onclick = () => setTab("extracciones");
}

function extractStatusLabel(job) {
  if (job.status === "running") return `En curso · ${Math.round(job.progress_percent || 0)}%`;
  if (job.status === "queued") return `En cola · #${job.queue_position || "?"}`;
  if (job.status === "completed" || job.status === "done") return "Completada";
  if (job.status === "canceled") return "Cancelada";
  if (job.status === "failed" || job.status === "error") return "Error";
  return job.status || "";
}

function extractElapsed(job) {
  if (!job.started_at) return "";
  const start = Date.parse(job.started_at);
  const end = job.finished_at ? Date.parse(job.finished_at) : Date.now();
  if (!Number.isFinite(start) || !Number.isFinite(end)) return "";
  const seconds = Math.max(0, Math.round((end - start) / 1000));
  const mins = Math.floor(seconds / 60);
  const secs = seconds % 60;
  return mins ? `${mins} min ${secs} s` : `${secs} s`;
}

function actividadFocusSelector(el) {
  if (!el || !el.closest || !el.closest("#tab-actividad")) return "";
  if (el.dataset.activityPane) return `[data-activity-pane="${CSS.escape(el.dataset.activityPane)}"]`;
  if (el.dataset.fsToggle) return `[data-fs-toggle="${CSS.escape(el.dataset.fsToggle)}"]`;
  if (el.dataset.fsCancel) return `[data-fs-cancel="${CSS.escape(el.dataset.fsCancel)}"]`;
  if (el.dataset.fsOpen) return `[data-fs-open="${CSS.escape(el.dataset.fsOpen)}"]`;
  if (el.dataset.fsClear) return `[data-fs-clear="${CSS.escape(el.dataset.fsClear)}"]`;
  if (el.dataset.extractCancel) return `[data-extract-cancel="${CSS.escape(el.dataset.extractCancel)}"]`;
  if (el.dataset.extractOpen) return `[data-extract-open="${CSS.escape(el.dataset.extractOpen)}"]`;
  if (el.id) return `#${CSS.escape(el.id)}`;
  return "";
}

function renderActividad() {
  const root = $("tab-actividad");
  if (!root) return;
  if (state.activityDetail) {
    renderActivityDetail();
    return;
  }
  const focusSel = actividadFocusSelector(document.activeElement);
  const scroller = document.querySelector(".app-main");
  const mainScroll = scroller ? scroller.scrollTop : 0;
  const pageScroll = window.scrollY;
  const pane = state.activityPane === "extracciones" ? "extracciones" : "copias";
  root.innerHTML = `
    <div class="activity-tabs" role="tablist" aria-label="Actividad">
      <button type="button" class="activity-tab ${pane === "copias" ? "active" : ""}" data-activity-pane="copias">Transferencias</button>
      <button type="button" class="activity-tab ${pane === "extracciones" ? "active" : ""}" data-activity-pane="extracciones">Extracciones RAR/ZIP</button>
    </div>
    <div id="pane-copias" class="${pane === "copias" ? "" : "hidden"}"></div>
    <div id="pane-extracciones" class="${pane === "extracciones" ? "" : "hidden"}"></div>
  `;
  root.querySelectorAll("[data-activity-pane]").forEach((btn) => {
    btn.onclick = () => {
      state.activityPane = btn.dataset.activityPane;
      renderActividad();
    };
  });
  renderTransfers();
  renderExtractions();
  if (scroller) scroller.scrollTop = mainScroll;
  window.scrollTo(0, pageScroll);
  if (focusSel) {
    const next = root.querySelector(focusSel);
    if (next) {
      next.focus({ preventScroll: true });
      if (document.documentElement.classList.contains("tv-nav")) next.classList.add("tv-focus");
    }
  }
}

function renderExtractions() {
  const root = $("pane-extracciones") || $("tab-extracciones");
  if (!root) return;
  const queue = state.extractQueue || { jobs: [] };
  const jobs = queue.jobs || [];
  const active = jobs.filter((job) => job.status === "running");
  const queued = jobs.filter((job) => job.status === "queued").sort((a, b) => (a.queue_position || 0) - (b.queue_position || 0));
  const history = jobs.filter((job) => !["running", "queued"].includes(job.status));
  const compact = (job) => {
    const pct = Math.max(0, Math.min(100, Math.round(job.progress_percent || 0)));
    return `<article class="card compact-job" data-extract-detail="${esc(job.id || job.job_id)}">
      <div class="row" style="justify-content:space-between">
        <div>
          <strong>${esc(job.archive_name || job.path || "")}</strong>
          <div class="muted">${esc(extractStatusLabel(job))}</div>
        </div>
        ${job.status === "running" || job.status === "queued" ? `<button type="button" class="icon-btn" data-extract-cancel="${esc(job.id || job.job_id)}" aria-label="Cancelar"><span class="material-symbols-rounded">close</span></button>` : ""}
      </div>
      ${bar(pct, 100)}
    </article>`;
  };
  root.innerHTML = `
    <div class="extract-hero">
      <strong>1 extracción a la vez · Cola secuencial</strong>
      <div class="muted">${extractBusyCount(queue)} activas o en espera · máximo ${queue.max_concurrent || 1}</div>
    </div>
    <div class="stack">${active.concat(queued).map(compact).join("") || `<div class="muted">No hay extracciones en curso.</div>`}</div>
    <div class="row" style="margin:12px 0 8px">
      <h3 style="flex:1;margin:0">Historial</h3>
      <button type="button" class="btn small ghost" id="extract-clear">Limpiar historial</button>
    </div>
    <div class="stack">${history.length ? history.map(compact).join("") : `<div class="muted">Todavía no hay extracciones terminadas.</div>`}</div>
  `;
  root.querySelectorAll("[data-extract-detail]").forEach((card) => {
    card.onclick = (ev) => {
      if (ev.target.closest("[data-extract-cancel]")) return;
      state.activityDetail = { kind: "extract", id: card.dataset.extractDetail };
      renderActividad();
    };
  });
  root.querySelectorAll("[data-extract-cancel]").forEach((btn) => {
    btn.onclick = () => cancelExtraction(btn.dataset.extractCancel);
  });
  root.querySelectorAll("[data-extract-open]").forEach((btn) => {
    btn.onclick = () => openExtractionDest(btn.dataset.extractOpen);
  });
  if ($("extract-clear")) $("extract-clear").onclick = () => clearExtractionHistory();
}

function extractionActiveHtml(job) {
  const pct = Math.max(0, Math.min(100, Math.round(job.progress_percent || 0)));
  return `<article class="extract-card extract-hero">
    <div class="extract-row">
      <div class="grow">
        <strong>${esc(job.archive_name || job.path || "")}</strong>
        <div class="muted">Destino: ${esc(job.destination || job.dest_dir || "")}</div>
        <div class="muted">${esc(extractSubfolderLabel(job))}</div>
      </div>
      <span class="extract-chip">${esc(job.tool || "…")}</span>
    </div>
    <div class="extract-progress" aria-label="Progreso ${pct}%"><span style="width:${pct}%"></span></div>
    <div class="row"><strong>${pct}%</strong><span class="muted">${esc(job.current_file || "Preparando…")}</span><span class="muted">${esc(extractElapsed(job))}</span></div>
    <button type="button" class="btn danger" data-extract-cancel="${esc(job.id || job.job_id)}">Cancelar</button>
  </article>`;
}

function extractionQueuedHtml(job) {
  return `<article class="extract-card">
    <div class="extract-row">
      <div class="extract-pos">#${esc(String(job.queue_position || ""))}</div>
      <div class="grow">
        <strong>${esc(job.archive_name || job.path || "")}</strong>
        <div class="muted">Destino: ${esc(job.destination || job.dest_dir || "")}</div>
        <div class="muted">${esc(extractSubfolderLabel(job))}</div>
      </div>
      <button type="button" class="btn small ghost" data-extract-cancel="${esc(job.id || job.job_id)}">Quitar</button>
    </div>
  </article>`;
}

function extractionHistoryHtml(job) {
  const failed = job.status === "failed" || job.status === "error";
  const canceled = job.status === "canceled";
  const chip = failed ? "Error" : canceled ? "Cancelada" : "Completada";
  const cls = failed ? "error" : canceled ? "" : "ok";
  return `<article class="extract-card">
    <div class="extract-row">
      <div class="grow">
        <strong>${esc(job.archive_name || job.path || "")}</strong>
        <div class="muted">Destino: ${esc(job.destination || job.dest_dir || "")}</div>
        <div class="muted">${esc(extractSubfolderLabel(job))}</div>
        ${job.error && failed ? `<div class="error">${esc(job.error)}</div>` : ""}
      </div>
      <span class="extract-chip ${cls}">${chip}</span>
    </div>
    <button type="button" class="btn small" data-extract-open="${esc(job.destination || job.dest_dir || "")}">Abrir carpeta</button>
  </article>`;
}

async function cancelExtraction(id) {
  try {
    await api(`/api/v1/extractions/${encodeURIComponent(id)}/cancel`, { method: "POST" });
    await refreshExtractJobs();
  } catch (err) {
    toast(err.message);
  }
}

async function clearExtractionHistory() {
  try {
    state.extractQueue = await api("/api/v1/extractions/clear", { method: "POST" });
    state.extractJobs = state.extractQueue.jobs || [];
    renderExtractBadge();
    renderExtractions();
  } catch (err) {
    toast(err.message);
  }
}

function openExtractionDest(dest) {
  const parts = String(dest || "").split("/").filter(Boolean);
  setTab("nas");
  openNas(parts.join("/"));
}

function driveLabel(path) {
  const drives = (state.nas && state.nas.drives) || [];
  const hit = drives.find((d) => d.path === path);
  return hit ? hit.name : path;
}

function fileKindLabel(entry) {
  if (entry.is_dir) return "Carpeta";
  const kind = mediaKind(entry.name);
  if (kind === "video") return "Video";
  if (kind === "audio") return "Audio";
  if (kind === "image") return "Imagen";
  if (isArchiveName(entry.name)) return "Archivo";
  const ext = (entry.name.split(".").pop() || "").toUpperCase();
  return ext && ext !== entry.name.toUpperCase() ? ext : "Archivo";
}

function fileIconName(entry) {
  if (entry.is_dir) return "folder";
  const kind = mediaKind(entry.name);
  if (kind === "video") return "movie";
  if (kind === "audio") return "audio_file";
  if (kind === "image") return "image";
  if (isArchiveName(entry.name)) return "folder_zip";
  return "draft";
}

function formatModified(ts) {
  if (!ts) return "—";
  const date = new Date(Number(ts) * 1000);
  if (Number.isNaN(date.getTime())) return "—";
  return date.toLocaleString("es", { dateStyle: "short", timeStyle: "short" });
}

function driveIsSleeping(drive) {
  return drive.sleeping === true || (drive.power_state || "") === "standby";
}

function driveTempPill(drive) {
  if (driveIsSleeping(drive)) {
    return `<span class="temp-pill sleep">🌙 Dormido</span>`;
  }
  if (drive.temperature_c == null || drive.temperature_c === "") return "";
  const temp = Number(drive.temperature_c);
  if (!Number.isFinite(temp)) return "";
  const level = temp >= 52 ? "hot" : temp >= 45 ? "warm" : "";
  return `<span class="temp-pill ${level}">${Math.round(temp)} °C</span>`;
}

function driveIndexLabel(drive) {
  if (drive.indexing) return "Indexando catálogo…";
  if (drive.indexed_at) return "Catálogo al día";
  return "Catálogo pendiente";
}

function driveCardHtml(d) {
  const used = (d.total_bytes || 0) - (d.free_bytes || 0);
  const sleeping = driveIsSleeping(d);
  return `<article class="card drive-card${sleeping ? " is-sleeping" : ""}">
    <button class="drive-open" data-drive="${esc(d.path)}" type="button">
      <strong>${esc(d.name)}</strong>
      <div class="drive-space-row">
        <span class="muted">${fmtBytes(d.free_bytes)} libres de ${fmtBytes(d.total_bytes)}</span>
        ${driveTempPill(d)}
      </div>
      ${bar(used, d.total_bytes)}
      <div class="muted drive-index-status">${esc(driveIndexLabel(d))}</div>
    </button>
    <button type="button" class="icon-btn drive-menu-btn" data-drive-menu="${esc(d.path)}" data-drive-name="${esc(d.name)}" data-drive-serial="${esc(d.serial || "")}" data-drive-power="${esc(sleeping ? "standby" : (d.power_state || ""))}" aria-label="Acciones de ${esc(d.name)}" title="Más"><span class="material-symbols-rounded">more_vert</span></button>
  </article>`;
}

function offlineDriveCardHtml(drive) {
  const used = (drive.total_bytes || 0) - (drive.free_bytes || 0);
  const seen = drive.last_seen ? formatModified(drive.last_seen) : "—";
  return `<article class="card drive-card drive-card-offline">
    <button class="drive-open" data-offline-drive="${esc(drive.serial)}" type="button">
      <div class="drive-offline-head">
        <strong>${esc(drive.last_label || drive.last_mount_name || "Disco")}</strong>
        <span class="offline-pill">Desconectado</span>
      </div>
      <div class="muted">${esc(drive.model || "Modelo desconocido")} · S/N ${esc(drive.serial)}</div>
      <div class="drive-space-row">
        <span class="muted">${fmtBytes(drive.free_bytes)} libres de ${fmtBytes(drive.total_bytes)}</span>
        <span class="muted">${drive.file_count || 0} archivos</span>
      </div>
      ${bar(used, drive.total_bytes)}
      <div class="muted">Última copia: ${esc(seen)}</div>
    </button>
    <button type="button" class="icon-btn drive-menu-btn" data-offline-menu="${esc(drive.serial)}" aria-label="Acciones de ${esc(drive.last_label || drive.serial)}" title="Más"><span class="material-symbols-rounded">more_vert</span></button>
  </article>`;
}

function renderNas() {
  const root = $("tab-nas");
  const nas = state.nas || { drives: [], entries: [], path: "" };
  const atRoot = !(nas.path || "");
  if (atRoot) {
    const offline = ((state.catalog && state.catalog.drives) || []).filter((drive) => !drive.online);
    root.innerHTML = `<div class="grid-2" id="nas-drives"></div><section id="nas-offline" class="offline-drives hidden"><h2>Discos desconectados</h2><div class="grid-2" id="nas-offline-drives"></div></section>`;
    $("nas-drives").innerHTML = (nas.drives || []).map(driveCardHtml).join("") || `<div class="muted">No hay discos en la raíz del NAS.</div>`;
    if (offline.length) {
      $("nas-offline").classList.remove("hidden");
      $("nas-offline-drives").innerHTML = offline.map(offlineDriveCardHtml).join("");
    }
    document.querySelectorAll("[data-drive]").forEach((btn) => {
      btn.onclick = () => openNas(btn.dataset.drive);
    });
    document.querySelectorAll("[data-offline-drive]").forEach((btn) => {
      btn.onclick = () => openNas(`offline/${btn.dataset.offlineDrive}`);
    });
    document.querySelectorAll("[data-drive-menu]").forEach((btn) => {
      btn.onclick = (ev) => {
        ev.stopPropagation();
        openDriveMenu(btn.dataset.driveMenu, btn.dataset.driveName, btn.dataset.driveSerial, btn.dataset.drivePower);
      };
    });
    document.querySelectorAll("[data-offline-menu]").forEach((btn) => {
      btn.onclick = (ev) => {
        ev.stopPropagation();
        openOfflineDriveMenu(btn.dataset.offlineMenu);
      };
    });
    renderRailDrives();
    return;
  }
  const offline = nasIsOffline();
  root.innerHTML = `
    <div class="files-head">
      <div class="crumbs" id="nas-crumbs"></div>
    </div>
    ${offline ? `<div class="offline-banner" id="offline-banner">Disco desconectado (S/N ${esc((offlineNasParts(state.nasPath) || {}).serial || "")}) — Modo solo lectura · Conéctalo para reproducir o editar</div>` : ""}
    <div class="files-iconbar" role="toolbar" aria-label="Archivos">
      <button type="button" class="icon-btn" id="nas-back" aria-label="Atrás" title="Atrás"><span class="material-symbols-rounded">arrow_back</span></button>
      <button type="button" class="icon-btn" id="nas-forward" aria-label="Adelante" title="Adelante"><span class="material-symbols-rounded">arrow_forward</span></button>
      <button type="button" class="icon-btn" id="nas-up" aria-label="Subir un nivel" title="Subir"><span class="material-symbols-rounded">arrow_upward</span></button>
      ${offline ? "" : `<label class="icon-btn" title="Subir" aria-label="Subir"><span class="material-symbols-rounded">upload</span><input id="nas-upload" class="file-input-clip" type="file" multiple></label>
      <button type="button" class="icon-btn" id="nas-mkdir" aria-label="Nueva carpeta" title="Nueva carpeta"><span class="material-symbols-rounded">create_new_folder</span></button>
      <button type="button" class="icon-btn" id="nas-select-mode" aria-label="Seleccionar" title="Seleccionar"><span class="material-symbols-rounded">checklist</span></button>`}
      <button type="button" class="icon-btn" id="nas-view" aria-label="Cambiar vista" title="Lista o cuadrícula"><span class="material-symbols-rounded">${state.nasView === "grid" ? "view_list" : "grid_view"}</span></button>
      <button type="button" class="icon-btn" id="nas-search-toggle" aria-label="Buscar" title="Buscar"><span class="material-symbols-rounded">search</span></button>
    </div>
    <input class="field hidden" id="nas-search" placeholder="Buscar en esta carpeta" value="${esc(state.nasQuery)}">
    <div class="row nas-select-bar hidden" id="nas-bulk"></div>
    <div id="nas-inline"></div>
    <div id="nas-list"></div>
    <div id="nas-history-pop" class="history-pop hidden"></div>
  `;
  renderCrumbs(nas);
  bindNasHistoryButton($("nas-back"), -1);
  bindNasHistoryButton($("nas-forward"), 1);
  $("nas-up").onclick = () => {
    const offline = offlineNasParts(state.nasPath);
    if (offline) {
      if (!offline.rel) openNas("");
      else {
        const parts = offline.rel.split("/").filter(Boolean);
        parts.pop();
        openNas(parts.length ? `offline/${offline.serial}/${parts.join("/")}` : `offline/${offline.serial}`);
      }
      return;
    }
    const parts = (state.nasPath || "").split("/").filter(Boolean);
    parts.pop();
    openNas(parts.join("/"));
  };
  if ($("nas-mkdir")) $("nas-mkdir").onclick = () => openMkdirScreen();
  if ($("nas-select-mode")) $("nas-select-mode").onclick = () => {
    state.nasSelecting = true;
    renderNasList();
  };
  $("nas-view").onclick = () => {
    state.nasView = state.nasView === "grid" ? "list" : "grid";
    localStorage.setItem("kitsu-view", state.nasView);
    renderNas();
  };
  $("nas-search-toggle").onclick = () => {
    $("nas-search").classList.toggle("hidden");
    if (!$("nas-search").classList.contains("hidden")) $("nas-search").focus();
  };
  if ($("nas-upload")) $("nas-upload").onchange = async (ev) => {
    const files = [...ev.target.files];
    ev.target.value = "";
    if (!files.length) return;
    for (const file of files) {
      try {
        await uploadNasFile(file);
      } catch (err) {
        if (err && err.message !== "Cancelado") toast(err.message);
      }
    }
    await refreshFsJobs(true);
    await refreshNas();
    renderNasList();
  };
  $("nas-search").oninput = async () => {
    state.nasQuery = $("nas-search").value;
    const offline = offlineNasParts(state.nasPath);
    if (offline && state.nasQuery.trim()) {
      try {
        const data = await api(`/api/v1/nas/catalog/${encodeURIComponent(offline.serial)}/search?q=${encodeURIComponent(state.nasQuery.trim())}`);
        if (!state.nas) return;
        state.nas.entries = (data.entries || []).map((entry) => ({
          ...entry,
          path: `offline/${offline.serial}/${entry.path}`,
        }));
      } catch (err) {
        toast(err.message);
      }
    } else if (offline) {
      try { await refreshNas(); } catch (_) {}
    }
    renderNasList();
  };
  renderNasList();
  renderRailDrives();
  observeNasList();
}

function renderCrumbs(nas) {
  const crumbs = $("nas-crumbs");
  const offline = offlineNasParts(nas.path || state.nasPath);
  if (offline) {
    const parts = (offline.rel || "").split("/").filter(Boolean);
    const items = [
      { path: "", label: "Archivos" },
      { path: `offline/${offline.serial}`, label: (state.nas && state.nas.label) || "Disco" },
    ].concat(parts.map((part, i) => ({
      path: `offline/${offline.serial}/${parts.slice(0, i + 1).join("/")}`,
      label: part,
    })));
    crumbs.innerHTML = items.map((item, i) => `${i ? "<span>›</span>" : ""}<button type="button" data-nas="${esc(item.path)}">${esc(item.label)}</button>`).join("");
    crumbs.querySelectorAll("[data-nas]").forEach((btn) => btn.onclick = () => openNas(btn.dataset.nas));
    return;
  }
  const parts = (nas.path || "").split("/").filter(Boolean);
  const items = [{ path: "", label: "Archivos" }].concat(parts.map((part, i) => ({
    path: parts.slice(0, i + 1).join("/"),
    label: i === 0 ? driveLabel(part) : part,
  })));
  let shown = items;
  if (items.length > 4) {
    shown = [items[0], { path: items[items.length - 3].path, label: "…" }, items[items.length - 2], items[items.length - 1]];
  }
  crumbs.innerHTML = shown.map((item, i) => `${i ? "<span>›</span>" : ""}<button type="button" data-nas="${esc(item.path)}">${esc(item.label)}</button>`).join("");
  crumbs.querySelectorAll("[data-nas]").forEach((btn) => btn.onclick = () => openNas(btn.dataset.nas));
  const current = crumbs.querySelector("[data-nas]:last-of-type") || crumbs.lastElementChild;
  if (current && current.scrollIntoView) current.scrollIntoView({ inline: "end", block: "nearest" });
}

function visibleNasEntries() {
  const nas = state.nas || { entries: [] };
  const query = (state.nasQuery || "").trim().toLowerCase();
  const entries = (nas.entries || []).filter((e) => !query || e.name.toLowerCase().includes(query));
  const dir = state.nasSortDir === "desc" ? -1 : 1;
  return entries.slice().sort((a, b) => {
    if (a.is_dir !== b.is_dir) return a.is_dir ? -1 : 1;
    let cmp = 0;
    if (state.nasSort === "size") cmp = (a.size || 0) - (b.size || 0);
    else if (state.nasSort === "modified") cmp = (a.modified || 0) - (b.modified || 0);
    else if (state.nasSort === "type") cmp = fileKindLabel(a).localeCompare(fileKindLabel(b), "es");
    else cmp = a.name.localeCompare(b.name, "es", { sensitivity: "base" });
    return cmp * dir;
  });
}

function selectedArchives() {
  const entries = (state.nas && state.nas.entries) || [];
  const seen = new Set();
  const archives = [];
  for (const path of state.nasSelected) {
    const entry = entries.find((e) => e.path === path);
    if (!entry || entry.is_dir || !isArchiveName(entry.name)) continue;
    const key = entry.name.toLowerCase().replace(/\.part0*1\.rar$/, ".rar");
    if (seen.has(key)) continue;
    seen.add(key);
    archives.push(entry);
  }
  return archives;
}

function selectCountLabel(count) {
  if (window.innerWidth <= 640) return count === 1 ? "1 sel." : `${count} sel.`;
  return `${count} seleccionado${count === 1 ? "" : "s"}`;
}

function renderBulkBar() {
  const count = state.nasSelected.size;
  const selecting = state.nasSelecting || count > 0;
  $("select-bar").classList.toggle("hidden", !selecting);
  document.querySelector(".topbar").classList.toggle("hidden", selecting && window.innerWidth <= 640);
  if ($("select-count")) $("select-count").textContent = selectCountLabel(count);
  if ($("select-rename")) $("select-rename").disabled = count !== 1;
  if ($("select-extract")) $("select-extract").classList.toggle("hidden", !selectedArchives().length);
  const bar = $("nas-bulk");
  if (bar) {
    bar.classList.add("hidden");
    bar.innerHTML = "";
  }
}

function isCutPath(path) {
  return state.clipboard && state.clipboard.mode === "cut" && (state.clipboard.items || []).some((item) => item.path === path);
}

function renderNasList() {
  const entries = visibleNasEntries();
  const query = (state.nasQuery || "").trim().toLowerCase();
  renderBulkBar();
  const list = $("nas-list");
  if (!list) return;
  if (state.nasView === "grid") {
    list.className = "file-grid";
    list.innerHTML = entries.map((e) => fileCardHtml(e)).join("") || `<div class="muted">${query ? "Sin coincidencias" : "Carpeta vacía"}</div>`;
  } else {
    list.className = "file-table";
    list.style.gridTemplateColumns = "";
    list.innerHTML = `<div class="file-table-head"><span></span><span>Nombre</span><span>Tamaño</span><span>Modificado</span><span>Tipo</span><span></span></div>` +
      (entries.map((e) => fileRowHtml(e)).join("") || `<div class="muted">${query ? "Sin coincidencias" : "Carpeta vacía"}</div>`);
  }
  bindNasList(list);
}

function fileRowHtml(e) {
  const selected = state.nasSelected.has(e.path);
  const offline = nasIsOffline();
  return `<div class="file-row ${selected ? "selected" : ""} ${isCutPath(e.path) ? "cut" : ""}" data-path="${esc(e.path)}" tabindex="0">
    <button type="button" class="file-icon" data-icon="${esc(e.path)}" aria-label="${offline ? esc(e.name) : `Seleccionar ${esc(e.name)}`}"><span class="material-symbols-rounded">${fileIconName(e)}</span></button>
    <button type="button" class="linkish" data-open="${esc(e.path)}" data-dir="${e.is_dir ? 1 : 0}" data-name="${esc(e.name)}">
      <strong class="file-name">${esc(e.name)}</strong>
      <div class="muted mobile-meta">${e.is_dir ? "Carpeta" : fmtBytes(e.size)}</div>
      ${resumeHintHtml(e)}
    </button>
    <span class="col-size muted">${e.is_dir ? "—" : fmtBytes(e.size)}</span>
    <span class="col-mod muted">${formatModified(e.modified)}</span>
    <span class="col-type muted">${esc(fileKindLabel(e))}</span>
    ${offline ? "<span></span>" : `<span class="file-actions"><button type="button" class="icon-btn" data-more="${esc(e.path)}" data-name="${esc(e.name)}" aria-label="Acciones"><span class="material-symbols-rounded">more_vert</span></button></span>`}
  </div>`;
}

function fileCardHtml(e) {
  const selected = state.nasSelected.has(e.path);
  const offline = nasIsOffline();
  const thumb = !offline && mediaKind(e.name) === "image" ? `<img alt="" src="${mediaUrl(e.path, false)}" style="width:100%;height:84px;object-fit:cover;border-radius:8px">` : `<span class="file-icon"><span class="material-symbols-rounded">${fileIconName(e)}</span></span>`;
  return `<div class="file-card ${selected ? "selected" : ""} ${isCutPath(e.path) ? "cut" : ""}" data-path="${esc(e.path)}" tabindex="0">
    <button type="button" class="linkish" data-open="${esc(e.path)}" data-dir="${e.is_dir ? 1 : 0}" data-name="${esc(e.name)}">${thumb}<strong class="file-name">${esc(e.name)}</strong>${resumeHintHtml(e)}</button>
    ${offline ? "" : `<button type="button" class="icon-btn" data-more="${esc(e.path)}" data-name="${esc(e.name)}" aria-label="Acciones"><span class="material-symbols-rounded">more_vert</span></button>`}
  </div>`;
}

function bindNasList(list) {
  list.querySelectorAll("[data-open]").forEach((btn) => {
    btn.onclick = (ev) => {
      if (ev.ctrlKey || ev.metaKey || ev.shiftKey || state.nasSelecting) {
        toggleNasSelect(btn.dataset.open, ev.shiftKey);
        return;
      }
      if (btn.dataset.dir === "1") openNas(btn.dataset.open);
      else if (nasIsOffline()) toast("Conéctalo para reproducir o editar");
      else if (mediaKind(btn.dataset.name)) {
        if (mediaKind(btn.dataset.name) === "video") requestAppFullscreen();
        playMedia(btn.dataset.open, btn.dataset.name);
      }
    };
  });
  list.querySelectorAll("[data-icon]").forEach((btn) => {
    btn.onclick = (ev) => {
      ev.stopPropagation();
      toggleNasSelect(btn.dataset.icon, false);
    };
  });
  list.querySelectorAll("[data-more]").forEach((btn) => {
    btn.onclick = (ev) => {
      ev.stopPropagation();
      openItemActions(btn.dataset.more, btn.dataset.name);
    };
  });
  list.querySelectorAll(".file-row, .file-card").forEach((row) => {
    let timer = null;
    row.addEventListener("pointerdown", () => {
      if (nasIsOffline()) return;
      timer = setTimeout(() => {
        state.nasSelecting = true;
        toggleNasSelect(row.dataset.path, false);
      }, 480);
    });
    row.addEventListener("pointerup", () => clearTimeout(timer));
    row.addEventListener("pointerleave", () => clearTimeout(timer));
    row.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter") {
        ev.preventDefault();
        ev.stopPropagation();
        row.querySelector("[data-open]").click();
      }
    });
    row.addEventListener("contextmenu", (ev) => {
      ev.preventDefault();
      if (nasIsOffline()) return;
      state.nasSelecting = true;
      if (!state.nasSelected.has(row.dataset.path)) toggleNasSelect(row.dataset.path, false);
      openItemActions(row.dataset.path, (row.querySelector("[data-name]") || {}).dataset?.name || "");
    });
  });
}

function toggleNasSelect(path, range) {
  if (range && state.nasLastSelect) {
    const entries = visibleNasEntries();
    const a = entries.findIndex((e) => e.path === state.nasLastSelect);
    const b = entries.findIndex((e) => e.path === path);
    if (a >= 0 && b >= 0) {
      const [from, to] = a < b ? [a, b] : [b, a];
      entries.slice(from, to + 1).forEach((e) => state.nasSelected.add(e.path));
    }
  } else if (state.nasSelected.has(path)) state.nasSelected.delete(path);
  else state.nasSelected.add(path);
  state.nasLastSelect = path;
  state.nasSelecting = state.nasSelected.size > 0;
  renderNasList();
}

async function openNas(path, fromHistory) {
  const next = path || "";
  if (!fromHistory) rememberNasNav(next);
  state.nasPath = next;
  state.nasQuery = "";
  state.nasSelected = new Set();
  state.nasSelecting = false;
  try {
    await refreshNas();
    if (state.tab !== "nas") setTab("nas", true);
    else renderNas();
    if (!fromHistory) pushAppHistory({ tab: "nas", path: state.nasPath });
    renderClipboardBanner();
    recordFolderVisit(state.nasPath);
    sendPresenceHeartbeat();
  } catch (err) {
    toast(err.message);
  }
}

function rememberNasNav(path) {
  const nav = state.nasNav || { stack: [""], index: 0 };
  if (nav.stack[nav.index] === path) {
    state.nasNav = nav;
    return;
  }
  nav.stack = nav.stack.slice(0, nav.index + 1);
  nav.stack.push(path);
  nav.index = nav.stack.length - 1;
  state.nasNav = nav;
}

function bindNasHistoryButton(btn, dir) {
  if (!btn) return;
  let timer = null;
  let held = false;
  const go = () => {
    const nav = state.nasNav;
    const next = nav.index + dir;
    if (next < 0 || next >= nav.stack.length) return;
    nav.index = next;
    openNas(nav.stack[next], true);
  };
  btn.onpointerdown = () => {
    held = false;
    timer = setTimeout(() => {
      held = true;
      showNasHistoryPop(btn, dir);
    }, 450);
  };
  btn.onpointerup = () => {
    clearTimeout(timer);
    if (!held) go();
  };
  btn.onpointerleave = () => clearTimeout(timer);
  btn.oncontextmenu = (ev) => {
    ev.preventDefault();
    showNasHistoryPop(btn, dir);
  };
}

function showNasHistoryPop(btn, dir) {
  const pop = $("nas-history-pop");
  if (!pop) return;
  const nav = state.nasNav;
  const items = dir < 0 ? nav.stack.slice(0, nav.index).reverse() : nav.stack.slice(nav.index + 1);
  pop.innerHTML = items.map((path, i) => `<button type="button" data-hist="${i}">${esc(path ? driveLabel(path.split("/")[0]) + (path.includes("/") ? " / " + path.split("/").slice(1).join(" / ") : "") : "Archivos")}</button>`).join("") || `<div class="muted" style="padding:8px">Sin historial</div>`;
  pop.classList.remove("hidden");
  const rect = btn.getBoundingClientRect();
  pop.style.left = `${Math.max(8, rect.left)}px`;
  pop.style.top = `${rect.bottom + 6}px`;
  pop.querySelectorAll("[data-hist]").forEach((item) => {
    item.onclick = () => {
      const path = items[Number(item.dataset.hist)];
      const index = nav.stack.lastIndexOf(path);
      if (index >= 0) nav.index = index;
      pop.classList.add("hidden");
      openNas(path, true);
    };
  });
}

function mediaKind(name) {
  const n = name.toLowerCase();
  if (/\.(mp4|webm|ogg|mov|m4v|mkv|avi|ts|m2ts|mpg|mpeg)$/.test(n)) return "video";
  if (/\.(mp3|wav|flac|m4a|aac|oga)$/.test(n)) return "audio";
  if (/\.(png|jpe?g|gif|webp|svg|bmp)$/.test(n)) return "image";
  return "";
}

async function playMedia(path, name) {
  const kind = mediaKind(name);
  const url = mediaUrl(path, false);
  if (kind === "video") requestAppFullscreen();
  state.playerPath = path;
  state.playerName = name;
  state.playerTracks = null;
  state.playerStarted = false;
  state.userPaused = false;
  state.playerFinished = false;
  state.playerRetryCount = 0;
  cancelPlayerRetry();
  stopPlayerWatchdog();
  state.playerStart = 0;
  state.playerLastPosition = 0;
  state.playerClosingPlayback = false;
  state.playerCues = [];
  state.playerSubPrefetch = null;
  state.playerStarting = false;
  state.preparingSubtitles = false;
  state.playerHlsPlaybackStarted = false;
  state.webosLastValidTime = 0;
  state.webosResumeCount = 0;
  state.webosRemuxResume = false;
  state.webosRecovering = false;
  state.playerBackAt = 0;
  stopSubtitleTick();
  showSubtitleWait(false);
  $("player-title").textContent = name;
  $("player-stage-title").textContent = name;
  state.fichaOpen = false;
  state.panelFichaOpen = false;
  if ($("player-meta-pills")) $("player-meta-pills").innerHTML = "";
  if ($("player-ficha")) $("player-ficha").classList.add("hidden");
  showSubtitleLoadScreen(false);
  setPlayerBuffering(false);
  const body = $("player-body");
  $("player").classList.remove("hidden");
  $("player").classList.remove("player-playing");
  $("player-setup").classList.remove("hidden");
  $("player-stage").classList.add("hidden");
  state.preplayOpenedAt = Date.now();
  closePlayerTracksPanel();
  if (kind !== "video") {
    $("player-controls").classList.add("hidden");
    $("player-setup-seek").classList.add("hidden");
    stopPlayerTick();
    if (kind === "audio") body.innerHTML = `<audio controls autoplay src="${url}"></audio>`;
    else body.innerHTML = `<img alt="${esc(name)}" src="${url}">`;
    return;
  }
  $("player-controls").classList.add("hidden");
  $("player-setup-seek").classList.add("hidden");
  if ($("player-problem-box")) $("player-problem-box").classList.add("hidden");
  if ($("player-pretranscode-progress")) $("player-pretranscode-progress").classList.add("hidden");
  pushPlayerHistory();
  $("player-mode").value = "remux";
  $("player-stage-mode").value = "remux";
  $("player-audio").innerHTML = `<option value="0">Audio</option>`;
  $("player-subs").innerHTML = `<option value="">Ninguno</option>`;
  $("player-stage-audio").innerHTML = `<option value="0">Audio</option>`;
  $("player-stage-subs").innerHTML = `<option value="">Ninguno</option>`;
  $("player-play").disabled = false;
  if ($("player-setup-goto")) $("player-setup-goto").value = "";
  $("player-goto").value = "";
  if ($("player-setup-preview")) $("player-setup-preview").textContent = "";
  $("player-seek-preview").textContent = "";
  $("player-goto-box").classList.add("hidden");
  body.innerHTML = "";
  if ($("player-preplay-spin")) $("player-preplay-spin").classList.remove("hidden");
  $("player-controls").classList.remove("hidden");
  syncPlayerToggle();
  updatePlayerClock(0);
  focusPreplayPlay();
  try {
    const tracks = await api(`/api/v1/nas/media/tracks?path=${encodeURIComponent(path)}`);
    state.playerTracks = tracks;
    fillPlayerTrackSelects(tracks);
    prewarmSelectedSubtitle();
    $("player-play").disabled = false;
    $("player-controls").classList.remove("hidden");
    setupPlayerSeek();
    applySavedResume(path, name);
  } catch (err) {
    toast(err.message);
    $("player-play").disabled = false;
    $("player-controls").classList.remove("hidden");
    applySavedResume(path, name);
  } finally {
    if ($("player-preplay-spin")) $("player-preplay-spin").classList.add("hidden");
    focusPreplayPlay();
  }
}

function preferredTrackIndex(tracks, lang, playableOnly) {
  const list = tracks || [];
  const wanted = String(lang || "").trim().toLowerCase();
  if (wanted) {
    const hit = list.findIndex((track) => String(track.language || "").toLowerCase().startsWith(wanted) && (!playableOnly || track.playable !== false));
    if (hit >= 0) return hit;
  }
  if (playableOnly) {
    const first = list.findIndex((track) => track.playable !== false);
    return first >= 0 ? first : -1;
  }
  return list.length ? 0 : -1;
}

function codecDisplay(codec) {
  const raw = String(codec || "").trim().toLowerCase();
  const map = {
    h264: "H.264", avc: "H.264", avc1: "H.264",
    hevc: "HEVC", h265: "HEVC", hvc1: "HEVC", hev1: "HEVC",
    av1: "AV1", vp9: "VP9", vp8: "VP8", mpeg2video: "MPEG-2",
    aac: "AAC", ac3: "AC3", eac3: "EAC3", dts: "DTS", truehd: "TrueHD",
    flac: "FLAC", mp3: "MP3", opus: "Opus", vorbis: "Vorbis",
    subrip: "SRT", srt: "SRT", ass: "ASS", ssa: "SSA", webvtt: "VTT",
    hdmv_pgs_subtitle: "PGS", dvd_subtitle: "DVD",
  };
  return map[raw] || String(codec || "").toUpperCase();
}

function audioCodecDisplay(track) {
  const profile = String((track && track.profile) || "");
  if (/dts[\s:_-]*x/i.test(profile) || /dts:x/i.test(profile)) return "DTS-X";
  if (/atmos/i.test(profile)) return `${codecDisplay(track.codec)} Atmos`;
  return codecDisplay(track && track.codec);
}

function formatFps(fps) {
  const value = Number(fps) || 0;
  if (!value) return "";
  const rounded = Math.round(value * 100) / 100;
  return Number.isInteger(rounded) ? String(rounded) : rounded.toFixed(2);
}

function formatSampleRate(rate) {
  const value = Number(rate) || 0;
  if (!value) return "";
  if (value % 1000 === 0) return `${value / 1000} kHz`;
  return `${(value / 1000).toFixed(1)} kHz`;
}

function formatBitrate(bps) {
  const value = Number(bps) || 0;
  if (!value) return "";
  if (value >= 1e6) return `${(value / 1e6).toFixed(1)} Mbps`;
  if (value >= 1e3) return `${Math.round(value / 1e3)} kbps`;
  return `${Math.round(value)} bps`;
}

function selectedAudioTrack() {
  const tracks = (state.playerTracks && state.playerTracks.audio_tracks) || [];
  const index = Number(($("player-audio") && $("player-audio").value) || ($("player-stage-audio") && $("player-stage-audio").value) || 0);
  return tracks.find((track) => Number(track.index) === index) || tracks[0] || null;
}

function selectedSubtitleMeta() {
  const choice = ($("player-subs") && $("player-subs").value) || ($("player-stage-subs") && $("player-stage-subs").value) || "";
  if (choice === "") return null;
  return ((state.playerTracks && state.playerTracks.subtitle_tracks) || [])[Number(choice)] || null;
}

function playbackModeLabel() {
  if (state.castStatus && state.castStatus.active) return "Cast";
  if (state.hlsSession) return "HLS";
  const mode = ($("player-stage-mode") && $("player-stage-mode").value) || ($("player-mode") && $("player-mode").value) || "remux";
  if (mode === "vaapi" || mode === "software") return "Transcode";
  if (mode === "direct" || mode === "directo") return "Directo";
  return "Remux";
}

function mediaMetaPills() {
  const tracks = state.playerTracks || {};
  const video = tracks.video || {};
  const audio = selectedAudioTrack();
  const sub = selectedSubtitleMeta();
  const pills = [];
  if (video.resolution_label) pills.push(video.resolution_label);
  if (video.codec) {
    const depth = video.bit_depth ? ` ${video.bit_depth}-bit` : "";
    pills.push(`${codecDisplay(video.codec)}${depth}`);
  }
  if (video.hdr && video.hdr !== "SDR") pills.push(video.hdr);
  if (video.fps) pills.push(`${formatFps(video.fps)} fps`);
  if (audio) {
    const layout = audio.channel_layout || "";
    pills.push(`${audioCodecDisplay(audio)}${layout ? ` ${layout}` : ""}`.trim());
  }
  if (sub) pills.push(sub.format || codecDisplay(sub.codec));
  const bitrate = tracks.total_bitrate_bps || video.bitrate_bps;
  if (bitrate) pills.push(formatBitrate(bitrate));
  if (tracks.file_size_bytes) pills.push(fmtBytes(tracks.file_size_bytes));
  return pills.filter(Boolean);
}

function fichaRows() {
  const tracks = state.playerTracks || {};
  const video = tracks.video || {};
  const audio = selectedAudioTrack();
  const sub = selectedSubtitleMeta();
  const rows = [];
  if (tracks.container) rows.push(["Contenedor", tracks.container]);
  if (tracks.file_size_bytes) rows.push(["Tamaño", fmtBytes(tracks.file_size_bytes)]);
  if (tracks.duration_secs || video.duration) rows.push(["Duración", `${Math.round(tracks.duration_secs || video.duration)} s`]);
  if (tracks.total_bitrate_bps) rows.push(["Bitrate total", formatBitrate(tracks.total_bitrate_bps)]);
  if (video.codec) {
    rows.push(["Video", [
      codecDisplay(video.codec),
      video.profile,
      video.width && video.height ? `${video.width}×${video.height}` : "",
      video.resolution_label,
    ].filter(Boolean).join(" · ")]);
  }
  if (video.pix_fmt || video.bit_depth || video.hdr) {
    rows.push(["Color", [video.pix_fmt, video.bit_depth ? `${video.bit_depth}-bit` : "", video.hdr, video.color_primaries, video.color_transfer].filter(Boolean).join(" · ")]);
  }
  if (video.fps) rows.push(["Fotogramas", `${formatFps(video.fps)} fps`]);
  if (video.bitrate_bps) rows.push(["Bitrate de video", formatBitrate(video.bitrate_bps)]);
  if (audio) {
    rows.push(["Audio", [
      audioCodecDisplay(audio),
      audio.profile,
      audio.channel_layout,
      formatSampleRate(audio.sample_rate),
      formatBitrate(audio.bitrate_bps),
      audio.language,
      audio.title,
    ].filter(Boolean).join(" · ")]);
  }
  if (sub) {
    rows.push(["Subtítulos", [sub.format || codecDisplay(sub.codec), sub.language, sub.title].filter(Boolean).join(" · ")]);
  } else {
    rows.push(["Subtítulos", "Ninguno"]);
  }
  rows.push(["Reproducción", playbackModeLabel()]);
  return rows;
}

function renderFicha(targetId) {
  const root = $(targetId);
  if (!root) return;
  root.innerHTML = fichaRows().map(([label, value]) => `<div><span>${esc(label)}</span><strong>${esc(value)}</strong></div>`).join("");
}

function preplayFichaWide() {
  return window.matchMedia("(min-width: 900px)").matches;
}

function fichaLine(label, value) {
  if (!value) return "";
  return `<div class="ficha-line"><span>${esc(label)}</span><strong>${esc(value)}</strong></div>`;
}

function fichaSection(title, rows) {
  const body = rows.filter(Boolean).join("") || `<div class="ficha-line"><span></span><strong>—</strong></div>`;
  return `<section class="ficha-block"><h3>${esc(title)}</h3>${body}</section>`;
}

function renderPreplayFicha() {
  const root = $("player-ficha");
  if (!root) return;
  const tracks = state.playerTracks || {};
  const video = tracks.video || {};
  const audio = selectedAudioTrack();
  const sub = selectedSubtitleMeta();
  const duration = tracks.duration_secs || video.duration || 0;
  const codec = [codecDisplay(video.codec), video.profile, video.bit_depth ? `${video.bit_depth}-bit` : ""].filter(Boolean).join(" ");
  const color = [video.hdr, video.pix_fmt, video.color_primaries, video.color_transfer].filter(Boolean).join(" · ");
  root.innerHTML = [
    fichaSection("Video", [
      fichaLine("Resolución", video.resolution_label || (video.width && video.height ? `${video.width}×${video.height}` : "")),
      fichaLine("Códec", codec),
      fichaLine("HDR / color", color),
      fichaLine("FPS", video.fps ? `${formatFps(video.fps)} fps` : ""),
      fichaLine("Bitrate", video.bitrate_bps ? formatBitrate(video.bitrate_bps) : ""),
    ]),
    fichaSection("Audio", audio ? [
      fichaLine("Códec", audioCodecDisplay(audio)),
      fichaLine("Canales", audio.channel_layout || ""),
      fichaLine("Frecuencia", formatSampleRate(audio.sample_rate)),
      fichaLine("Bitrate", formatBitrate(audio.bitrate_bps)),
      fichaLine("Idioma", [audio.language, audio.title].filter(Boolean).join(" · ")),
    ] : [fichaLine("Audio", "Sin audio")]),
    fichaSection("Subtítulos", sub ? [
      fichaLine("Formato", sub.format || codecDisplay(sub.codec)),
      fichaLine("Idioma", [sub.language, sub.title].filter(Boolean).join(" · ")),
    ] : [fichaLine("Subtítulos", "Ninguno")]),
    fichaSection("Archivo", [
      fichaLine("Contenedor", tracks.container || ""),
      fichaLine("Tamaño", tracks.file_size_bytes ? fmtBytes(tracks.file_size_bytes) : ""),
      fichaLine("Duración", duration ? formatPlayerTime(duration) : ""),
      fichaLine("Modo", playbackModeLabel()),
    ]),
  ].join("");
}

function syncPreplayFicha() {
  const preToggle = $("player-ficha-toggle");
  const preFicha = $("player-ficha");
  if (!preToggle || !preFicha) return;
  const wide = preplayFichaWide();
  if (wide) {
    preFicha.classList.remove("hidden");
    preToggle.setAttribute("aria-expanded", "true");
    return;
  }
  preToggle.setAttribute("aria-expanded", state.fichaOpen ? "true" : "false");
  preFicha.classList.toggle("hidden", !state.fichaOpen);
}

function renderMediaMeta() {
  const pills = $("player-meta-pills");
  if (pills) {
    pills.innerHTML = mediaMetaPills().map((text) => `<span class="meta-pill">${esc(text)}</span>`).join("");
  }
  renderPreplayFicha();
  renderFicha("player-panel-ficha");
  syncPreplayFicha();
  const panelToggle = $("player-panel-ficha-toggle");
  const panelFicha = $("player-panel-ficha");
  if (panelToggle && panelFicha) {
    panelToggle.setAttribute("aria-expanded", state.panelFichaOpen ? "true" : "false");
    panelFicha.classList.toggle("hidden", !state.panelFichaOpen);
  }
}

function audioChoiceHtml(track) {
  const meta = [audioCodecDisplay(track), track.channel_layout, formatSampleRate(track.sample_rate)].filter(Boolean).join(" · ");
  return `${esc(track.label || "Audio")}${meta ? `<span class="choice-meta">${esc(meta)}</span>` : ""}`;
}

function subtitleChoiceHtml(track) {
  const format = track.format || codecDisplay(track.codec);
  return `${esc(track.label || "Subtítulos")}${format ? `<span class="choice-meta">${esc(format)}</span>` : ""}`;
}

function fillPlayerTrackSelects(tracks) {
  const audio = tracks.audio_tracks || [];
  const audioHtml = audio.length
    ? audio.map((track) => `<option value="${track.index}">${esc(track.label)}</option>`).join("")
    : `<option value="0">Sin pista de audio</option>`;
  const subsHtml = `<option value="">Ninguno</option>` + (tracks.subtitle_tracks || []).map((track, index) => {
    const disabled = track.playable === false ? " disabled" : "";
    return `<option value="${index}"${disabled}>${esc(track.label)}</option>`;
  }).join("");
  $("player-audio").innerHTML = audioHtml;
  $("player-stage-audio").innerHTML = audioHtml;
  $("player-subs").innerHTML = subsHtml;
  $("player-stage-subs").innerHTML = subsHtml;
  const audioPick = preferredTrackIndex(audio, state.audioLang, false);
  if (audioPick >= 0) {
    $("player-audio").value = String(audio[audioPick].index);
    $("player-stage-audio").value = String(audio[audioPick].index);
  }
  const subPick = preferredTrackIndex(tracks.subtitle_tracks || [], state.subLang, true);
  const subValue = subPick >= 0 ? String(subPick) : "";
  $("player-subs").value = subValue;
  $("player-stage-subs").value = subValue;
  renderPreplayChips();
  renderPlayerChoiceLists();
  renderMediaMeta();
}

function renderPreplayChips() {
  const tracks = state.playerTracks || {};
  const audio = tracks.audio_tracks || [];
  const focused = document.activeElement;
  const keepAudio = focused && focused.dataset ? focused.dataset.preAudio : null;
  const keepSub = focused && focused.dataset && Object.prototype.hasOwnProperty.call(focused.dataset, "preSub")
    ? focused.dataset.preSub
    : null;
  if ($("player-preplay-audio")) {
    $("player-preplay-audio").innerHTML = (audio.length ? audio : [{ index: 0, label: "Audio" }]).map((track) =>
      `<button type="button" class="choice ${String(track.index) === String($("player-audio").value || "0") ? "active" : ""}" data-pre-audio="${track.index}">${audioChoiceHtml(track)}</button>`
    ).join("");
    $("player-preplay-audio").querySelectorAll("[data-pre-audio]").forEach((btn) => {
      btn.onclick = () => {
        $("player-audio").value = btn.dataset.preAudio;
        $("player-stage-audio").value = btn.dataset.preAudio;
        renderPreplayChips();
        renderMediaMeta();
      };
    });
  }
  if ($("player-preplay-subs")) {
    const subs = tracks.subtitle_tracks || [];
    $("player-preplay-subs").innerHTML = `<button type="button" class="choice ${!$("player-subs").value ? "active" : ""}" data-pre-sub="">Ninguno</button>` +
      subs.map((track, index) => `<button type="button" class="choice ${String(index) === String($("player-subs").value) ? "active" : ""}" data-pre-sub="${index}" ${track.playable === false ? "disabled" : ""}>${subtitleChoiceHtml(track)}</button>`).join("");
    $("player-preplay-subs").querySelectorAll("[data-pre-sub]").forEach((btn) => {
      btn.onclick = () => {
        $("player-subs").value = btn.dataset.preSub;
        $("player-stage-subs").value = btn.dataset.preSub;
        renderPreplayChips();
        renderMediaMeta();
        prewarmSelectedSubtitle();
      };
    });
  }
  if (keepAudio != null) {
    const next = [...document.querySelectorAll("[data-pre-audio]")].find((btn) => btn.dataset.preAudio === String(keepAudio));
    if (next) next.focus();
  } else if (keepSub != null) {
    const next = [...document.querySelectorAll("[data-pre-sub]")].find((btn) => btn.dataset.preSub === String(keepSub));
    if (next) next.focus();
  }
}

function syncPlayerTrackSelects(source) {
  if (source === "audio") $("player-stage-audio").value = $("player-audio").value;
  if (source === "subs") $("player-stage-subs").value = $("player-subs").value;
  if (source === "mode") $("player-stage-mode").value = $("player-mode").value;
  if (source === "stage-audio") $("player-audio").value = $("player-stage-audio").value;
  if (source === "stage-subs") $("player-subs").value = $("player-stage-subs").value;
  if (source === "stage-mode") $("player-mode").value = $("player-stage-mode").value;
}

function playerDuration() {
  const duration = state.playerTracks && state.playerTracks.video && Number(state.playerTracks.video.duration);
  return Number.isFinite(duration) && duration > 0 ? duration : 0;
}

function formatPlayerTime(seconds) {
  const total = Math.max(0, Math.floor(Number(seconds) || 0));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const secs = total % 60;
  const mm = String(minutes).padStart(2, "0");
  const ss = String(secs).padStart(2, "0");
  return hours > 0 ? `${hours}:${mm}:${ss}` : `${mm}:${ss}`;
}

function parsePlayerTime(value) {
  const raw = String(value || "").trim();
  if (!raw) return null;
  if (/^\d+(\.\d+)?$/.test(raw)) return Number(raw);
  const parts = raw.split(":").map((part) => part.trim());
  if (parts.length < 2 || parts.length > 3 || parts.some((part) => part === "" || Number.isNaN(Number(part)))) return null;
  const nums = parts.map(Number);
  if (nums.some((n) => n < 0)) return null;
  if (nums.length === 2) return nums[0] * 60 + nums[1];
  return nums[0] * 3600 + nums[1] * 60 + nums[2];
}

function clampPlayerTime(seconds) {
  const duration = playerDuration();
  const value = Math.max(0, Number(seconds) || 0);
  if (duration > 0) return Math.min(value, Math.max(0, duration - 0.25));
  return value;
}

function playerRealTime() {
  const video = $("player-video");
  const local = video && state.playerStarted && Number.isFinite(video.currentTime) ? video.currentTime : 0;
  return (state.playerStart || 0) + local;
}

function selectedPlayerStart() {
  return clampPlayerTime(state.playerStart || 0);
}

function bindPlayerSeekBar(bar) {
  if (!bar) return;
  bar.addEventListener("input", () => previewPlayerSeek(bar));
  bar.addEventListener("change", () => commitPlayerSeek(bar));
  bar.addEventListener("pointerup", () => commitPlayerSeek(bar));
  bar.addEventListener("pointercancel", cancelPlayerSeek);
  bar.addEventListener("keyup", () => commitPlayerSeek(bar));
}

function setupPlayerSeek() {
  const duration = playerDuration();
  [$("player-seek-bar"), $("player-setup-bar")].forEach((bar) => {
    if (!bar) return;
    bar.max = String(Math.max(0, Math.floor(duration)));
    bar.disabled = duration <= 0;
  });
  updatePlayerClock(selectedPlayerStart());
}

function updatePlayerClock(seconds) {
  const current = clampPlayerTime(seconds);
  const duration = playerDuration();
  const label = `${formatPlayerTime(current)} / ${formatPlayerTime(duration)}`;
  if ($("player-time")) $("player-time").textContent = formatPlayerTime(current);
  if ($("player-remain")) $("player-remain").textContent = `-${formatPlayerTime(Math.max(0, duration - current))}`;
  if ($("player-setup-time")) $("player-setup-time").textContent = label;
  if (!state.playerSeeking) {
    if ($("player-seek-bar")) $("player-seek-bar").value = String(Math.floor(current));
    if ($("player-setup-bar")) $("player-setup-bar").value = String(Math.floor(current));
  }
}

function previewPlayerSeek(bar) {
  state.playerSeeking = true;
  const seconds = clampPlayerTime((bar || $("player-seek-bar")).value);
  const preview = `Ir a ${formatPlayerTime(seconds)}`;
  const label = `${formatPlayerTime(seconds)} / ${formatPlayerTime(playerDuration())}`;
  if ($("player-seek-preview")) $("player-seek-preview").textContent = preview;
  if ($("player-setup-preview")) $("player-setup-preview").textContent = preview;
  if ($("player-time")) $("player-time").textContent = formatPlayerTime(seconds);
  if ($("player-remain")) $("player-remain").textContent = `-${formatPlayerTime(Math.max(0, playerDuration() - seconds))}`;
  if ($("player-setup-time")) $("player-setup-time").textContent = label;
  showPlayerHud(true);
}

function commitPlayerSeek(bar) {
  if (!state.playerSeeking) return;
  const seconds = clampPlayerTime((bar || $("player-seek-bar")).value);
  const current = state.playerStarted ? playerRealTime() : selectedPlayerStart();
  state.playerSeeking = false;
  if ($("player-seek-preview")) $("player-seek-preview").textContent = "";
  if ($("player-setup-preview")) $("player-setup-preview").textContent = "";
  if (Math.floor(seconds) === Math.floor(current)) {
    updatePlayerClock(current);
    showPlayerHud();
    return;
  }
  seekPlayer(seconds);
}

function cancelPlayerSeek() {
  if (!state.playerSeeking) return;
  state.playerSeeking = false;
  if ($("player-seek-preview")) $("player-seek-preview").textContent = "";
  if ($("player-setup-preview")) $("player-setup-preview").textContent = "";
  updatePlayerClock(state.playerStarted ? playerRealTime() : selectedPlayerStart());
}

function skipPlayer(delta) {
  const base = state.playerStarted ? playerRealTime() : selectedPlayerStart();
  seekPlayer(base + delta);
}

function queueSkipPlayer(delta) {
  state.seekAccum = (state.seekAccum || 0) + delta;
  const sign = state.seekAccum >= 0 ? "+" : "−";
  flashPlayer(`${sign}${Math.abs(state.seekAccum)} s`);
  clearTimeout(state.seekTimer);
  state.seekTimer = setTimeout(() => {
    const total = state.seekAccum || 0;
    state.seekAccum = 0;
    if (total) skipPlayer(total);
  }, 550);
}

function gotoPlayerTime() {
  const parsed = parsePlayerTime($("player-goto").value);
  if (parsed == null) {
    toast("Escribe un tiempo como 14:30 o 1:05:00");
    return;
  }
  seekPlayer(parsed);
  $("player-goto").value = "";
  $("player-goto-box").classList.add("hidden");
}

function gotoSetupPlayerTime() {
  const parsed = parsePlayerTime($("player-setup-goto").value);
  if (parsed == null) {
    toast("Escribe un tiempo como 14:30 o 1:05:00");
    return;
  }
  seekPlayer(parsed);
  $("player-setup-goto").value = "";
}

function togglePlayerGoto() {
  const box = $("player-goto-box");
  box.classList.toggle("hidden");
  if (!box.classList.contains("hidden")) $("player-goto").focus();
  showPlayerHud(true);
}

function seekPlayer(seconds) {
  const target = clampPlayerTime(seconds);
  state.playerStart = target;
  updatePlayerClock(target);
  if (state.playerStarted) {
    cancelPlayerRetry();
    state.userPaused = false;
    state.playerFinished = false;
    loadPlayerStream(target);
    showPlayerHud();
  }
}

function startPlayerTick() {
  stopPlayerTick();
  state.playerTick = setInterval(() => {
    if (!state.playerStarted || state.playerSeeking) return;
    updatePlayerClock(playerRealTime());
  }, 250);
}

function stopPlayerTick() {
  if (state.playerTick) {
    clearInterval(state.playerTick);
    state.playerTick = null;
  }
}

function togglePlayerPlayback() {
  const video = $("player-video");
  if (!video || !state.playerStarted) {
    startPlaybackWhenReady(selectedPlayerStart());
    return;
  }
  if (video.paused || state.userPaused) {
    if (webosPlayNeedsRemux(video)) {
      resumeWebOsRemux(state.webosLastValidTime, false);
      return;
    }
    state.userPaused = false;
    state.playerFinished = false;
    cancelPlayerRetry();
    video.play().catch(() => {});
  } else {
    state.userPaused = true;
    cancelPlayerRetry();
    setPlayerBuffering(false);
    video.pause();
  }
  syncPlayerToggle();
}

function syncPlayerToggle() {
  const video = $("player-video");
  const btn = $("player-toggle");
  if (!btn) return;
  const paused = !video || video.paused;
  const playIcon = btn.querySelector(".icon-play");
  const pauseIcon = btn.querySelector(".icon-pause");
  if (playIcon && pauseIcon) {
    playIcon.classList.toggle("hidden", !paused);
    pauseIcon.classList.toggle("hidden", paused);
  } else {
    btn.textContent = paused ? "Play" : "Pausa";
  }
  if (paused) showPlayerHud(true);
  else schedulePlayerHudHide();
}

function playerFullscreenTarget() {
  return $("player") || $("player-stage");
}

function playerIsFullscreen() {
  const player = $("player");
  const stage = $("player-stage");
  return document.fullscreenElement === player
    || document.webkitFullscreenElement === player
    || document.fullscreenElement === stage
    || document.webkitFullscreenElement === stage
    || state.playerCssFullscreen;
}

function requestAppFullscreen() {
  const target = playerFullscreenTarget();
  if (!target) return;
  const fallback = () => {
    state.playerCssFullscreen = true;
    target.classList.add("player-fs");
    if ($("player-stage")) $("player-stage").classList.add("player-stage-fs");
  };
  try {
    if (document.fullscreenElement === target || document.webkitFullscreenElement === target) {
      syncPlayerEscapeLock();
      return;
    }
    if (target.requestFullscreen) {
      const pending = target.requestFullscreen();
      if (pending && typeof pending.catch === "function") {
        pending.then(() => syncPlayerEscapeLock()).catch(() => {
          fallback();
          syncPlayerEscapeLock();
        });
      }
    } else if (target.webkitRequestFullscreen) {
      target.webkitRequestFullscreen();
      syncPlayerEscapeLock();
    } else {
      fallback();
      syncPlayerEscapeLock();
    }
  } catch (_) {
    fallback();
    syncPlayerEscapeLock();
  }
}

function syncPlayerFullscreenButton() {
  const btn = $("player-fullscreen");
  if (!btn) return;
  const fs = playerIsFullscreen();
  const enter = btn.querySelector(".icon-fs");
  const exit = btn.querySelector(".icon-fs-exit");
  if (enter && exit) {
    enter.classList.toggle("hidden", fs);
    exit.classList.toggle("hidden", !fs);
  } else {
    btn.textContent = fs ? "Salir" : "Pantalla completa";
  }
  btn.setAttribute("aria-label", fs ? "Salir de pantalla completa" : "Pantalla completa");
  if (!document.fullscreenElement && !document.webkitFullscreenElement && !state.playerCssFullscreen) {
    $("player-stage").classList.remove("player-stage-fs");
    if ($("player")) $("player").classList.remove("player-fs");
  }
}

async function enterPlayerFullscreen() {
  const target = playerFullscreenTarget();
  const video = $("player-video");
  try {
    if (target.requestFullscreen) await target.requestFullscreen();
    else if (target.webkitRequestFullscreen) target.webkitRequestFullscreen();
    else throw new Error("fullscreen");
  } catch (_) {
    if (isIphoneOrIpad() && video && typeof video.webkitEnterFullscreen === "function") {
      try {
        video.webkitEnterFullscreen();
        syncPlayerFullscreenButton();
        return;
      } catch (_) {}
    }
    state.playerCssFullscreen = true;
    target.classList.add("player-fs");
    $("player-stage").classList.add("player-stage-fs");
  }
  try {
    await screen.orientation?.lock?.("landscape");
  } catch (_) {}
  syncPlayerFullscreenButton();
  syncPlayerEscapeLock();
}

async function exitPlayerFullscreen() {
  try {
    if (document.fullscreenElement && document.exitFullscreen) await document.exitFullscreen();
    else if (document.webkitFullscreenElement && document.webkitExitFullscreen) document.webkitExitFullscreen();
  } catch (_) {}
  state.playerCssFullscreen = false;
  if ($("player")) $("player").classList.remove("player-fs");
  $("player-stage").classList.remove("player-stage-fs");
  try {
    screen.orientation?.unlock?.();
  } catch (_) {}
  syncPlayerFullscreenButton();
  syncPlayerEscapeLock();
}

function togglePlayerFullscreen() {
  if (playerIsFullscreen()) exitPlayerFullscreen();
  else enterPlayerFullscreen();
  showPlayerHud();
}

function playerTime() {
  return playerRealTime();
}

function isIphoneOrIpad() {
  const ua = navigator.userAgent || "";
  if (/iPad|iPhone|iPod/i.test(ua)) return true;
  if (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1) return true;
  if (navigator.userAgentData && navigator.userAgentData.platform === "iOS") return true;
  return false;
}

function isIos() {
  return isIphoneOrIpad();
}

function isWebOsTv() {
  if (isIos()) return false;
  const ua = navigator.userAgent || "";
  return /Web0S|webOS|NetCast/i.test(ua);
}

function playerAggressiveRecovery() {
  return isIos();
}

function playerUsesHls() {
  return isIphoneOrIpad() || !!state.hlsSession;
}

function hlsStartupPending(video) {
  if (!playerUsesHls() || !video || state.playerHlsPlaybackStarted) return false;
  return !(video.currentTime > 0) || video.readyState < 2;
}

function noteHlsPlaybackStarted(video) {
  if (!playerUsesHls() || !video) return;
  if (video.currentTime > 0 && video.readyState >= 2) state.playerHlsPlaybackStarted = true;
}

function beginSubtitlePrep() {
  state.preparingSubtitles = true;
  cancelPlayerRetry();
  if (state.playerStarted) setPlayerBuffering(true, "Preparando subtítulos…");
}

function endSubtitlePrep() {
  if (!state.preparingSubtitles) return;
  state.preparingSubtitles = false;
  const video = $("player-video");
  if (video && state.playerStarted && !video.paused && video.currentTime > 0 && !state.playerStreamLoading) {
    setPlayerBuffering(false);
  }
}

async function stopHlsSession() {
  const id = state.hlsSession;
  state.hlsSession = "";
  if (!id) return;
  try {
    await api(`/api/v1/stream/hls/${encodeURIComponent(id)}/stop`, { method: "POST" });
  } catch (_) {}
}

function mediaStreamUrl(path, audio, mode, start, remuxResume) {
  const q = new URLSearchParams({
    path,
    token: state.token,
    audio: String(audio || 0),
    mode: mode || "remux",
    start: String(start || 0),
  });
  if (isWebOsTv()) {
    q.set("client", "webos");
    if (remuxResume) q.set("remux_resume", "1");
  }
  return `/api/v1/nas/media/stream?${q}`;
}

function noteWebOsValidTime(video) {
  if (!isWebOsTv() || !video || !state.playerStarted) return;
  if (video.paused || video.ended) return;
  const now = playerRealTime();
  if (!(now > 0.2)) return;
  if ((state.webosLastValidTime || 0) > 2 && now < 1) return;
  if (now + 0.05 >= (state.webosLastValidTime || 0)) {
    state.webosLastValidTime = now;
    state.playerLastPosition = now;
  }
}

function webosPrematureStop() {
  if (!isWebOsTv() || !state.playerStarted || state.userPaused) return false;
  const duration = playerKnownDuration();
  const last = state.webosLastValidTime || 0;
  return duration > 0 && last > 2 && last < duration - 5;
}

async function resolveWebOsKeyframe(at) {
  const fallback = Math.max(0, Number(at) || 0);
  try {
    const data = await api(`/api/v1/nas/media/keyframe?path=${encodeURIComponent(state.playerPath)}&at=${encodeURIComponent(String(fallback))}`);
    const start = data && Number(data.start);
    if (Number.isFinite(start) && start >= 0) return start;
  } catch (_) {}
  return fallback;
}

async function resumeWebOsRemux(fromTime, automatic) {
  if (!isWebOsTv() || state.webosRecovering || state.userPaused) return false;
  if (automatic && (state.webosResumeCount || 0) >= 3) return false;
  const resumeFrom = Math.max(0, Number(fromTime) || state.webosLastValidTime || 0);
  if (!(resumeFrom > 0.4)) return false;
  state.webosRecovering = true;
  if (automatic) state.webosResumeCount = (state.webosResumeCount || 0) + 1;
  state.userPaused = false;
  state.playerFinished = false;
  cancelPlayerRetry();
  setPlayerBuffering(true, "Cargando…");
  const keyframe = await resolveWebOsKeyframe(resumeFrom);
  state.playerStart = keyframe;
  state.webosRemuxResume = true;
  updatePlayerClock(resumeFrom);
  loadPlayerStream(keyframe);
  startSubtitleTick();
  renderPlayerSubs();
  state.webosRecovering = false;
  return true;
}

function webosPlayNeedsRemux(video) {
  return !!(isWebOsTv() && video && video.ended && webosPrematureStop());
}

function selectedSubtitleAudioIndex() {
  return Number(($("player-stage-audio") && $("player-stage-audio").value) || ($("player-audio") && $("player-audio").value) || 0);
}

function subtitleUrl(path, track) {
  const q = new URLSearchParams({
    path,
    token: state.token,
    source: track.source || "embedded",
    start: "0",
    audio: String(selectedSubtitleAudioIndex()),
  });
  if (track.source === "external") q.set("file", track.file || "");
  else q.set("index", String(track.index || 0));
  return `/api/v1/nas/media/subtitle?${q}`;
}

function showPlayerStage() {
  $("player").classList.add("player-playing");
  $("player-setup").classList.add("hidden");
  $("player-stage").classList.remove("hidden");
  $("player-stage-title").textContent = state.playerName || "";
  showPlayerHud();
}

function loadPlayerStream(start) {
  const video = $("player-video");
  const volume = video.volume;
  const muted = video.muted;
  const gen = (state.playerLoadGen || 0) + 1;
  state.playerLoadGen = gen;
  state.playerStreamLoading = true;
  state.playerLoadStartedAt = Date.now();
  state.playerHlsPlaybackStarted = false;
  if (!state.playerRecovering) {
    state.userPaused = false;
    state.playerFinished = false;
  }
  if (state.playerReadyHandler) {
    video.removeEventListener("loadedmetadata", state.playerReadyHandler);
    state.playerReadyHandler = null;
  }
  video.pause();
  video.removeAttribute("src");
  video.load();
  showPlayerStage();
  if ($("player-audio") && $("player-stage-audio") && $("player-audio").value) {
    $("player-stage-audio").value = $("player-audio").value;
  }
  if ($("player-subs") && $("player-stage-subs")) {
    $("player-stage-subs").value = $("player-subs").value;
  }
  const audio = Number(($("player-stage-audio").value || $("player-audio").value || 0));
  const mode = $("player-stage-mode").value || $("player-mode").value || "remux";
  const resumeAt = start > 0.4 ? start : 0;
  const remuxResume = !!(isWebOsTv() && state.webosRemuxResume);
  state.webosRemuxResume = false;
  state.playerStart = resumeAt;
  state.playerStarted = true;
  video.volume = volume;
  video.muted = muted;
  if (isIphoneOrIpad()) {
    loadIosPlayerStream(video, audio, mode, resumeAt);
    return;
  }
  video.src = mediaStreamUrl(state.playerPath, audio, mode, resumeAt, remuxResume);
  video.load();
  applySubtitle();
  const ready = () => {
    if (state.playerLoadGen !== gen) return;
    video.removeEventListener("loadedmetadata", ready);
    state.playerReadyHandler = null;
    applySubtitle();
    updatePlayerClock(resumeAt);
    startPlayerTick();
    state.playerStreamLoading = false;
    state.playerRecovering = false;
    if (!state.userPaused) video.play().catch(() => {});
    syncPlayerToggle();
    syncPlayerVolumeUi();
    notePlayerProgress();
    noteHlsPlaybackStarted(video);
    if (isWebOsTv()) {
      startSubtitleTick();
      renderPlayerSubs();
    }
    startPlayerWatchdog();
  };
  state.playerReadyHandler = ready;
  video.addEventListener("loadedmetadata", ready);
  video.addEventListener("canplay", () => {
    if (state.playerLoadGen !== gen || state.userPaused) return;
    video.play().catch(() => {});
  }, { once: true });
}

async function loadIosPlayerStream(video, audio, mode, resumeAt) {
  await stopHlsSession();
  try {
    const started = await api("/api/v1/stream/hls/start", {
      method: "POST",
      json: { path: state.playerPath, audio, mode, start: resumeAt },
    });
    state.hlsSession = started.session_id || "";
    video.src = started.playlist;
    video.load();
    applySubtitle();
    const ready = () => {
      video.removeEventListener("loadedmetadata", ready);
      applySubtitle();
      updatePlayerClock(resumeAt);
      startPlayerTick();
      state.playerStreamLoading = false;
      state.playerRecovering = false;
      if (!state.userPaused) video.play().catch(() => {});
      syncPlayerToggle();
      syncPlayerVolumeUi();
      noteHlsPlaybackStarted(video);
      startPlayerWatchdog();
    };
    video.addEventListener("loadedmetadata", ready);
  } catch (err) {
    toast(err.message);
    state.playerStreamLoading = false;
    state.playerRecovering = false;
    if (!state.userPaused && state.playerStarted) schedulePlayerReconnect("ios");
  }
}

function disableNativeSubtitleTracks() {
  const video = $("player-video");
  if (!video) return;
  [...video.textTracks].forEach((track) => { track.mode = "disabled"; });
  [...video.querySelectorAll("track")].forEach((track) => track.remove());
}

function stopSubtitleTick() {
  if (state.playerSubTick) {
    clearInterval(state.playerSubTick);
    state.playerSubTick = null;
  }
  const video = $("player-video");
  if (state.playerSubFrame != null) {
    if (state.playerSubFrameVideo && video && typeof video.cancelVideoFrameCallback === "function") {
      video.cancelVideoFrameCallback(state.playerSubFrame);
    } else if (typeof cancelAnimationFrame === "function") {
      cancelAnimationFrame(state.playerSubFrame);
    }
    state.playerSubFrame = null;
  }
  state.playerSubFrameVideo = false;
}

function startSubtitleTick() {
  stopSubtitleTick();
  const video = $("player-video");
  const schedule = () => {
    if (!state.playerStarted) return;
    renderPlayerSubs();
    if (video && typeof video.requestVideoFrameCallback === "function") {
      state.playerSubFrameVideo = true;
      state.playerSubFrame = video.requestVideoFrameCallback(schedule);
    } else if (typeof requestAnimationFrame === "function") {
      state.playerSubFrameVideo = false;
      state.playerSubFrame = requestAnimationFrame(schedule);
    }
  };
  if (video && typeof video.requestVideoFrameCallback === "function") {
    state.playerSubFrameVideo = true;
    state.playerSubFrame = video.requestVideoFrameCallback(schedule);
  } else if (typeof requestAnimationFrame === "function") {
    state.playerSubFrameVideo = false;
    state.playerSubFrame = requestAnimationFrame(schedule);
  } else {
    state.playerSubTick = setInterval(() => {
      if (!state.playerStarted) return;
      renderPlayerSubs();
    }, 50);
  }
}

function parseVttTimestamp(value) {
  const raw = String(value || "").trim().replace(",", ".");
  const parts = raw.split(":");
  if (parts.length === 3) {
    const hours = Number(parts[0]);
    const minutes = Number(parts[1]);
    const seconds = Number(parts[2]);
    if ([hours, minutes, seconds].every(Number.isFinite)) return hours * 3600 + minutes * 60 + seconds;
  } else if (parts.length === 2) {
    const minutes = Number(parts[0]);
    const seconds = Number(parts[1]);
    if ([minutes, seconds].every(Number.isFinite)) return minutes * 60 + seconds;
  }
  return null;
}

function cleanSubtitleCueText(input) {
  let text = String(input || "")
    .replace(/\\N/g, "\n")
    .replace(/\\n/g, "\n")
    .replace(/\\h/g, " ");
  text = text.replace(/\{[^}]*\}/g, "");
  text = text.replace(/<\/?[^>]+>/g, "");
  text = text
    .replace(/&nbsp;/gi, " ")
    .replace(/&amp;/gi, "&")
    .replace(/&lt;/gi, "<")
    .replace(/&gt;/gi, ">")
    .replace(/&quot;/gi, "\"");
  return text.split("\n").map((line) => line.trim()).filter(Boolean).join("\n");
}

function parseWebVtt(source) {
  const text = String(source || "").replace(/^\uFEFF/, "").replace(/\r\n/g, "\n").replace(/\r/g, "\n");
  const lines = text.split("\n");
  const cues = [];
  let index = 0;
  if (lines[0] && lines[0].startsWith("WEBVTT")) index = 1;
  while (index < lines.length) {
    const line = lines[index];
    if (!line.trim()) {
      index += 1;
      continue;
    }
    if (/^(NOTE|STYLE|REGION)\b/.test(line.trim())) {
      index += 1;
      while (index < lines.length && lines[index].trim()) index += 1;
      continue;
    }
    let timing = line;
    if (!timing.includes("-->") && index + 1 < lines.length && lines[index + 1].includes("-->")) {
      index += 1;
      timing = lines[index];
    }
    if (!timing.includes("-->")) {
      index += 1;
      continue;
    }
    const arrow = timing.split("-->");
    const start = parseVttTimestamp(arrow[0]);
    const endToken = String(arrow[1] || "").trim().split(/\s+/)[0];
    const end = parseVttTimestamp(endToken);
    index += 1;
    const body = [];
    while (index < lines.length && lines[index].trim()) {
      body.push(lines[index]);
      index += 1;
    }
    if (start == null || end == null) continue;
    const cueText = cleanSubtitleCueText(body.join("\n"));
    if (cueText) cues.push({ start, end, text: cueText });
  }
  return cues;
}

async function fetchSubtitleVtt(url) {
  const headers = { Authorization: `Bearer ${state.token}` };
  let res = await fetch(url, { headers });
  if (!res.ok) {
    const fallback = url.includes("token=")
      ? url
      : `${url}${url.includes("?") ? "&" : "?"}token=${encodeURIComponent(state.token)}`;
    res = await fetch(fallback);
  }
  if (!res.ok) throw new Error("No se pudieron cargar los subtítulos");
  return res.text();
}

function selectedSubtitleTrack() {
  const choice = ($("player-stage-subs") && $("player-stage-subs").value) || ($("player-subs") && $("player-subs").value) || "";
  if (choice === "") return null;
  const track = ((state.playerTracks && state.playerTracks.subtitle_tracks) || [])[Number(choice)];
  if (!track || track.playable === false) return null;
  return track;
}

function subtitlePrefetchKey(track) {
  if (!track || !state.playerPath) return "";
  return [state.playerPath, track.source || "embedded", track.index || 0, track.file || "", selectedSubtitleAudioIndex()].join("|");
}

function showSubtitleWait(on) {
  const wait = $("player-subs-wait");
  if (wait) wait.classList.toggle("hidden", !on);
}

function showSubtitleLoadScreen(on) {
  const overlay = $("player-subs-load");
  const setup = $("player-setup");
  if (!overlay) return;
  if (on) {
    if ($("player-subs-load-title")) $("player-subs-load-title").textContent = state.playerName || "";
    overlay.classList.remove("hidden", "leaving");
    if (setup) setup.classList.add("leaving");
    setTimeout(() => {
      if (setup && !overlay.classList.contains("hidden")) setup.classList.add("hidden");
    }, 180);
  } else {
    overlay.classList.add("leaving");
    setTimeout(() => {
      overlay.classList.add("hidden");
      overlay.classList.remove("leaving");
      if (setup) setup.classList.remove("leaving");
    }, 220);
  }
}

function subtitleNeedsWait() {
  const track = selectedSubtitleTrack();
  if (!track) return false;
  const key = subtitlePrefetchKey(track);
  return !(state.playerSubPrefetch && state.playerSubPrefetch.key === key && state.playerSubPrefetch.ready);
}

function prewarmSelectedSubtitle() {
  const track = selectedSubtitleTrack();
  if (!track) {
    state.playerSubPrefetch = null;
    return null;
  }
  const key = subtitlePrefetchKey(track);
  if (state.playerSubPrefetch && state.playerSubPrefetch.key === key) {
    return state.playerSubPrefetch.promise;
  }
  const entry = { key, promise: null, vtt: "", ready: false, error: null };
  entry.promise = fetchSubtitleVtt(subtitleUrl(state.playerPath, track))
    .then((vtt) => {
      if (state.playerSubPrefetch === entry) {
        entry.vtt = vtt;
        entry.ready = true;
      }
      return vtt;
    })
    .catch((err) => {
      if (state.playerSubPrefetch === entry) entry.error = err;
      throw err;
    });
  state.playerSubPrefetch = entry;
  return entry.promise;
}

async function waitForPlayerTracks() {
  const started = Date.now();
  while (!state.playerTracks && Date.now() - started < 20000) {
    if (!$("player") || $("player").classList.contains("hidden")) return;
    await new Promise((resolve) => setTimeout(resolve, 40));
  }
}

async function ensureSubtitlesReady() {
  await waitForPlayerTracks();
  const track = selectedSubtitleTrack();
  if (!track) return;
  const pending = prewarmSelectedSubtitle();
  if (!pending) return;
  const ready = state.playerSubPrefetch && state.playerSubPrefetch.ready;
  if (!ready) {
    showSubtitleWait(true);
    beginSubtitlePrep();
  }
  try {
    await pending;
  } catch (_) {
    // Playback continues even if subtitle extraction fails.
  } finally {
    showSubtitleWait(false);
    endSubtitlePrep();
  }
}

async function startPlaybackWhenReady(start) {
  if (state.playerStarting) return;
  state.playerStarting = true;
  const path = state.playerPath;
  const play = $("player-play");
  if (play) play.disabled = true;
  const waitScreen = subtitleNeedsWait();
  if (waitScreen) showSubtitleLoadScreen(true);
  try {
    await ensureSubtitlesReady();
    if (state.playerPath !== path || !$("player") || $("player").classList.contains("hidden")) return;
    state.userPaused = false;
    state.playerFinished = false;
    loadPlayerStream(start);
  } finally {
    if (waitScreen) showSubtitleLoadScreen(false);
    state.playerStarting = false;
    if (play) play.disabled = false;
  }
}

function attachIosNativeSubtitleFallback() {
  const video = $("player-video");
  const track = selectedSubtitleTrack();
  if (!video || !track || !isIphoneOrIpad()) return;
  disableNativeSubtitleTracks();
  const el = document.createElement("track");
  el.kind = "subtitles";
  el.label = track.label || "Subtítulos";
  el.srclang = track.language || "es";
  el.src = subtitleUrl(state.playerPath, track);
  el.default = true;
  video.appendChild(el);
  const show = () => {
    if (video.textTracks[0]) video.textTracks[0].mode = "showing";
  };
  el.addEventListener("load", show);
}

async function applySubtitle() {
  const video = $("player-video");
  if (!video) return;
  const gen = (state.playerSubGen || 0) + 1;
  state.playerSubGen = gen;
  state.playerCues = [];
  disableNativeSubtitleTracks();
  renderPlayerSubs();
  const track = selectedSubtitleTrack();
  if (!track) {
    stopSubtitleTick();
    endSubtitlePrep();
    return;
  }
  const key = subtitlePrefetchKey(track);
  const cached = state.playerSubPrefetch && state.playerSubPrefetch.key === key && state.playerSubPrefetch.ready;
  if (!cached) beginSubtitlePrep();
  try {
    let vtt = "";
    if (cached) {
      vtt = state.playerSubPrefetch.vtt;
    } else {
      const pending = prewarmSelectedSubtitle();
      vtt = pending ? await pending : await fetchSubtitleVtt(subtitleUrl(state.playerPath, track));
    }
    if (state.playerSubGen !== gen) return;
    state.playerCues = parseWebVtt(vtt);
    startSubtitleTick();
    renderPlayerSubs();
  } catch (err) {
    if (state.playerSubGen !== gen) return;
    toast(err.message);
  } finally {
    if (state.playerSubGen === gen) endSubtitlePrep();
  }
}

function subtitleDelaySeconds() {
  const delay = Number((state.subStyle && state.subStyle.delay) || 0);
  return Number.isFinite(delay) ? delay : 0;
}

function subtitleEffectiveTime() {
  return playerRealTime() - subtitleDelaySeconds();
}

function renderPlayerSubs() {
  const box = $("player-subs-overlay");
  if (!box) return;
  if (isIphoneOrIpad() && $("player-video") && $("player-video").webkitDisplayingFullscreen) {
    if (state.playerSubHtml !== "") {
      box.innerHTML = "";
      state.playerSubHtml = "";
    }
    return;
  }
  const effectiveTime = subtitleEffectiveTime();
  const cues = (state.playerCues || []).filter((cue) => effectiveTime >= cue.start && effectiveTime < cue.end);
  const html = cues.map((cue) => `<span>${esc(cue.text).replace(/\n/g, "<br>")}</span>`).join("");
  if (html === state.playerSubHtml) return;
  state.playerSubHtml = html;
  box.innerHTML = html;
}

function revealPlayerHud() {
  state.playerHudLockUntil = 0;
  showPlayerHud();
}

function showPlayerHud(hold) {
  const stage = $("player-stage");
  if (!stage || stage.classList.contains("hidden")) return;
  if (!hold && Date.now() < (state.playerHudLockUntil || 0)) return;
  stage.classList.remove("hud-hidden");
  if (hold) {
    clearTimeout(state.playerHudTimer);
    state.playerHudTimer = null;
    return;
  }
  schedulePlayerHudHide();
}

function hidePlayerHud() {
  const video = $("player-video");
  if (!state.playerStarted || state.playerSeeking) return;
  if (!$("player-tracks-panel").classList.contains("hidden")) return;
  if ($("player-style-panel") && !$("player-style-panel").classList.contains("hidden")) return;
  if (!$("player-goto-box").classList.contains("hidden")) return;
  if (video && video.paused) return;
  hidePlayerHudForced();
}

function schedulePlayerHudHide() {
  clearTimeout(state.playerHudTimer);
  state.playerHudTimer = setTimeout(hidePlayerHud, 4000);
}

function togglePlayerHud() {
  const stage = $("player-stage");
  if (stage.classList.contains("hud-hidden")) revealPlayerHud();
  else hidePlayerHudForced();
}

function hidePlayerHudForced() {
  const stage = $("player-stage");
  if (!stage) return;
  stage.classList.add("hud-hidden");
  const active = document.activeElement;
  if (active && stage.contains(active) && typeof active.blur === "function") active.blur();
  state.playerHudLockUntil = Date.now() + 700;
}

function syncPlayerPanelOpen() {
  const stage = $("player-stage");
  if (!stage) return;
  const tracksOpen = $("player-tracks-panel") && !$("player-tracks-panel").classList.contains("hidden");
  const styleOpen = $("player-style-panel") && !$("player-style-panel").classList.contains("hidden");
  stage.classList.toggle("panel-open", !!(tracksOpen || styleOpen));
}

function togglePlayerTracksPanel() {
  const panel = $("player-tracks-panel");
  const open = panel.classList.contains("hidden");
  panel.classList.toggle("hidden", !open);
  if (open) {
    closePlayerStylePanel();
    state.playerPanelReturn = "player-tracks-btn";
    pushPlayerPanelHistory();
  } else {
    clearPlayerPanelHistory();
  }
  syncPlayerPanelOpen();
  showPlayerHud(true);
}

function closePlayerTracksPanel() {
  $("player-tracks-panel").classList.add("hidden");
  closePlayerStylePanel();
  syncPlayerPanelOpen();
  if (!playerPanelOpen()) clearPlayerPanelHistory();
}

function setPlayerVolume() {
  const video = $("player-video");
  video.volume = Number($("player-volume").value);
  video.muted = video.volume === 0;
  syncPlayerVolumeUi();
  showPlayerHud();
}

function togglePlayerMute() {
  const video = $("player-video");
  video.muted = !video.muted;
  syncPlayerVolumeUi();
  showPlayerHud();
}

function syncPlayerVolumeUi() {
  const video = $("player-video");
  $("player-volume").value = String(video.muted ? 0 : video.volume);
  const muted = video.muted || video.volume === 0;
  const vol = $("player-mute").querySelector(".icon-vol");
  const mute = $("player-mute").querySelector(".icon-mute");
  if (vol && mute) {
    vol.classList.toggle("hidden", muted);
    mute.classList.toggle("hidden", !muted);
  } else {
    $("player-mute").textContent = muted ? "Silencio" : "Volumen";
  }
}

function hardenPlayerVideo() {
  const video = $("player-video");
  if (!video) return;
  video.controls = false;
  video.removeAttribute("controls");
  video.disableRemotePlayback = true;
  video.disablePictureInPicture = true;
  video.setAttribute("disableRemotePlayback", "");
  video.setAttribute("disablePictureInPicture", "");
  video.setAttribute("controlsList", "nodownload noremoteplayback noplaybackrate");
  try {
    video.controlsList = "nodownload noremoteplayback noplaybackrate";
  } catch (_) {}
}

function bindPlayerStageEvents() {
  const stage = $("player-stage");
  const video = $("player-video");
  hardenPlayerVideo();
  video.addEventListener("play", () => {
    syncPlayerToggle();
    if (!state.userPaused) startPlayerWatchdog();
  });
  video.addEventListener("pause", () => {
    if (state.userPaused && !state.playerClosingPlayback) {
      savePlaybackProgress(true);
      sendPresenceHeartbeat();
    }
    syncPlayerToggle();
    if (state.userPaused || state.playerStreamLoading || state.playerFinished) {
      if (state.userPaused) setPlayerBuffering(false);
      return;
    }
    if (state.playerStarted) {
      setPlayerBuffering(true, "Cargando…");
      if (playerAggressiveRecovery()) resumePlayerIfBuffered();
    }
  });
  video.addEventListener("timeupdate", () => {
    if (!state.playerSeeking) updatePlayerClock(playerRealTime());
    renderPlayerSubs();
    if (!video.paused) notePlayerProgress();
    if (state.playerStarted) {
      if (isWebOsTv()) noteWebOsValidTime(video);
      else state.playerLastPosition = playerRealTime();
    }
  });
  ["waiting", "stalled", "seeking", "loadstart"].forEach((name) => {
    video.addEventListener(name, () => {
      if (state.playerStarted && !state.userPaused && !state.playerFinished) {
        setPlayerBuffering(true, bufferingStatusLabel());
      }
    });
  });
  ["playing", "canplay", "canplaythrough", "seeked", "progress"].forEach((name) => {
    video.addEventListener(name, () => {
      if (name === "playing" || name === "seeked") notePlayerProgress();
      if (playerAggressiveRecovery()) resumePlayerIfBuffered();
      else if (name === "playing" || name === "canplay" || name === "seeked") setPlayerBuffering(false);
    });
  });
  video.addEventListener("ended", () => {
    if (playerReachedRealEnd()) {
      state.playerFinished = true;
      setPlayerBuffering(false);
      stopPlayerWatchdog();
      return;
    }
    if (webosPrematureStop()) {
      resumeWebOsRemux(state.webosLastValidTime, true);
      return;
    }
    if (!state.userPaused && playerAggressiveRecovery()) schedulePlayerReconnect("ended");
    else setPlayerBuffering(false);
  });
  video.addEventListener("error", () => {
    if (state.userPaused || !state.playerStarted || state.playerFinished) return;
    state.playerStreamLoading = false;
    state.playerRecovering = false;
    if (playerAggressiveRecovery()) schedulePlayerReconnect("error");
    else setPlayerBuffering(true, "Cargando…");
  });
  video.addEventListener("webkitbeginfullscreen", () => {
    if (isIphoneOrIpad()) attachIosNativeSubtitleFallback();
  });
  video.addEventListener("webkitendfullscreen", () => {
    disableNativeSubtitleTracks();
    renderPlayerSubs();
  });
  stage.addEventListener("touchstart", () => {
    state.playerLastTouchAt = Date.now();
  }, { passive: true });
  stage.addEventListener("mousemove", (ev) => {
    if (Date.now() - state.playerLastTouchAt < 800) return;
    if (stage._playerMouse && stage._playerMouse.x === ev.clientX && stage._playerMouse.y === ev.clientY) return;
    stage._playerMouse = { x: ev.clientX, y: ev.clientY };
    if (stage.classList.contains("hud-hidden")) state.playerHudShownByMoveAt = Date.now();
    showPlayerHud();
  });
  stage.addEventListener("dblclick", (ev) => {
    if (ev.target.closest("button, input, select, label, .player-tracks-panel")) return;
    togglePlayerFullscreen();
  });
  stage.addEventListener("click", (ev) => {
    if (Date.now() < state.playerSuppressHudClickUntil && ev.target.closest(".player-hud")) {
      ev.preventDefault();
      ev.stopImmediatePropagation();
    }
  }, true);
  ["player-hud", "player-tracks-panel", "player-style-panel", "cast-modal"].forEach((id) => {
    const root = $(id);
    if (!root) return;
    root.addEventListener("click", (ev) => {
      if (ev.target.closest("button, a, input, select, textarea, [role='button'], [tabindex]")) {
        ev.stopPropagation();
      }
    });
    root.addEventListener("pointerdown", () => {
      if (!$("player-stage").classList.contains("hud-hidden")) showPlayerHud();
    });
  });
  stage.addEventListener("pointerdown", (ev) => {
    if (ev.pointerType === "mouse" && Date.now() - state.playerLastTouchAt < 800) return;
    if (ev.target.closest("button, input, select, label, .player-tracks-panel")) return;
    const shownByMove = Date.now() - (state.playerHudShownByMoveAt || 0) < 80;
    stage._playerPointer = { x: ev.clientX, y: ev.clientY, t: Date.now(), touch: playerUsesTouch(ev), hudHidden: stage.classList.contains("hud-hidden") || shownByMove };
  });
  stage.addEventListener("pointerup", (ev) => {
    if (ev.pointerType === "mouse" && Date.now() - state.playerLastTouchAt < 800) return;
    if (ev.target.closest("button, input, select, label, .player-tracks-panel")) return;
    const start = stage._playerPointer;
    stage._playerPointer = null;
    if (!start || Math.hypot(ev.clientX - start.x, ev.clientY - start.y) > 12) return;
    if (playerUsesTouch(ev) || start.touch) handlePlayerTouchTap(ev.clientX);
    else if (start.hudHidden) revealPlayerHud();
    else hidePlayerHudForced();
  });
}

function playerUsesTouch(ev) {
  if (ev && (ev.pointerType === "touch" || ev.pointerType === "pen")) return true;
  return window.matchMedia("(pointer: coarse)").matches || window.matchMedia("(hover: none)").matches;
}

function handlePlayerTouchTap(x) {
  const now = Date.now();
  const stage = $("player-stage");
  const width = stage.clientWidth || window.innerWidth;
    if (now - state.playerLastTap < 320) {
    clearTimeout(state.playerTapTimer);
    state.playerTapTimer = null;
    state.playerLastTap = 0;
    if (x > width * 0.33 && x < width * 0.67) togglePlayerFullscreen();
    else queueSkipPlayer(x < width / 2 ? -10 : 10);
    showPlayerHud();
    return;
  }
  state.playerLastTap = now;
  state.playerLastTapX = x;
  clearTimeout(state.playerTapTimer);
  state.playerTapTimer = setTimeout(() => {
    const hidden = $("player-stage").classList.contains("hud-hidden");
    if (hidden) state.playerSuppressHudClickUntil = Date.now() + 500;
    togglePlayerHud();
    state.playerTapTimer = null;
  }, 280);
}

function playerPanelOpen() {
  const tracks = $("player-tracks-panel");
  const style = $("player-style-panel");
  const cast = $("cast-modal");
  const gotoBox = $("player-goto-box");
  return !!(
    (tracks && !tracks.classList.contains("hidden"))
    || (style && !style.classList.contains("hidden"))
    || (cast && !cast.classList.contains("hidden"))
    || (gotoBox && !gotoBox.classList.contains("hidden"))
  );
}

function playerHudVisible() {
  const stage = $("player-stage");
  if (!stage || stage.classList.contains("hidden")) return false;
  return playerPanelOpen() || !stage.classList.contains("hud-hidden");
}

function playerInteractiveFocus(el) {
  if (!el || el === document.body || el === document.documentElement) return false;
  if (el.id === "player-video" || el.id === "player-stage" || el.id === "player") return false;
  const tag = el.tagName || "";
  if (tag === "BUTTON" || tag === "A" || tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA") return true;
  if (el.getAttribute && el.getAttribute("role") === "button") return true;
  if (el.hasAttribute && el.hasAttribute("tabindex") && el.tabIndex >= 0) return true;
  return false;
}

function activateFocusedPlayerControl(ev) {
  const el = document.activeElement;
  if (!playerInteractiveFocus(el)) return false;
  ev.preventDefault();
  ev.stopPropagation();
  if (el.tagName === "INPUT" || el.tagName === "SELECT" || el.tagName === "TEXTAREA") return true;
  if (typeof el.click === "function") el.click();
  if (!$("player-stage").classList.contains("hud-hidden")) showPlayerHud();
  return true;
}

function preplayOpen() {
  const player = $("player");
  const setup = $("player-setup");
  const stage = $("player-stage");
  return !!(player && !player.classList.contains("hidden") && setup && !setup.classList.contains("hidden") && stage && stage.classList.contains("hidden"));
}

function focusPreplayPlay(force) {
  const setup = $("player-setup");
  const play = $("player-play");
  if (!setup || setup.classList.contains("hidden") || !play) return;
  const active = document.activeElement;
  if (!force && active && setup.contains(active) && active !== document.body && active !== document.documentElement) return;
  try { play.focus(); } catch (_) {}
}

function onPreplayKeydown(ev) {
  if (!preplayOpen()) return false;
  const code = ev.keyCode || ev.which;
  const tag = (ev.target && ev.target.tagName) || "";
  const typing = tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA";
  if (playerBackKey(ev) && !(ev.key === "Backspace" && typing)) {
    ev.preventDefault();
    handlePlayerBack(ev);
    return true;
  }
  if (typing) return false;
  if (["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(ev.key)) {
    ev.preventDefault();
    ev.stopPropagation();
    enableTvMode();
    document.documentElement.classList.add("tv-nav");
    movePreplayFocus({ ArrowLeft: "left", ArrowRight: "right", ArrowUp: "up", ArrowDown: "down" }[ev.key]);
    return true;
  }
  const enter = ev.key === "Enter" || code === 13;
  const space = ev.key === " " || ev.key === "Spacebar" || code === 32;
  if (enter || space) {
    ev.preventDefault();
    if (ev.repeat) return true;
    if (enter && Date.now() < (state.preplayOpenedAt || 0) + 250) return true;
    const el = document.activeElement;
    if (el && $("player-setup").contains(el) && playerInteractiveFocus(el)) {
      if (el.id === "player-play" || el.id === "player-live-transcode") requestAppFullscreen();
      if (typeof el.click === "function") el.click();
      return true;
    }
    focusPreplayPlay(true);
    return true;
  }
  return false;
}

function bufferingStatusLabel() {
  if (state.preparingSubtitles) return "Preparando subtítulos…";
  if (playerUsesHls() && hlsStartupPending($("player-video"))) return "Cargando…";
  return state.playerRecovering ? "Reconectando…" : "Cargando…";
}

function setPlayerBuffering(on, label) {
  state.playerBuffering = !!on;
  const overlay = $("player-buffer");
  if (overlay) overlay.classList.toggle("hidden", !on);
  const text = $("player-buffer-label");
  const shown = on && state.preparingSubtitles ? "Preparando subtítulos…" : label;
  if (text && shown) text.textContent = shown;
}

function playerBufferedEnd(video) {
  if (!video || !video.buffered || !video.buffered.length) return 0;
  try {
    return video.buffered.end(video.buffered.length - 1);
  } catch (_) {
    return 0;
  }
}

function playerKnownDuration() {
  const probed = playerDuration();
  if (probed > 0) return probed;
  const video = $("player-video");
  const media = video && Number.isFinite(video.duration) ? video.duration : 0;
  return media > 0 ? (state.playerStart || 0) + media : 0;
}

function playerReachedRealEnd() {
  const duration = playerKnownDuration();
  if (!(duration > 0)) return false;
  return playerRealTime() >= duration - 3;
}

function notePlayerProgress() {
  const video = $("player-video");
  const now = video ? video.currentTime : 0;
  if (now > (state.playerLastTime || 0) + 0.05) {
    if (!state.playerSmoothSince) state.playerSmoothSince = Date.now();
    if (Date.now() - state.playerSmoothSince >= 3000) state.playerRetryCount = 0;
    noteHlsPlaybackStarted(video);
    if (!state.userPaused && !state.preparingSubtitles) setPlayerBuffering(false);
  } else if (now + 0.01 < (state.playerLastTime || 0)) {
    state.playerSmoothSince = Date.now();
  }
  state.playerLastTime = now;
  state.playerLastProgressAt = Date.now();
  state.playerLastBufferedEnd = playerBufferedEnd(video);
}

function resumePlayerIfBuffered() {
  if (!playerAggressiveRecovery()) return;
  const video = $("player-video");
  if (!video || !state.playerStarted || state.userPaused || state.playerFinished || state.playerStreamLoading) return;
  if (playerBufferedEnd(video) > video.currentTime + 0.3) {
    video.play().catch(() => {});
  }
}

function bindPlayerMediaSession() {
  if (!navigator.mediaSession || typeof navigator.mediaSession.setActionHandler !== "function") return;
  try {
    navigator.mediaSession.setActionHandler("play", () => {
      const video = $("player-video");
      if (!video || !state.playerStarted) return;
      if (webosPlayNeedsRemux(video)) {
        resumeWebOsRemux(state.webosLastValidTime, false);
        return;
      }
      state.userPaused = false;
      state.playerFinished = false;
      cancelPlayerRetry();
      video.play().catch(() => {});
    });
    navigator.mediaSession.setActionHandler("pause", () => {
      const video = $("player-video");
      if (!video || !state.playerStarted) return;
      state.userPaused = true;
      cancelPlayerRetry();
      setPlayerBuffering(false);
      video.pause();
    });
  } catch (_) {}
}

function cancelPlayerRetry() {
  clearTimeout(state.playerRetryTimer);
  state.playerRetryTimer = null;
  state.playerRecovering = false;
}

function startPlayerWatchdog() {
  if (state.playerWatchdog) return;
  state.playerLastProgressAt = Date.now();
  state.playerWatchdog = setInterval(playerWatchdogTick, 1000);
}

function stopPlayerWatchdog() {
  if (state.playerWatchdog) {
    clearInterval(state.playerWatchdog);
    state.playerWatchdog = null;
  }
  cancelPlayerRetry();
}

function playerWatchdogTick() {
  const video = $("player-video");
  if (!video || !state.playerStarted || state.userPaused || state.playerFinished) return;
  if ($("player") && $("player").classList.contains("hidden")) return;
  noteHlsPlaybackStarted(video);
  if (state.preparingSubtitles) {
    setPlayerBuffering(true, "Preparando subtítulos…");
    state.playerLastProgressAt = Date.now();
    return;
  }
  if (!playerAggressiveRecovery()) {
    if (state.playerStreamLoading || (playerUsesHls() && hlsStartupPending(video))) {
      setPlayerBuffering(true, bufferingStatusLabel());
    }
    return;
  }
  if (state.playerStreamLoading) {
    setPlayerBuffering(true, bufferingStatusLabel());
    const waited = Date.now() - (state.playerLoadStartedAt || Date.now());
    if (playerUsesHls()) {
      if (video.networkState === HTMLMediaElement.NETWORK_LOADING || waited < 35000) return;
      state.playerStreamLoading = false;
      schedulePlayerReconnect("hls-startup");
      return;
    }
    // El disco USB puede tardar en entregar el primer fragmento. El backend
    // espera hasta 90 s; el reproductor no debe cortar esa espera.
    if (waited > 95000) {
      state.playerStreamLoading = false;
      state.playerRecovering = false;
      schedulePlayerReconnect("load-timeout");
    }
    return;
  }
  if (playerUsesHls() && hlsStartupPending(video)) {
    setPlayerBuffering(true, "Cargando…");
    const waited = Date.now() - (state.playerLoadStartedAt || Date.now());
    if (video.networkState === HTMLMediaElement.NETWORK_LOADING || waited < 35000) return;
    schedulePlayerReconnect("hls-startup");
    return;
  }
  if (state.playerRecovering) {
    setPlayerBuffering(true, "Reconectando…");
    return;
  }
  const advanced = video.currentTime > (state.playerLastTime || 0) + 0.05;
  if (advanced && !video.paused) {
    notePlayerProgress();
    return;
  }
  const frozenFor = Date.now() - (state.playerLastProgressAt || Date.now());
  const buffered = playerBufferedEnd(video);
  const bufferAdvanced = buffered > (state.playerLastBufferedEnd || 0) + 0.05;
  if (bufferAdvanced) state.playerLastBufferedEnd = buffered;
  if (frozenFor >= 2000) setPlayerBuffering(true, "Cargando…");
  if (frozenFor >= 2000 && buffered > video.currentTime + 0.3) {
    video.play().catch(() => {});
  }
  if (video.paused && !state.userPaused) {
    const before = video.currentTime;
    video.play().then(() => {
      if (!state.userPaused && video.paused) schedulePlayerReconnect("pause");
      else if (!state.userPaused && video.currentTime <= before + 0.01 && frozenFor >= 2000) resumePlayerIfBuffered();
    }).catch(() => schedulePlayerReconnect("pause"));
  }
  if (frozenFor >= 6500 && !bufferAdvanced) schedulePlayerReconnect("freeze");
}

function schedulePlayerReconnect(reason) {
  if (!playerAggressiveRecovery()) return;
  if (state.preparingSubtitles) return;
  if (state.userPaused || state.playerFinished || !state.playerStarted) return;
  const video = $("player-video");
  if (playerUsesHls() && video && reason !== "error" && hlsStartupPending(video)) {
    if (video.networkState === HTMLMediaElement.NETWORK_LOADING) return;
    if (Date.now() - (state.playerLoadStartedAt || Date.now()) < 35000) return;
  }
  if (state.playerRetryTimer || state.playerRecovering) return;
  if (state.playerRetryCount >= 8) {
    setPlayerBuffering(true, "Cargando…");
    return;
  }
  const delays = [1000, 2000, 4000, 6000, 6000, 8000, 8000, 8000];
  const delay = delays[Math.min(state.playerRetryCount, delays.length - 1)];
  state.playerRecovering = true;
  setPlayerBuffering(true, "Reconectando…");
  state.playerRetryTimer = setTimeout(() => {
    state.playerRetryTimer = null;
    if (state.userPaused || state.playerFinished || !state.playerStarted) {
      state.playerRecovering = false;
      return;
    }
    const resumeAt = Math.max(0, playerRealTime());
    state.playerRetryCount += 1;
    state.playerStart = resumeAt;
    loadPlayerStream(resumeAt);
  }, delay);
  state.playerReconnectReason = reason;
}

function visibleFocusable(el) {
  if (!el || el.disabled) return false;
  const rect = el.getBoundingClientRect();
  const style = getComputedStyle(el);
  return rect.width > 0 && rect.height > 0 && style.visibility !== "hidden" && !el.closest(".hidden");
}

function preplayRows() {
  const rows = [];
  const head = [$("player-close"), $("player-cast")].filter(visibleFocusable);
  if (head.length) rows.push(head);
  const audio = [...document.querySelectorAll("#player-preplay-audio .choice")].filter(visibleFocusable);
  if (audio.length) rows.push(audio);
  const subs = [...document.querySelectorAll("#player-preplay-subs .choice")].filter(visibleFocusable);
  if (subs.length) rows.push(subs);
  const actions = [$("player-play"), $("player-problems")].filter(visibleFocusable);
  if (actions.length) rows.push(actions);
  const box = $("player-problem-box");
  if (box && !box.classList.contains("hidden")) {
    const extra = [$("player-live-transcode"), $("player-pretranscode"), $("player-pretranscode-cancel")].filter(visibleFocusable);
    if (extra.length) rows.push(extra);
  }
  if (visibleFocusable($("player-ficha-toggle"))) rows.push([$("player-ficha-toggle")]);
  return rows;
}

function movePreplayFocus(dir) {
  const rows = preplayRows();
  if (!rows.length) return;
  const active = document.activeElement;
  let rowIndex = rows.findIndex((row) => row.includes(active));
  let colIndex = rowIndex >= 0 ? rows[rowIndex].indexOf(active) : 0;
  if (rowIndex < 0) {
    const playRow = rows.findIndex((row) => row.includes($("player-play")));
    focusHudNode(rows[playRow >= 0 ? playRow : 0][0]);
    return;
  }
  if (dir === "left" || dir === "right") {
    const next = dir === "left" ? colIndex - 1 : colIndex + 1;
    if (rows[rowIndex][next]) focusHudNode(rows[rowIndex][next]);
    return;
  }
  const targetRow = dir === "up" ? rowIndex - 1 : rowIndex + 1;
  if (!rows[targetRow]) return;
  const nextCol = Math.min(colIndex, rows[targetRow].length - 1);
  focusHudNode(rows[targetRow][nextCol]);
}

function pushPlayerPanelHistory() {
  if (!playerIsOpen()) return;
  if (!state.historyReady) ensureHistorySentinel();
  if (history.state && history.state.kitsuPanel) return;
  history.pushState({
    kitsu: true,
    kitsuPlayer: true,
    kitsuPanel: true,
    player: true,
    tab: state.tab,
    path: state.nasPath || "",
  }, "");
}

function clearPlayerPanelHistory() {
  if (history.state && history.state.kitsuPanel) {
    history.replaceState({
      kitsu: true,
      kitsuPlayer: true,
      player: true,
      tab: state.tab,
      path: state.nasPath || "",
    }, "");
  }
}

function syncPlayerEscapeLock() {
  try {
    if (playerIsFullscreen()) navigator.keyboard?.lock?.(["Escape"]);
    else navigator.keyboard?.unlock?.();
  } catch (_) {}
}

function restorePlayerPanelFocus() {
  showPlayerHud(true);
  const id = state.playerPanelReturn || "player-toggle";
  const btn = $(id) || $("player-toggle");
  if (btn && visibleFocusable(btn)) focusHudNode(btn);
  else if ($("player-toggle")) focusHudNode($("player-toggle"));
}

function hudFocusables(root) {
  if (!root) return [];
  return [...root.querySelectorAll("button")].filter((el) => {
    const rect = el.getBoundingClientRect();
    const style = getComputedStyle(el);
    return rect.width > 0 && rect.height > 0 && style.visibility !== "hidden" && !el.disabled && !el.closest(".hidden");
  });
}

function focusHudNode(el) {
  if (!el) return;
  document.querySelectorAll(".tv-focus").forEach((node) => node.classList.remove("tv-focus"));
  el.classList.add("tv-focus");
  try { el.focus(); } catch (_) {}
}

function hudBottomFocusables() {
  const bottom = document.querySelector(".player-osc");
  if (!bottom) return [];
  return [...bottom.querySelectorAll("button, input")].filter((el) => {
    const rect = el.getBoundingClientRect();
    const style = getComputedStyle(el);
    return rect.width > 0 && rect.height > 0 && style.visibility !== "hidden" && !el.disabled && !el.closest(".hidden");
  });
}

function movePlayerHudFocus(dir) {
  const active = document.activeElement;
  const seek = $("player-seek-bar");
  const top = document.querySelector(".player-hud-top");
  const topButtons = hudFocusables(top);
  const bottomButtons = hudBottomFocusables();
  const inTop = !!(top && active && top.contains(active));
  const inBottom = !!(active && bottomButtons.includes(active));
  if (dir === "left" || dir === "right") {
    const row = inTop ? topButtons : bottomButtons;
    const index = row.indexOf(active);
    if (index < 0) {
      focusHudNode(row[0] || $("player-toggle"));
      return;
    }
    const next = dir === "left" ? row[index - 1] : row[index + 1];
    if (next) focusHudNode(next);
    return;
  }
  if (dir === "up") {
    if (inBottom && seek) {
      focusHudNode(seek);
      return;
    }
    if (active === seek && topButtons[0]) focusHudNode(topButtons[0]);
    return;
  }
  if (dir === "down") {
    if (inTop && seek) {
      focusHudNode(seek);
      return;
    }
    if (active === seek || inTop || !inBottom) {
      const fallback = bottomButtons.find((btn) => btn.id === "player-toggle") || bottomButtons[0];
      focusHudNode(fallback);
    }
  }
}

function onPlayerKeydown(ev) {
  if (preplayOpen()) return false;
  if ($("player-stage").classList.contains("hidden")) return false;
  const code = ev.keyCode || ev.which;
  const seekBar = $("player-seek-bar");
  const seekFocused = document.activeElement === seekBar;
  if ((ev.key === "ArrowLeft" || ev.key === "ArrowRight") && seekFocused) {
    ev.preventDefault();
    queueSkipPlayer(ev.key === "ArrowLeft" ? -10 : 10);
    revealPlayerHud();
    return true;
  }
  if ((ev.key === "ArrowUp" || ev.key === "ArrowDown") && seekFocused) {
    ev.preventDefault();
    movePlayerHudFocus(ev.key === "ArrowUp" ? "up" : "down");
    revealPlayerHud();
    return true;
  }
  const tag = (ev.target && ev.target.tagName) || "";
  const active = document.activeElement;
  if (active && active.id === "player-volume" && (ev.key === "ArrowLeft" || ev.key === "ArrowRight" || ev.key === "ArrowUp" || ev.key === "ArrowDown")) {
    ev.preventDefault();
    movePlayerHudFocus({ ArrowLeft: "left", ArrowRight: "right", ArrowUp: "up", ArrowDown: "down" }[ev.key]);
    revealPlayerHud();
    return true;
  }
  if (tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA") {
    if (ev.key === "Escape") {
      ev.target.blur();
      $("player-goto-box").classList.add("hidden");
    }
    return false;
  }
  const hudHidden = !playerHudVisible();
  const enter = ev.key === "Enter" || code === 13;
  const space = ev.key === " " || ev.key === "Spacebar" || code === 32;
  if ((enter || space) && hudHidden) {
    ev.preventDefault();
    revealPlayerHud();
    focusHudNode($("player-toggle"));
    return true;
  }
  if (enter || space || ev.key === "k" || ev.key === "K") {
    if ((enter || space) && playerHudVisible() && playerInteractiveFocus(document.activeElement)) {
      activateFocusedPlayerControl(ev);
      return true;
    }
    ev.preventDefault();
    togglePlayerPlayback();
    showPlayerHud();
    return true;
  }
  if (code === 415) {
    ev.preventDefault();
    const video = $("player-video");
    if (webosPlayNeedsRemux(video)) resumeWebOsRemux(state.webosLastValidTime, false);
    else if (video) video.play().catch(() => {});
    return true;
  }
  if (code === 19) { ev.preventDefault(); $("player-video").pause(); return true; }
  if (code === 413) { ev.preventDefault(); closePlayer(); return true; }
  if (code === 412) { ev.preventDefault(); queueSkipPlayer(-10); return true; }
  if (code === 417) { ev.preventDefault(); queueSkipPlayer(10); return true; }
  if (ev.key === "ArrowLeft" || ev.key === "ArrowRight") {
    ev.preventDefault();
    if (hudHidden) {
      queueSkipPlayer(ev.key === "ArrowLeft" ? -10 : 10);
    } else if (playerPanelOpen()) {
      moveSpatialFocus(ev.key === "ArrowLeft" ? "left" : "right");
      revealPlayerHud();
    } else {
      movePlayerHudFocus(ev.key === "ArrowLeft" ? "left" : "right");
      revealPlayerHud();
    }
    return true;
  }
  if ((ev.key === "ArrowUp" || ev.key === "ArrowDown") && hudHidden) {
    ev.preventDefault();
    revealPlayerHud();
    focusHudNode($("player-toggle"));
    return true;
  }
  if (ev.key === "ArrowUp" || ev.key === "ArrowDown") {
    ev.preventDefault();
    if (playerPanelOpen()) moveSpatialFocus(ev.key === "ArrowUp" ? "up" : "down");
    else movePlayerHudFocus(ev.key === "ArrowUp" ? "up" : "down");
    revealPlayerHud();
    return true;
  }
  if (ev.key === "f" || ev.key === "F") {
    ev.preventDefault();
    togglePlayerFullscreen();
    return true;
  }
  if (ev.key === "m" || ev.key === "M") {
    ev.preventDefault();
    togglePlayerMute();
    return true;
  }
  if (playerBackKey(ev)) {
    ev.preventDefault();
    handlePlayerBack(ev);
    return true;
  }
  return false;
}

function openExtract(path, name) {
  $("extract-name").textContent = name;
  $("extract-form").dataset.path = path;
  $("extract-form").dataset.batch = "";
  $("extract-dest").value = defaultExtractDest();
  $("extract-pass").value = "";
  $("extract-save").checked = false;
  $("extract-delete").checked = false;
  syncExtractSubfolderToggle();
  $("extract-modal").classList.remove("hidden");
  pushAppHistory({ screen: "descomprimir" });
}

function closeExtract() {
  $("extract-modal").classList.add("hidden");
}

function openExtractBatch(archives) {
  if (!archives.length) {
    toast("No hay archivos comprimidos seleccionados");
    return;
  }
  $("extract-name").textContent = archives.map((e) => e.name).join(", ");
  $("extract-form").dataset.path = "";
  $("extract-form").dataset.batch = archives.map((e) => e.path).join("\n");
  $("extract-dest").value = defaultExtractDest();
  $("extract-pass").value = "";
  $("extract-save").checked = false;
  $("extract-delete").checked = false;
  syncExtractSubfolderToggle();
  $("extract-modal").classList.remove("hidden");
}

async function submitExtract(ev) {
  ev.preventDefault();
  const batch = ($("extract-form").dataset.batch || "").split("\n").filter(Boolean);
  const paths = batch.length ? batch : [$("extract-form").dataset.path];
  try {
    await api("/api/v1/nas/extract", {
      method: "POST",
      json: {
        path: paths[0],
        paths,
        dest_dir: $("extract-dest").value.trim(),
        password: $("extract-pass").value,
        save_password: $("extract-save").checked,
        save_password_label: $("extract-name").textContent,
        delete_after: $("extract-delete").checked,
        create_subfolder: $("extract-subfolder").checked,
      },
    });
    closeExtract();
    showExtractBanner(paths.length);
    refreshExtractJobs();
  } catch (err) {
    toast(err.message);
  }
}

async function submitMove(ev) {
  ev.preventDefault();
  const dest = $("move-dest").value.trim().replace(/^\/+|\/+$/g, "");
  try {
    const job = await api("/api/v1/nas/move", {
      method: "POST",
      json: { sources: [...state.nasSelected], dest_dir: dest, conflict: "rename" },
    });
    $("move-modal").classList.add("hidden");
    toast("Movimiento en marcha");
    watchFsJob(job.job_id, "Moviendo");
    refreshFsJobs(true);
  } catch (err) {
    toast(err.message);
  }
}

async function deleteSelected() {
  if (!state.nasSelected.size) return;
  if (!(await askConfirm("Eliminar", `¿Eliminar ${state.nasSelected.size} elemento(s)?`, [...state.nasSelected]))) return;
  try {
    for (const path of [...state.nasSelected]) {
      await api(`/api/v1/nas/entry?path=${encodeURIComponent(path)}`, { method: "DELETE" });
    }
    openNas(state.nasPath);
  } catch (err) {
    toast(err.message);
  }
}

function nasRoot() {
  return ((state.settings && state.settings.nas_root) || "").replace(/\/+$/, "");
}

async function openPicker(targetId, absolute) {
  state.pickerTarget = targetId;
  state.pickerAbsolute = !!absolute;
  $("picker-inline").innerHTML = "";
  $("picker-modal").classList.remove("hidden");
  pushAppHistory({ screen: "destino" });
  await openPickerPath(null);
}

function closePicker() {
  $("picker-modal").classList.add("hidden");
}

async function openPickerPath(path) {
  state.pickerPath = path;
  const crumbs = $("picker-crumbs");
  const parts = path === null ? [] : String(path).split("/").filter(Boolean);
  crumbs.innerHTML = `<button type="button" data-pick-root="1">Unidades</button>` + parts.map((p, i) => {
    const next = parts.slice(0, i + 1).join("/");
    return ` / <button type="button" data-pick="${esc(next)}">${esc(p)}</button>`;
  }).join("");
  crumbs.querySelector("[data-pick-root]").onclick = () => openPickerPath(null);
  crumbs.querySelectorAll("[data-pick]").forEach((btn) => btn.onclick = () => openPickerPath(btn.dataset.pick));
  const list = $("picker-list");
  try {
    if (path === null) {
      const drives = (await api("/api/v1/nas/drives")).drives || [];
      list.innerHTML = drives.map((d) => `
        <button class="card" type="button" data-pick-dir="${esc(d.path)}" data-pick-empty="${d.path ? 0 : 1}" style="text-align:left">
          <strong>${esc(d.name)}</strong>
          <div class="muted">${fmtBytes(d.free_bytes)} libres de ${fmtBytes(d.total_bytes)}</div>
        </button>`).join("") || `<div class="muted">No hay unidades.</div>`;
      list.querySelectorAll("[data-pick-dir]").forEach((btn) => {
        btn.onclick = () => openPickerPath(btn.dataset.pickEmpty === "1" ? "" : btn.dataset.pickDir);
      });
      return;
    }
    const listing = await api(`/api/v1/nas/list?path=${encodeURIComponent(path)}`);
    const folders = (listing.entries || []).filter((e) => e.is_dir);
    list.innerHTML = folders.map((e) => `
      <button class="item" type="button" data-pick-dir="${esc(e.path)}" style="text-align:left; width:100%">
        <strong>📁 ${esc(e.name)}</strong>
      </button>`).join("") || `<div class="muted">No hay subcarpetas.</div>`;
    list.querySelectorAll("[data-pick-dir]").forEach((btn) => btn.onclick = () => openPickerPath(btn.dataset.pickDir));
  } catch (err) {
    list.innerHTML = `<div class="error">${esc(err.message)}</div>`;
  }
}

function usePickerFolder() {
  if (!state.pickerTarget) return;
  if (state.pickerPath === null) {
    toast("Entra a una unidad o carpeta");
    return;
  }
  const rel = state.pickerPath || "";
  $(state.pickerTarget).value = state.pickerAbsolute ? [nasRoot(), rel].filter(Boolean).join("/") : rel;
  closePicker();
}

function pickerMkdir() {
  if (state.pickerPath === null) {
    toast("Entra a una unidad para crear una carpeta");
    return;
  }
  $("picker-inline").innerHTML = `<form class="row" id="picker-mkdir-form">
    <input class="field" id="picker-mkdir-name" placeholder="Nombre de la carpeta" required>
    <button class="btn small" type="submit">Crear</button>
  </form>`;
  $("picker-mkdir-form").onsubmit = async (ev) => {
    ev.preventDefault();
    const name = $("picker-mkdir-name").value.trim();
    if (!name) return;
    const path = [state.pickerPath, name].filter(Boolean).join("/");
    try {
      await api("/api/v1/nas/mkdir", { method: "POST", json: { path } });
      $("picker-inline").innerHTML = "";
      openPickerPath(path);
    } catch (err) {
      toast(err.message);
    }
  };
}

async function openCast(path, name) {
  if (!path) return;
  state.castPath = path;
  state.castName = name;
  state.castPick = "";
  state.castScanned = false;
  state.castDevices = [];
  $("cast-name").textContent = name;
  const fsEl = document.fullscreenElement || document.webkitFullscreenElement;
  const modal = $("cast-modal");
  if (fsEl && modal && !fsEl.contains(modal)) {
    await exitPlayerFullscreen();
  }
  modal.classList.remove("hidden");
  if ($("cast-step-type")) $("cast-step-type").classList.remove("hidden");
  if ($("cast-step-scan")) $("cast-step-scan").classList.add("hidden");
  if ($("cast-manual-box")) $("cast-manual-box").classList.add("hidden");
  if ($("cast-devices")) $("cast-devices").innerHTML = "";
  if (playerIsOpen()) {
    state.playerPanelReturn = $("player-stage") && !$("player-stage").classList.contains("hidden")
      ? "player-cast-stage"
      : "player-cast";
    pushPlayerPanelHistory();
  } else {
    pushAppHistory({ screen: "emitir" });
  }
  refreshCastStatus(true);
}

function pickCastType(kind) {
  state.castPick = kind;
  $("cast-type").value = kind;
  if ($("cast-step-type")) $("cast-step-type").classList.add("hidden");
  if ($("cast-step-scan")) $("cast-step-scan").classList.remove("hidden");
  if ($("cast-devices")) $("cast-devices").innerHTML = `<div class="muted">Pulsa Buscar dispositivos para encontrar ${kind === "chromecast" ? "Chromecast" : "televisores DLNA"}.</div>`;
}

function closeCast() {
  $("cast-modal").classList.add("hidden");
  if (playerIsOpen() && !playerPanelOpen()) clearPlayerPanelHistory();
}

function renderCastDevices() {
  const box = $("cast-devices");
  const devices = state.castDevices || [];
  const filtered = devices.filter((d) => !state.castPick || d.device_type === state.castPick);
  box.innerHTML = filtered.map((d) => {
    const i = devices.indexOf(d);
    return `
    <div class="item">
      <div>
        <strong>${esc(d.name)}</strong>
        <div class="muted">${d.device_type === "chromecast" ? "Chromecast" : "DLNA"} · ${esc(d.host)}${d.model ? " · " + esc(d.model) : ""}</div>
      </div>
      <button class="btn small" data-cast-i="${i}">Emitir</button>
    </div>`;
  }).join("") || `<div class="muted">${state.castScanned ? "No se encontró ningún dispositivo." : "Pulsa Buscar dispositivos."}</div>`;
  if ($("cast-manual-box")) $("cast-manual-box").classList.toggle("hidden", !(state.castScanned && !filtered.length));
  box.querySelectorAll("[data-cast-i]").forEach((btn) => {
    btn.onclick = () => playCastDevice(devices[Number(btn.dataset.castI)]);
  });
}

async function scanCastDevices() {
  $("cast-devices").innerHTML = `<div class="muted">Buscando televisores y Chromecast…</div>`;
  try {
    state.castDevices = (await api("/api/v1/cast/devices")).devices || [];
    state.castScanned = true;
    renderCastDevices();
  } catch (err) {
    toast(err.message);
    renderCastDevices();
  }
}

async function playCastDevice(device) {
  try {
    state.castStatus = await api("/api/v1/cast/play", {
      method: "POST",
      json: {
        path: state.castPath,
        device_type: device.device_type,
        device_id: device.id,
        device_name: device.name,
        control_url: device.control_url,
        rendering_url: device.rendering_url,
        host: device.host,
        port: device.port,
        title: state.castName,
      },
    });
    renderCastRemote();
  } catch (err) {
    toast(err.message);
  }
}

async function playCastManual() {
  const host = $("cast-host").value.trim();
  if (!host) {
    toast("Escribe la IP del televisor o Chromecast");
    return;
  }
  const device_type = $("cast-type").value;
  await playCastDevice({
    device_type,
    host,
    port: device_type === "chromecast" ? 8009 : 1400,
    name: host,
  });
}

async function castControl(action, extra = {}) {
  try {
    state.castStatus = await api("/api/v1/cast/control", {
      method: "POST",
      json: Object.assign({ action }, extra),
    });
    renderCastRemote();
  } catch (err) {
    toast(err.message);
  }
}

async function refreshCastStatus(silent) {
  try {
    state.castStatus = await api("/api/v1/cast/status");
    renderCastRemote();
  } catch (err) {
    if (!silent) toast(err.message);
  }
}

function renderCastRemote() {
  const status = state.castStatus || {};
  const remote = $("cast-remote");
  if (!status.active && status.state !== "paused") {
    remote.classList.add("hidden");
    return;
  }
  remote.classList.remove("hidden");
  const pos = status.position != null ? Math.round(status.position) : "—";
  const dur = status.duration != null ? Math.round(status.duration) : "—";
  $("cast-status-line").textContent = `${status.device_name || status.device_type || "Dispositivo"} · ${status.state || ""} · ${pos}s / ${dur}s`;
  if (status.duration) {
    $("cast-seek").max = 100;
    $("cast-seek").value = Math.round(((status.position || 0) / status.duration) * 100);
  }
  if (status.volume != null) $("cast-volume").value = status.volume;
}

function closePlayer() {
  const resumeAt = state.playerStarted ? playerRealTime() : (state.playerLastPosition || 0);
  state.playerClosingPlayback = true;
  if (state.playerStarted || resumeAt > 1) savePlaybackProgress(true, resumeAt);
  sendPresenceHeartbeat();
  if ($("player-resume-hint")) $("player-resume-hint").classList.add("hidden");
  clearTimeout(state.pretranscodeTimer);
  state.pretranscodeId = "";
  stopHlsSession();
  const video = $("player-video");
  state.userPaused = true;
  state.playerFinished = true;
  stopPlayerWatchdog();
  if (video) {
    video.pause();
    video.removeAttribute("src");
    video.load();
  }
  exitPlayerFullscreen();
  closePlayerTracksPanel();
  clearTimeout(state.playerHudTimer);
  clearTimeout(state.playerTapTimer);
  $("player-subs-overlay").innerHTML = "";
  state.playerSubHtml = "";
  state.playerCues = [];
  state.playerSubPrefetch = null;
  state.playerStarting = false;
  state.preparingSubtitles = false;
  state.playerHlsPlaybackStarted = false;
  state.playerSubGen = (state.playerSubGen || 0) + 1;
  stopSubtitleTick();
  showSubtitleWait(false);
  showSubtitleLoadScreen(false);
  setPlayerBuffering(false);
  disableNativeSubtitleTracks();
  $("player-stage").classList.add("hidden");
  $("player-stage").classList.remove("hud-hidden");
  $("player-setup").classList.remove("hidden");
  $("player").classList.add("hidden");
  $("player").classList.remove("player-playing");
  $("player-body").innerHTML = "";
  state.playerStarted = false;
  state.playerBackAt = 0;
  if (!state.closingPlayer && history.state && (history.state.kitsuPlayer || history.state.player)) {
    state.closingPlayer = true;
    history.back();
    setTimeout(() => { state.closingPlayer = false; }, 800);
  }
  $("player-controls").classList.add("hidden");
  $("player-setup-seek").classList.add("hidden");
  stopPlayerTick();
  state.playerStarted = false;
  state.playerSeeking = false;
  state.playerStart = 0;
  state.playerClosingPlayback = false;
}

async function startPairFromGate() {
  $("pair-wait").classList.remove("hidden");
  $("pair-status").textContent = "Generando código…";
  try {
    const res = await fetch("/api/v1/auth/pair/start", { method: "POST" });
    const data = await res.json();
    if (!res.ok) throw new Error(data.error || "No se pudo crear el código");
    $("pair-code").textContent = data.code;
    $("pair-status").textContent = "Esperando aprobación desde el teléfono o el PC…";
    clearInterval(state.pairTimer);
    state.pairTimer = setInterval(() => pollPair(data.device_id), 2000);
    pollPair(data.device_id);
  } catch (err) {
    $("pair-status").textContent = err.message;
  }
}

async function pollPair(deviceId) {
  try {
    const res = await fetch(`/api/v1/auth/pair/poll?device_id=${encodeURIComponent(deviceId)}`);
    const data = await res.json();
    if (data.status === "approved" && data.token) {
      clearInterval(state.pairTimer);
      state.token = data.token;
      localStorage.setItem(TOKEN_KEY, state.token);
      $("gate-error").hidden = true;
      showApp();
      ensureHistorySentinel();
      await refreshAll();
      try { await startUserSession(); } catch (_) {}
      startPoll();
      return;
    }
    if (data.status === "expired") {
      clearInterval(state.pairTimer);
      $("pair-status").textContent = "El código caducó o fue rechazado. Genera otro.";
    }
  } catch (err) {
    $("pair-status").textContent = err.message;
  }
}

async function refreshPairs(silent) {
  if (!state.token) return;
  try {
    state.pendingPairs = (await api("/api/v1/auth/pair/pending")).pending || [];
    const alert = $("pair-alert");
    if (alert) {
      alert.classList.toggle("hidden", state.pendingPairs.length === 0);
      alert.textContent = state.pendingPairs.length === 1 ? "TV esperando" : `${state.pendingPairs.length} dispositivos esperando`;
    }
    if (state.tab === "ajustes") renderPairPending();
  } catch (err) {
    if (!silent) toast(err.message);
  }
}

function renderPairPending() {
  const box = $("pair-pending");
  if (!box) return;
  const pending = state.pendingPairs || [];
  box.innerHTML = pending.map((item) => `
    <div class="item">
      <div>
        <strong class="pair-code" style="font-size:1.4rem">${esc(item.code)}</strong>
        <div class="muted">${esc(item.device_label)} · ${esc(item.client_ip)} · ${item.expires_in}s</div>
      </div>
      <div class="row">
        <button class="btn small" data-pair-ok="${esc(item.code)}">Aprobar</button>
        <button class="btn small danger" data-pair-no="${esc(item.code)}">Rechazar</button>
      </div>
    </div>`).join("") || `<div class="muted">No hay dispositivos esperando.</div>`;
  box.querySelectorAll("[data-pair-ok]").forEach((btn) => {
    btn.onclick = () => decidePair(btn.dataset.pairOk, true);
  });
  box.querySelectorAll("[data-pair-no]").forEach((btn) => {
    btn.onclick = () => decidePair(btn.dataset.pairNo, false);
  });
}

async function decidePair(code, approve) {
  try {
    await api(approve ? "/api/v1/auth/pair/approve" : "/api/v1/auth/pair/reject", {
      method: "POST",
      json: { code },
    });
    toast(approve ? "Dispositivo aprobado" : "Solicitud rechazada");
    await refreshPairs();
  } catch (err) {
    toast(err.message);
  }
}

function providerItem(source) {
  const p = state.providers || {};
  return source === "openlist" ? p.openlist : source === "google_drive" ? p.google_drive : p.kumoyami;
}

function providerAccounts(source) {
  const item = providerItem(source);
  if (item && Array.isArray(item.accounts) && item.accounts.length) return item.accounts;
  if (item && item.connected) {
    return [{
      id: (item.profile && item.profile.id) || source,
      label: item.user || item.base_url || providerTitle(source),
      user: item.user || "",
      connected: true,
      active: true,
    }];
  }
  return [];
}

function sourceStatus(source) {
  const item = providerItem(source);
  if (!item) return "Sin datos";
  const accounts = providerAccounts(source);
  if (accounts.length > 1) return `${accounts.length} cuentas`;
  if (item.connected) return `Conectado${item.user ? " como " + item.user : ""}`;
  return "Sin conexión";
}

function providerTitle(source) {
  if (source === "google_drive") return "Google Drive";
  if (source === "kumoyami") return "KumoYami";
  return "OpenList";
}

function providerConnected(source) {
  const item = providerItem(source);
  return !!(item && item.connected) || providerAccounts(source).length > 0;
}

function refreshProviderUi() {
  if (state.tab === "drives") renderDrives();
  else if (state.tab === "ajustes") renderSettings();
}

function renderDrives() {
  const root = $("tab-drives");
  const cloudBrowse = state.cloudLevel === "browse";
  if ($("cloud-search-btn")) $("cloud-search-btn").classList.toggle("hidden", state.tab !== "drives" || !cloudBrowse);
  if ($("cloud-link-btn")) $("cloud-link-btn").classList.toggle("hidden", state.tab !== "drives" || !cloudBrowse);
  if ($("top-title") && state.tab === "drives") {
    $("top-title").textContent = state.cloudLevel === "providers" ? "Unidades remotas" : state.cloudLevel === "accounts" ? providerTitle(state.drives.source) : "Cloud";
  }
  if (state.cloudEdit) {
    root.innerHTML = cloudConfigHtml(state.cloudEdit);
    bindCloudConfig(state.cloudEdit);
    syncDriveSelectBar();
    return;
  }
  if (state.cloudLevel === "accounts") {
    renderCloudAccounts(root);
    syncDriveSelectBar();
    return;
  }
  if (state.cloudLevel === "browse") {
    renderCloudBrowse(root);
    return;
  }
  syncDriveSelectBar();
  root.innerHTML = `
    <h2>Unidades remotas</h2>
    <div class="grid-2">
      ${["google_drive", "openlist", "kumoyami"].map((source) => {
        const accounts = providerAccounts(source);
        return `<article class="card provider-card cloud-provider-card">
          <button type="button" class="drive-open" data-cloud-provider="${source}">
            <span class="material-symbols-rounded">${source === "google_drive" ? "add_to_drive" : source === "kumoyami" ? "cloud_sync" : "cloud"}</span>
            <strong>${providerTitle(source)}</strong>
            <div class="muted">${esc(sourceStatus(source))}</div>
          </button>
          ${accounts.length === 1 ? `<button type="button" class="icon-btn drive-menu-btn" data-cloud-provider-menu="${source}" aria-label="Acciones de ${providerTitle(source)}" title="Más"><span class="material-symbols-rounded">more_vert</span></button>` : ""}
        </article>`;
      }).join("")}
    </div>`;
  root.querySelectorAll("[data-cloud-provider]").forEach((btn) => {
    btn.onclick = () => openCloudProvider(btn.dataset.cloudProvider);
  });
  root.querySelectorAll("[data-cloud-provider-menu]").forEach((btn) => {
    btn.onclick = (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      const source = btn.dataset.cloudProviderMenu;
      const account = providerAccounts(source)[0];
      openCloudProviderMenu(source, account && account.id);
    };
  });
}

function openCloudProvider(source) {
  state.drives.source = source;
  const accounts = providerAccounts(source);
  if (!accounts.length) {
    startCloudEdit(source, "", true, "providers");
    return;
  }
  if (accounts.length === 1) {
    openCloudAccount(source, accounts[0].id);
    return;
  }
  state.cloudLevel = "accounts";
  renderDrives();
}

function cloudHomeLevel(source) {
  return providerAccounts(source).length > 1 ? "accounts" : "providers";
}

function rememberCloudPlace() {
  if (state.cloudLevel !== "browse" || !state.drives.source) return;
  state.cloudScroll = window.scrollY || 0;
  state.cloudPlace = {
    source: state.drives.source,
    accountId: state.cloudAccountId || "",
    path: state.drives.path,
    crumbs: (state.drives.crumbs || []).map((crumb) => ({ path: crumb.path, name: crumb.name })),
    mode: state.drives.mode || "files",
    scroll: state.cloudScroll,
  };
}

function restoreCloudPlace() {
  const place = state.cloudPlace;
  if (!place || !place.source) return;
  state.drives.source = place.source;
  state.cloudAccountId = place.accountId || "";
  state.drives.path = place.path;
  state.drives.crumbs = (place.crumbs || []).map((crumb) => ({ path: crumb.path, name: crumb.name }));
  state.drives.mode = place.mode || "files";
  state.cloudLevel = "browse";
  state.cloudScroll = place.scroll || 0;
  if (!(state.drives.folderEntries || []).length && place.path) {
    const crumb = (state.drives.crumbs || []).slice(-1)[0] || {};
    browseDrive(place.path, crumb.name || "", true);
  }
}

function restoreCloudScroll() {
  const y = state.cloudScroll || 0;
  requestAnimationFrame(() => window.scrollTo(0, y));
}

function leaveCloudBrowse(level) {
  state.cloudLevel = level;
  state.cloudPlace = null;
  state.cloudScroll = 0;
}

function startCloudEdit(source, accountId, adding, returnLevel) {
  state.drives.source = source;
  state.cloudEdit = source;
  state.cloudAccountId = accountId || "";
  state.cloudAdding = !!adding;
  state.cloudEditReturn = returnLevel || cloudHomeLevel(source);
  renderDrives();
}

function cloudTargetPayload() {
  if (state.cloudAdding) return { create_new: true };
  if (state.cloudAccountId) return { profile_id: state.cloudAccountId };
  return {};
}

function renderCloudAccounts(root) {
  const source = state.drives.source;
  const accounts = providerAccounts(source);
  root.innerHTML = `
    <div class="cloud-toolbar">
      <button type="button" class="icon-btn" id="cloud-back" aria-label="Volver"><span class="material-symbols-rounded">arrow_back</span></button>
      <h2 style="flex:1;margin:0">${providerTitle(source)}</h2>
      <button type="button" class="icon-btn" id="cloud-add" aria-label="Agregar cuenta" title="Agregar"><span class="material-symbols-rounded">add</span></button>
    </div>
    <div class="stack">
      ${accounts.map((account) => `<article class="card account-card">
        <button type="button" class="drive-open" data-cloud-account="${esc(account.id)}">
          <strong>${esc(account.label || account.user || account.name || providerTitle(source))}</strong>
          <div class="muted">${account.connected ? "Conectada" : "Guardada"}</div>
        </button>
        <button type="button" class="icon-btn drive-menu-btn" data-cloud-account-menu="${esc(account.id)}" aria-label="Acciones de ${esc(account.label || account.name || "cuenta")}" title="Más"><span class="material-symbols-rounded">more_vert</span></button>
      </article>`).join("") || `<div class="card muted">No hay cuentas conectadas. Pulsa + para agregar una.</div>`}
    </div>
  `;
  $("cloud-back").onclick = () => { leaveCloudBrowse("providers"); renderDrives(); };
  $("cloud-add").onclick = () => startCloudEdit(source, "", true, "accounts");
  root.querySelectorAll("[data-cloud-account]").forEach((btn) => {
    btn.onclick = () => openCloudAccount(source, btn.dataset.cloudAccount);
  });
  root.querySelectorAll("[data-cloud-account-menu]").forEach((btn) => {
    btn.onclick = (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      openCloudAccountMenu(source, btn.dataset.cloudAccountMenu);
    };
  });
}

function openCloudProviderMenu(source, accountId) {
  openActionScreen({
    title: providerTitle(source),
    primary: "Cerrar",
    body: `<div class="choice-list">
      <button type="button" class="choice" data-cloud-act="edit">Editar cuenta</button>
      <button type="button" class="choice" data-cloud-act="reconnect">Reconectar</button>
      <button type="button" class="choice" data-cloud-act="add">Agregar otra cuenta</button>
      <button type="button" class="choice" data-cloud-act="delete">Eliminar cuenta</button>
    </div>`,
  });
  bindCloudMenuActions(source, accountId, "providers");
}

function openCloudAccountMenu(source, accountId) {
  const account = providerAccounts(source).find((item) => item.id === accountId) || {};
  openActionScreen({
    title: account.label || account.name || providerTitle(source),
    primary: "Cerrar",
    body: `<div class="choice-list">
      <button type="button" class="choice" data-cloud-act="edit">Editar cuenta</button>
      <button type="button" class="choice" data-cloud-act="delete">Eliminar cuenta</button>
    </div>`,
  });
  bindCloudMenuActions(source, accountId, state.cloudLevel === "browse" ? "browse" : "accounts");
}

function bindCloudMenuActions(source, accountId, returnLevel) {
  setTimeout(() => {
    document.querySelectorAll("[data-cloud-act]").forEach((btn) => {
      btn.onclick = async () => {
        const act = btn.dataset.cloudAct;
        closeActionScreen(false);
        if (act === "edit") startCloudEdit(source, accountId, false, returnLevel);
        else if (act === "add") startCloudEdit(source, "", true, returnLevel);
        else if (act === "reconnect") await reconnectCloudAccount(source, accountId);
        else if (act === "delete") await deleteCloudAccount(source, accountId);
      };
    });
  }, 20);
}

async function reconnectCloudAccount(source, accountId) {
  try {
    if (accountId && accountId !== source) {
      await api(`/api/v1/providers/${source}/accounts/${encodeURIComponent(accountId)}/activate`, { method: "POST" });
    } else if (source === "google_drive") {
      await api("/api/v1/gdrive/test", { method: "POST", json: cloudTargetPayload() });
    } else if (source === "kumoyami") {
      await api("/api/v1/kumoyami/test", { method: "POST", json: cloudTargetPayload() });
    }
    toast("Cuenta reconectada");
    await refreshProviders();
    renderDrives();
  } catch (err) {
    toast(err.message);
  }
}

async function openCloudAccount(source, accountId) {
  state.cloudLevel = "browse";
  state.drives.source = source;
  state.cloudAccountId = accountId || state.cloudAccountId || "";
  state.drives.selected = new Set();
  const account = providerAccounts(source).find((item) => item.id === state.cloudAccountId);
  if (account && account.id && account.id !== source && !account.connected) {
    try {
      await api(`/api/v1/providers/${source}/accounts/${encodeURIComponent(account.id)}/activate`, { method: "POST" });
      await refreshProviders();
    } catch (err) {
      leaveCloudBrowse(cloudHomeLevel(source));
      toast(err.message);
      renderDrives();
      return;
    }
  }
  if (source === "google_drive") {
    state.drives.path = "roots";
    state.drives.crumbs = [{ path: "roots", name: "Google Drive" }];
    state.drives.folderEntries = [
      { name: "Mi unidad", path: "my_drive", is_dir: true, size: 0 },
      { name: "Compartidos conmigo", path: "shared_with_me", is_dir: true, size: 0 },
      { name: "Unidades compartidas", path: "shared_drives", is_dir: true, size: 0 },
    ];
    state.drives.entries = state.drives.folderEntries;
    state.drives.searchEntries = [];
    state.drives.query = "";
    state.drives.searchOpen = false;
    renderDrives();
    return;
  }
  await switchDrive(source);
}

async function deleteCloudAccount(source, accountId) {
  if (!(await askConfirm("Eliminar cuenta", "¿Desconectar esta cuenta?"))) return;
  try {
    if (accountId && accountId !== source) {
      await api(`/api/v1/providers/${source}/accounts/${encodeURIComponent(accountId)}`, { method: "DELETE" });
    } else if (source === "google_drive") await api("/api/v1/gdrive/disconnect", { method: "POST", json: {} });
    else if (source === "kumoyami") await api("/api/v1/kumoyami/disconnect", { method: "POST", json: {} });
    else await api("/api/v1/providers/openlist/connect", { method: "POST", json: { base_url: "", username: "", password: "" } });
    await refreshProviders();
    state.cloudAccountId = "";
    leaveCloudBrowse(providerAccounts(source).length > 1 ? "accounts" : "providers");
    renderDrives();
  } catch (err) {
    toast(err.message);
  }
}

function renderCloudBrowse(root) {
  const d = state.drives;
  const view = state.nasView === "grid" ? "grid" : "list";
  root.innerHTML = `
    <div class="cloud-toolbar">
      <button type="button" class="icon-btn" id="cloud-browse-back" aria-label="Volver"><span class="material-symbols-rounded">arrow_back</span></button>
      <div class="crumbs" id="drive-crumbs"></div>
      <button type="button" class="icon-btn" id="cloud-view" aria-label="Cambiar vista"><span class="material-symbols-rounded">${view === "grid" ? "view_list" : "grid_view"}</span></button>
      <button type="button" class="icon-btn drive-menu-btn" id="cloud-browse-menu" aria-label="Acciones de la cuenta" title="Más"><span class="material-symbols-rounded">more_vert</span></button>
    </div>
    <div class="error" id="drive-error">${esc(d.browseError || "")}</div>
    <input class="field ${d.searchOpen || d.query ? "" : "hidden"}" id="drive-search" placeholder="Buscar en esta carpeta y en la cuenta" value="${esc(d.query || "")}">
    <div id="drive-list" class="${view === "grid" ? "file-grid" : "file-table"}"></div>
    <input class="field hidden" id="drive-link" value="${esc(d.link || "")}">
  `;
  $("cloud-browse-back").onclick = () => {
    if ((d.crumbs || []).length > 1) {
      d.crumbs.pop();
      const crumb = d.crumbs[d.crumbs.length - 1];
      if (crumb.path === "roots") {
        openCloudAccount("google_drive", state.cloudAccountId);
        return;
      }
      browseDrive(crumb.path, crumb.name, true);
      return;
    }
    leaveCloudBrowse(cloudHomeLevel(d.source));
    renderDrives();
  };
  $("cloud-browse-menu").onclick = () => {
    const accountId = state.cloudAccountId || ((providerAccounts(d.source)[0] || {}).id);
    if (providerAccounts(d.source).length > 1) openCloudAccountMenu(d.source, accountId);
    else openCloudProviderMenu(d.source, accountId);
  };
  $("cloud-view").onclick = () => {
    state.nasView = state.nasView === "grid" ? "list" : "grid";
    localStorage.setItem("kitsu-view", state.nasView);
    renderDrives();
  };
  $("drive-crumbs").innerHTML = d.crumbs.map((c, i) => `<button data-crumb="${i}">${esc(c.name)}</button>`).join(" / ");
  $("drive-crumbs").querySelectorAll("[data-crumb]").forEach((btn) => {
    btn.onclick = () => {
      const crumb = d.crumbs[Number(btn.dataset.crumb)];
      d.crumbs = d.crumbs.slice(0, Number(btn.dataset.crumb) + 1);
      if (crumb.path === "roots") openCloudAccount("google_drive", state.cloudAccountId);
      else browseDrive(crumb.path, crumb.name, true);
    };
  });
  if ($("drive-search")) {
    $("drive-search").oninput = () => {
      d.query = $("drive-search").value;
      applyLocalCloudFilter();
      scheduleCloudSearch();
    };
  }
  d.entries = visibleCloudEntries();
  paintCloudList();
}

function foldCloudSearch(text) {
  return String(text || "").normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
}

function cloudNameMatches(name, query) {
  const needle = foldCloudSearch(query).trim();
  return !needle || foldCloudSearch(name).includes(needle);
}

function visibleCloudEntries() {
  const d = state.drives;
  const query = (d.query || "").trim();
  const folder = d.folderEntries || d.entries || [];
  if (!query) return folder;
  const local = folder.filter((entry) => cloudNameMatches(entry.name, query));
  const seen = new Set(local.map((entry) => entry.path));
  const remote = (d.searchEntries || []).filter((entry) => cloudNameMatches(entry.name, query) && !seen.has(entry.path));
  return local.concat(remote);
}

function applyLocalCloudFilter() {
  const d = state.drives;
  d.entries = visibleCloudEntries();
  paintCloudList();
}

function paintCloudList() {
  const d = state.drives;
  const list = $("drive-list");
  if (!list) return;
  const view = state.nasView === "grid" ? "grid" : "list";
  const query = (d.query || "").trim();
  const entries = d.entries || [];
  list.className = view === "grid" ? "file-grid" : "file-table";
  list.innerHTML = entries.map((e) => {
    const selected = d.selected.has(e.path);
    if (view === "grid") {
      return `<div class="file-card ${selected ? "selected" : ""}">
        <button type="button" class="linkish" data-enter="${esc(e.path)}" data-dir="${e.is_dir ? 1 : 0}" data-name="${esc(e.name)}">
          <span class="file-icon"><span class="material-symbols-rounded">${e.is_dir ? "folder" : "draft"}</span></span>
          <strong class="file-name">${esc(e.name)}</strong>
        </button>
        <label class="check"><input type="checkbox" data-sel="${esc(e.path)}" ${selected ? "checked" : ""}> Elegir</label>
      </div>`;
    }
    return `<div class="file-row cloud-file-row ${selected ? "selected" : ""}">
      <label class="check file-check"><input type="checkbox" data-sel="${esc(e.path)}" ${selected ? "checked" : ""}></label>
      <span class="file-icon" aria-hidden="true"><span class="material-symbols-rounded">${e.is_dir ? "folder" : (mediaKind(e.name) === "video" ? "movie" : "draft")}</span></span>
      <button type="button" class="linkish" data-enter="${esc(e.path)}" data-dir="${e.is_dir ? 1 : 0}" data-name="${esc(e.name)}">
        <strong class="file-name">${esc(e.name)}</strong>
        <div class="muted mobile-meta">${e.is_dir ? "Carpeta" : fmtBytes(e.size)}</div>
      </button>
      <span class="col-size muted">${e.is_dir ? "—" : fmtBytes(e.size)}</span>
      <span class="file-actions"><button type="button" class="icon-btn" data-dl="${esc(e.path)}" aria-label="Descargar"><span class="material-symbols-rounded">download</span></button></span>
    </div>`;
  }).join("") || `<div class="muted">${query ? "Sin coincidencias." : "Sin elementos."}</div>`;
  list.querySelectorAll("[data-sel]").forEach((box) => {
    box.onchange = () => {
      if (box.checked) d.selected.add(box.dataset.sel); else d.selected.delete(box.dataset.sel);
      const row = box.closest(".file-row, .file-card");
      if (row) row.classList.toggle("selected", box.checked);
      syncDriveSelectBar();
    };
  });
  list.querySelectorAll("[data-enter]").forEach((btn) => {
    btn.onclick = () => {
      if (btn.dataset.dir === "1") {
        d.query = "";
        d.searchEntries = [];
        d.searchOpen = false;
        d.crumbs.push({ path: btn.dataset.enter, name: btn.dataset.name });
        browseDrive(btn.dataset.enter, btn.dataset.name, true);
      } else {
        openCloudDownload([btn.dataset.enter]);
      }
    };
  });
  list.querySelectorAll("[data-dl]").forEach((btn) => {
    btn.onclick = () => downloadCloudItem(btn.dataset.dl);
  });
  syncDriveSelectBar();
}

function cloudConfigHtml(source) {
  const p = state.providers || {};
  if (source === "openlist") {
    return `<div class="cloud-toolbar"><button type="button" class="icon-btn" id="cloud-edit-back" aria-label="Volver"><span class="material-symbols-rounded">arrow_back</span></button><h2 style="margin:0">OpenList</h2></div>
      <section class="card">
        <div class="muted">${esc(sourceStatus("openlist"))}</div>
        <input class="field" id="ol-url" placeholder="URL" value="${esc((p.openlist && p.openlist.base_url) || "")}">
        <input class="field" id="ol-user" placeholder="Usuario">
        <input class="field" id="ol-pass" type="password" placeholder="Contraseña o token">
        <button class="btn" id="ol-connect">Conectar y guardar</button>
      </section>`;
  }
  if (source === "google_drive") {
    return `<div class="cloud-toolbar"><button type="button" class="icon-btn" id="cloud-edit-back" aria-label="Volver"><span class="material-symbols-rounded">arrow_back</span></button><h2 style="margin:0">Google Drive</h2></div>
      <section class="card" id="drive-settings">
        <div class="muted" id="gd-status">${esc(sourceStatus("google_drive"))}</div>
        <p class="muted">Importa el JSON de Google Cloud o una sesión exportada con refresh token.</p>
        <label class="btn ghost" for="gd-json-file">Importar archivo JSON</label>
        <input id="gd-json-file" type="file" accept=".json,application/json" hidden>
        <textarea class="field" id="gd-json" rows="5" placeholder="O pega aquí el contenido JSON"></textarea>
        <button class="btn" type="button" id="gd-import">Importar JSON pegado</button>
        <input class="field" id="gd-id" placeholder="Client ID" value="${esc((p.google_drive && p.google_drive.client_id) || "")}">
        <input class="field" id="gd-secret" type="password" placeholder="Client secret (no se muestra)">
        <input class="field" id="gd-folder" placeholder="Carpeta personalizada (ID o enlace de Drive)" value="${esc((p.google_drive && p.google_drive.folder) || "")}">
        <div class="row">
          <button class="btn" type="button" id="gd-oauth">Conectar con Google Drive</button>
          <button class="btn ghost" type="button" id="gd-test">Probar conexión</button>
          <button class="btn ghost" type="button" id="gd-disconnect">Desconectar / Borrar credenciales</button>
        </div>
        <div id="gd-oauth-box" class="hidden">
          <p class="muted">Abre el enlace de Google. Si el servidor es remoto, copia la URL completa o el código y pulsa Completar conexión.</p>
          <a id="gd-auth-link" class="btn ghost" href="#" target="_blank" rel="noopener">Abrir autorización de Google</a>
          <div class="muted" id="gd-redirect"></div>
          <input class="field" id="gd-code" placeholder="Pega la URL de redirección o el código">
          <button class="btn" type="button" id="gd-exchange">Completar conexión</button>
        </div>
      </section>`;
  }
  return `<div class="cloud-toolbar"><button type="button" class="icon-btn" id="cloud-edit-back" aria-label="Volver"><span class="material-symbols-rounded">arrow_back</span></button><h2 style="margin:0">KumoYami</h2></div>
    <section class="card" id="kumo-settings">
      <div class="muted" id="ku-status">${esc(sourceStatus("kumoyami"))}</div>
      <div class="row">
        <input class="field" id="ku-code" placeholder="Código del servidor" value="${esc((p.kumoyami && p.kumoyami.server_code) || "")}">
        <button class="btn ghost" type="button" id="ku-resolve">Resolver código</button>
      </div>
      <input class="field" id="ku-url" placeholder="https://nube.ejemplo.com" value="${esc((p.kumoyami && p.kumoyami.base_url) || "")}">
      <input class="field" id="ku-library" placeholder="https://app.ejemplo.com" value="${esc((p.kumoyami && p.kumoyami.library_url) || "")}">
      <input class="field" id="ku-user" placeholder="Usuario">
      <input class="field" id="ku-pass" type="password" placeholder="Contraseña">
      <input class="field" id="ku-token" type="password" placeholder="Token Bearer o clave manual">
      <div class="row">
        <button class="btn" type="button" id="ku-patreon">Conectar con Patreon (KumoYami)</button>
        <button class="btn ghost" type="button" id="ku-test">Probar conexión</button>
        <button class="btn ghost" type="button" id="ku-disconnect">Desconectar / Borrar credenciales</button>
      </div>
      <button class="btn ghost" type="button" id="ku-connect">Conectar y guardar</button>
      <div id="ku-patreon-box" class="hidden kumo-patreon-box">
        <div class="kumo-user-code" id="ku-user-code"></div>
        <a id="ku-auth-link" class="btn ghost" href="#" target="_blank" rel="noopener">Abrir aprobación de KumoYami</a>
        <div class="muted" id="ku-auth-url"></div>
        <input class="field" id="ku-redirect" placeholder="Pega la URL de redirección, el código o el token">
        <button class="btn" type="button" id="ku-exchange">Completar conexión</button>
      </div>
    </section>`;
}

function bindCloudConfig(source) {
  $("cloud-edit-back").onclick = () => {
    state.cloudEdit = "";
    state.cloudAdding = false;
    state.cloudLevel = state.cloudEditReturn || "providers";
    renderDrives();
  };
  if (source === "openlist") {
    $("ol-connect").onclick = () => connectProvider("openlist", {
      base_url: $("ol-url").value,
      username: $("ol-user").value,
      password: $("ol-pass").value,
      name: $("ol-user").value || "OpenList",
      ...cloudTargetPayload(),
    });
    return;
  }
  if (source === "google_drive") {
    $("gd-json-file").onchange = () => importDriveFile($("gd-json-file").files && $("gd-json-file").files[0]);
    $("gd-import").onclick = () => importDriveJson($("gd-json").value);
    $("gd-oauth").onclick = startDriveOauth;
    $("gd-exchange").onclick = finishDriveOauth;
    $("gd-test").onclick = testDrive;
    $("gd-disconnect").onclick = disconnectDrive;
    return;
  }
  $("ku-connect").onclick = () => connectProvider("kumoyami", {
    base_url: $("ku-url").value,
    library_url: $("ku-library").value,
    server_code: $("ku-code").value,
    username: $("ku-user").value,
    password: $("ku-pass").value,
    token: $("ku-token").value,
    name: $("ku-user").value || "KumoYami",
    ...cloudTargetPayload(),
  });
  $("ku-resolve").onclick = resolveKumoCode;
  $("ku-patreon").onclick = startKumoPatreon;
  $("ku-exchange").onclick = finishKumoPatreon;
  $("ku-test").onclick = testKumo;
  $("ku-disconnect").onclick = disconnectKumo;
  restoreKumoPatreonBox();
}

function openCloudSearch() {
  if (state.tab !== "drives" || state.cloudLevel !== "browse") return;
  state.drives.searchOpen = true;
  const field = $("drive-search");
  if (!field) {
    renderDrives();
    return;
  }
  field.classList.remove("hidden");
  field.focus();
}

function openCloudLinkPrompt() {
  openActionScreen({
    title: "Abrir enlace",
    primary: "Abrir",
    body: `<input class="field" id="cloud-link-field" placeholder="Pega un enlace compartido" value="${esc(state.drives.link || "")}">`,
  }).then((ok) => {
    if (!ok) return;
    const field = $("cloud-link-field");
    state.drives.link = field ? field.value.trim() : "";
    openDriveLink();
  });
}

function formatUptime(seconds) {
  const total = Math.max(0, Math.floor(Number(seconds) || 0));
  const days = Math.floor(total / 86400);
  const hours = Math.floor((total % 86400) / 3600);
  const mins = Math.floor((total % 3600) / 60);
  if (days > 0) return `${days} día${days === 1 ? "" : "s"}, ${hours} h ${mins} min`;
  if (hours > 0) return `${hours} h ${mins} min`;
  return `${mins} min`;
}

function tempLevel(celsius) {
  if (celsius == null || !Number.isFinite(Number(celsius))) return "";
  const value = Number(celsius);
  if (value >= 80) return "hot";
  if (value >= 65) return "warm";
  return "";
}

function tempLabel(celsius) {
  const level = tempLevel(celsius);
  if (celsius == null || !Number.isFinite(Number(celsius))) return "";
  if (level === "hot") return "alto";
  if (level === "warm") return "tibio";
  return "normal";
}

function sparklineSvg(history) {
  const values = (history || []).map((value) => Number(value) || 0);
  if (values.length < 2) return `<svg class="sparkline" viewBox="0 0 120 36" aria-hidden="true"></svg>`;
  const max = Math.max(100, ...values);
  const points = values.map((value, index) => {
    const x = (index / (values.length - 1)) * 120;
    const y = 34 - (value / max) * 30;
    return `${x.toFixed(1)},${y.toFixed(1)}`;
  }).join(" ");
  return `<svg class="sparkline" viewBox="0 0 120 36" aria-hidden="true"><polyline fill="none" stroke="#FFB956" stroke-width="2" points="${points}"></polyline></svg>`;
}

function systemStatusGlance(status) {
  if (!status) return "CPU — · RAM — · Temp — · Encendido —";
  const cpu = Math.round((status.cpu && status.cpu.usage_percent) || 0);
  const mem = status.memory || {};
  const ram = mem.total_bytes ? `${Math.round((mem.used_bytes / mem.total_bytes) * 100)}%` : "—";
  const temp = status.primary_temp_c == null ? "—" : `${Math.round(status.primary_temp_c)} °C`;
  return `CPU ${cpu}% · RAM ${ram} · Temp ${temp} · Encendido ${formatUptime(status.uptime_secs)}`;
}

function setText(id, value) {
  const el = $(id);
  if (el && el.textContent !== String(value)) el.textContent = String(value);
}

function setBar(id, pct) {
  const el = $(id);
  if (!el) return;
  const width = `${Math.max(0, Math.min(100, Number(pct) || 0))}%`;
  if (el.style.width !== width) el.style.width = width;
}

function ensureSystemStatusLayout() {
  const screen = $("system-status-screen");
  if (!screen || screen.dataset.ready === "1") return screen;
  screen.innerHTML = `
    <div class="row system-status-head">
      <button type="button" class="icon-btn" id="system-status-back" aria-label="Atrás"><span class="material-symbols-rounded">arrow_back</span></button>
      <h2>Estado del Mini PC</h2>
    </div>
    <div class="muted" id="ss-loading">Leyendo el estado del mini PC…</div>
    <div class="system-status-grid hidden" id="ss-grid">
      <section class="card">
        <h3>CPU</h3>
        <div class="system-big" id="ss-cpu">—</div>
        <div id="ss-spark">${sparklineSvg([])}</div>
        <div class="muted" id="ss-cpu-model">CPU</div>
        <div class="muted" id="ss-cpu-load">Carga —</div>
        <div class="core-list" id="ss-cores"></div>
      </section>
      <section class="card">
        <h3>Memoria</h3>
        <div id="ss-ram">RAM —</div>
        <div class="bar"><span id="ss-ram-bar"></span></div>
        <div class="muted" id="ss-cache">Caché —</div>
        <div id="ss-swap">Swap —</div>
        <div class="bar"><span id="ss-swap-bar"></span></div>
      </section>
      <section class="card">
        <h3>Temperatura</h3>
        <div class="system-big"><span class="temp-pill" id="ss-temp">—</span></div>
        <div class="muted" id="ss-temp-state">Sin sensor principal</div>
        <div class="sensor-list" id="ss-sensors"></div>
      </section>
      <section class="card">
        <h3>Almacenamiento del sistema</h3>
        <div id="ss-storage">—</div>
        <div class="bar"><span id="ss-storage-bar"></span></div>
      </section>
      <section class="card" style="grid-column:1/-1">
        <h3>Discos conectados (HDD)</h3>
        <div class="hdd-list" id="ss-hdds"><div class="muted">No hay discos conectados.</div></div>
      </section>
      <section class="card">
        <h3>Tiempo encendido y sistema</h3>
        <div class="system-big" id="ss-uptime">—</div>
        <div id="ss-host">Host: —</div>
        <div id="ss-kernel">Kernel: —</div>
        <div id="ss-arch">Arquitectura: —</div>
        <div>WireGuard: <span class="offline-pill" id="ss-wg">wg0 apagado</span></div>
      </section>
    </div>`;
  screen.dataset.ready = "1";
  $("system-status-back").onclick = () => closeSystemStatus(true);
  return screen;
}

function syncKeyedRows(container, items, keyOf, createRow, patchRow) {
  if (!container) return;
  const wanted = items.map(keyOf);
  [...container.children].forEach((child) => {
    const key = child.dataset.key;
    if (key && !wanted.includes(key)) child.remove();
  });
  items.forEach((item, index) => {
    const key = keyOf(item);
    let row = [...container.children].find((child) => child.dataset.key === key);
    if (!row) {
      row = createRow(item, key);
      const before = container.children[index] || null;
      container.insertBefore(row, before);
    } else if (container.children[index] !== row) {
      container.insertBefore(row, container.children[index] || null);
    }
    patchRow(row, item);
  });
  if (!items.length && !container.querySelector(".muted")) {
    container.innerHTML = "";
  }
}

function paintSparkline(history) {
  const host = $("ss-spark");
  if (!host) return;
  let svg = host.querySelector("svg.sparkline");
  if (!svg) {
    host.innerHTML = sparklineSvg(history);
    return;
  }
  const values = (history || []).map((value) => Number(value) || 0);
  let poly = svg.querySelector("polyline");
  if (values.length < 2) {
    if (poly) poly.remove();
    return;
  }
  if (!poly) {
    poly = document.createElementNS("http://www.w3.org/2000/svg", "polyline");
    poly.setAttribute("fill", "none");
    poly.setAttribute("stroke", "#FFB956");
    poly.setAttribute("stroke-width", "2");
    svg.appendChild(poly);
  }
  const max = Math.max(100, ...values);
  const points = values.map((value, index) => {
    const x = (index / (values.length - 1)) * 120;
    const y = 34 - (value / max) * 30;
    return `${x.toFixed(1)},${y.toFixed(1)}`;
  }).join(" ");
  if (poly.getAttribute("points") !== points) poly.setAttribute("points", points);
}

function hddStateLabel(hdd) {
  if ((hdd.power_state || "") === "standby") return "🌙 Dormido";
  if (hdd.temperature_c == null || hdd.temperature_c === "") return "Activo";
  return `${hdd.temperature_c} °C`;
}

function fmtIoRate(bps) {
  return `${((Number(bps) || 0) / 1e6).toFixed(1)} MB/s`;
}

function paintSystemStatus() {
  const status = state.systemStatus;
  if ($("system-status-glance")) $("system-status-glance").textContent = systemStatusGlance(status);
  const screen = $("system-status-screen");
  if (!screen || screen.classList.contains("hidden")) return;
  ensureSystemStatusLayout();
  if (!status) {
    if ($("ss-loading")) $("ss-loading").classList.remove("hidden");
    if ($("ss-grid")) $("ss-grid").classList.add("hidden");
    return;
  }
  if ($("ss-loading")) $("ss-loading").classList.add("hidden");
  if ($("ss-grid")) $("ss-grid").classList.remove("hidden");
  const cpu = status.cpu || {};
  const mem = status.memory || {};
  const storage = status.storage || {};
  const ramPct = mem.total_bytes ? Math.round((mem.used_bytes / mem.total_bytes) * 100) : 0;
  const swapPct = mem.swap_total_bytes ? Math.round((mem.swap_used_bytes / mem.swap_total_bytes) * 100) : 0;
  const diskPct = storage.total_bytes ? Math.round((storage.used_bytes / storage.total_bytes) * 100) : 0;
  const temp = status.primary_temp_c;
  setText("ss-cpu", `${Math.round(cpu.usage_percent || 0)}%`);
  paintSparkline(cpu.history);
  setText("ss-cpu-model", `${cpu.model || "CPU"} · ${cpu.core_count || 0} núcleos`);
  setText("ss-cpu-load", `Carga ${Number((cpu.loadavg && cpu.loadavg["1m"]) || 0).toFixed(2)} · ${Number((cpu.loadavg && cpu.loadavg["5m"]) || 0).toFixed(2)} · ${Number((cpu.loadavg && cpu.loadavg["15m"]) || 0).toFixed(2)}`);
  const cores = $("ss-cores");
  if (cores) {
    const values = cpu.cores || [];
    while (cores.children.length > values.length) cores.lastElementChild.remove();
    values.forEach((value, index) => {
      let row = cores.children[index];
      if (!row) {
        row = document.createElement("div");
        row.className = "core-row";
        row.innerHTML = `<span>Núcleo ${index + 1}</span><div class="bar"><span></span></div><strong></strong>`;
        cores.appendChild(row);
      }
      const bar = row.querySelector(".bar > span");
      const label = row.querySelector("strong");
      const width = `${Math.max(0, Math.min(100, value))}%`;
      if (bar && bar.style.width !== width) bar.style.width = width;
      if (label) label.textContent = `${Math.round(value)}%`;
    });
  }
  setText("ss-ram", `RAM ${fmtBytes(mem.used_bytes)} usados · ${fmtBytes(mem.available_bytes)} disponibles · ${fmtBytes(mem.total_bytes)}`);
  setBar("ss-ram-bar", ramPct);
  setText("ss-cache", `Caché ${fmtBytes(mem.cached_bytes)}`);
  setText("ss-swap", `Swap ${fmtBytes(mem.swap_used_bytes)} de ${fmtBytes(mem.swap_total_bytes)}`);
  setBar("ss-swap-bar", swapPct);
  const tempEl = $("ss-temp");
  if (tempEl) {
    tempEl.textContent = temp == null ? "—" : `${Number(temp).toFixed(1)} °C`;
    tempEl.className = `temp-pill ${tempLevel(temp)}`;
  }
  setText("ss-temp-state", temp == null ? "Sin sensor principal" : `Estado ${tempLabel(temp)}`);
  const sensors = $("ss-sensors");
  if (sensors) {
    const list = status.temperatures || [];
    if (!list.length) {
      sensors.querySelectorAll(".sensor-row").forEach((row) => row.remove());
      if (!sensors.querySelector(":scope > .muted")) sensors.innerHTML = `<div class="muted">No hay sensores legibles.</div>`;
    } else {
      const emptySensors = sensors.querySelector(":scope > .muted");
      if (emptySensors) emptySensors.remove();
      syncKeyedRows(
        sensors,
        list,
        (sensor) => sensor.name,
        (sensor, key) => {
          const row = document.createElement("div");
          row.className = "sensor-row";
          row.dataset.key = key;
          row.innerHTML = `<span>${esc(sensor.name)}</span><strong class="temp-pill"></strong>`;
          return row;
        },
        (row, sensor) => {
          const pill = row.querySelector("strong");
          if (!pill) return;
          pill.textContent = `${Number(sensor.celsius).toFixed(1)} °C`;
          pill.className = `temp-pill ${tempLevel(sensor.celsius)}`;
        }
      );
    }
  }
  setText("ss-storage", `${storage.mount_point || "/"} · ${fmtBytes(storage.used_bytes)} usados · ${fmtBytes(storage.free_bytes)} libres · ${fmtBytes(storage.total_bytes)}`);
  setBar("ss-storage-bar", diskPct);
  const hdds = $("ss-hdds");
  if (hdds) {
    const list = status.hdds || [];
    if (!list.length) {
      hdds.querySelectorAll(".hdd-row").forEach((row) => row.remove());
      if (!hdds.querySelector(":scope > .muted")) hdds.innerHTML = `<div class="muted">No hay discos conectados.</div>`;
    } else {
      const emptyHdds = hdds.querySelector(":scope > .muted");
      if (emptyHdds) emptyHdds.remove();
      syncKeyedRows(
        hdds,
        list,
        (hdd) => hdd.id || hdd.label,
        (hdd, key) => {
          const row = document.createElement("article");
          row.className = "hdd-row";
          row.dataset.key = key;
          row.innerHTML = `<div class="hdd-head"><strong data-hdd-label></strong><span class="muted" data-hdd-device></span><span class="temp-pill" data-hdd-state></span></div>
            <div data-hdd-capacity></div><div class="bar"><span data-hdd-cap-bar></span></div>
            <div class="muted" data-hdd-io></div><div class="bar"><span data-hdd-io-bar></span></div>`;
          return row;
        },
        (row, hdd) => {
          const sleeping = (hdd.power_state || "") === "standby";
          row.querySelector("[data-hdd-label]").textContent = hdd.label || hdd.id || "Disco";
          row.querySelector("[data-hdd-device]").textContent = hdd.device || "sin dispositivo";
          const stateEl = row.querySelector("[data-hdd-state]");
          stateEl.textContent = hddStateLabel(hdd);
          stateEl.className = `temp-pill${sleeping ? " sleep" : ` ${tempLevel(hdd.temperature_c)}`}`;
          const pct = Number(hdd.used_percent) || 0;
          row.querySelector("[data-hdd-capacity]").textContent = hdd.total_bytes
            ? `${fmtBytes(hdd.used_bytes)} / ${fmtBytes(hdd.total_bytes)} · ${Math.round(pct)}%`
            : "Capacidad en caché pendiente";
          const capBar = row.querySelector("[data-hdd-cap-bar]");
          if (capBar) capBar.style.width = `${Math.max(0, Math.min(100, pct))}%`;
          const util = Number(hdd.io_util_percent) || 0;
          row.querySelector("[data-hdd-io]").textContent = `Actividad: ${Math.round(util)}% · Lectura: ${fmtIoRate(hdd.read_bytes_per_sec)} · Escritura: ${fmtIoRate(hdd.write_bytes_per_sec)}`;
          const ioBar = row.querySelector("[data-hdd-io-bar]");
          if (ioBar) ioBar.style.width = `${Math.max(0, Math.min(100, util))}%`;
        }
      );
    }
  }
  setText("ss-uptime", formatUptime(status.uptime_secs));
  setText("ss-host", `Host: ${status.hostname || "—"}`);
  setText("ss-kernel", `Kernel: ${status.kernel || "—"}`);
  setText("ss-arch", `Arquitectura: ${status.arch || "—"}`);
  const wg = $("ss-wg");
  if (wg) {
    wg.textContent = status.wireguard_up ? "wg0 activo" : "wg0 apagado";
    wg.classList.toggle("wg-up", !!status.wireguard_up);
  }
}

function openSystemStatus() {
  closeLiveUsers(false);
  state.systemStatusOpen = true;
  document.body.classList.add("system-status-open");
  $("system-status-screen").classList.remove("hidden");
  ensureSystemStatusLayout();
  startSystemStatusPoll();
  paintSystemStatus();
  try { $("system-status-back").focus(); } catch (_) {}
}

function closeSystemStatus(focusCard) {
  state.systemStatusOpen = false;
  stopSystemStatusPoll();
  document.body.classList.remove("system-status-open");
  const screen = $("system-status-screen");
  if (screen) {
    screen.classList.add("hidden");
    screen.innerHTML = "";
    delete screen.dataset.ready;
  }
  paintSystemStatus();
  if (focusCard && $("open-system-status")) $("open-system-status").focus();
}

async function refreshSystemStatusGlance() {
  if (state.tab !== "ajustes" || state.systemStatusOpen) return;
  try {
    state.systemStatus = await api("/api/v1/system/status");
    paintSystemStatus();
  } catch (_) {}
}

function startSystemStatusPoll() {
  if (state.systemStatusTimer) return;
  const tick = async () => {
    state.systemStatusTimer = null;
    if (!state.systemStatusOpen) return;
    try {
      state.systemStatus = await api("/api/v1/system/status");
      paintSystemStatus();
    } catch (_) {}
    if (state.systemStatusOpen) {
      state.systemStatusTimer = setTimeout(tick, 2000);
    }
  };
  tick();
}

function stopSystemStatusPoll() {
  clearTimeout(state.systemStatusTimer);
  state.systemStatusTimer = null;
}

function renderSettings() {
  const s = state.settings || {};
  const style = state.subStyle || loadSubStyle();
  const root = $("tab-ajustes");
  root.innerHTML = `
    <h2>Ajustes</h2>
    <div class="stack">
      <button type="button" class="card system-status-card" id="open-system-status">
        <div class="system-status-card-row">
          <div>
            <h3>Estado del Mini PC</h3>
            <div class="muted" id="system-status-glance">CPU — · RAM — · Temp — · Encendido —</div>
          </div>
          <span class="material-symbols-rounded">chevron_right</span>
        </div>
      </button>
      <button type="button" class="card system-status-card" id="open-live-users">
        <div class="system-status-card-row">
          <div>
            <h3>Usuarios en vivo</h3>
            <div class="muted" id="live-users-glance">Nadie conectado ahora</div>
          </div>
          <span class="material-symbols-rounded">chevron_right</span>
        </div>
      </button>
      <section class="card" id="update-card">
        <div class="row" style="justify-content:space-between;align-items:center">
          <h3>Actualizaciones</h3>
          <span class="update-badge hidden" id="update-badge">Nueva versión disponible</span>
        </div>
        <div class="muted" id="update-current">Versión actual: ${esc(shortCommit((state.updateInfo && state.updateInfo.current_commit) || ""))}</div>
        <div id="update-release" class="update-release hidden"></div>
        <div class="muted" id="update-status">${esc(state.updateStatus || "")}</div>
        <div class="row">
          <button class="btn ghost" type="button" id="update-check">Buscar actualizaciones</button>
          <button class="btn hidden" type="button" id="update-apply">Actualizar ahora</button>
        </div>
      </section>
      <section class="card" id="profile-card">
        <h3>Perfil de usuario</h3>
        <p class="muted">Cada perfil guarda su propio historial y el punto donde dejó un video.</p>
        <div class="row">
          <button class="btn" type="button" id="profile-open-picker">Elegir perfil</button>
          <button class="btn ghost" type="button" id="profile-manage-settings">Administrar perfiles</button>
        </div>
      </section>
      <section class="card">
        <h3>Subtítulos</h3>
        <label>Fuente
          <select class="field" id="set-sub-font">
            ${["Noto Sans", "Roboto", "Inter", "Atkinson Hyperlegible", "Lexend", "Fira Sans", "Roboto Mono", "Noto Sans Mono"].map((name) => `<option ${style.font === name ? "selected" : ""}>${name}</option>`).join("")}
          </select>
        </label>
        <label>Tamaño <span id="set-sub-size-label">${style.size}%</span>
          <input type="range" id="set-sub-size" min="50" max="250" step="10" value="${style.size}">
        </label>
        <label>Color <input type="color" id="set-sub-color" value="${esc(style.color)}"></label>
        <label class="check"><input type="checkbox" id="set-sub-bold" ${style.bold ? "checked" : ""}> Negrita</label>
        <div class="sub-preview" id="settings-sub-preview"><span class="sub-preview-text">Así se ven los subtítulos</span></div>
      </section>
      <section class="card">
        <h3>Idioma preferido</h3>
        <label>Audio
          <input class="field" id="set-audio-lang" placeholder="spa, eng, jpn…" value="${esc(state.audioLang || "")}">
        </label>
        <label>Subtítulos
          <input class="field" id="set-sub-lang" placeholder="spa, eng, jpn…" value="${esc(state.subLang || "")}">
        </label>
        <button class="btn" type="button" id="set-lang-save">Guardar idiomas</button>
      </section>
      <section class="card">
        <h3>Descompresión</h3>
        <label class="check"><input type="checkbox" id="set-auto" ${s.default_auto_extract ? "checked" : ""}> Descomprimir ZIP/RAR al terminar</label>
        <div class="row"><input class="field" id="set-extract" placeholder="Carpeta destino por defecto" value="${esc(s.default_extract_dir || "")}"><button class="btn ghost" type="button" id="set-extract-browse">Explorar...</button></div>
        <label class="check"><input type="checkbox" id="set-del" ${s.default_delete_archive_after_extract ? "checked" : ""}> Borrar el comprimido después</label>
        <label class="switch-row" for="set-extract-subfolder">
          <span class="switch-copy">
            <strong>Crear subcarpeta por archivo</strong>
            <span class="muted">Si está desactivado, extrae todo directo en la carpeta destino</span>
          </span>
          <input class="switch" type="checkbox" role="switch" id="set-extract-subfolder" ${extractCreateSubfolderPref() ? "checked" : ""}>
        </label>
        <input class="field" id="set-dest" placeholder="Carpeta de descarga por defecto" value="${esc(s.default_download_dir || "")}">
        <button class="btn" id="set-save">Guardar preferencias</button>
      </section>
      <section class="card">
        <h3>Bóveda de contraseñas ZIP/RAR</h3>
        <div class="list" id="vault-list"></div>
        <input class="field" id="vault-label" placeholder="Etiqueta">
        <input class="field" id="vault-pass" type="password" placeholder="Contraseña">
        <button class="btn" id="vault-add">Agregar</button>
      </section>
      <section class="card">
        <h3>Vincular TV</h3>
        <p class="muted">Aprueba el código que aparece en la pantalla de la TV, o escríbelo aquí.</p>
        <div class="list" id="pair-pending"></div>
        <div class="row">
          <input class="field" id="pair-manual" placeholder="Código, por ejemplo AB3-9KQ" autocomplete="off">
          <button class="btn" type="button" id="pair-manual-ok">Aprobar código</button>
        </div>
      </section>
      <section class="card">
        <h3>Sesión</h3>
        <button class="btn ghost" id="logout">Cerrar sesión</button>
      </section>
    </div>
  `;
  $("vault-list").innerHTML = (state.passwords || []).map((p) => `
    <div class="item"><div><strong>${esc(p.label || "Sin etiqueta")}</strong><div class="muted">${esc(p.masked)}</div></div>
    <button class="btn small danger" data-vp="${p.id}">Eliminar</button></div>`).join("") || `<div class="muted">No hay contraseñas guardadas.</div>`;
  $("vault-list").querySelectorAll("[data-vp]").forEach((btn) => {
    btn.onclick = async () => {
      await api(`/api/v1/archive-passwords/${btn.dataset.vp}`, { method: "DELETE" });
      await refreshSettings();
      refreshProviderUi();
    };
  });
  $("vault-add").onclick = async () => {
    await api("/api/v1/archive-passwords", { method: "POST", json: { label: $("vault-label").value, password: $("vault-pass").value } });
    await refreshSettings();
    refreshProviderUi();
  };
  renderPairPending();
  $("pair-manual-ok").onclick = () => {
    const code = $("pair-manual").value.trim();
    if (code) decidePair(code, true);
  };
  $("set-extract-browse").onclick = () => openPicker("set-extract", true);
  $("set-extract-subfolder").onchange = () => {
    setExtractCreateSubfolderPref($("set-extract-subfolder").checked);
    syncExtractSubfolderToggle();
  };
  $("set-save").onclick = async () => {
    await api("/api/v1/settings", { method: "PATCH", json: {
      default_auto_extract: $("set-auto").checked,
      default_extract_dir: $("set-extract").value || null,
      default_delete_archive_after_extract: $("set-del").checked,
      default_download_dir: $("set-dest").value || null,
    }});
    toast("Preferencias guardadas");
    refreshSettings();
  };
  $("set-lang-save").onclick = () => {
    state.audioLang = $("set-audio-lang").value.trim();
    state.subLang = $("set-sub-lang").value.trim();
    localStorage.setItem("kitsu-audio-lang", state.audioLang);
    localStorage.setItem("kitsu-sub-lang", state.subLang);
    toast("Idiomas guardados");
  };
  const syncSettingsSubs = () => {
    state.subStyle.font = $("set-sub-font").value;
    state.subStyle.size = Number($("set-sub-size").value) || 100;
    state.subStyle.color = $("set-sub-color").value;
    state.subStyle.bold = $("set-sub-bold").checked;
    $("set-sub-size-label").textContent = `${state.subStyle.size}%`;
    saveSubStyle();
  };
  $("set-sub-font").onchange = syncSettingsSubs;
  $("set-sub-size").oninput = syncSettingsSubs;
  $("set-sub-color").oninput = syncSettingsSubs;
  $("set-sub-bold").onchange = syncSettingsSubs;
  $("logout").onclick = logout;
  if ($("open-system-status")) $("open-system-status").onclick = () => openSystemStatus();
  if ($("open-live-users")) $("open-live-users").onclick = () => openLiveUsers();
  if ($("profile-open-picker")) $("profile-open-picker").onclick = () => openProfileGate(false);
  if ($("profile-manage-settings")) $("profile-manage-settings").onclick = () => openProfileGate(true);
  if ($("update-check")) $("update-check").onclick = () => checkForUpdates(true);
  if ($("update-apply")) $("update-apply").onclick = () => applyUpdateNow();
  paintUpdateCard();
  if (!state.updateInfo) checkForUpdates(false);
  paintSystemStatus();
  refreshLiveUsersGlance();
}

function shortCommit(value) {
  const text = String(value || "").trim();
  if (!text) return "desconocida";
  return text.length > 7 ? text.slice(0, 7) : text;
}

function paintUpdateCard() {
  const info = state.updateInfo || {};
  if ($("update-current")) {
    $("update-current").textContent = `Versión actual: ${shortCommit(info.current_commit)}`;
  }
  const available = !!info.update_available;
  if ($("update-badge")) $("update-badge").classList.toggle("hidden", !available);
  if ($("update-apply")) {
    $("update-apply").classList.toggle("hidden", !available);
    $("update-apply").disabled = !!state.updateBusy || info.can_update_now === false;
  }
  if ($("update-check")) $("update-check").disabled = !!state.updateBusy;
  const release = $("update-release");
  if (release) {
    if (available) {
      const title = info.release_name || info.latest_tag || "Nueva versión";
      const notes = (info.release_notes || "").trim();
      release.classList.remove("hidden");
      release.innerHTML = `<strong>${esc(title)}</strong>${notes ? `<pre class="update-notes">${esc(notes)}</pre>` : ""}`;
    } else {
      release.classList.add("hidden");
      release.innerHTML = "";
    }
  }
  if ($("update-status")) {
    const busy = info.busy_reason || "";
    $("update-status").textContent = state.updateStatus || busy || info.error || "";
  }
}

async function checkForUpdates(fromButton) {
  if (state.updateBusy) return;
  if (fromButton) state.updateStatus = "Buscando actualizaciones…";
  paintUpdateCard();
  try {
    state.updateInfo = await api("/api/v1/system/update/check");
    if (fromButton) {
      if (state.updateInfo.error) state.updateStatus = state.updateInfo.error;
      else if (state.updateInfo.update_available) state.updateStatus = "";
      else state.updateStatus = "Ya tienes la última versión.";
    } else if (!state.updateStatus) {
      state.updateStatus = "";
    }
  } catch (err) {
    state.updateStatus = err.message;
    if (!state.updateInfo) state.updateInfo = { current_commit: "" };
  }
  paintUpdateCard();
}

async function applyUpdateNow() {
  if (state.updateBusy) return;
  state.updateBusy = true;
  state.updateStatus = "Descargando y verificando SHA-256…";
  paintUpdateCard();
  try {
    const result = await api("/api/v1/system/update/apply", { method: "POST", json: {} });
    state.updateStatus = "Reiniciando kitsuDrive…";
    paintUpdateCard();
    await waitForServerBack();
    location.reload();
    return result;
  } catch (err) {
    state.updateBusy = false;
    state.updateStatus = err.message;
    paintUpdateCard();
  }
}

async function waitForServerBack() {
  const started = Date.now();
  while (Date.now() - started < 90000) {
    try {
      const res = await fetch("/api/v1/health", { cache: "no-store" });
      if (res.ok) return;
    } catch (_) {}
    await new Promise((resolve) => setTimeout(resolve, 800));
  }
  throw new Error("kitsuDrive no volvió a responder después de actualizar.");
}

async function switchDrive(source) {
  state.drives.source = source;
  state.drives.selected = new Set();
  const start = source === "google_drive" ? "my_drive" : "/";
  state.drives.crumbs = source === "google_drive"
    ? [{ path: "roots", name: "Google Drive" }, { path: start, name: "Mi unidad" }]
    : [{ path: start, name: "Inicio" }];
  if (source === "google_drive") {
    const drive = (state.providers && state.providers.google_drive) || {};
    if (!drive.connected && (drive.has_refresh_token || drive.has_access_token)) {
      try {
        await api("/api/v1/gdrive/test", { method: "POST", json: {} });
        await refreshProviders();
      } catch (err) {
        state.drives.browseError = err.message;
      }
    }
  }
  if (source === "kumoyami") {
    const kumo = (state.providers && state.providers.kumoyami) || {};
    if (!kumo.connected && kumo.has_token) {
      try {
        await api("/api/v1/kumoyami/test", { method: "POST", json: {} });
        await refreshProviders();
      } catch (err) {
        state.drives.browseError = err.message;
      }
    }
  }
  await browseDrive(start, state.drives.crumbs[state.drives.crumbs.length - 1].name, true);
}

async function browseDrive(path, name, keepCrumbs) {
  const d = state.drives;
  d.path = path;
  if (!keepCrumbs && name) d.crumbs = [{ path, name }];
  try {
    const q = new URLSearchParams({ path });
    if (d.source === "kumoyami" && d.mode === "library") q.set("mode", "library");
    const data = await api(`/api/v1/providers/${d.source}/browse?${q}`);
    d.folderEntries = data.entries || [];
    d.entries = d.folderEntries;
    d.searchEntries = [];
    d.query = "";
    d.searchOpen = false;
    d.selected = new Set();
    d.browseError = "";
    renderDrives();
  } catch (err) {
    d.entries = [];
    d.folderEntries = [];
    d.searchEntries = [];
    d.browseError = err.message;
    renderDrives();
  }
}

function scheduleCloudSearch() {
  const d = state.drives;
  clearTimeout(d.searchTimer);
  const q = (d.query || "").trim();
  if (!q) {
    d.searchEntries = [];
    d.entries = d.folderEntries || [];
    d.browseError = "";
    paintCloudList();
    return;
  }
  d.searchTimer = setTimeout(() => { searchDrive(); }, 280);
}

async function searchDrive() {
  const d = state.drives;
  const q = (d.query || "").trim();
  if (!q) {
    d.searchEntries = [];
    d.entries = d.folderEntries || [];
    d.browseError = "";
    paintCloudList();
    return;
  }
  applyLocalCloudFilter();
  try {
    const params = new URLSearchParams({
      source: d.source === "kumoyami" ? "kumoyami" : d.source,
      q,
      path: d.path || "/",
    });
    if (d.source === "kumoyami" && d.mode === "library") params.set("mode", "library");
    const data = await api(`/api/v1/cloud/search?${params}`);
    if ((d.query || "").trim() !== q) return;
    d.searchEntries = data.entries || [];
    d.browseError = "";
    applyLocalCloudFilter();
  } catch (err) {
    if ((d.query || "").trim() !== q) return;
    d.searchEntries = [];
    d.browseError = err.message;
    applyLocalCloudFilter();
  }
}

async function openDriveLink() {
  const link = (state.drives.link || "").trim();
  if (!link) return;
  try {
    const data = await api(`/api/v1/providers/${state.drives.source}/open-link`, { method: "POST", json: { url: link } });
    state.drives.folderEntries = data.entries || [];
    state.drives.entries = state.drives.folderEntries;
    state.drives.searchEntries = [];
    state.drives.query = "";
    state.drives.searchOpen = false;
    state.drives.path = data.path || link;
    state.drives.crumbs.push({ path: state.drives.path, name: "Enlace compartido" });
    state.drives.selected = new Set();
    state.cloudLevel = "browse";
    renderDrives();
  } catch (err) {
    toast(err.message);
  }
}

function selectedCloudItems(paths) {
  const wanted = paths ? new Set(paths) : state.drives.selected;
  return (state.drives.entries || []).filter((e) => wanted.has(e.path));
}

function syncDriveSelectBar() {
  const bar = $("drive-select-bar");
  if (!bar) return;
  const count = (state.drives.selected && state.drives.selected.size) || 0;
  bar.classList.toggle("hidden", count === 0);
  if ($("drive-select-count")) {
    $("drive-select-count").textContent = count === 1 ? "1 seleccionado" : `${count} seleccionados`;
  }
  document.body.classList.toggle("cloud-selecting", count > 0 && state.tab === "drives" && state.cloudLevel === "browse");
}

function downloadCloudItem(path) {
  openCloudDownload([path]);
}

function openCloudDownload(paths) {
  const items = selectedCloudItems(paths);
  if (!items.length) return toast("Selecciona archivos o carpetas");
  if (!(state.queues || []).length) return toast("Crea una cola primero");
  state.cloudDownloadPaths = items.map((item) => item.path);
  state.cloudScroll = window.scrollY || 0;
  const bytes = items.reduce((sum, e) => sum + (e.is_dir ? 0 : (e.size || 0)), 0);
  $("download-summary").textContent = items.length === 1 ? items[0].name : `${items.length} elementos seleccionados`;
  $("download-size").textContent = bytes ? fmtBytes(bytes) : "Carpetas incluidas";
  $("download-queue").innerHTML = (state.queues || []).map((q) => `<option value="${q.id}">${esc(q.name)}</option>`).join("");
  $("download-modal").classList.remove("hidden");
  updateDownloadSpace();
  pushAppHistory({ screen: "descargar" });
}

function closeCloudDownload() {
  if ($("download-modal")) $("download-modal").classList.add("hidden");
}

async function updateDownloadSpace() {
  const queueId = $("download-queue") && $("download-queue").value;
  const queue = (state.queues || []).find((q) => q.id === queueId);
  if (!queue || !$("download-space")) return;
  const items = selectedCloudItems(state.cloudDownloadPaths || []);
  const bytes = items.reduce((sum, e) => sum + (e.is_dir ? 0 : (e.size || 0)), 0);
  try {
    const proj = await api(`/api/v1/space?dest=${encodeURIComponent(queue.dest_dir)}&bytes=${bytes}`);
    $("download-space").textContent = proj.summary || "";
  } catch {
    $("download-space").textContent = "";
  }
}

async function submitCloudDownload(ev) {
  ev.preventDefault();
  const queueId = $("download-queue") && $("download-queue").value;
  if (!queueId) return toast("Crea una cola primero");
  const items = selectedCloudItems(state.cloudDownloadPaths || []);
  if (!items.length) return toast("Selecciona archivos o carpetas");
  const queue = (state.queues || []).find((item) => item.id === queueId);
  const scroll = state.cloudScroll || window.scrollY || 0;
  try {
    await api(`/api/v1/queues/${queueId}/enqueue`, {
      method: "POST",
      json: { source: state.drives.source, items },
    });
    closeCloudDownload();
    state.drives.selected = new Set();
    state.cloudDownloadPaths = [];
    state.cloudScroll = scroll;
    if (state.tab === "drives" && state.cloudLevel === "browse") {
      paintCloudList();
      restoreCloudScroll();
    }
    syncDriveSelectBar();
    toast(`Enviado a ${queue && queue.name ? queue.name : "la cola"}`);
    refreshQueues(true);
  } catch (err) {
    toast(err.message);
  }
}

async function sendSelection() {
  openCloudDownload();
}

async function importDriveFile(file) {
  if (!file) return;
  const text = await file.text();
  $("gd-json").value = text;
  await importDriveJson(text);
}

async function importDriveJson(text) {
  try {
    await api("/api/v1/gdrive/import-json", {
      method: "POST",
      json: { json: text, folder: $("gd-folder") ? $("gd-folder").value : "", ...cloudTargetPayload() },
    });
    toast("JSON de Google Drive importado");
    await refreshProviders();
    refreshProviderUi();
  } catch (err) {
    toast(err.message);
  }
}

async function startDriveOauth() {
  try {
    const data = await api("/api/v1/gdrive/oauth/start", {
      method: "POST",
      json: {
        client_id: $("gd-id").value,
        client_secret: $("gd-secret").value,
        folder: $("gd-folder").value,
        ...cloudTargetPayload(),
      },
    });
    $("gd-oauth-box").classList.remove("hidden");
    const link = $("gd-auth-link");
    link.href = data.auth_url;
    link.textContent = "Abrir autorización de Google";
    $("gd-redirect").textContent = data.redirect_uri ? `Redirección: ${data.redirect_uri}` : "";
    window.open(data.auth_url, "_blank", "noopener");
    toast("Autoriza Google y pega la URL de vuelta o el código");
  } catch (err) {
    toast(err.message);
  }
}

async function finishDriveOauth() {
  try {
    await api("/api/v1/gdrive/oauth/exchange", {
      method: "POST",
      json: { redirect_url: $("gd-code").value },
    });
    toast("Google Drive conectado");
    await refreshProviders();
    refreshProviderUi();
  } catch (err) {
    toast(err.message);
  }
}

async function testDrive() {
  try {
    await api("/api/v1/gdrive/test", {
      method: "POST",
      json: {
        client_id: $("gd-id").value,
        client_secret: $("gd-secret").value,
        folder: $("gd-folder").value,
        ...cloudTargetPayload(),
      },
    });
    toast("Conexión con Google Drive correcta");
    await refreshProviders();
    refreshProviderUi();
  } catch (err) {
    toast(err.message);
  }
}

async function disconnectDrive() {
  try {
    await api("/api/v1/gdrive/disconnect", { method: "POST", json: {} });
    toast("Credenciales de Google Drive borradas");
    await refreshProviders();
    refreshProviderUi();
  } catch (err) {
    toast(err.message);
  }
}

function kumoFields() {
  return {
    base_url: $("ku-url") ? $("ku-url").value : "",
    library_url: $("ku-library") ? $("ku-library").value : "",
    server_code: $("ku-code") ? $("ku-code").value : "",
    username: $("ku-user") ? $("ku-user").value : "",
    password: $("ku-pass") ? $("ku-pass").value : "",
    token: $("ku-token") ? $("ku-token").value : "",
    ...cloudTargetPayload(),
  };
}

function showKumoPatreonBox(data) {
  const box = $("ku-patreon-box");
  if (!box) return;
  box.classList.remove("hidden");
  const authUrl = data.auth_url || "";
  const link = $("ku-auth-link");
  link.href = authUrl || "#";
  link.textContent = "Abrir aprobación de KumoYami";
  $("ku-user-code").textContent = data.user_code ? `Código: ${data.user_code}` : "";
  $("ku-auth-url").textContent = authUrl ? `Enlace directo: ${authUrl}` : "";
}

async function restoreKumoPatreonBox() {
  try {
    const status = await api("/api/v1/kumoyami/status");
    if (status.pending && status.auth_url) showKumoPatreonBox(status);
  } catch (_) {}
}

async function resolveKumoCode() {
  try {
    const data = await api("/api/v1/kumoyami/resolve", {
      method: "POST",
      json: { server_code: $("ku-code").value, ...cloudTargetPayload() },
    });
    if ($("ku-url") && data.files_url) $("ku-url").value = data.files_url;
    if ($("ku-library") && data.library_url) $("ku-library").value = data.library_url;
    toast(`Servidor ${data.name || "KumoYami"} resuelto`);
    await refreshProviders();
  } catch (err) {
    toast(err.message);
  }
}

async function startKumoPatreon() {
  try {
    const data = await api("/api/v1/kumoyami/patreon/start", {
      method: "POST",
      json: kumoFields(),
    });
    showKumoPatreonBox(data);
    if (data.auth_url) window.open(data.auth_url, "_blank", "noopener");
    toast(data.user_code ? `Aprueba el código ${data.user_code} y pulsa Completar conexión` : "Aprueba el inicio de sesión y pulsa Completar conexión");
  } catch (err) {
    toast(err.message);
  }
}

async function finishKumoPatreon() {
  try {
    await api("/api/v1/kumoyami/patreon/exchange", {
      method: "POST",
      json: { redirect_url: $("ku-redirect").value },
    });
    toast("KumoYami conectado");
    await refreshProviders();
    refreshProviderUi();
  } catch (err) {
    toast(err.message);
  }
}

async function testKumo() {
  try {
    await api("/api/v1/kumoyami/test", { method: "POST", json: kumoFields() });
    toast("Conexión con KumoYami correcta");
    await refreshProviders();
    refreshProviderUi();
  } catch (err) {
    toast(err.message);
  }
}

async function disconnectKumo() {
  try {
    await api("/api/v1/kumoyami/disconnect", { method: "POST", json: {} });
    toast("Credenciales de KumoYami borradas");
    await refreshProviders();
    refreshProviderUi();
  } catch (err) {
    toast(err.message);
  }
}

async function connectProvider(source, body) {
  try {
    await api(`/api/v1/providers/${source}/connect`, { method: "POST", json: body });
    toast("Conectado");
    await refreshProviders();
    state.cloudEdit = "";
    state.cloudAdding = false;
    const accounts = providerAccounts(source);
    if (accounts.length === 1) await openCloudAccount(source, accounts[0].id);
    else {
      state.cloudLevel = accounts.length > 1 ? "accounts" : "providers";
      renderDrives();
    }
  } catch (err) {
    toast(err.message);
  }
}

function esc(value) {
  return String(value ?? "").replace(/[&<>"']/g, (ch) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[ch]));
}

function loadClipboard() {
  try { return JSON.parse(sessionStorage.getItem("kitsu-clipboard") || "null"); } catch (_) { return null; }
}

function saveClipboard() {
  if (state.clipboard) sessionStorage.setItem("kitsu-clipboard", JSON.stringify(state.clipboard));
  else sessionStorage.removeItem("kitsu-clipboard");
}

function loadSubStyle() {
  try {
    return Object.assign({
      font: "Noto Sans", size: 100, color: "#ffffff", bold: false, outline: 3, box: 62, pos: 12, delay: 0, fileStyle: false,
    }, JSON.parse(localStorage.getItem("kitsu-sub-style") || "{}"));
  } catch (_) {
    return { font: "Noto Sans", size: 100, color: "#ffffff", bold: false, outline: 3, box: 62, pos: 12, delay: 0, fileStyle: false };
  }
}

function detectTvMode() {
  const ua = navigator.userAgent || "";
  state.tvMode = /Web0S|WebOS|SmartTV|SMART-TV|BRAVIA|Tizen|VIDAA|AFT/i.test(ua);
  document.documentElement.classList.toggle("tv", state.tvMode);
}

function enableTvMode() {
  if (state.tvMode) return;
  state.tvMode = true;
  document.documentElement.classList.add("tv");
}

function ensureHistorySentinel() {
  if (state.historyReady) return;
  history.replaceState({ kitsu: true, sentinel: true, tab: state.tab, path: state.nasPath || "" }, "");
  history.pushState({ kitsu: true, tab: state.tab, path: state.nasPath || "" }, "");
  state.historyReady = true;
}

function pushAppHistory(extra) {
  if (!state.historyReady) return;
  history.pushState(Object.assign({ kitsu: true, tab: state.tab, path: state.nasPath || "" }, extra || {}), "");
}

function pushPlayerHistory() {
  if (!state.historyReady) ensureHistorySentinel();
  history.pushState({
    kitsu: true,
    kitsuPlayer: true,
    player: true,
    tab: state.tab,
    path: state.nasPath || "",
  }, "");
}

function playerIsOpen() {
  return !!($("player") && !$("player").classList.contains("hidden"));
}

function playerBackKey(ev) {
  const code = ev.keyCode || ev.which;
  return code === 461
    || ev.key === "Escape"
    || ev.key === "Backspace"
    || ev.key === "GoBack"
    || ev.key === "BrowserBack"
    || ev.key === "Back";
}

function onPlayerBackCapture(ev) {
  if (!playerIsOpen() || !playerBackKey(ev)) return;
  const tag = (ev.target && ev.target.tagName) || "";
  const typing = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
  if (ev.key === "Backspace" && typing) return;
  ev.preventDefault();
  ev.stopPropagation();
  ev.stopImmediatePropagation();
  handlePlayerBack(ev);
}

function onAppPopState(ev) {
  const data = ev.state || {};
  if (state.closingPlayer) {
    state.closingPlayer = false;
    return;
  }
  if (playerIsOpen()) {
    handlePlayerBack(ev);
    return;
  }
  if (state.systemStatusOpen) {
    closeSystemStatus(true);
    pushAppHistory({ tab: state.tab, path: state.nasPath || "" });
    return;
  }
  if (state.liveUsersOpen) {
    closeLiveUsers(true);
    pushAppHistory({ tab: state.tab, path: state.nasPath || "" });
    return;
  }
  if (!data.kitsu) {
    ensureHistorySentinel();
    return;
  }
  if (closeTopScreen()) {
    pushAppHistory({ tab: state.tab, path: state.nasPath || "" });
    return;
  }
  if (state.nasSelected.size || state.nasSelecting) {
    clearNasSelection();
    pushAppHistory({ tab: state.tab, path: state.nasPath || "" });
    return;
  }
  if (data.tab === "nas" && (data.path || "") !== (state.nasPath || "")) {
    openNas(data.path || "", true);
    return;
  }
  if (state.tab === "nas" && state.nasPath) {
    const parts = state.nasPath.split("/").filter(Boolean);
    parts.pop();
    openNas(parts.join("/"), true);
    return;
  }
  if (data.tab && data.tab !== state.tab) setTab(data.tab, true);
}

function closeTopScreen() {
  const ids = ["action-modal", "picker-modal", "extract-modal", "download-modal", "move-modal", "cast-modal", "drive-screen"];
  for (const id of ids) {
    const el = $(id);
    if (el && !el.classList.contains("hidden")) {
      el.classList.add("hidden");
      if (state.actionReturn) {
        const done = state.actionReturn;
        state.actionReturn = null;
        done(false);
      }
      return true;
    }
  }
  if ($("profile-editor") && !$("profile-editor").classList.contains("hidden")) {
    closeProfileEditor();
    return true;
  }
  if ($("profile-gate") && !$("profile-gate").classList.contains("hidden") && state.userProfile) {
    closeProfileGate();
    return true;
  }
  return false;
}

function bindShellControls() {
  $("select-close").onclick = clearNasSelection;
  if ($("drive-send")) $("drive-send").onclick = () => openCloudDownload();
  if ($("drive-select-clear")) $("drive-select-clear").onclick = () => {
    state.drives.selected = new Set();
    if (state.tab === "drives" && state.cloudLevel === "browse") renderCloudBrowse($("tab-drives"));
    else syncDriveSelectBar();
  };
  window.addEventListener("resize", () => {
    if ($("select-count") && !$("select-bar").classList.contains("hidden")) {
      $("select-count").textContent = selectCountLabel(state.nasSelected.size);
    }
  });
  $("select-copy").onclick = () => setClipboard("copy");
  $("select-cut").onclick = () => setClipboard("cut");
  $("select-rename").onclick = () => {
    const path = [...state.nasSelected][0];
    const entry = ((state.nas && state.nas.entries) || []).find((e) => e.path === path);
    if (entry) openRenameScreen(entry.path, entry.name);
  };
  $("select-delete").onclick = deleteSelected;
  $("select-download").onclick = downloadSelected;
  $("select-extract").onclick = () => openExtractBatch(selectedArchives());
  $("select-more").onclick = openSelectionMore;
  $("clipboard-paste").onclick = pasteClipboard;
  $("clipboard-cancel").onclick = () => { state.clipboard = null; saveClipboard(); renderClipboardBanner(); renderNasList(); };
  $("job-cancel").onclick = cancelFsJob;
  $("view-toggle").onclick = () => {
    state.nasView = state.nasView === "grid" ? "list" : "grid";
    localStorage.setItem("kitsu-view", state.nasView);
    if (state.tab === "nas") renderNasList();
  };
  $("sort-toggle").onclick = openSortScreen;
  $("action-back").onclick = () => closeActionScreen(false);
  $("action-primary").onclick = () => closeActionScreen(true);
  document.querySelectorAll("[data-cast-type]").forEach((btn) => {
    btn.onclick = () => {
      $("cast-type").value = btn.dataset.castType;
      document.querySelectorAll("[data-cast-type]").forEach((el) => el.classList.toggle("active", el === btn));
    };
  });
  document.querySelectorAll("#player-mode-list [data-mode]").forEach((btn) => {
    btn.onclick = () => {
      $("player-stage-mode").value = btn.dataset.mode;
      $("player-mode").value = btn.dataset.mode;
      renderPlayerChoiceLists();
      renderMediaMeta();
      if (state.playerStarted) loadPlayerStream(playerRealTime());
    };
  });
}

function clearNasSelection() {
  state.nasSelected = new Set();
  state.nasSelecting = false;
  if (state.tab === "nas") renderNasList();
  else renderBulkBar();
}

function renderRailDrives() {
  const box = $("rail-drives");
  if (!box) return;
  const drives = (state.nas && state.nas.drives) || [];
  box.innerHTML = drives.map((d) => {
    const used = (d.total_bytes || 0) - (d.free_bytes || 0);
    return `<button type="button" class="card drive-chip" data-rail-drive="${esc(d.path)}">
      <strong>${esc(d.name)}</strong>
      <div class="drive-space-row"><span class="muted">${fmtBytes(d.free_bytes)} libres</span>${driveTempPill(d)}</div>
      ${bar(used, d.total_bytes)}
    </button>`;
  }).join("");
  box.querySelectorAll("[data-rail-drive]").forEach((btn) => btn.onclick = () => openNas(btn.dataset.railDrive));
}

function observeNasList() {
  const list = $("nas-list");
  if (!list || list._obs) return;
  const obs = new ResizeObserver(() => {
    if (state.nasView !== "grid") return;
    const width = list.clientWidth || 0;
    const cols = Math.max(2, Math.min(8, Math.floor(width / 150)));
    list.style.gridTemplateColumns = `repeat(${cols}, minmax(0, 1fr))`;
  });
  obs.observe(list);
  list._obs = obs;
}

function selectedNasItems() {
  const entries = (state.nas && state.nas.entries) || [];
  return [...state.nasSelected].map((path) => entries.find((e) => e.path === path)).filter(Boolean);
}

function setClipboard(mode) {
  const items = selectedNasItems().map((e) => ({ path: e.path, name: e.name, is_dir: e.is_dir, size: e.size }));
  if (!items.length) return;
  state.clipboard = { mode, source: "nas", from: state.nasPath || "Archivos", items };
  saveClipboard();
  clearNasSelection();
  renderClipboardBanner();
  toast(mode === "cut" ? "Elementos cortados" : "Elementos copiados");
}

function renderClipboardBanner() {
  const banner = $("clipboard-banner");
  if (!banner) return;
  const clip = state.clipboard;
  if (!clip || !clip.items || !clip.items.length) {
    banner.classList.add("hidden");
    return;
  }
  banner.classList.remove("hidden");
  $("clipboard-icon").textContent = clip.mode === "cut" ? "content_cut" : "content_copy";
  $("clipboard-title").textContent = `${clip.items.length} elemento${clip.items.length === 1 ? "" : "s"} ${clip.mode === "cut" ? "cortado" : "copiado"}${clip.items.length === 1 ? "" : "s"}`;
  $("clipboard-detail").textContent = `de ${clip.from || "Archivos"}`;
  const paste = $("clipboard-paste");
  if (clip.source !== "nas") {
    paste.disabled = true;
    paste.textContent = "Pegar no disponible";
    $("clipboard-detail").textContent = "Pegar entre Drive y el NAS no está disponible en esta fase. Usa la cola de descargas.";
  } else {
    paste.disabled = state.tab !== "nas";
    paste.textContent = "Pegar aquí";
  }
}

async function pasteClipboard() {
  const clip = state.clipboard;
  if (!clip || clip.source !== "nas") {
    toast("Pegar desde o hacia Google Drive no está disponible en esta fase");
    return;
  }
  if (state.tab !== "nas") {
    toast("Abre Archivos para pegar en la carpeta actual");
    return;
  }
  const destNames = new Set(((state.nas && state.nas.entries) || []).map((e) => e.name));
  const conflicts = clip.items.filter((item) => destNames.has(item.name));
  let conflict = "rename";
  if (conflicts.length) {
    conflict = await askConflict(conflicts);
    if (!conflict) return;
  }
  try {
    const endpoint = clip.mode === "cut" ? "/api/v1/nas/move" : "/api/v1/nas/copy";
    const job = await api(endpoint, {
      method: "POST",
      json: { sources: clip.items.map((item) => item.path), dest_dir: state.nasPath || "", conflict },
    });
    if (clip.mode === "cut") {
      state.clipboard = null;
      saveClipboard();
    }
    renderClipboardBanner();
    watchFsJob(job.job_id, clip.mode === "cut" ? "Moviendo" : "Copiando");
    refreshFsJobs(true);
  } catch (err) {
    toast(err.message);
  }
}

function watchFsJob(jobId, title) {
  state.fsJobId = jobId;
  $("job-banner").classList.remove("hidden");
  $("job-title").textContent = title;
  refreshFsJobs(true);
}

function renderTransferBanner() {
  const jobs = (state.fsQueue && state.fsQueue.jobs) || [];
  const live = jobs.find((job) => job.status === "running") || jobs.find((job) => job.status === "queued");
  const banner = $("job-banner");
  if (!banner) return;
  if (!live || (state.tab === "actividad" && state.activityPane !== "extracciones")) {
    if (!live && state.fsJobId) state.fsJobId = "";
    banner.classList.add("hidden");
    if (!live) return;
    state.fsJobId = live.id || live.job_id;
    return;
  }
  state.fsJobId = live.id || live.job_id;
  const verb = transferVerb(live, true);
  const name = live.current_file || live.current || (live.sources && live.sources[0]) || live.message || "";
  const pct = Math.round(live.progress_percent || live.progress || 0);
  $("job-title").textContent = `${verb} ${name}`.trim();
  $("job-bar").style.width = `${pct}%`;
  $("job-detail").textContent = `${pct}% · ${fmtSpeed(live.current_speed_bps || live.speed_bps || 0)}`;
  banner.classList.remove("hidden");
}

function transferVerb(job, progressive) {
  const op = (job && (job.operation || job.kind)) || "";
  if (op === "upload") return progressive ? "Subiendo" : "Subida";
  if (op === "move") return progressive ? "Moviendo" : "Movimiento";
  return progressive ? "Copiando" : "Copia";
}

function uploadNasFile(file) {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    state.uploadXhr = xhr;
    const query = new URLSearchParams({
      path: state.nasPath || "",
      size: String(file.size || 0),
    });
    xhr.open("POST", `/api/v1/nas/upload?${query}`);
    xhr.setRequestHeader("Authorization", `Bearer ${state.token}`);
    const body = new FormData();
    body.append("file", file, file.name);
    const poll = setInterval(() => refreshFsJobs(true), 350);
    xhr.upload.onprogress = () => { refreshFsJobs(true); };
    xhr.onload = () => {
      clearInterval(poll);
      if (state.uploadXhr === xhr) state.uploadXhr = null;
      if (xhr.status === 401) {
        logout();
        reject(new Error("Token inválido"));
        return;
      }
      let data = {};
      try { data = JSON.parse(xhr.responseText || "{}"); } catch (_) { data = {}; }
      if (xhr.status >= 200 && xhr.status < 300) {
        resolve(data);
        return;
      }
      reject(new Error((data && data.error) || `Error ${xhr.status}`));
    };
    xhr.onerror = () => {
      clearInterval(poll);
      if (state.uploadXhr === xhr) state.uploadXhr = null;
      reject(new Error("No se pudo subir el archivo"));
    };
    xhr.onabort = () => {
      clearInterval(poll);
      if (state.uploadXhr === xhr) state.uploadXhr = null;
      reject(new Error("Cancelado"));
    };
    xhr.send(body);
    refreshFsJobs(true);
  });
}

async function cancelFsJob() {
  if (!state.fsJobId) return;
  try {
    await api(`/api/v1/nas/jobs/${state.fsJobId}/cancel`, { method: "POST" });
    if (state.uploadXhr) state.uploadXhr.abort();
    await refreshFsJobs(true);
  } catch (err) {
    toast(err.message);
  }
}

function sourceLabel(job) {
  const sources = job.sources || [];
  if (!sources.length) return job.current_file || "Archivos";
  const names = sources.map((path) => String(path).split("/").filter(Boolean).pop() || path);
  if (names.length === 1) return names[0];
  return `${names[0]} + ${names.length - 1}`;
}

function renderTransfers() {
  const root = $("pane-copias");
  if (!root) return;
  const jobs = (state.fsQueue && state.fsQueue.jobs) || [];
  const active = jobs.filter((job) => job.status === "running" || job.status === "queued");
  const history = jobs.filter((job) => jobDone(job));
  const compact = (job) => {
    const id = job.id || job.job_id;
    const pct = Math.max(0, Math.min(100, Math.round(job.progress_percent || job.progress || 0)));
    return `<article class="card compact-job" data-fs-detail="${esc(id)}">
      <div class="row" style="justify-content:space-between">
        <div>
          <strong>${esc(sourceLabel(job))} → ${esc(job.destination || job.dest_dir || "Archivos")}</strong>
          <div class="muted">${transferVerb(job, false)} · ${fmtSpeed(job.current_speed_bps || job.avg_speed_bps || job.speed_bps || 0)}</div>
        </div>
        ${job.status === "running" || job.status === "queued" ? `<button type="button" class="icon-btn" data-fs-cancel="${esc(id)}" aria-label="Cancelar"><span class="material-symbols-rounded">close</span></button>` : ""}
      </div>
      ${bar(pct, 100)}
    </article>`;
  };
  root.innerHTML = `
    <div class="extract-hero">
      <strong>Transferencias del NAS</strong>
      <div class="muted">${fsBusyCount()} activas o en espera · se recuperan al recargar</div>
    </div>
    <div class="stack">${active.length ? active.map(compact).join("") : `<div class="muted">No hay transferencias en curso.</div>`}</div>
    <div class="row" style="margin:12px 0 8px">
      <h3 style="flex:1;margin:0">Historial</h3>
      <button type="button" class="btn small ghost" id="fs-clear" data-fs-clear="all">Limpiar historial</button>
    </div>
    <div class="stack">${history.length ? history.map(compact).join("") : `<div class="muted">Todavía no hay transferencias terminadas.</div>`}</div>
  `;
  root.querySelectorAll("[data-fs-detail]").forEach((card) => {
    card.onclick = (ev) => {
      if (ev.target.closest("[data-fs-cancel]")) return;
      state.activityDetail = { kind: "fs", id: card.dataset.fsDetail };
      renderActividad();
    };
  });
  root.querySelectorAll("[data-fs-toggle]").forEach((btn) => {
    btn.onclick = () => {
      const id = btn.dataset.fsToggle;
      if (state.fsExpanded.has(id)) state.fsExpanded.delete(id);
      else state.fsExpanded.add(id);
      renderTransfers();
    };
  });
  root.querySelectorAll("[data-fs-cancel]").forEach((btn) => {
    btn.onclick = () => cancelTransfer(btn.dataset.fsCancel);
  });
  root.querySelectorAll("[data-fs-open]").forEach((btn) => {
    btn.onclick = () => openTransferDest(btn.dataset.fsOpen);
  });
  root.querySelectorAll("[data-fs-clear]").forEach((btn) => {
    btn.onclick = () => clearTransferHistory();
  });
}

function renderActivityDetail() {
  const root = $("tab-actividad");
  const detail = state.activityDetail || {};
  if (detail.kind === "extract") {
    const job = ((state.extractQueue && state.extractQueue.jobs) || []).find((item) => (item.id || item.job_id) === detail.id);
    if (!job) {
      state.activityDetail = null;
      renderActividad();
      return;
    }
    root.innerHTML = `<div class="job-detail-screen">
      <div class="row"><button type="button" class="icon-btn" id="activity-detail-back" aria-label="Volver"><span class="material-symbols-rounded">arrow_back</span></button><h2 style="margin:0">Extracción</h2></div>
      ${job.status === "running" ? extractionActiveHtml(job) : job.status === "queued" ? extractionQueuedHtml(job) : extractionHistoryHtml(job)}
    </div>`;
  } else {
    const job = ((state.fsQueue && state.fsQueue.jobs) || []).find((item) => (item.id || item.job_id) === detail.id);
    if (!job) {
      state.activityDetail = null;
      renderActividad();
      return;
    }
    state.fsExpanded.add(job.id || job.job_id);
    root.innerHTML = `<div class="job-detail-screen">
      <div class="row"><button type="button" class="icon-btn" id="activity-detail-back" aria-label="Volver"><span class="material-symbols-rounded">arrow_back</span></button><h2 style="margin:0">${transferVerb(job, false)}</h2></div>
      ${transferCard(job)}
    </div>`;
  }
  $("activity-detail-back").onclick = () => { state.activityDetail = null; renderActividad(); };
  root.querySelectorAll("[data-extract-cancel]").forEach((btn) => { btn.onclick = () => cancelExtraction(btn.dataset.extractCancel); });
  root.querySelectorAll("[data-extract-open]").forEach((btn) => { btn.onclick = () => openExtractionDest(btn.dataset.extractOpen); });
  root.querySelectorAll("[data-fs-toggle]").forEach((btn) => { btn.onclick = () => renderActivityDetail(); });
  root.querySelectorAll("[data-fs-cancel]").forEach((btn) => { btn.onclick = () => cancelTransfer(btn.dataset.fsCancel); });
  root.querySelectorAll("[data-fs-open]").forEach((btn) => { btn.onclick = () => openTransferDest(btn.dataset.fsOpen); });
  root.querySelectorAll("[data-fs-clear]").forEach((btn) => { btn.onclick = () => clearTransferHistory(); });
}

function transferCard(job) {
  const id = job.id || job.job_id;
  const expanded = state.fsExpanded.has(id);
  const pct = Math.max(0, Math.min(100, Math.round(job.progress_percent || job.progress || 0)));
  const running = job.status === "running" || job.status === "queued";
  const failed = job.status === "failed" || job.status === "error";
  const canceled = job.status === "canceled" || job.status === "cancelled";
  const chip = running ? (job.status === "queued" ? "En cola" : transferVerb(job, true)) : failed ? "Error" : canceled ? "Cancelada" : "Completada";
  const chipCls = failed ? "error" : running ? "" : canceled ? "" : "ok";
  const dest = job.destination || job.dest_dir || "";
  return `<article class="extract-card transfer-card" data-fs-job="${esc(id)}">
    <div class="extract-row">
      <div class="grow">
        <span class="extract-chip ${chipCls}">${chip}</span>
        <strong>${esc(sourceLabel(job))} → ${esc(dest || "Archivos")}</strong>
        <div class="muted">${esc(job.current_file || job.current || job.message || "")}</div>
      </div>
    </div>
    <div class="extract-progress" aria-label="Progreso ${pct}%"><span style="width:${pct}%"></span></div>
    <div class="row transfer-meta"><strong>${pct}%</strong><span class="muted">${fmtSpeed(job.current_speed_bps || job.avg_speed_bps || job.speed_bps || 0)}</span><span class="muted">${fmtBytes(job.bytes_done || 0)} / ${fmtBytes(job.bytes_total || 0)}</span></div>
    ${expanded ? transferDetails(job) : ""}
    <div class="row">
      <button type="button" class="btn small ghost" data-fs-toggle="${esc(id)}">${expanded ? "Menos detalles" : "Más detalles"}</button>
      ${running ? `<button type="button" class="btn small danger" data-fs-cancel="${esc(id)}">Cancelar</button>` : `<button type="button" class="btn small" data-fs-open="${esc(dest)}">Abrir destino</button><button type="button" class="btn small ghost" data-fs-clear="${esc(id)}">Limpiar historial</button>`}
    </div>
    ${job.error && failed ? `<div class="error">${esc(job.error)}</div>` : ""}
  </article>`;
}

function transferDetails(job) {
  const remainingFiles = Math.max(0, (job.files_total || 0) - (job.files_done || 0));
  const remainingBytes = Math.max(0, (job.bytes_total || 0) - (job.bytes_done || 0));
  const eta = job.eta_seconds ? fmtEta(Math.max(0, (job.bytes_total || 0) - (job.bytes_done || 0)), job.current_speed_bps || job.avg_speed_bps || 0) : "—";
  return `<div class="speed-panel">
    ${speedGraphSvg(job)}
    <div class="speed-rows">
      <div><span>Archivo actual</span><strong>${esc(job.current_file || job.current || "—")}</strong></div>
      <div><span>Origen</span><strong>${esc((job.sources || []).join(", ") || "—")}</strong></div>
      <div><span>Destino</span><strong>${esc(job.destination || job.dest_dir || "—")}</strong></div>
      <div><span>Elementos restantes</span><strong>${remainingFiles} de ${job.files_total || 0} archivos · ${fmtBytes(remainingBytes)}</strong></div>
      <div><span>Tiempo restante estimado</span><strong>${esc(eta)}</strong></div>
      <div><span>Velocidad promedio</span><strong>${fmtSpeed(job.avg_speed_bps || 0)}</strong></div>
      <div><span>Velocidad máxima</span><strong>${fmtSpeed(job.peak_speed_bps || 0)}</strong></div>
    </div>
  </div>`;
}

function speedGraphSvg(job) {
  const samples = job.speed_history || [];
  const peak = Math.max(job.peak_speed_bps || 0, ...samples.map((sample) => sample.bps || 0), 1);
  const current = job.current_speed_bps || job.speed_bps || 0;
  const width = 640;
  const height = 180;
  const padX = 8;
  const padY = 16;
  const innerW = width - padX * 2;
  const innerH = height - padY * 2;
  const points = samples.length ? samples : [{ t: 0, bps: current }];
  const coords = points.map((sample, index) => {
    const x = padX + (points.length === 1 ? innerW : (index / (points.length - 1)) * innerW);
    const y = padY + innerH - ((sample.bps || 0) / peak) * innerH;
    return [x, y];
  });
  const line = coords.map((pair, index) => `${index ? "L" : "M"}${pair[0].toFixed(1)},${pair[1].toFixed(1)}`).join(" ");
  const area = `${line} L${(padX + innerW).toFixed(1)},${(padY + innerH).toFixed(1)} L${padX},${(padY + innerH).toFixed(1)} Z`;
  const grids = [0.25, 0.5, 0.75, 1].map((step) => {
    const y = padY + innerH - step * innerH;
    return `<line x1="${padX}" y1="${y}" x2="${padX + innerW}" y2="${y}" class="speed-grid"></line>`;
  }).join("");
  return `<div class="speed-graph">
    <div class="speed-graph-head"><strong>Velocidad: ${fmtSpeed(current)}</strong><span class="muted">máx. ${fmtSpeed(peak)}</span></div>
    <svg viewBox="0 0 ${width} ${height}" role="img" aria-label="Historial de velocidad">
      <defs>
        <linearGradient id="speed-fill-${esc(job.id || job.job_id)}" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stop-color="#C1C1FF" stop-opacity="0.45"></stop>
          <stop offset="100%" stop-color="#C1C1FF" stop-opacity="0.04"></stop>
        </linearGradient>
      </defs>
      ${grids}
      <path d="${area}" fill="url(#speed-fill-${esc(job.id || job.job_id)})"></path>
      <path d="${line}" fill="none" stroke="#C1C1FF" stroke-width="3" stroke-linejoin="round" stroke-linecap="round"></path>
    </svg>
  </div>`;
}

async function cancelTransfer(id) {
  try {
    await api(`/api/v1/nas/jobs/${encodeURIComponent(id)}/cancel`, { method: "POST" });
    if (state.uploadXhr) state.uploadXhr.abort();
    await refreshFsJobs(true);
  } catch (err) {
    toast(err.message);
  }
}

async function clearTransferHistory() {
  try {
    state.fsQueue = await api("/api/v1/nas/jobs/clear", { method: "POST" });
    renderActivityBadge();
    renderTransferBanner();
    renderActividad();
  } catch (err) {
    toast(err.message);
  }
}

function openTransferDest(dest) {
  const parts = String(dest || "").split("/").filter(Boolean);
  setTab("nas");
  openNas(parts.join("/"));
}

function downloadSelected() {
  selectedNasItems().filter((e) => !e.is_dir).forEach((e) => {
    const a = document.createElement("a");
    a.href = mediaUrl(e.path, true);
    a.download = e.name;
    a.click();
  });
}

function openActionScreen({ title, primary, body, danger }) {
  $("action-title").textContent = title;
  $("action-primary").textContent = primary || "Aceptar";
  $("action-primary").classList.toggle("danger", !!danger);
  $("action-body").innerHTML = body || "";
  $("action-modal").classList.remove("hidden");
  pushAppHistory({ screen: title });
  return new Promise((resolve) => { state.actionReturn = resolve; });
}

function closeActionScreen(ok) {
  $("action-modal").classList.add("hidden");
  const done = state.actionReturn;
  state.actionReturn = null;
  if (done) done(!!ok);
}

function askConfirm(title, message, items) {
  const list = (items || []).map((item) => `<div class="item"><strong>${esc(String(item).split("/").pop())}</strong></div>`).join("");
  return openActionScreen({
    title,
    primary: "Eliminar",
    danger: true,
    body: `<p>${esc(message)}</p><div class="list">${list}</div>`,
  });
}

function askConflict(conflicts) {
  return new Promise(async (resolve) => {
    const ok = await openActionScreen({
      title: `Ya existe «${conflicts[0].name}»`,
      primary: "Continuar",
      body: `
        <p class="muted">${conflicts.length} conflicto${conflicts.length === 1 ? "" : "s"} en esta carpeta.</p>
        <div class="choice-list" id="conflict-choices">
          <button type="button" class="choice" data-conflict="overwrite">Reemplazar</button>
          <button type="button" class="choice active" data-conflict="rename">Conservar ambos</button>
          <button type="button" class="choice" data-conflict="skip">Omitir</button>
        </div>
        <label class="check"><input type="checkbox" id="conflict-all" checked> Aplicar a todos</label>`,
    });
    if (!ok) { resolve(""); return; }
    const active = document.querySelector("#conflict-choices .choice.active");
    resolve((active && active.dataset.conflict) || "rename");
  }).then((value) => value);
  setTimeout(() => {
    document.querySelectorAll("#conflict-choices .choice").forEach((btn) => {
      btn.onclick = () => {
        document.querySelectorAll("#conflict-choices .choice").forEach((el) => el.classList.remove("active"));
        btn.classList.add("active");
      };
    });
  }, 20);
}

function openRenameScreen(path, name) {
  const dot = name.lastIndexOf(".");
  const stem = dot > 0 ? name.slice(0, dot) : name;
  openActionScreen({
    title: "Renombrar",
    primary: "Guardar",
    body: `<label>Nombre<input class="field" id="rename-name" value="${esc(name)}"></label><p class="muted" id="rename-preview">${esc(name)}</p>`,
  }).then(async (ok) => {
    if (!ok) return;
    const next = $("rename-name") ? $("rename-name").value.trim() : "";
    if (!next) return;
    const parent = path.split("/").slice(0, -1).join("/");
    try {
      await api("/api/v1/nas/rename", { method: "POST", json: { from: path, to: [parent, next].filter(Boolean).join("/") } });
      openNas(state.nasPath, true);
    } catch (err) { toast(err.message); }
  });
  setTimeout(() => {
    const input = $("rename-name");
    if (!input) return;
    input.focus();
    input.setSelectionRange(0, stem.length);
    input.oninput = () => { if ($("rename-preview")) $("rename-preview").textContent = input.value; };
  }, 30);
}

function openMkdirScreen() {
  openActionScreen({
    title: "Nueva carpeta",
    primary: "Crear",
    body: `<label>Nombre<input class="field" id="mkdir-name" placeholder="Nombre de la carpeta"></label>`,
  }).then(async (ok) => {
    if (!ok) return;
    const name = $("mkdir-name") ? $("mkdir-name").value.trim() : "";
    if (!name) return;
    try {
      await api("/api/v1/nas/mkdir", { method: "POST", json: { path: [state.nasPath, name].filter(Boolean).join("/") } });
      openNas(state.nasPath, true);
    } catch (err) { toast(err.message); }
  });
}

function openSortScreen() {
  openActionScreen({
    title: "Ordenar",
    primary: "Aplicar",
    body: `<div class="choice-list" id="sort-choices">
      ${[["name","Nombre"],["size","Tamaño"],["modified","Fecha"],["type","Tipo"]].map(([id, label]) => `<button type="button" class="choice ${state.nasSort === id ? "active" : ""}" data-sort="${id}">${label}</button>`).join("")}
      <button type="button" class="choice ${state.nasSortDir === "asc" ? "active" : ""}" data-dir="asc">Ascendente</button>
      <button type="button" class="choice ${state.nasSortDir === "desc" ? "active" : ""}" data-dir="desc">Descendente</button>
    </div>`,
  }).then((ok) => {
    if (!ok) return;
    const sort = document.querySelector("#sort-choices [data-sort].active");
    const dir = document.querySelector("#sort-choices [data-dir].active");
    if (sort) state.nasSort = sort.dataset.sort;
    if (dir) state.nasSortDir = dir.dataset.dir;
    localStorage.setItem("kitsu-sort", state.nasSort);
    localStorage.setItem("kitsu-sort-dir", state.nasSortDir);
    renderNasList();
  });
  setTimeout(() => {
    document.querySelectorAll("#sort-choices .choice").forEach((btn) => {
      btn.onclick = () => {
        const group = btn.dataset.sort ? "[data-sort]" : "[data-dir]";
        document.querySelectorAll(`#sort-choices ${group}`).forEach((el) => el.classList.remove("active"));
        btn.classList.add("active");
      };
    });
  }, 20);
}

function openItemActions(path, name) {
  const entry = ((state.nas && state.nas.entries) || []).find((e) => e.path === path) || { path, name, is_dir: false };
  openActionScreen({
    title: name || "Acciones",
    primary: "Cerrar",
    body: `<div class="choice-list">
      <button type="button" class="choice" data-item-act="open">Abrir</button>
      ${mediaKind(name) ? `<button type="button" class="choice" data-item-act="cast">Emitir</button>` : ""}
      ${!entry.is_dir && isArchiveName(name) ? `<button type="button" class="choice" data-item-act="extract">Descomprimir</button>` : ""}
      ${entry.is_dir ? "" : `<button type="button" class="choice" data-item-act="download">Descargar</button>`}
      <button type="button" class="choice" data-item-act="rename">Renombrar</button>
      <button type="button" class="choice" data-item-act="copy">Copiar</button>
      <button type="button" class="choice" data-item-act="cut">Cortar</button>
      <button type="button" class="choice" data-item-act="delete">Eliminar</button>
      <button type="button" class="choice" data-item-act="details">Detalles</button>
    </div>`,
  });
  setTimeout(() => {
    document.querySelectorAll("[data-item-act]").forEach((btn) => {
      btn.onclick = async () => {
        const act = btn.dataset.itemAct;
        closeActionScreen(false);
        if (act === "open") {
          if (entry.is_dir) openNas(path);
          else if (mediaKind(name)) {
            if (mediaKind(name) === "video") requestAppFullscreen();
            playMedia(path, name);
          }
        } else if (act === "cast") openCast(path, name);
        else if (act === "extract") openExtract(path, name);
        else if (act === "download") { const a = document.createElement("a"); a.href = mediaUrl(path, true); a.click(); }
        else if (act === "rename") openRenameScreen(path, name);
        else if (act === "copy" || act === "cut") {
          state.nasSelected = new Set([path]);
          setClipboard(act === "cut" ? "cut" : "copy");
        } else if (act === "delete") {
          if (await askConfirm("Eliminar", "¿Eliminar este elemento?", [path])) {
            await api(`/api/v1/nas/entry?path=${encodeURIComponent(path)}`, { method: "DELETE" });
            openNas(state.nasPath, true);
          }
        } else if (act === "details") {
          openItemDetails(entry);
        }
      };
    });
  }, 20);
}

function openSelectionMore() {
  openActionScreen({
    title: "Selección",
    primary: "Cerrar",
    body: `<div class="choice-list">
      <button type="button" class="choice" id="sel-all">Seleccionar todo</button>
      <button type="button" class="choice" id="sel-invert">Invertir selección</button>
    </div>`,
  });
  setTimeout(() => {
    if ($("sel-all")) $("sel-all").onclick = () => {
      visibleNasEntries().forEach((e) => state.nasSelected.add(e.path));
      closeActionScreen(false);
      renderNasList();
    };
    if ($("sel-invert")) $("sel-invert").onclick = () => {
      visibleNasEntries().forEach((e) => {
        if (state.nasSelected.has(e.path)) state.nasSelected.delete(e.path);
        else state.nasSelected.add(e.path);
      });
      closeActionScreen(false);
      renderNasList();
    };
  }, 20);
}

function renderPlayerChoiceLists() {
  const tracks = state.playerTracks || {};
  const audio = tracks.audio_tracks || [];
  if ($("player-audio-list")) {
    $("player-audio-list").innerHTML = (audio.length ? audio : [{ index: 0, label: "Audio" }]).map((track) =>
      `<button type="button" class="choice ${String(track.index) === String($("player-stage-audio").value || "0") ? "active" : ""}" data-audio="${track.index}">${audioChoiceHtml(track)}</button>`
    ).join("");
    $("player-audio-list").querySelectorAll("[data-audio]").forEach((btn) => {
      btn.onclick = () => {
        $("player-stage-audio").value = btn.dataset.audio;
        $("player-audio").value = btn.dataset.audio;
        renderPlayerChoiceLists();
        renderMediaMeta();
        if (state.playerStarted) {
          loadPlayerStream(playerRealTime());
          applySubtitle();
        }
      };
    });
  }
  if ($("player-subs-list")) {
    const subs = tracks.subtitle_tracks || [];
    $("player-subs-list").innerHTML = `<button type="button" class="choice ${!$("player-stage-subs").value ? "active" : ""}" data-sub="">Ninguno</button>` +
      subs.map((track, index) => `<button type="button" class="choice ${String(index) === String($("player-stage-subs").value) ? "active" : ""}" data-sub="${index}" ${track.playable === false ? "disabled" : ""}>${subtitleChoiceHtml(track)}</button>`).join("");
    $("player-subs-list").querySelectorAll("[data-sub]").forEach((btn) => {
      btn.onclick = () => {
        $("player-stage-subs").value = btn.dataset.sub;
        $("player-subs").value = btn.dataset.sub;
        renderPlayerChoiceLists();
        renderMediaMeta();
        prewarmSelectedSubtitle();
        if (state.playerStarted) applySubtitle();
      };
    });
  }
  document.querySelectorAll("#player-mode-list [data-mode]").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.mode === ($("player-stage-mode").value || "remux"));
  });
  renderMediaMeta();
}

function openPlayerStylePanel() {
  $("player-tracks-panel").classList.add("hidden");
  $("player-style-panel").classList.remove("hidden");
  fillSubtitleFontList();
  state.playerPanelReturn = "player-subs-btn";
  pushPlayerPanelHistory();
  syncPlayerPanelOpen();
  showPlayerHud(true);
}

function closePlayerStylePanel() {
  if ($("player-style-panel")) $("player-style-panel").classList.add("hidden");
  syncPlayerPanelOpen();
  if (!playerPanelOpen()) clearPlayerPanelHistory();
}

function fillSubtitleFontList() {
  const fonts = [
    ["Noto Sans", '"Noto Sans", Roboto, system-ui, sans-serif'],
    ["Roboto", "Roboto, sans-serif"],
    ["Inter", "Inter, sans-serif"],
    ["Atkinson Hyperlegible", '"Atkinson Hyperlegible", sans-serif'],
    ["Lexend", "Lexend, sans-serif"],
    ["Fira Sans", '"Fira Sans", sans-serif'],
    ["Roboto Mono", '"Roboto Mono", monospace'],
    ["Noto Sans Mono", '"Noto Sans Mono", monospace'],
  ];
  $("sub-font-list").innerHTML = fonts.map(([name]) => `<button type="button" class="choice ${state.subStyle.font === name ? "active" : ""}" data-font="${esc(name)}">${esc(name)}</button>`).join("");
  $("sub-font-list").querySelectorAll("[data-font]").forEach((btn) => {
    btn.onclick = () => {
      state.subStyle.font = btn.dataset.font;
      saveSubStyle();
      fillSubtitleFontList();
    };
  });
}

function bindSubtitleStyleControls() {
  const map = [
    ["sub-size", "size", "sub-size-label", (v) => `${v}%`],
    ["sub-outline", "outline", null, null],
    ["sub-box", "box", "sub-box-label", (v) => `${v}%`],
    ["sub-pos", "pos", "sub-pos-label", (v) => `${v}%`],
  ];
  map.forEach(([id, key, label, fmt]) => {
    if (!$(id)) return;
    $(id).value = state.subStyle[key];
    if (label) $(label).textContent = fmt(state.subStyle[key]);
    $(id).oninput = () => {
      state.subStyle[key] = Number($(id).value);
      if (label) $(label).textContent = fmt(state.subStyle[key]);
      saveSubStyle();
    };
  });
  if ($("sub-color")) {
    $("sub-color").value = state.subStyle.color;
    $("sub-color").oninput = () => { state.subStyle.color = $("sub-color").value; saveSubStyle(); };
  }
  if ($("sub-bold")) {
    $("sub-bold").checked = !!state.subStyle.bold;
    $("sub-bold").onchange = () => { state.subStyle.bold = $("sub-bold").checked; saveSubStyle(); };
  }
  if ($("sub-delay")) {
    $("sub-delay").value = state.subStyle.delay;
    $("sub-delay").onchange = () => { state.subStyle.delay = Number($("sub-delay").value) || 0; saveSubStyle(); renderPlayerSubs(); };
  }
  if ($("sub-file-style")) {
    $("sub-file-style").checked = !!state.subStyle.fileStyle;
    $("sub-file-style").onchange = () => { state.subStyle.fileStyle = $("sub-file-style").checked; saveSubStyle(); };
  }
}

function saveSubStyle() {
  localStorage.setItem("kitsu-sub-style", JSON.stringify(state.subStyle));
  applySubtitleStyle();
}

function applySubtitleStyle() {
  const style = state.subStyle || loadSubStyle();
  const root = document.documentElement;
  const fonts = {
    "Noto Sans": '"Noto Sans", Roboto, system-ui, sans-serif',
    Roboto: "Roboto, sans-serif",
    Inter: "Inter, sans-serif",
    "Atkinson Hyperlegible": '"Atkinson Hyperlegible", sans-serif',
    Lexend: "Lexend, sans-serif",
    "Fira Sans": '"Fira Sans", sans-serif',
    "Roboto Mono": '"Roboto Mono", monospace',
    "Noto Sans Mono": '"Noto Sans Mono", monospace',
  };
  root.style.setProperty("--sub-font", fonts[style.font] || fonts["Noto Sans"]);
  root.style.setProperty("--sub-scale", String((style.size || 100) / 100));
  root.style.setProperty("--sub-color", style.color || "#fff");
  root.style.setProperty("--sub-weight", style.bold ? "700" : "400");
  root.style.setProperty("--sub-box", String((style.box || 0) / 100));
  root.style.setProperty("--sub-pos", `${style.pos || 12}%`);
  const outline = Number(style.outline) || 0;
  root.style.setProperty("--sub-outline", outline ? `0 0 ${outline}px #000, 0 1px 2px #000, 1px 1px 0 #000, -1px -1px 0 #000` : "none");
}

function flashPlayer(text) {
  const el = $("player-flash");
  if (!el) return;
  el.textContent = text;
  el.classList.remove("hidden");
  clearTimeout(flashPlayer._t);
  flashPlayer._t = setTimeout(() => el.classList.add("hidden"), 600);
}

function hudHasRemoteFocus() {
  const hud = $("player-hud");
  return !!(hud && document.activeElement && hud.contains(document.activeElement) && document.documentElement.classList.contains("tv-nav"));
}

function closePlayerSubpanels() {
  let closed = false;
  if ($("player-panel-ficha") && state.panelFichaOpen) {
    state.panelFichaOpen = false;
    renderMediaMeta();
    return true;
  }
  if ($("player-style-panel") && !$("player-style-panel").classList.contains("hidden")) {
    closePlayerStylePanel();
    closed = true;
  }
  if ($("player-tracks-panel") && !$("player-tracks-panel").classList.contains("hidden")) {
    closePlayerTracksPanel();
    closed = true;
  }
  if ($("cast-modal") && !$("cast-modal").classList.contains("hidden")) {
    closeCast();
    closed = true;
  }
  if ($("player-goto-box") && !$("player-goto-box").classList.contains("hidden")) {
    $("player-goto-box").classList.add("hidden");
    closed = true;
  }
  return closed;
}

function handlePlayerBack(ev) {
  if (!playerIsOpen()) return false;
  if (ev && typeof ev.preventDefault === "function") {
    ev.preventDefault();
    ev.stopPropagation?.();
    ev.stopImmediatePropagation?.();
  }
  const fromPop = !!(ev && ev.type === "popstate");
  const now = Date.now();
  if (now - (state.playerBackAt || 0) < 450) {
    if (fromPop && playerIsOpen()) pushPlayerHistory();
    return true;
  }
  state.playerBackAt = now;
  if (closePlayerSubpanels()) {
    restorePlayerPanelFocus();
    if (fromPop) pushPlayerHistory();
    else clearPlayerPanelHistory();
    return true;
  }
  if (preplayOpen() && state.fichaOpen) {
    state.fichaOpen = false;
    renderMediaMeta();
    if (fromPop) pushPlayerHistory();
    return true;
  }
  const stage = $("player-stage");
  const playing = stage && !stage.classList.contains("hidden");
  if (playing && !stage.classList.contains("hud-hidden")) {
    hidePlayerHudForced();
    state.playerHudBackAt = now;
    if (fromPop) pushPlayerHistory();
    return true;
  }
  closePlayer();
  return true;
}

function onAppKeydown(ev) {
  const code = ev.keyCode || ev.which;
  if (playerIsOpen() && playerBackKey(ev)) {
    const tag = (ev.target && ev.target.tagName) || "";
    const typing = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
    if (!(ev.key === "Backspace" && typing)) {
      enableTvMode();
      ev.preventDefault();
      ev.stopPropagation();
      ev.stopImmediatePropagation();
      handlePlayerBack(ev);
      return;
    }
  }
  if (code === 461 || ev.key === "GoBack" || ev.key === "BrowserBack") {
    enableTvMode();
    ev.preventDefault();
    handleAppBack();
    return;
  }
  if (["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(ev.key) || (code >= 412 && code <= 417)) enableTvMode();
  if (preplayOpen() && onPreplayKeydown(ev)) return;
  if (!$("player-stage").classList.contains("hidden") && onPlayerKeydown(ev)) return;
  if (code === 405) {
    ev.preventDefault();
    state.nasSelecting = true;
    renderNasList();
    return;
  }
  if (code === 404) {
    ev.preventDefault();
    $("view-toggle").click();
    return;
  }
  if (["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(ev.key) && (state.tvMode || document.documentElement.classList.contains("tv-nav"))) {
    if (ev.target && ["INPUT", "TEXTAREA", "SELECT"].includes(ev.target.tagName) && ev.target.type !== "range") return;
    ev.preventDefault();
    document.documentElement.classList.add("tv-nav");
    moveSpatialFocus({ ArrowLeft: "left", ArrowRight: "right", ArrowUp: "up", ArrowDown: "down" }[ev.key]);
    return;
  }
  if (ev.key === "Escape") {
    if (state.systemStatusOpen) {
      closeSystemStatus(true);
      return;
    }
    if (state.liveUsersOpen) {
      closeLiveUsers(true);
      return;
    }
    if (state.nasSelected.size || state.nasSelecting) {
      clearNasSelection();
      return;
    }
  }
  if ((ev.ctrlKey || ev.metaKey) && state.tab === "nas" && $("player").classList.contains("hidden")) {
    if (ev.key === "a" || ev.key === "A") {
      ev.preventDefault();
      visibleNasEntries().forEach((e) => state.nasSelected.add(e.path));
      state.nasSelecting = true;
      renderNasList();
    } else if (ev.key === "c" || ev.key === "C") {
      ev.preventDefault();
      setClipboard("copy");
    } else if (ev.key === "x" || ev.key === "X") {
      ev.preventDefault();
      setClipboard("cut");
    } else if (ev.key === "v" || ev.key === "V") {
      ev.preventDefault();
      pasteClipboard();
    }
  }
  if (ev.key === "F2" && state.nasSelected.size === 1) {
    ev.preventDefault();
    $("select-rename").click();
  }
  if (ev.key === "Delete" && state.nasSelected.size) {
    ev.preventDefault();
    deleteSelected();
  }
}

function handleAppBack() {
  if (!$("player").classList.contains("hidden")) {
    handlePlayerBack();
    return;
  }
  if (state.systemStatusOpen) {
    closeSystemStatus(true);
    return;
  }
  if (state.liveUsersOpen) {
    closeLiveUsers(true);
    return;
  }
  if (closeTopScreen()) return;
  if ($("drive-screen") && !$("drive-screen").classList.contains("hidden")) {
    $("drive-screen").classList.add("hidden");
    return;
  }
  if (state.tab === "colas" && state.queueEdit) {
    closeQueueEditor();
    return;
  }
  if (state.tab === "colas" && state.queueDetailId) {
    if (state.queueDetailTab === "cola" && state.queueDetailPath) {
      queueDetailGoUp();
      return;
    }
    closeQueueDetail();
    return;
  }
  if (state.tab === "actividad" && state.activityDetail) {
    state.activityDetail = null;
    renderActividad();
    return;
  }
  if (state.tab === "drives" && (state.cloudEdit || state.cloudLevel !== "providers")) {
    if (state.cloudEdit) {
      state.cloudEdit = "";
      state.cloudAdding = false;
      state.cloudLevel = state.cloudEditReturn || "providers";
    } else if (state.cloudLevel === "browse") {
      leaveCloudBrowse(cloudHomeLevel(state.drives.source));
    } else {
      leaveCloudBrowse("providers");
    }
    renderDrives();
    return;
  }
  if (state.nasSelected.size || state.nasSelecting) {
    clearNasSelection();
    return;
  }
  if (state.tab === "nas" && state.nasPath) {
    const parts = state.nasPath.split("/").filter(Boolean);
    parts.pop();
    openNas(parts.join("/"));
    return;
  }
  history.back();
}

function spatialScope() {
  if (preplayOpen()) return $("player-setup");
  const stage = $("player-stage");
  if (stage && !stage.classList.contains("hidden")) {
    const style = $("player-style-panel");
    const tracks = $("player-tracks-panel");
    const cast = $("cast-modal");
    if (style && !style.classList.contains("hidden")) return style;
    if (tracks && !tracks.classList.contains("hidden")) return tracks;
    if (cast && !cast.classList.contains("hidden")) return cast;
    return stage;
  }
  const cast = $("cast-modal");
  if (cast && !cast.classList.contains("hidden")) return cast;
  if (state.liveUsersOpen && $("live-users-screen")) return $("live-users-screen");
  if (state.systemStatusOpen && $("system-status-screen")) return $("system-status-screen");
  return document;
}

function moveSpatialFocus(dir, root) {
  const scope = root || spatialScope();
  const nodes = [...scope.querySelectorAll("button, a, [tabindex='0'], input, select")].filter((el) => {
    const rect = el.getBoundingClientRect();
    const style = getComputedStyle(el);
    return rect.width > 0 && rect.height > 0 && style.visibility !== "hidden" && !el.disabled && !el.closest(".hidden");
  });
  const current = document.activeElement && nodes.includes(document.activeElement) ? document.activeElement : nodes[0];
  if (!current) return;
  const from = current.getBoundingClientRect();
  const cx = from.left + from.width / 2;
  const cy = from.top + from.height / 2;
  let best = null;
  let bestScore = Infinity;
  nodes.forEach((el) => {
    if (el === current) return;
    const rect = el.getBoundingClientRect();
    const x = rect.left + rect.width / 2;
    const y = rect.top + rect.height / 2;
    const dx = x - cx;
    const dy = y - cy;
    if (dir === "left" && dx >= -4) return;
    if (dir === "right" && dx <= 4) return;
    if (dir === "up" && dy >= -4) return;
    if (dir === "down" && dy <= 4) return;
    const primary = dir === "left" || dir === "right" ? Math.abs(dx) : Math.abs(dy);
    const secondary = dir === "left" || dir === "right" ? Math.abs(dy) : Math.abs(dx);
    const score = primary + 2 * secondary;
    if (score < bestScore) {
      bestScore = score;
      best = el;
    }
  });
  if (best) {
    document.querySelectorAll(".tv-focus").forEach((el) => el.classList.remove("tv-focus"));
    best.classList.add("tv-focus");
    best.focus();
    best.scrollIntoView({ block: "nearest", behavior: "smooth" });
  } else if (dir === "down" || dir === "up") {
    window.scrollBy({ top: dir === "down" ? 120 : -120, behavior: "smooth" });
  }
}

function onCursorStateChange(ev) {
  const visible = !(ev && ev.detail && ev.detail.visibility === false);
  document.documentElement.classList.toggle("tv-pointer", visible);
  if (visible) document.documentElement.classList.remove("tv-nav");
}

window.addEventListener("gamepadconnected", enableTvMode);

async function openItemDetails(entry) {
  openActionScreen({
    title: "Detalles",
    primary: "Cerrar",
    body: `<p><strong>${esc(entry.name)}</strong></p><p class="muted">${esc(entry.path)}</p><p id="detail-size">${entry.is_dir ? `<span class="spinner" style="display:inline-block;width:18px;height:18px;vertical-align:middle"></span>` : fmtBytes(entry.size)}</p><p class="muted">${formatModified(entry.modified)}</p>`,
  });
  if (!entry.is_dir) return;
  try {
    const info = await api(`/api/v1/nas/info?path=${encodeURIComponent(entry.path)}`);
    if ($("detail-size")) $("detail-size").textContent = `${fmtBytes(info.size)} · ${info.files || 0} archivos · ${info.folders || 0} carpetas`;
  } catch (err) {
    if ($("detail-size")) $("detail-size").textContent = err.message;
  }
}

function openDriveMenu(path, name, serial, power) {
  const powerAction = power === "standby"
    ? `<button type="button" class="choice" data-drive-act="wake">Despertar disco</button>`
    : `<button type="button" class="choice" data-drive-act="sleep">Dormir disco</button>`;
  openActionScreen({
    title: name || path,
    primary: "Cerrar",
    body: `<div class="choice-list">
      <button type="button" class="choice" data-drive-act="smart">Reporte SMART</button>
      ${powerAction}
      <button type="button" class="choice" data-drive-act="unmount">Desmontar de forma segura</button>
      <button type="button" class="choice" data-drive-act="reindex">Actualizar catálogo offline</button>
    </div>`,
  });
  setTimeout(() => {
    document.querySelectorAll("[data-drive-act]").forEach((btn) => {
      btn.onclick = async () => {
        const act = btn.dataset.driveAct;
        closeActionScreen(false);
        if (act === "smart") openSmartReport(path, name);
        else if (act === "sleep") runDriveAction(path, "standby");
        else if (act === "wake") runDriveAction(path, "wake");
        else if (act === "unmount") confirmUnmount(path, name);
        else if (act === "reindex") {
          if (!serial) {
            toast("Todavía no hay número de serie para este disco");
            return;
          }
          try {
            await api(`/api/v1/nas/catalog/${encodeURIComponent(serial)}/reindex`, { method: "POST" });
            toast("Actualizando el catálogo offline");
            await refreshNas();
            renderNas();
          } catch (err) {
            toast(err.message);
          }
        }
      };
    });
  }, 20);
}

function catalogDrive(serial) {
  return ((state.catalog && state.catalog.drives) || []).find((drive) => drive.serial === serial) || null;
}

function openOfflineDriveMenu(serial) {
  const drive = catalogDrive(serial) || { serial };
  openActionScreen({
    title: drive.last_label || serial,
    primary: "Cerrar",
    body: `<div class="choice-list">
      <button type="button" class="choice" data-offline-act="info">Info del disco</button>
      <button type="button" class="choice" data-offline-act="forget">Olvidar disco del catálogo</button>
    </div>`,
  });
  setTimeout(() => {
    document.querySelectorAll("[data-offline-act]").forEach((btn) => {
      btn.onclick = async () => {
        const act = btn.dataset.offlineAct;
        closeActionScreen(false);
        if (act === "info") {
          openActionScreen({
            title: "Info del disco",
            primary: "Cerrar",
            body: `<p><strong>${esc(drive.last_label || drive.last_mount_name || "Disco")}</strong></p>
              <p>S/N ${esc(drive.serial || serial)}</p>
              <p>Modelo: ${esc(drive.model || "Desconocido")}</p>
              <p>Última vez visto: ${esc(drive.last_seen ? formatModified(drive.last_seen) : "—")}</p>`,
          });
        } else if (act === "forget") {
          try {
            await api(`/api/v1/nas/catalog/${encodeURIComponent(serial)}`, { method: "DELETE" });
            toast("Disco olvidado del catálogo");
            await refreshNas();
            renderNas();
          } catch (err) {
            toast(err.message);
          }
        }
      };
    });
  }, 20);
}

async function runDriveAction(path, action) {
  const drive = ((state.nas && state.nas.drives) || []).find((item) => item.path === path);
  const name = (drive && drive.name) || path;
  if (action === "standby") toast(`Durmiendo ${name}…`);
  if (action === "wake") toast(`Despertando ${name}…`);
  try {
    const data = await api(`/api/v1/nas/drives/${encodeURIComponent(path)}/${action}`, { method: "POST" });
    if (action === "standby") toast(`${name} está dormido`);
    else if (action === "wake") toast(`${name} está despierto`);
    else toast(data.message || "Listo");
    await refreshNas();
    renderNas();
  } catch (err) {
    toast(err.message);
  }
}

function confirmUnmount(path, name) {
  const screen = $("drive-screen");
  screen.innerHTML = `
    <div class="row"><button type="button" class="icon-btn" id="drive-screen-back" aria-label="Volver"><span class="material-symbols-rounded">arrow_back</span></button><h2 style="margin:0">Desmontar seguro</h2></div>
    <div class="card">
      <p>Se sincronizará <strong>${esc(name || path)}</strong>, se desmontará y se intentará dejar el disco en reposo.</p>
      <button type="button" class="btn danger" id="drive-unmount-ok">Desmontar</button>
    </div>`;
  screen.classList.remove("hidden");
  $("drive-screen-back").onclick = () => screen.classList.add("hidden");
  $("drive-unmount-ok").onclick = async () => {
    screen.classList.add("hidden");
    await runDriveAction(path, "unmount");
  };
}

async function openSmartReport(path, name) {
  const screen = $("drive-screen");
  screen.innerHTML = `<div class="row"><button type="button" class="icon-btn" id="drive-screen-back" aria-label="Volver"><span class="material-symbols-rounded">arrow_back</span></button><h2 style="margin:0">SMART · ${esc(name || path)}</h2></div><div class="preplay-spin"><span class="spinner"></span></div>`;
  screen.classList.remove("hidden");
  $("drive-screen-back").onclick = () => screen.classList.add("hidden");
  try {
    const report = await api(`/api/v1/nas/drives/${encodeURIComponent(path)}/smart`);
    const health = report.health === "good" ? "Buena" : report.health === "caution" ? "Precaución" : report.health === "bad" ? "Crítica" : "Desconocida";
    const rows = (report.attributes || []).map((attr) => `<tr>
      <td>${esc(attr.id_hex || attr.id)}</td>
      <td>${esc(attr.name)}</td>
      <td>${attr.current ?? "—"}</td>
      <td>${attr.worst ?? "—"}</td>
      <td>${attr.threshold ?? "—"}</td>
      <td>${esc(attr.raw_string || attr.raw_value || "—")}</td>
      <td class="${attr.status === "fail" ? "smart-fail" : attr.status === "warn" ? "smart-warn" : "smart-ok"}">${esc(attr.status || "")}</td>
    </tr>`).join("");
    screen.innerHTML = `
      <div class="row"><button type="button" class="icon-btn" id="drive-screen-back" aria-label="Volver"><span class="material-symbols-rounded">arrow_back</span></button><h2 style="margin:0">SMART · ${esc(name || path)}</h2></div>
      <div class="card">
        <div class="row" style="justify-content:space-between"><strong>${esc(report.model || "Disco")}</strong>${driveTempPill(report)}</div>
        <div class="muted">${esc(report.device || "")} · ${esc(report.serial || "sin serie")} · ${esc(report.firmware || "")}</div>
        <div class="muted">${fmtBytes(report.capacity_bytes || 0)} · ${esc(report.interface || "")} · ${esc(report.rotation_rate || "")}</div>
        <p>Salud: <strong>${health}</strong> · Energía: ${report.power_state === "standby" ? "En reposo" : report.power_state === "active" ? "Activo" : "Desconocida"}</p>
        <p class="muted">Horas encendido: ${report.power_on_hours ?? "—"} · Ciclos: ${report.power_cycle_count ?? "—"}</p>
        ${report.message ? `<p class="muted">${esc(report.message)}</p>` : ""}
        ${report.power_state === "standby" ? `<button type="button" class="btn" id="drive-wake-smart">Despertar disco</button>` : ""}
      </div>
      ${rows ? `<div class="card" style="overflow:auto"><table class="smart-table"><thead><tr><th>ID</th><th>Atributo</th><th>Actual</th><th>Peor</th><th>Umbral</th><th>Raw</th><th>Estado</th></tr></thead><tbody>${rows}</tbody></table></div>` : ""}
    `;
    $("drive-screen-back").onclick = () => screen.classList.add("hidden");
    if ($("drive-wake-smart")) $("drive-wake-smart").onclick = async () => {
      await runDriveAction(path, "wake");
      openSmartReport(path, name);
    };
  } catch (err) {
    screen.innerHTML = `<div class="row"><button type="button" class="icon-btn" id="drive-screen-back" aria-label="Volver"><span class="material-symbols-rounded">arrow_back</span></button><h2 style="margin:0">SMART</h2></div><p class="error">${esc(err.message)}</p>`;
    $("drive-screen-back").onclick = () => screen.classList.add("hidden");
  }
}

async function startPretranscode() {
  try {
    const audio = Number($("player-audio").value || 0);
    const job = await api("/api/v1/stream/pretranscode", { method: "POST", json: { path: state.playerPath, audio } });
    state.pretranscodeId = job.id;
    $("player-pretranscode-progress").classList.remove("hidden");
    pollPretranscode();
  } catch (err) {
    toast(err.message);
  }
}

async function pollPretranscode() {
  if (!state.pretranscodeId) return;
  try {
    const job = await api(`/api/v1/stream/pretranscode/${encodeURIComponent(state.pretranscodeId)}`);
    const pct = Math.max(0, Math.min(100, Math.round(job.progress_percent || 0)));
    if ($("player-pretranscode-bar")) $("player-pretranscode-bar").style.width = `${pct}%`;
    if ($("player-pretranscode-label")) $("player-pretranscode-label").textContent = `${job.status} · ${pct}%`;
    if (job.status === "completed") {
      const video = $("player-video");
      $("player-setup").classList.add("hidden");
      $("player-stage").classList.remove("hidden");
      $("player").classList.add("player-playing");
      state.playerStarted = true;
      video.src = `/api/v1/stream/pretranscode/${encodeURIComponent(state.pretranscodeId)}/file?token=${encodeURIComponent(state.token)}`;
      video.play().catch(() => {});
      return;
    }
    if (job.status === "failed" || job.status === "canceled") {
      toast(job.error || "La preparación se detuvo");
      return;
    }
    state.pretranscodeTimer = setTimeout(pollPretranscode, 800);
  } catch (err) {
    toast(err.message);
  }
}

async function cancelPretranscode() {
  if (!state.pretranscodeId) return;
  clearTimeout(state.pretranscodeTimer);
  try {
    await api(`/api/v1/stream/pretranscode/${encodeURIComponent(state.pretranscodeId)}/cancel`, { method: "POST" });
  } catch (err) {
    toast(err.message);
  }
}

const PROFILE_COLORS = ["#5C6BC0", "#2E7D6F", "#C75B6A", "#C48A2A", "#7E57C2", "#00838F", "#00796B", "#0288D1"];
const PROFILE_ICONS = ["", "movie", "star", "favorite", "pets", "sports_esports", "music_note", "rocket_launch"];

function clientId() {
  let id = localStorage.getItem("kitsudrive.clientId");
  if (!id) {
    id = (crypto.randomUUID && crypto.randomUUID()) || `c-${Date.now()}-${Math.random().toString(16).slice(2)}`;
    localStorage.setItem("kitsudrive.clientId", id);
  }
  return id;
}

function defaultProfileName() {
  const ua = navigator.userAgent || "";
  if (/Web0S|WebOS|LG Browser|NetCast/i.test(ua)) return "LG TV";
  if (/iPad/i.test(ua) || (/Macintosh/i.test(ua) && navigator.maxTouchPoints > 1)) return "iPad";
  if (/iPhone/i.test(ua)) return "iPhone";
  if (/Android/i.test(ua)) return "Android";
  return "PC";
}

function deviceLabel() {
  const name = defaultProfileName();
  const ua = navigator.userAgent || "";
  if (/Firefox/i.test(ua)) return `${name} · Firefox`;
  if (/Edg/i.test(ua)) return `${name} · Edge`;
  if (/Chrome|Chromium|CriOS/i.test(ua)) return `${name} · Chromium`;
  if (/Safari/i.test(ua)) return `${name} · Safari`;
  return name;
}

function savedProfileId() {
  return localStorage.getItem("kitsudrive.active_profile_id") || localStorage.getItem("kitsudrive.userId") || "";
}

function rememberProfile(id) {
  if (!id) {
    localStorage.removeItem("kitsudrive.active_profile_id");
    localStorage.removeItem("kitsudrive.userId");
    return;
  }
  localStorage.setItem("kitsudrive.active_profile_id", id);
  localStorage.setItem("kitsudrive.userId", id);
}

function profileAvatarHtml(user, extraClass) {
  const color = (user && user.avatar_color) || "#5C6BC0";
  const icon = (user && user.avatar_icon) || "";
  const letter = ((user && user.name) || "?").trim().charAt(0).toUpperCase() || "?";
  const inner = icon ? `<span class="material-symbols-rounded">${esc(icon)}</span>` : esc(letter);
  return `<span class="profile-avatar ${extraClass || ""}" style="background:${esc(color)}">${inner}</span>`;
}

function paintProfilePill() {
  const name = (state.userProfile && state.userProfile.name) || "Perfil";
  if ($("profile-pill-name")) $("profile-pill-name").textContent = name;
  const avatar = $("profile-pill-avatar");
  if (!avatar) return;
  const color = (state.userProfile && state.userProfile.avatar_color) || "#5C6BC0";
  const icon = (state.userProfile && state.userProfile.avatar_icon) || "";
  avatar.style.background = color;
  avatar.innerHTML = icon ? `<span class="material-symbols-rounded">${esc(icon)}</span>` : esc((name.trim().charAt(0) || "?").toUpperCase());
}

function refreshProfileSurfaces() {
  paintProfilePill();
  if (state.tab === "nas") renderNas();
  if (state.tab === "historial") renderHistorial();
  if (state.tab === "ajustes") renderSettings();
  sendPresenceHeartbeat();
}

async function refreshUserHistory() {
  if (!state.userProfile) return;
  const data = await api(`/api/v1/users/${encodeURIComponent(state.userProfile.id)}/history`);
  state.userProfile = data;
  state.userHistory = data;
  paintProfilePill();
}

async function startUserSession() {
  const listed = await api(`/api/v1/users?client_id=${encodeURIComponent(clientId())}`);
  state.userProfiles = listed.users || [];
  const saved = savedProfileId();
  let profile = saved ? state.userProfiles.find((user) => user.id === saved) || null : null;
  if (!profile && listed.current) profile = listed.current;
  if (profile && !(profile.client_ids || []).includes(clientId())) {
    profile = await api(`/api/v1/users/${encodeURIComponent(profile.id)}`, { method: "PATCH", json: { client_id: clientId() } });
  }
  state.userProfile = profile;
  if (profile) {
    rememberProfile(profile.id);
    await refreshUserHistory();
  } else {
    rememberProfile("");
    state.userHistory = null;
    paintProfilePill();
  }
  const again = await api("/api/v1/users");
  state.userProfiles = again.users || [];
  startPresenceLoop();
  refreshProfileSurfaces();
  if (!state.userProfile) openProfileGate(false);
}

async function switchUserProfile(id) {
  if (!id) return;
  try {
    state.userProfile = await api(`/api/v1/users/${encodeURIComponent(id)}`, { method: "PATCH", json: { client_id: clientId() } });
    rememberProfile(id);
    await refreshUserHistory();
    const listed = await api("/api/v1/users");
    state.userProfiles = listed.users || [];
    closeProfileGate();
    toast(`Ahora usas ${state.userProfile.name}`);
    refreshProfileSurfaces();
  } catch (err) {
    toast(err.message);
  }
}

function openProfileGate(manage) {
  state.profileManage = !!manage;
  closeProfileEditor();
  renderProfileGate();
  if ($("profile-gate")) $("profile-gate").classList.remove("hidden");
}

function closeProfileGate() {
  if ($("profile-gate")) $("profile-gate").classList.add("hidden");
  closeProfileEditor();
  state.profileManage = false;
}

function closeProfileEditor() {
  if ($("profile-editor")) $("profile-editor").classList.add("hidden");
  state.profileEditId = "";
}

function renderProfileGate() {
  const grid = $("profile-grid");
  if (!grid) return;
  const users = state.userProfiles || [];
  const manage = !!state.profileManage;
  const tiles = users.map((user) => `<button type="button" class="profile-tile" data-profile-id="${esc(user.id)}">
      ${profileAvatarHtml(user, "profile-avatar-lg")}
      <strong>${esc(user.name)}</strong>
      ${manage ? `<span class="muted">Editar</span>` : ""}
    </button>`).join("");
  const addLabel = users.length ? "Agregar perfil" : "Crear primer perfil";
  grid.innerHTML = `${tiles}<button type="button" class="profile-tile profile-tile-add" id="profile-add">
      <span class="profile-avatar profile-avatar-lg profile-avatar-add"><span class="material-symbols-rounded">add</span></span>
      <strong>${addLabel}</strong>
    </button>`;
  if ($("profile-manage")) $("profile-manage").textContent = manage ? "Listo" : "Administrar perfiles";
  if ($("profile-gate-title")) $("profile-gate-title").textContent = manage ? "Administrar perfiles" : "¿Quién está viendo?";
  grid.querySelectorAll("[data-profile-id]").forEach((btn) => {
    btn.onclick = () => {
      if (state.profileManage) openProfileEditor(btn.dataset.profileId);
      else switchUserProfile(btn.dataset.profileId);
    };
  });
  if ($("profile-add")) $("profile-add").onclick = () => openProfileEditor("");
}

function openProfileEditor(id) {
  const user = (state.userProfiles || []).find((item) => item.id === id) || null;
  state.profileEditId = user ? user.id : "";
  state.profileEditColor = (user && user.avatar_color) || PROFILE_COLORS[(state.userProfiles || []).length % PROFILE_COLORS.length];
  state.profileEditIcon = (user && user.avatar_icon) || "";
  if ($("profile-editor-title")) $("profile-editor-title").textContent = user ? "Editar perfil" : "Nuevo perfil";
  if ($("profile-editor-name")) $("profile-editor-name").value = user ? user.name : "";
  if ($("profile-editor-delete")) $("profile-editor-delete").classList.toggle("hidden", !user);
  renderProfileEditorChoices();
  if ($("profile-editor")) $("profile-editor").classList.remove("hidden");
  if ($("profile-editor-name")) $("profile-editor-name").focus();
}

function renderProfileEditorChoices() {
  if ($("profile-editor-colors")) {
    $("profile-editor-colors").innerHTML = PROFILE_COLORS.map((color) => `<button type="button" class="profile-swatch ${state.profileEditColor === color ? "active" : ""}" data-color="${color}" style="background:${color}" aria-label="Color ${color}"></button>`).join("");
    $("profile-editor-colors").querySelectorAll("[data-color]").forEach((btn) => {
      btn.onclick = () => {
        state.profileEditColor = btn.dataset.color;
        renderProfileEditorChoices();
      };
    });
  }
  if ($("profile-editor-icons")) {
    $("profile-editor-icons").innerHTML = PROFILE_ICONS.map((icon) => `<button type="button" class="profile-icon-choice ${state.profileEditIcon === icon ? "active" : ""}" data-icon="${icon}" aria-label="${icon || "Inicial"}">${icon ? `<span class="material-symbols-rounded">${icon}</span>` : "A"}</button>`).join("");
    $("profile-editor-icons").querySelectorAll("[data-icon]").forEach((btn) => {
      btn.onclick = () => {
        state.profileEditIcon = btn.dataset.icon;
        renderProfileEditorChoices();
      };
    });
  }
}

async function saveProfileEditor(ev) {
  if (ev) ev.preventDefault();
  const name = ($("profile-editor-name") && $("profile-editor-name").value.trim()) || "";
  if (!name) return toast("El perfil necesita un nombre");
  const payload = { name, avatar_color: state.profileEditColor, avatar_icon: state.profileEditIcon || "" };
  try {
    let profile;
    if (state.profileEditId) {
      profile = await api(`/api/v1/users/${encodeURIComponent(state.profileEditId)}`, { method: "PATCH", json: payload });
      if (state.userProfile && state.userProfile.id === profile.id) state.userProfile = profile;
    } else {
      profile = await api("/api/v1/users", { method: "POST", json: Object.assign({ client_id: clientId() }, payload) });
    }
    const created = !state.profileEditId;
    const listed = await api("/api/v1/users");
    state.userProfiles = listed.users || [];
    closeProfileEditor();
    if (created) {
      await switchUserProfile(profile.id);
      return;
    }
    renderProfileGate();
    paintProfilePill();
    toast("Perfil actualizado");
  } catch (err) {
    toast(err.message);
  }
}

async function deleteEditedProfile() {
  if (!state.profileEditId) return;
  const user = (state.userProfiles || []).find((item) => item.id === state.profileEditId);
  if (!(await askConfirm("Eliminar perfil", `Se borrará ${user ? user.name : "este perfil"} y su historial.`, []))) return;
  try {
    await api(`/api/v1/users/${encodeURIComponent(state.profileEditId)}`, { method: "DELETE" });
    if (state.userProfile && state.userProfile.id === state.profileEditId) {
      state.userProfile = null;
      state.userHistory = null;
      rememberProfile("");
    }
    const listed = await api("/api/v1/users");
    state.userProfiles = listed.users || [];
    closeProfileEditor();
    renderProfileGate();
    paintProfilePill();
    if (!state.userProfile) openProfileGate(false);
    toast("Perfil eliminado");
  } catch (err) {
    toast(err.message);
  }
}

function bindProfileGate() {
  if ($("profile-pill")) $("profile-pill").onclick = () => openProfileGate(false);
  if ($("profile-manage")) $("profile-manage").onclick = () => {
    state.profileManage = !state.profileManage;
    renderProfileGate();
  };
  if ($("profile-editor-form")) $("profile-editor-form").onsubmit = saveProfileEditor;
  if ($("profile-editor-cancel")) $("profile-editor-cancel").onclick = closeProfileEditor;
  if ($("profile-editor-delete")) $("profile-editor-delete").onclick = deleteEditedProfile;
}

function recordFolderVisit(path) {
  if (!state.userProfile || !path || nasIsOffline()) return;
  const driveId = path.split("/")[0] || "";
  const folderName = path.split("/").filter(Boolean).pop() || driveId;
  api(`/api/v1/users/${encodeURIComponent(state.userProfile.id)}/history/folder`, {
    method: "POST",
    json: {
      drive_id: driveId,
      drive_label: driveLabel(driveId),
      path,
      folder_name: folderName,
    },
  }).then((data) => {
    state.userHistory = data;
    state.userProfile = data;
  }).catch(() => {});
}

function playbackMark(path) {
  const marks = (state.userHistory && state.userHistory.playback) || [];
  return marks.find((item) => item.path === path) || null;
}

function resumeHintHtml(entry) {
  if (!entry || entry.is_dir || mediaKind(entry.name) !== "video") return "";
  const mark = playbackMark(entry.path);
  if (!mark || !(mark.position_sec > 5)) return "";
  const pct = mark.duration_sec > 0 ? Math.max(2, Math.min(100, (mark.position_sec / mark.duration_sec) * 100)) : 8;
  return `<div class="file-resume"><div class="resume-bar" aria-hidden="true"><span style="width:${pct}%"></span></div><span class="resume-hint">Reanudar ${esc(formatPlayerTime(mark.position_sec))}</span></div>`;
}

function applySavedResume(path, name) {
  const hint = $("player-resume-hint");
  const mark = playbackMark(path);
  state.playerResumeFromStart = false;
  const nearEnd = mark && mark.duration_sec > 0 && (mark.duration_sec - mark.position_sec < 8 || mark.position_sec / mark.duration_sec > 0.95);
  if (!mark || !(mark.position_sec > 5) || nearEnd) {
    if (hint) hint.classList.add("hidden");
    return;
  }
  state.playerStart = mark.position_sec;
  updatePlayerClock(mark.position_sec);
  if ($("player-setup-bar")) $("player-setup-bar").value = String(Math.floor(mark.position_sec));
  if (!hint) return;
  hint.classList.remove("hidden");
  hint.innerHTML = `Reanudar ${esc(name)} desde ${esc(formatPlayerTime(mark.position_sec))}${mark.duration_sec ? ` / ${esc(formatPlayerTime(mark.duration_sec))}` : ""} · <button type="button" class="btn small ghost" id="player-resume-start">Desde el inicio</button>`;
  if ($("player-resume-start")) $("player-resume-start").onclick = () => {
    state.playerStart = 0;
    state.playerResumeFromStart = true;
    updatePlayerClock(0);
    hint.classList.add("hidden");
  };
}

function savePlaybackProgress(force, forcedPosition) {
  if (!state.userProfile || !state.playerPath || mediaKind(state.playerName || "") !== "video") return;
  if (!state.playerStarted && !force) return;
  let position = Number.isFinite(forcedPosition) ? forcedPosition : (state.playerStarted ? playerRealTime() : (state.playerLastPosition || 0));
  if (isWebOsTv() && position < 1 && (state.webosLastValidTime || 0) > 2) position = state.webosLastValidTime;
  if (position < 1 && (state.playerLastPosition || 0) > 1) position = state.playerLastPosition;
  if (!state.playerStarted && position < 1) return;
  if (position > 0) state.playerLastPosition = position;
  const duration = playerDuration();
  if (!force && state.playerLastSave && Date.now() - state.playerLastSave < 8000) return;
  state.playerLastSave = Date.now();
  api(`/api/v1/users/${encodeURIComponent(state.userProfile.id)}/history/playback`, {
    method: "POST",
    json: {
      drive_id: (state.playerPath.split("/")[0] || ""),
      path: state.playerPath,
      file_name: state.playerName,
      position_sec: position,
      duration_sec: duration,
    },
  }).then(() => refreshUserHistory()).then(() => {
    if (state.tab === "nas" && state.nasPath) renderNasList();
  }).catch(() => {});
}

function relativeVisit(ts) {
  const delta = Math.max(0, Math.floor(Date.now() / 1000) - Number(ts || 0));
  if (delta < 60) return "hace un momento";
  if (delta < 3600) return `hace ${Math.floor(delta / 60)} min`;
  if (delta < 86400) return `hace ${Math.floor(delta / 3600)} h`;
  return `hace ${Math.floor(delta / 86400)} d`;
}

function lastPlaybackMark() {
  const history = state.userHistory || {};
  const last = history.last_location || {};
  const marks = history.playback || [];
  if (!last.last_file) return null;
  const full = last.path ? `${last.path}/${last.last_file}` : last.last_file;
  return marks.find((item) => item.path === full) || marks.find((item) => item.file_name === last.last_file && (!last.path || item.path.startsWith(`${last.path}/`))) || null;
}

function historyPathParts(path) {
  return String(path || "").split("/").filter(Boolean);
}

function historyDriveName(path, fallback) {
  const driveId = historyPathParts(path)[0] || "";
  return fallback || driveLabel(driveId) || driveId;
}

function historyFolderSubtitle(path) {
  const parts = historyPathParts(path);
  const rest = parts.slice(1).join(" / ");
  return rest || "Raíz del disco";
}

function historyFolderTitle(item) {
  const parts = historyPathParts(item.path);
  const drive = historyDriveName(item.path, item.drive_label || item.drive_id);
  if (parts.length <= 1) return drive;
  const folder = item.folder_name || parts[parts.length - 1] || drive;
  return folder === drive ? drive : folder;
}

function continueCardCopy(last) {
  const drive = historyDriveName(last.path);
  const parts = historyPathParts(last.path);
  const folderLine = parts.length <= 1 ? "Raíz del disco" : parts.slice(1).join(" / ");
  if (last.last_file) {
    return {
      title: last.last_file,
      subtitle: `${drive} · ${folderLine}`,
    };
  }
  return {
    title: drive || parts[parts.length - 1] || last.path,
    subtitle: folderLine,
  };
}

function recentHistoryItems() {
  const history = state.userHistory || {};
  const folders = (history.folders || []).map((item) => ({
    kind: "folder",
    path: item.path,
    title: historyFolderTitle(item),
    subtitle: `${historyFolderSubtitle(item.path)} · ${relativeVisit(item.last_visited_at)}`,
    badge: item.drive_label || item.drive_id,
    at: item.last_visited_at || 0,
    removePath: item.path,
  }));
  const videos = (history.playback || []).map((item) => {
    const parent = historyPathParts(item.path).slice(0, -1).join("/");
    const partial = item.position_sec > 5;
    const mark = partial
      ? `${formatPlayerTime(item.position_sec)}${item.duration_sec ? ` / ${formatPlayerTime(item.duration_sec)}` : ""}`
      : relativeVisit(item.updated_at);
    return {
      kind: "video",
      path: parent || item.path,
      file: item.file_name,
      fullPath: item.path,
      title: item.file_name || item.path,
      subtitle: `${historyDriveName(parent || item.path)} · ${historyFolderSubtitle(parent || item.path)} · ${mark}`,
      badge: "Video",
      at: item.updated_at || 0,
      removePath: parent,
      position: item.position_sec || 0,
      duration: item.duration_sec || 0,
      partial,
    };
  });
  return [...folders, ...videos].sort((a, b) => (b.at || 0) - (a.at || 0));
}

function renderHistorial() {
  const root = $("tab-historial");
  if (!root) return;
  if (!state.userProfile) {
    root.innerHTML = `<section class="history-panel" id="historial-panel">
      <div class="history-head"><h2>Continuar viendo</h2></div>
      <div class="muted">Elige un perfil para ver el historial.</div>
      <button type="button" class="btn" id="history-pick-profile">Elegir perfil</button>
    </section>`;
    if ($("history-pick-profile")) $("history-pick-profile").onclick = () => openProfileGate(false);
    return;
  }
  const history = state.userHistory || {};
  const last = history.last_location || {};
  const lastMark = lastPlaybackMark();
  const items = recentHistoryItems();
  const visible = state.historyShowAll ? items : items.slice(0, 12);
  const copy = last.path ? continueCardCopy(last) : null;
  const hasHistory = !!(items.length || last.path);
  const progress = lastMark && lastMark.position_sec > 5
    ? `<div class="resume-bar"><span style="width:${lastMark.duration_sec ? Math.min(100, (lastMark.position_sec / lastMark.duration_sec) * 100) : 8}%"></span></div>`
    : "";
  const timeLine = lastMark && lastMark.position_sec > 5
    ? `${formatPlayerTime(lastMark.position_sec)}${lastMark.duration_sec ? ` / ${formatPlayerTime(lastMark.duration_sec)}` : ""}`
    : "";
  const continueHtml = last.path ? `<button type="button" class="continue-card continue-hero" id="history-continue">
      <span class="continue-play" aria-hidden="true"><span class="material-symbols-rounded">play_arrow</span></span>
      <span class="continue-copy">
        <strong class="continue-title">${esc(copy.title)}</strong>
        ${progress}
        <span class="muted continue-meta">${timeLine ? `${esc(timeLine)} · ` : ""}${esc(copy.subtitle)}</span>
      </span>
    </button>` : `<div class="muted">Todavía no hay un punto para continuar en este perfil.</div>`;
  root.innerHTML = `<section class="history-panel" id="historial-panel">
    <div class="history-head"><h2>Continuar viendo</h2>${hasHistory ? `<button type="button" class="btn small ghost" id="history-clear">Limpiar</button>` : ""}</div>
    ${continueHtml}
    <div class="history-head"><h2>Recientes</h2></div>
    ${visible.map((item) => `<div class="history-row">
      <button type="button" class="history-item history-recent" data-history-kind="${esc(item.kind)}" data-history-path="${esc(item.path)}" data-history-file="${esc(item.fullPath || "")}" data-history-name="${esc(item.file || "")}">
        <span class="history-icon" aria-hidden="true"><span class="material-symbols-rounded">${item.kind === "video" ? "movie" : "folder"}</span></span>
        <span class="history-copy">
          <strong>${esc(item.title)}</strong>
          <span class="muted">${esc(item.subtitle)}</span>
          ${item.partial ? `<div class="resume-bar"><span style="width:${item.duration ? Math.min(100, (item.position / item.duration) * 100) : 8}%"></span></div>` : ""}
        </span>
      </button>
      ${item.removePath ? `<button type="button" class="icon-btn" data-history-remove="${esc(item.removePath)}" aria-label="Quitar ${esc(item.title)}"><span class="material-symbols-rounded">close</span></button>` : ""}
    </div>`).join("") || `<div class="muted">Todavía no hay carpetas ni videos en este perfil.</div>`}
    ${items.length > 12 ? `<button type="button" class="btn small ghost" id="history-more">${state.historyShowAll ? "Ver menos" : "Ver más"}</button>` : ""}
  </section>`;
  if ($("history-clear")) $("history-clear").onclick = () => clearUserHistory();
  if ($("history-continue")) $("history-continue").onclick = () => continueWhereLeftOff();
  if ($("history-more")) $("history-more").onclick = () => { state.historyShowAll = !state.historyShowAll; renderHistorial(); };
  root.querySelectorAll("[data-history-path]").forEach((btn) => {
    btn.onclick = async () => {
      if (btn.dataset.historyKind === "video" && btn.dataset.historyFile) {
        await openNas(btn.dataset.historyPath);
        playMedia(btn.dataset.historyFile, btn.dataset.historyName || btn.dataset.historyFile.split("/").pop());
        return;
      }
      openNas(btn.dataset.historyPath);
    };
  });
  root.querySelectorAll("[data-history-remove]").forEach((btn) => {
    btn.onclick = async () => {
      await api(`/api/v1/users/${encodeURIComponent(state.userProfile.id)}/history/folder?path=${encodeURIComponent(btn.dataset.historyRemove)}`, { method: "DELETE" });
      await refreshUserHistory();
      renderHistorial();
    };
  });
}

async function continueWhereLeftOff() {
  const last = (state.userHistory && state.userHistory.last_location) || {};
  if (!last.path) return;
  await openNas(last.path);
  if (last.last_file) {
    const full = `${last.path}/${last.last_file}`;
    const entry = ((state.nas && state.nas.entries) || []).find((item) => item.path === full || item.name === last.last_file);
    if (entry) playMedia(entry.path, entry.name);
  }
}

async function clearUserHistory() {
  if (!state.userProfile) return;
  if (!(await askConfirm("Borrar historial", "Se borrará el historial y los puntos de reproducción de este perfil.", []))) return;
  await api(`/api/v1/users/${encodeURIComponent(state.userProfile.id)}/history`, { method: "DELETE" });
  await refreshUserHistory();
  if (state.tab === "historial") renderHistorial();
  if (state.tab === "nas") renderNas();
}

function presenceState() {
  const playerOpen = $("player") && !$("player").classList.contains("hidden");
  const video = $("player-video");
  if (playerOpen && state.playerStarted && video && !video.paused) return "streaming";
  if (playerOpen && state.playerStarted) return "paused";
  return "browsing";
}

function presencePayload(leaving) {
  const section = ({ nas: "Archivos", historial: "Historial", drives: "Cloud", colas: "Descargas", actividad: "Actividad", ajustes: "Ajustes" })[state.tab] || state.tab;
  return {
    client_id: clientId(),
    user_id: (state.userProfile && state.userProfile.id) || "",
    user_name: (state.userProfile && state.userProfile.name) || "Invitado",
    device_label: deviceLabel(),
    state: leaving ? "browsing" : presenceState(),
    section,
    current_path: state.tab === "nas" ? (state.nasPath || "") : "",
    media_title: presenceState() === "browsing" ? "" : (state.playerName || ""),
    media_path: presenceState() === "browsing" ? "" : (state.playerPath || ""),
    position_sec: state.playerStarted ? playerRealTime() : 0,
    duration_sec: playerDuration(),
    stream_mode: presenceState() === "browsing" ? "" : playbackModeLabel(),
  };
}

function sendPresenceHeartbeat(leaving) {
  if (!state.token) return;
  const body = JSON.stringify(presencePayload(!!leaving));
  if (leaving && navigator.sendBeacon) {
    const blob = new Blob([body], { type: "application/json" });
    navigator.sendBeacon(`/api/v1/presence/heartbeat?token=${encodeURIComponent(state.token)}`, blob);
  }
  fetch("/api/v1/presence/heartbeat", {
    method: "POST",
    headers: { Authorization: `Bearer ${state.token}`, "Content-Type": "application/json" },
    body,
    keepalive: true,
  }).catch(() => {});
}

function startPresenceLoop() {
  if (state.presenceTimer) return;
  sendPresenceHeartbeat();
  state.presenceTimer = setInterval(() => {
    sendPresenceHeartbeat();
    if (presenceState() === "streaming") savePlaybackProgress(false);
  }, 5000);
  window.addEventListener("pagehide", () => sendPresenceHeartbeat(true));
  window.addEventListener("beforeunload", () => sendPresenceHeartbeat(true));
}

async function refreshLiveUsersGlance() {
  try {
    const data = await api("/api/v1/presence/live");
    state.liveUsers = data;
    if ($("live-users-glance")) {
      $("live-users-glance").innerHTML = data.total_count
        ? `<span class="live-dot stream"></span>${data.streaming_count} streameando · <span class="live-dot browse"></span>${data.browsing_count} navegando`
        : "Nadie conectado ahora";
    }
    if (state.liveUsersOpen) paintLiveUsers();
  } catch (_) {}
}

function startLiveUsersGlancePoll() {
  if (state.liveUsersGlanceTimer) return;
  state.liveUsersGlanceTimer = setInterval(() => {
    if (state.tab === "ajustes") refreshLiveUsersGlance();
  }, 2000);
}

function stopLiveUsersGlancePoll() {
  clearInterval(state.liveUsersGlanceTimer);
  state.liveUsersGlanceTimer = null;
}

function openLiveUsers() {
  closeSystemStatus(false);
  state.liveUsersOpen = true;
  document.body.classList.add("system-status-open");
  $("live-users-screen").classList.remove("hidden");
  ensureLiveUsersLayout();
  paintLiveUsers();
  clearInterval(state.liveUsersTimer);
  state.liveUsersTimer = setInterval(refreshLiveUsersGlance, 2000);
  refreshLiveUsersGlance();
  try { $("live-users-back").focus(); } catch (_) {}
}

function closeLiveUsers(focusCard) {
  state.liveUsersOpen = false;
  clearInterval(state.liveUsersTimer);
  state.liveUsersTimer = null;
  document.body.classList.remove("system-status-open");
  const screen = $("live-users-screen");
  if (screen) {
    screen.classList.add("hidden");
    screen.innerHTML = "";
    delete screen.dataset.ready;
  }
  if (focusCard && $("open-live-users")) $("open-live-users").focus();
}

function ensureLiveUsersLayout() {
  const screen = $("live-users-screen");
  if (!screen || screen.dataset.ready === "1") return screen;
  screen.innerHTML = `<div class="row system-status-head">
      <button type="button" class="icon-btn" id="live-users-back" aria-label="Atrás"><span class="material-symbols-rounded">arrow_back</span></button>
      <h2 style="margin:0">Usuarios en vivo</h2>
    </div>
    <div class="live-pills">
      <div class="live-pill stream"><span class="live-dot stream"></span><span id="live-stream-count">Streameando ahora · 0</span></div>
      <div class="live-pill browse"><span class="live-dot browse"></span><span id="live-browse-count">Solo navegando · 0</span></div>
    </div>
    <h3><span class="material-symbols-rounded">play_arrow</span> Streameando</h3>
    <div class="live-users-list" id="live-stream-list"><div class="muted">Nadie está reproduciendo ahora.</div></div>
    <h3><span class="material-symbols-rounded">visibility</span> Solo navegando</h3>
    <div class="live-users-list" id="live-browse-list"><div class="muted">Nadie más está navegando.</div></div>`;
  screen.dataset.ready = "1";
  $("live-users-back").onclick = () => closeLiveUsers(true);
  return screen;
}

function liveUserKey(user) {
  return user.client_id || `${user.ip || "ip"}:${user.user_name || "user"}`;
}

function patchLiveUserCard(row, user, stream) {
  const pct = user.duration_sec > 0 ? Math.min(100, (user.position_sec / user.duration_sec) * 100) : 0;
  const name = row.querySelector("[data-live-name]");
  const meta = row.querySelector("[data-live-meta]");
  const detail = row.querySelector("[data-live-detail]");
  const extra = row.querySelector("[data-live-extra]");
  const bar = row.querySelector("[data-live-bar]");
  const barWrap = row.querySelector(".resume-bar");
  if (name) name.textContent = user.user_name || "Invitado";
  if (meta) meta.textContent = `${user.device_label || "Dispositivo"} · ${user.ip || "sin IP"}`;
  if (stream) {
    if (detail) detail.textContent = user.media_title || "Video";
    if (barWrap) barWrap.classList.remove("hidden");
    if (bar) bar.style.width = `${pct}%`;
    if (extra) extra.textContent = `${formatPlayerTime(user.position_sec || 0)}${user.duration_sec ? ` / ${formatPlayerTime(user.duration_sec)}` : ""} · ${user.stream_mode || "Directo"}${user.state === "paused" ? " · En pausa" : ""}`;
  } else {
    if (detail) detail.textContent = `${user.section || "App"}${user.current_path ? ` · /${user.current_path}` : ""}`;
    if (barWrap) barWrap.classList.add("hidden");
    if (extra) extra.textContent = relativeVisit(user.last_seen);
  }
}

function syncLiveUserList(container, users, stream, emptyText) {
  if (!container) return;
  if (!users.length) {
    if (container.dataset.empty !== "1") {
      container.innerHTML = `<div class="muted">${emptyText}</div>`;
      container.dataset.empty = "1";
    }
    return;
  }
  container.querySelectorAll(":scope > .muted").forEach((el) => el.remove());
  container.dataset.empty = "0";
  syncKeyedRows(
    container,
    users,
    liveUserKey,
    (user, key) => {
      const row = document.createElement("article");
      row.className = "card live-user";
      row.tabIndex = 0;
      row.dataset.key = key;
      row.innerHTML = `<strong data-live-name></strong>
        <div class="muted" data-live-meta></div>
        <div data-live-detail></div>
        <div class="resume-bar${stream ? "" : " hidden"}"><span data-live-bar></span></div>
        <div class="muted" data-live-extra></div>`;
      return row;
    },
    (row, user) => patchLiveUserCard(row, user, stream)
  );
}

function paintLiveUsers() {
  const screen = $("live-users-screen");
  if (!screen || screen.classList.contains("hidden")) return;
  ensureLiveUsersLayout();
  const data = state.liveUsers || { users: [], streaming_count: 0, browsing_count: 0 };
  const users = data.users || [];
  setText("live-stream-count", `Streameando ahora · ${data.streaming_count || 0}`);
  setText("live-browse-count", `Solo navegando · ${data.browsing_count || 0}`);
  syncLiveUserList($("live-stream-list"), users.filter((user) => user.streaming), true, "Nadie está reproduciendo ahora.");
  syncLiveUserList($("live-browse-list"), users.filter((user) => !user.streaming), false, "Nadie más está navegando.");
}

boot();
