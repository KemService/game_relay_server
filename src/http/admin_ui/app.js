const CONFIG_FIELDS = [
  ["DIRECT_ROOMS_ENABLED", "checkbox"],
  ["MAX_ROOMS", "number"],
  ["MAX_PLAYERS", "number"],
  ["MAX_BOTS", "number"],
  ["ROOM_MAX_PLAYERS", "number"],
  ["DIRECT_MASTER_JOIN_TIMEOUT_SEC", "number"],
  ["DIRECT_MATCH_START_TIMEOUT_SEC", "number"],
  ["MATCHMAKING_JOIN_TOKEN_TTL_SEC", "number"],
  ["MATCHMAKING_MATCH_START_TIMEOUT_SEC", "number"],
  ["ROOM_EMPTY_TIMEOUT_SEC", "number"],
  ["ROOM_MAX_DURATION_SEC", "number"],
  ["AUTH_TIMEOUT_SEC", "number"],
];

const CONFIG_GROUPS = [
  ["Capacity", ["MAX_ROOMS", "MAX_PLAYERS", "MAX_BOTS", "ROOM_MAX_PLAYERS"]],
  ["Timeouts", ["ROOM_EMPTY_TIMEOUT_SEC", "ROOM_MAX_DURATION_SEC", "AUTH_TIMEOUT_SEC"]],
  ["Direct rooms", ["DIRECT_ROOMS_ENABLED", "DIRECT_MASTER_JOIN_TIMEOUT_SEC", "DIRECT_MATCH_START_TIMEOUT_SEC"]],
  ["Matchmaking", ["MATCHMAKING_JOIN_TOKEN_TTL_SEC", "MATCHMAKING_MATCH_START_TIMEOUT_SEC"]],
];

const CONFIG_LABELS = {
  DIRECT_ROOMS_ENABLED: "Direct rooms",
  MAX_ROOMS: "Max rooms",
  MAX_PLAYERS: "Max players",
  MAX_BOTS: "Max bots",
  ROOM_MAX_PLAYERS: "Max players per room",
  DIRECT_MASTER_JOIN_TIMEOUT_SEC: "Direct master join timeout (sec)",
  DIRECT_MATCH_START_TIMEOUT_SEC: "Direct match start timeout (sec)",
  MATCHMAKING_JOIN_TOKEN_TTL_SEC: "Matchmaking join token TTL (sec)",
  MATCHMAKING_MATCH_START_TIMEOUT_SEC: "Matchmaking match start timeout (sec)",
  ROOM_EMPTY_TIMEOUT_SEC: "Empty room timeout (sec)",
  ROOM_MAX_DURATION_SEC: "Max room duration (sec)",
  AUTH_TIMEOUT_SEC: "Auth timeout (sec)",
};

const MATCHMAKING_FIELDS = [
  ["REGION", "Region"],
  ["MM_SERVERS_REGISTER_URL", "Register URL"],
  ["MM_SERVERS_ONLINE_URL", "Online URL"],
  ["MM_SERVERS_OFFLINE_URL", "Offline URL"],
  ["MM_SERVERS_DEREGISTER_URL", "Deregister URL"],
  ["MM_SERVERS_MATCH_END_URL", "Match end URL"],
];

const MATCHMAKING_LABELS = {
  REGION: "Region",
  MM_SERVERS_REGISTER_URL: "Register URL",
  MM_SERVERS_ONLINE_URL: "Online URL",
  MM_SERVERS_OFFLINE_URL: "Offline URL",
  MM_SERVERS_DEREGISTER_URL: "Deregister URL",
  MM_SERVERS_MATCH_END_URL: "Match end URL",
  MATCHMAKING_AUTO_REGISTER: "Auto-register",
  registration_key_set: "Registration key set",
};

const MATCHMAKING_STATUS = {
  unregistered: "Unregistered",
  pending_verify: "Registered, pending verify",
  verified: "Verified",
};

const LIFECYCLE_ACTIONS = [
  ["Drain", "/internal/drain", "secondary", "Stop accepting new matches. Open rooms keep running."],
  ["Resume", "/internal/resume", "secondary", "Accept matches again."],
  ["Start", "/internal/lifecycle/start", "secondary", "Bring a stopped instance back, or retry registration."],
  ["Stop", "/internal/lifecycle/stop", "danger-outline", "Mark the instance stopped. Needs zero rooms."],
  ["Reset", "/internal/lifecycle/reset", "danger-outline", "Clear replay records and apply saved transports. Needs zero rooms."],
];

const LIFECYCLE_CONFIRM = {
  "/internal/drain": {
    title: "Drain instance",
    body: "Drain will stop accepting new matches. Continue?",
    confirmLabel: "Drain",
    danger: true,
  },
  "/internal/lifecycle/stop": {
    title: "Stop instance",
    body: "Stop this instance?",
    confirmLabel: "Stop",
    danger: true,
  },
  "/internal/lifecycle/reset": {
    title: "Reset lifecycle",
    body: "Reset clears match replay records and applies the saved transport settings. It only succeeds when no room is open. Continue?",
    confirmLabel: "Reset",
    danger: true,
  },
};

const page = location.pathname;
let confirmResolver = null;

function $(id) {
  return document.getElementById(id);
}

function escapeHtml(value) {
  return String(value ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function formatValue(value) {
  if (typeof value === "boolean") return value ? "Yes" : "No";
  return value ?? "";
}

function showError(id, message) {
  const node = $(id);
  if (node) node.textContent = message || "";
}

function showToast(message, options = {}) {
  const root = $("toast-root");
  if (!root || !message) return;
  const variant = options.variant || "info";
  const duration = options.duration ?? 3200;
  const toast = document.createElement("div");
  toast.className = `toast toast-${variant}`;
  toast.textContent = message;
  root.appendChild(toast);
  window.setTimeout(() => toast.remove(), duration);
}

function mountOverlays() {
  document.body.insertAdjacentHTML("beforeend", `
    <div class="modal hidden" id="confirm-modal" role="alertdialog" aria-modal="true" aria-labelledby="confirm-title" aria-describedby="confirm-body">
      <section class="card dialog">
        <h2 id="confirm-title">Confirm</h2>
        <p id="confirm-body"></p>
        <div class="modal-actions">
          <button type="button" class="secondary" id="confirm-cancel">Cancel</button>
          <button type="button" id="confirm-ok">Confirm</button>
        </div>
      </section>
    </div>
    <div id="toast-root" class="toast-root" aria-live="polite"></div>`);
}

function confirmAction({ title, body, confirmLabel, danger }) {
  const modal = $("confirm-modal");
  $("confirm-title").textContent = title || "Confirm";
  $("confirm-body").textContent = body || "";
  const ok = $("confirm-ok");
  ok.textContent = confirmLabel || "Confirm";
  ok.className = danger ? "danger" : "";
  modal.classList.remove("hidden");
  $("confirm-cancel").focus();
  return new Promise((resolve) => {
    confirmResolver = resolve;
  });
}

function closeConfirm(result) {
  $("confirm-modal")?.classList.add("hidden");
  if (confirmResolver) {
    confirmResolver(result);
    confirmResolver = null;
  }
}

function closeOpenModals() {
  if (confirmResolver) {
    closeConfirm(false);
    return;
  }
  $("config-modal")?.classList.add("hidden");
  $("matchmaking-modal")?.classList.add("hidden");
  $("transport-modal")?.classList.add("hidden");
}

async function api(path, options = {}) {
  const response = await fetch(path, {
    credentials: "include",
    headers: {
      ...(options.body ? { "Content-Type": "application/json" } : {}),
      ...(options.headers || {}),
    },
    ...options,
  });
  const text = await response.text();
  let data = null;
  if (text) {
    try { data = JSON.parse(text); } catch { data = { error_message: text }; }
  }
  // Success hands callers the envelope's data; failures keep the envelope.
  if (data && data.success === true) data = data.data;
  return { response, data };
}

function errorMessage(data, fallback) {
  return (data && data.error_message) || fallback;
}

async function me() {
  const { response, data } = await api("/admin/api/me");
  if (response.status === 401) return null;
  if (!response.ok) throw new Error(errorMessage(data, "Could not read the current session."));
  return data;
}

async function logout() {
  await api("/admin/api/logout", { method: "POST" });
  location.href = "/admin/login";
}

const ICONS = {
  dashboard: '<rect x="3" y="3" width="7" height="9" rx="1"/><rect x="14" y="3" width="7" height="5" rx="1"/><rect x="14" y="12" width="7" height="9" rx="1"/><rect x="3" y="16" width="7" height="5" rx="1"/>',
  configuration: '<path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M20 18h0"/><circle cx="16" cy="6" r="2"/><circle cx="10" cy="12" r="2"/><circle cx="18" cy="18" r="2"/>',
  transports: '<path d="M4 8h15l-4-4M20 16H5l4 4"/>',
  matchmaking: '<circle cx="12" cy="12" r="3"/><circle cx="12" cy="12" r="9"/>',
  accounts: '<circle cx="9" cy="8" r="4"/><path d="M2 21c0-4 3-6 7-6s7 2 7 6M17 4a4 4 0 0 1 0 8M19 15c2 1 3 3 3 6"/>',
  requests: '<circle cx="9" cy="8" r="4"/><path d="M2 21c0-4 3-6 7-6s7 2 7 6M19 8v6M16 11h6"/>',
  profile: '<circle cx="12" cy="8" r="4"/><path d="M4 21c0-4 4-6 8-6s8 2 8 6"/>',
  password: '<rect x="4" y="11" width="16" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>',
  logout: '<path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4M16 17l5-5-5-5M21 12H9"/>',
};

function icon(name) {
  return `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[name]}</svg>`;
}

function navLink(href, label, name) {
  const current = page === href ? ' aria-current="page"' : "";
  return `<a class="nav-item" href="${href}"${current}>${icon(name)}<span>${label}</span></a>`;
}

function navGroup(title, links) {
  return `<div class="nav-group"><div class="nav-title">${title}</div>${links.join("")}</div>`;
}

function renderNav(session) {
  const sidebar = $("sidebar");
  if (!sidebar || !session) return;
  const groups = [];
  if (session.status === "active" || session.is_root) {
    groups.push(navGroup("Operate", [
      navLink("/admin", "Dashboard", "dashboard"),
      navLink("/admin/configuration", "Configuration", "configuration"),
      navLink("/admin/transports", "Transports", "transports"),
      navLink("/admin/matchmaking", "Matchmaking", "matchmaking"),
    ]));
  }
  if (session.is_root) {
    groups.push(navGroup("Access", [
      navLink("/admin/accounts", "Accounts", "accounts"),
      navLink("/admin/signup-requests", "Sign-up requests", "requests"),
    ]));
  }
  groups.push(navGroup("My account", [
    navLink("/admin/profile", "My profile", "profile"),
    navLink("/admin/password", "Change password", "password"),
  ]));
  const name = session.display_name || session.username;
  const role = session.is_root ? "root" : (session.permission || session.status);
  sidebar.innerHTML = `
    <div class="sidebar-head">
      <div class="brand"><span class="brand-logo" aria-hidden="true">R</span><strong>Relay Admin</strong></div>
      <button type="button" class="ghost nav-toggle" id="nav-toggle" aria-expanded="false" aria-controls="nav">Menu</button>
    </div>
    <div class="sidebar-body">
      <nav id="nav" class="nav">${groups.join("")}</nav>
      <div class="sidebar-user">
        <a class="user-card" href="/admin/profile">
          <span class="avatar" aria-hidden="true">${escapeHtml([...name][0] || "")}</span>
          <span class="user-text"><strong>${escapeHtml(name)}</strong><span>${escapeHtml(session.username)} · ${escapeHtml(role)}</span></span>
        </a>
        <button type="button" class="secondary" id="logout-link">${icon("logout")}Log out</button>
      </div>
    </div>`;
  $("logout-link").addEventListener("click", logout);
  $("nav-toggle").addEventListener("click", () => {
    const open = sidebar.classList.toggle("open");
    $("nav-toggle").setAttribute("aria-expanded", String(open));
  });
  if (session.is_root) showPendingCount();
}

async function showPendingCount() {
  const { response, data } = await api("/admin/api/accounts/pending?per_page=1");
  const link = document.querySelector('.nav-item[href="/admin/signup-requests"]');
  if (!response.ok || !link) return;
  link.querySelector(".nav-count")?.remove();
  const count = data.total;
  if (count) link.insertAdjacentHTML("beforeend", `<span class="nav-count">${count}</span>`);
}

function canEdit(session) {
  return session.is_root || session.permission === "edit";
}

async function requireSession(expect) {
  const session = await me();
  if (!session) {
    location.href = "/admin/login";
    return null;
  }
  if (session.status === "pending" && expect !== "pending-ok") {
    location.href = "/admin/pending-notice";
    return null;
  }
  if (expect === "root" && !session.is_root) {
    location.href = "/admin";
    return null;
  }
  if (expect === "active" && session.status !== "active" && !session.is_root) {
    location.href = session.status === "pending" ? "/admin/pending-notice" : "/admin/login";
    return null;
  }
  if (page !== "/admin/profile") renderNav(session);
  return session;
}

async function onLogin(event) {
  event.preventDefault();
  showError("error", "");
  const { response, data } = await api("/admin/api/login", {
    method: "POST",
    body: JSON.stringify({
      username: $("username").value,
      password: $("password").value,
    }),
  });
  if (!response.ok) {
    const message = errorMessage(data, "Sign-in failed.");
    showError("error", message);
    showToast(message, { variant: "error" });
    return;
  }
  location.href = data.status === "pending" ? "/admin/pending-notice" : "/admin";
}

async function onRegister(event) {
  event.preventDefault();
  showError("error", "");
  if ($("password").value !== $("confirm_password").value) {
    const message = "Password confirmation does not match.";
    showError("error", message);
    showToast(message, { variant: "error" });
    return;
  }
  const { response, data } = await api("/admin/api/register", {
    method: "POST",
    body: JSON.stringify({
      username: $("username").value,
      password: $("password").value,
      display_name: $("display_name").value,
      email: $("email").value,
    }),
  });
  if (!response.ok) {
    const message = errorMessage(data, "Registration failed.");
    showError("error", message);
    showToast(message, { variant: "error" });
    return;
  }
  location.href = "/admin/login";
}

async function onProfile(event) {
  event.preventDefault();
  showError("error", "");
  const { response, data } = await api("/admin/api/profile", {
    method: "PATCH",
    body: JSON.stringify({
      display_name: $("display_name").value,
      email: $("email").value,
    }),
  });
  if (!response.ok) {
    const message = errorMessage(data, "Could not save the profile.");
    showError("error", message);
    showToast(message, { variant: "error" });
    return;
  }
  showToast("Profile saved.", { variant: "success" });
  const session = await me();
  if (session) fillProfile(session);
}

function fillProfile(session) {
  renderNav(session);
  $("username").value = session.username;
  $("display_name").value = session.display_name;
  $("email").value = session.email;
}

async function onPassword(event) {
  event.preventDefault();
  showError("error", "");
  $("ok").textContent = "";
  if ($("new_password").value !== $("confirm_password").value) {
    const message = "New password confirmation does not match.";
    showError("error", message);
    showToast(message, { variant: "error" });
    return;
  }
  const { response, data } = await api("/admin/api/password", {
    method: "POST",
    body: JSON.stringify({
      current_password: $("current_password").value,
      new_password: $("new_password").value,
    }),
  });
  if (!response.ok) {
    const message = errorMessage(data, "Could not change the password.");
    showError("error", message);
    showToast(message, { variant: "error" });
    return;
  }
  $("ok").textContent = "Password updated.";
  showToast("Password updated.", { variant: "success" });
  event.target.reset();
}

function healthBadge(status) {
  const value = String(status || "");
  let kind = "";
  if (value === "READY") kind = "badge-ok";
  else if (value === "DRAINING" || value === "FULL") kind = "badge-warn";
  return `<span class="badge badge-lg ${kind}">${escapeHtml(value)}</span>`;
}

function matchmakingBadge(status) {
  const label = MATCHMAKING_STATUS[status] || status || "";
  let kind = "";
  if (status === "verified") kind = "badge-ok";
  else if (status === "pending_verify") kind = "badge-warn";
  return `<span class="badge ${kind}">${escapeHtml(label)}</span>`;
}

function statusBadge(status) {
  const value = String(status || "");
  let kind = "";
  if (value === "active") kind = "badge-ok";
  else if (value === "pending") kind = "badge-warn";
  else if (value === "disabled") kind = "badge-danger";
  return `<span class="badge ${kind}">${escapeHtml(value)}</span>`;
}

function renderKv(targetId, rows) {
  $(targetId).innerHTML = `<dl class="kv-list">${rows.map(([label, value, key, rawHtml]) => `
    <div class="kv-row">
      <dt>${escapeHtml(label)}${key ? `<span class="env-key">${escapeHtml(key)}</span>` : ""}</dt>
      <dd>${rawHtml ? value : escapeHtml(formatValue(value))}</dd>
    </div>`).join("")}</dl>`;
}

function statCard(label, used, max) {
  const percent = max > 0 ? Math.min(100, Math.round((used / max) * 100)) : 0;
  const level = percent >= 90 ? "full" : percent >= 75 ? "warn" : "";
  const limit = max > 0 ? `/ ${escapeHtml(max)}` : "· Disabled";
  return `
    <section class="card stat-card">
      <div class="stat-label">${label}</div>
      <div class="stat-value">${escapeHtml(used)} <small>${limit}</small></div>
      <div class="meter ${level}" role="meter" aria-label="${label}" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${percent}"><span style="width:${percent}%"></span></div>
    </section>`;
}

function renderHealth(health) {
  const data = health || {};
  $("health-status").innerHTML = healthBadge(data.status);
  $("health").innerHTML = [
    statCard("Matches", data.active_matches, data.max_matches),
    statCard("Players", data.player_count, data.max_players),
    statCard("Bots", data.bot_count, data.max_bots),
  ].join("");
}

function renderDashboardTransports(data) {
  $("paused-banner").classList.toggle("hidden", !data.paused);
  $("pending-banner").classList.toggle("hidden", !data.reset_required);
  $("dash-transports").innerHTML = TRANSPORTS.map((transport) => {
    const status = data[transport.id];
    const [label, kind] = TRANSPORT_STATE[status.state] || [status.state, ""];
    return `
      <div class="list-row">
        <div><strong>${transport.name}</strong><small>${escapeHtml(status.connections)} / ${escapeHtml(status.max_connections)} connections</small></div>
        <span class="badge ${kind}">${escapeHtml(label)}</span>
      </div>`;
  }).join("");
}

let dashboardBusy = false;

async function refreshDashboard() {
  if (dashboardBusy) return;
  dashboardBusy = true;
  try {
    const [health, transports] = await Promise.all([
      api("/internal/health"),
      api("/admin/api/transports"),
    ]);
    if (health.response.status === 401 || transports.response.status === 401) {
      location.href = "/admin/login";
      return;
    }
    const failed = [health, transports].find((result) => !result.response.ok);
    if (health.response.ok) renderHealth(health.data);
    if (transports.response.ok) renderDashboardTransports(transports.data);
    showError("error", failed ? errorMessage(failed.data, "Could not load server status.") : "");
    if (!failed) $("updated").textContent = `Updated ${new Date().toLocaleTimeString()}`;
  } catch {
    showError("error", "Cannot reach the server. Retrying.");
  } finally {
    dashboardBusy = false;
  }
}

async function runLifecycle(label, path) {
  const prompt = LIFECYCLE_CONFIRM[path];
  if (prompt && !(await confirmAction(prompt))) return;
  const result = await api(path, { method: "POST", body: "{}" });
  if (!result.response.ok) {
    showToast(errorMessage(result.data, "Control command failed."), { variant: "error" });
    return;
  }
  showToast(`${label} succeeded.`, { variant: "success" });
  await refreshDashboard();
}

function renderLifecycle() {
  const controls = $("controls");
  controls.innerHTML = "";
  const zone = document.createElement("div");
  zone.className = "danger-zone";
  zone.innerHTML = "<h3>Danger zone</h3>";
  for (const [label, path, variant, hint] of LIFECYCLE_ACTIONS) {
    const row = document.createElement("div");
    row.className = "list-row";
    row.innerHTML = `<div><strong>${label}</strong><small>${hint}</small></div>`;
    row.appendChild(actionButton(label, variant, () => runLifecycle(label, path)));
    (variant === "danger-outline" ? zone : controls).appendChild(row);
  }
  controls.appendChild(zone);
  $("lifecycle-card").classList.remove("hidden");
}

async function loadDashboard(session) {
  if (canEdit(session)) renderLifecycle();
  await refreshDashboard();
  window.setInterval(() => {
    if (!document.hidden) refreshDashboard();
  }, 5000);
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) refreshDashboard();
  });
}

function renderConfig(config) {
  $("config").innerHTML = CONFIG_GROUPS.map(([title, keys], index) => `
    <section class="card">
      <h2>${title}</h2>
      <div id="config-group-${index}"></div>
    </section>`).join("");
  CONFIG_GROUPS.forEach(([, keys], index) => {
    renderKv(`config-group-${index}`, keys.map((key) => [CONFIG_LABELS[key] || key, config[key], key]));
  });
}

async function loadConfiguration(session) {
  showError("error", "");
  const config = await api("/internal/config");
  if (!config.response.ok) {
    const message = errorMessage(config.data, "Could not load configuration.");
    showError("error", message);
    showToast(message, { variant: "error" });
    return;
  }
  renderConfig(config.data);
  const edit = $("edit-config");
  if (canEdit(session)) {
    edit.classList.remove("hidden");
    edit.onclick = () => openConfigModal(config.data, session);
  } else {
    edit.classList.add("hidden");
  }
}

async function loadMatchmaking(session) {
  showError("error", "");
  const matchmaking = await api("/admin/api/matchmaking");
  if (!matchmaking.response.ok) {
    const message = errorMessage(matchmaking.data, "Could not load Matchmaking.");
    showError("error", message);
    showToast(message, { variant: "error" });
    return;
  }
  renderMatchmaking(matchmaking.data, session);
}

function renderMatchmaking(data, session) {
  const status = $("matchmaking-status");
  if (status) {
    status.innerHTML = matchmakingBadge(data.status);
  }
  renderKv("matchmaking", [
    [MATCHMAKING_LABELS.REGION, data.REGION || "", "REGION"],
    [MATCHMAKING_LABELS.MM_SERVERS_REGISTER_URL, data.MM_SERVERS_REGISTER_URL || "", "MM_SERVERS_REGISTER_URL"],
    [MATCHMAKING_LABELS.MM_SERVERS_ONLINE_URL, data.MM_SERVERS_ONLINE_URL || "", "MM_SERVERS_ONLINE_URL"],
    [MATCHMAKING_LABELS.MM_SERVERS_OFFLINE_URL, data.MM_SERVERS_OFFLINE_URL || "", "MM_SERVERS_OFFLINE_URL"],
    [MATCHMAKING_LABELS.MM_SERVERS_DEREGISTER_URL, data.MM_SERVERS_DEREGISTER_URL || "", "MM_SERVERS_DEREGISTER_URL"],
    [MATCHMAKING_LABELS.MM_SERVERS_MATCH_END_URL, data.MM_SERVERS_MATCH_END_URL || "", "MM_SERVERS_MATCH_END_URL"],
    [MATCHMAKING_LABELS.registration_key_set, data.registration_key_set, "registration_key_set"],
  ]);
  const controls = $("matchmaking-controls");
  controls.innerHTML = "";
  const auto = document.createElement("label");
  auto.className = "switch";
  auto.innerHTML = `<input type="checkbox" role="switch" id="auto-register" ${data.MATCHMAKING_AUTO_REGISTER ? "checked" : ""} ${canEdit(session) ? "" : "disabled"}> Auto-register`;
  if (canEdit(session)) {
    auto.querySelector("input").addEventListener("change", async (event) => {
      const result = await api("/admin/api/matchmaking", {
        method: "PATCH",
        body: JSON.stringify({ MATCHMAKING_AUTO_REGISTER: event.target.checked }),
      });
      if (!result.response.ok) {
        const message = errorMessage(result.data, "Could not save auto-register.");
        showError("error", message);
        showToast(message, { variant: "error" });
        event.target.checked = data.MATCHMAKING_AUTO_REGISTER;
        return;
      }
      showToast("Auto-register updated.", { variant: "success" });
      await loadMatchmaking(session);
    });
  }
  controls.appendChild(auto);
  if (!canEdit(session)) return;
  const register = document.createElement("button");
  register.type = "button";
  register.textContent = "Register";
  register.addEventListener("click", async () => {
    const result = await api("/admin/api/matchmaking/register", { method: "POST", body: "{}" });
    if (!result.response.ok) {
      const message = errorMessage(result.data, "Matchmaking registration failed.");
      showError("error", message);
      showToast(message, { variant: "error" });
      return;
    }
    showToast("Matchmaking registration started.", { variant: "success" });
    await loadMatchmaking(session);
  });
  controls.appendChild(register);
  const deregister = document.createElement("button");
  deregister.type = "button";
  deregister.className = "danger-outline";
  deregister.textContent = "Deregister";
  deregister.addEventListener("click", async () => {
    const confirmed = await confirmAction({
      title: "Deregister from Matchmaking",
      body: "Deregister from Matchmaking?",
      confirmLabel: "Deregister",
      danger: true,
    });
    if (!confirmed) return;
    const result = await api("/admin/api/matchmaking/deregister", { method: "POST", body: "{}" });
    if (!result.response.ok) {
      const message = errorMessage(result.data, "Deregister failed.");
      showError("error", message);
      showToast(message, { variant: "error" });
      return;
    }
    if (result.data && result.data.warning) {
      showError("error", result.data.warning);
      showToast(result.data.warning, { variant: "info" });
    } else {
      showToast("Deregistered from Matchmaking.", { variant: "success" });
    }
    await loadMatchmaking(session);
  });
  controls.appendChild(deregister);
  const edit = document.createElement("button");
  edit.type = "button";
  edit.className = "secondary";
  edit.textContent = "Edit connection";
  edit.addEventListener("click", () => {
    openMatchmakingModal(data, session);
  });
  controls.appendChild(edit);
}

function openMatchmakingModal(data, session) {
  const form = $("matchmaking-form");
  // Only the match end URL may change without deregistering.
  const locked = data.status !== "unregistered";
  form.innerHTML = MATCHMAKING_FIELDS.map(([key, label]) =>
    `<label for="mm-${key}">${escapeHtml(label)} <span class="env-key">${escapeHtml(key)}</span></label><input id="mm-${key}" name="${key}" type="text" value="${escapeHtml(data[key] || "")}"${locked && key !== "MM_SERVERS_MATCH_END_URL" ? " readonly" : ""}>`
  ).join("") + `<label for="mm-key">Registration key <span class="env-key">MM_REGISTRATION_KEY</span></label><input id="mm-key" name="MM_REGISTRATION_KEY" type="password" placeholder="Leave blank to keep the current key" value=""${locked ? " readonly" : ""}>`;
  $("matchmaking-modal").classList.remove("hidden");
  $("matchmaking-error").textContent = "";
  form.onsubmit = async (event) => {
    event.preventDefault();
    const patch = {};
    for (const [key] of MATCHMAKING_FIELDS) {
      patch[key] = form.elements[key].value;
    }
    patch.MM_REGISTRATION_KEY = form.elements.MM_REGISTRATION_KEY.value;
    const result = await api("/admin/api/matchmaking", {
      method: "PATCH",
      body: JSON.stringify(patch),
    });
    if (!result.response.ok) {
      $("matchmaking-error").textContent = errorMessage(result.data, "Connection settings are invalid.");
      return;
    }
    $("matchmaking-modal").classList.add("hidden");
    showToast("Matchmaking connection saved.", { variant: "success" });
    await loadMatchmaking(session);
  };
}

function switchRow(key, label, checked) {
  return `<label class="switch-row"><span>${escapeHtml(label)}<span class="env-key">${escapeHtml(key)}</span></span><input type="checkbox" role="switch" name="${key}" ${checked ? "checked" : ""}></label>`;
}

function openConfigModal(config, session) {
  const form = $("config-form");
  const types = Object.fromEntries(CONFIG_FIELDS);
  form.innerHTML = CONFIG_GROUPS.map(([title, keys]) => `<h3 class="group-title">${title}</h3>` + keys.map((key) => {
    const label = CONFIG_LABELS[key] || key;
    if (types[key] === "checkbox") return switchRow(key, label, config[key]);
    return `<label for="${key}">${escapeHtml(label)} <span class="env-key">${escapeHtml(key)}</span></label><input id="${key}" name="${key}" type="number" value="${escapeHtml(config[key])}">`;
  }).join("")).join("");
  $("config-modal").classList.remove("hidden");
  $("config-error").textContent = "";
  form.onsubmit = async (event) => {
    event.preventDefault();
    const patch = {};
    for (const [key, type] of CONFIG_FIELDS) {
      const field = form.elements[key];
      patch[key] = type === "checkbox" ? field.checked : Number(field.value);
    }
    const result = await api("/internal/config", {
      method: "PATCH",
      body: JSON.stringify(patch),
    });
    if (!result.response.ok) {
      $("config-error").textContent = errorMessage(result.data, "Configuration is invalid.");
      return;
    }
    $("config-modal").classList.add("hidden");
    showToast("Configuration saved.", { variant: "success" });
    await loadConfiguration(session);
  };
}

const TRANSPORTS = [
  {
    id: "websocket",
    name: "WebSocket",
    enable: "ENABLE_WEB_SOCKET",
    offWarning: "Browser games will no longer be able to connect. The HTTP API and Admin keep working.",
    fields: [
      ["WS_PORT", "Port", "number"],
      ["WS_MAX_CONNECTIONS", "Max connections", "number"],
      ["WS_PING_INTERVAL_SEC", "Ping interval (sec)", "number"],
      ["WS_IDLE_TIMEOUT_SEC", "Idle timeout (sec)", "number"],
      ["WS_ALLOWED_ORIGINS", "Allowed origins", "text"],
      ["PUBLIC_WS_SECURE", "Clients use wss://", "checkbox"],
      ["WS_READ_BUFFER_BYTES", "Read buffer (bytes)", "number"],
    ],
  },
  {
    id: "tcp",
    name: "TCP",
    enable: "ENABLE_TCP",
    fields: [
      ["TCP_PORT", "Port", "number"],
      ["TCP_MAX_CONNECTIONS", "Max connections", "number"],
      ["TCP_PING_INTERVAL_SEC", "Ping interval (sec)", "number"],
      ["TCP_IDLE_TIMEOUT_SEC", "Idle timeout (sec)", "number"],
      ["TCP_NODELAY", "No delay", "checkbox"],
    ],
  },
  {
    id: "kcp",
    name: "KCP",
    enable: "ENABLE_KCP",
    fields: [
      ["KCP_PORT", "Port (UDP)", "number"],
      ["KCP_MAX_CONNECTIONS", "Max connections", "number"],
      ["KCP_PING_INTERVAL_SEC", "Ping interval (sec)", "number"],
      ["KCP_IDLE_TIMEOUT_SEC", "Idle timeout (sec)", "number"],
      ["KCP_MTU", "MTU", "number"],
      ["KCP_WINDOW", "Window (segments)", "number"],
      ["KCP_NODELAY", "No delay", "checkbox"],
      ["KCP_INTERVAL_MS", "Interval (ms)", "number"],
      ["KCP_FAST_RESEND", "Fast resend", "number"],
      ["KCP_CONGESTION_CONTROL", "Congestion control", "checkbox"],
      ["KCP_MAX_UNSENT", "Max unsent segments", "number"],
      ["KCP_MAX_BACKLOG", "Max backlog messages", "number"],
      ["KCP_BACKLOG_MIN_BYTES", "Backlog minimum (bytes)", "number"],
      ["KCP_LINGER_MS", "Linger (ms)", "number"],
      ["KCP_DATAGRAM_QUEUE_SIZE", "Datagram queue size", "number"],
    ],
  },
];

const TRANSPORT_STATE = {
  listening: ["Listening", "badge-ok"],
  disabled: ["Disabled", ""],
  error: ["Port unavailable", "badge-danger"],
};

async function loadTransports(session) {
  showError("error", "");
  const { response, data } = await api("/admin/api/transports");
  if (!response.ok) {
    const message = errorMessage(data, "Could not load transports.");
    showError("error", message);
    showToast(message, { variant: "error" });
    return;
  }
  renderTransports(data, session);
}

// Sends a change and redraws the page from the reply.
async function changeTransports(session, path, options, success) {
  showError("error", "");
  const { response, data } = await api(path, options);
  if (!response.ok) {
    const message = errorMessage(data, "Could not change the transports.");
    showError("error", message);
    showToast(message, { variant: "error" });
    return;
  }
  renderTransports(data, session);
  showToast(success, { variant: "success" });
  return true;
}

function actionButton(label, variant, onClick) {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = label;
  if (variant) button.className = variant;
  button.addEventListener("click", onClick);
  return button;
}

function renderTransports(data, session) {
  $("paused-banner").classList.toggle("hidden", !data.paused);
  $("pending-banner").classList.toggle("hidden", !data.reset_required);

  const actions = $("transport-actions");
  actions.innerHTML = "";
  actions.appendChild(actionButton("Refresh", "secondary", () => loadTransports(session)));
  if (canEdit(session)) {
    actions.appendChild(data.paused
      ? actionButton("Accept new connections", "", () => changeTransports(
        session, "/admin/api/transports/resume", { method: "POST", body: "{}" }, "Accepting new connections."))
      : actionButton("Pause new connections", "danger", async () => {
        const confirmed = await confirmAction({
          title: "Pause new connections",
          body: "No transport will accept new connections, including players trying to reconnect. Connected players keep playing.",
          confirmLabel: "Pause",
          danger: true,
        });
        if (!confirmed) return;
        await changeTransports(session, "/admin/api/transports/pause", { method: "POST", body: "{}" }, "New connections paused.");
      }));
  }

  const list = $("transports");
  list.innerHTML = "";
  for (const transport of TRANSPORTS) {
    const status = data[transport.id];
    const [label, kind] = TRANSPORT_STATE[status.state] || [status.state, ""];
    const enabled = data.saved[transport.enable];
    const card = document.createElement("section");
    card.className = "card";
    card.innerHTML = `
      <div class="card-head">
        <h2>${escapeHtml(transport.name)}</h2>
        <div class="status-chip">
          <span class="muted">${escapeHtml(status.connections)} / ${escapeHtml(status.max_connections)} connections</span>
          <span class="badge ${kind}">${escapeHtml(label)}</span>
          <label class="switch"><input type="checkbox" role="switch" aria-label="Enable ${transport.name}" ${enabled ? "checked" : ""} ${canEdit(session) ? "" : "disabled"}>${enabled ? "On" : "Off"}</label>
        </div>
      </div>
      <div id="transport-${transport.id}"></div>
      <div class="toolbar"></div>`;
    list.appendChild(card);
    renderKv(`transport-${transport.id}`, transport.fields.map(([key, name]) => {
      const running = data.running[key];
      const saved = data.saved[key];
      if (running === saved) return [name, running, key];
      const value = `${escapeHtml(formatValue(running))} &rarr; ${escapeHtml(formatValue(saved))} <span class="badge badge-warn">Pending reset</span>`;
      return [name, value, key, true];
    }));
    if (!canEdit(session)) continue;
    const toggle = card.querySelector('input[role="switch"]');
    toggle.addEventListener("change", async () => {
      const on = toggle.checked;
      toggle.disabled = true;
      const confirmed = on || await confirmAction({
        title: `Turn off ${transport.name}`,
        body: `New ${transport.name} connections will be refused. Connected players keep playing. ${transport.offWarning || ""}`.trim(),
        confirmLabel: "Turn off",
        danger: true,
      });
      const changed = confirmed && await changeTransports(
        session, "/admin/api/transports",
        { method: "PATCH", body: JSON.stringify({ [transport.enable]: on }) },
        `${transport.name} turned ${on ? "on" : "off"}.`);
      if (!changed) {
        toggle.checked = !on;
        toggle.disabled = false;
      }
    });
    card.querySelector(".toolbar").appendChild(
      actionButton("Edit settings", "secondary", () => openTransportModal(transport, data, session)));
  }
}

function openTransportModal(transport, data, session) {
  const form = $("transport-form");
  $("transport-title").textContent = `Edit ${transport.name}`;
  form.innerHTML = transport.fields.map(([key, name, type]) => {
    const value = data.saved[key];
    if (type === "checkbox") return switchRow(key, name, value);
    return `<label for="${key}">${escapeHtml(name)} <span class="env-key">${key}</span></label><input id="${key}" name="${key}" type="${type}" value="${escapeHtml(value)}" required>`;
  }).join("");
  $("transport-modal").classList.remove("hidden");
  $("transport-error").textContent = "";
  form.onsubmit = async (event) => {
    event.preventDefault();
    const body = {};
    for (const [key, , type] of transport.fields) {
      const field = form.elements[key];
      if (type === "checkbox") body[key] = field.checked;
      else body[key] = type === "number" ? Number(field.value) : field.value;
    }
    const result = await api("/admin/api/transports", { method: "PATCH", body: JSON.stringify(body) });
    if (!result.response.ok) {
      $("transport-error").textContent = errorMessage(result.data, "Settings are invalid.");
      return;
    }
    $("transport-modal").classList.add("hidden");
    renderTransports(result.data, session);
    showToast(result.data.reset_required ? "Saved. Applies after Reset." : "Saved.", { variant: "success" });
  };
}

const PER_PAGE = 20;
let listPage = Math.max(1, Math.trunc(Number(new URLSearchParams(location.search).get("page"))) || 1);

// Draws the pager under a list and keeps the page number in the address bar.
function renderPager(data, reload) {
  const pager = $("pager");
  const pages = Math.max(1, Math.ceil(data.total / data.per_page));
  history.replaceState(null, "", listPage > 1 ? `${page}?page=${listPage}` : page);
  pager.innerHTML = "";
  if (!data.total) return;
  const first = (data.page - 1) * data.per_page + 1;
  const last = first + data.accounts.length - 1;
  pager.innerHTML = `<span class="muted">${first}–${last} of ${escapeHtml(data.total)}</span>`;
  if (pages === 1) return;
  const go = (target) => () => {
    listPage = target;
    reload();
  };
  const previous = actionButton("Previous", "secondary", go(data.page - 1));
  previous.disabled = data.page <= 1;
  const next = actionButton("Next", "secondary", go(data.page + 1));
  next.disabled = data.page >= pages;
  const position = document.createElement("span");
  position.textContent = `Page ${data.page} of ${pages}`;
  const buttons = document.createElement("div");
  buttons.className = "pager-buttons";
  buttons.append(previous, position, next);
  pager.appendChild(buttons);
}

// Deleting or approving the last row of the last page leaves it empty: step back.
function pastLastPage(data) {
  if (data.accounts.length || !data.total) return false;
  listPage = Math.ceil(data.total / data.per_page);
  return true;
}

async function loadAccounts() {
  const { response, data } = await api(`/admin/api/accounts?page=${listPage}&per_page=${PER_PAGE}`);
  if (!response.ok) {
    const message = errorMessage(data, "Could not load accounts.");
    showError("error", message);
    showToast(message, { variant: "error" });
    return;
  }
  if (pastLastPage(data)) return loadAccounts();
  renderPager(data, loadAccounts);
  const accounts = data.accounts;
  if (!accounts.length) {
    $("accounts").innerHTML = `<tr><td class="empty-state" colspan="5">No approved accounts.</td></tr>`;
    return;
  }
  $("accounts").innerHTML = accounts.map((account) => {
    const username = escapeHtml(account.username);
    const enabled = account.status !== "disabled";
    return `
    <tr>
      <td data-label="Account">
        <div class="person">
          <strong>${escapeHtml(account.display_name || account.username)}</strong>
          <span>@${username}</span>
          <span>${escapeHtml(account.email || "Email not set")}</span>
        </div>
      </td>
      <td data-label="Permission">
        <select data-username="${username}" class="permission" aria-label="Permission for ${username}">
          <option value="view" ${account.permission === "view" ? "selected" : ""}>view</option>
          <option value="edit" ${account.permission === "edit" ? "selected" : ""}>edit</option>
        </select>
      </td>
      <td data-label="Status">${statusBadge(account.status)}</td>
      <td data-label="Enabled">
        <label class="switch"><input type="checkbox" role="switch" data-toggle="account" data-username="${username}" aria-label="Enable ${username}" ${enabled ? "checked" : ""}></label>
      </td>
      <td data-label="Actions">
        <div class="cell-actions">
          <button type="button" class="secondary" data-action="permission" data-username="${username}">Save permission</button>
          <button type="button" class="danger-outline" data-action="delete" data-username="${username}">Delete</button>
        </div>
      </td>
    </tr>`;
  }).join("");
}

async function loadPending() {
  const { response, data } = await api(`/admin/api/accounts/pending?page=${listPage}&per_page=${PER_PAGE}`);
  if (!response.ok) {
    const message = errorMessage(data, "Could not load sign-up requests.");
    showError("error", message);
    showToast(message, { variant: "error" });
    return;
  }
  if (pastLastPage(data)) return loadPending();
  renderPager(data, loadPending);
  const accounts = data.accounts;
  if (!accounts.length) {
    $("pending").innerHTML = `<tr><td class="empty-state" colspan="5">No sign-up requests waiting.</td></tr>`;
    return;
  }
  $("pending").innerHTML = accounts.map((account) => {
    const username = escapeHtml(account.username);
    return `
    <tr>
      <td data-label="Account">
        <div class="person">
          <strong>${escapeHtml(account.display_name || account.username)}</strong>
          <span>@${username}</span>
        </div>
      </td>
      <td data-label="Email">${escapeHtml(account.email || "Not set")}</td>
      <td data-label="Requested">${escapeHtml(formatDate(account.created_at))}</td>
      <td data-label="Permission">
        <select data-username="${username}" class="permission" aria-label="Permission for ${username}">
          <option value="view">view</option>
          <option value="edit">edit</option>
        </select>
      </td>
      <td data-label="Actions">
        <div class="cell-actions">
          <button type="button" data-action="approve" data-username="${username}">Approve</button>
          <button type="button" class="danger-outline" data-action="delete" data-username="${username}">Delete</button>
        </div>
      </td>
    </tr>`;
  }).join("");
}

function formatDate(value) {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString();
}

async function onAccountToggle(event) {
  const toggle = event.target.closest('input[data-toggle="account"]');
  if (!toggle) return;
  const action = toggle.checked ? "enable" : "disable";
  toggle.disabled = true;
  showError("error", "");
  const { response, data } = await api(
    `/admin/api/accounts/${encodeURIComponent(toggle.dataset.username)}/${action}`, { method: "POST" });
  if (!response.ok) {
    const message = errorMessage(data, "Action failed.");
    showError("error", message);
    showToast(message, { variant: "error" });
    toggle.checked = !toggle.checked;
    toggle.disabled = false;
    return;
  }
  showToast(toggle.checked ? "Account enabled." : "Account disabled.", { variant: "success" });
  await loadAccounts();
}

async function onAccountAction(event) {
  const button = event.target.closest("button[data-action]");
  if (!button) return;
  const username = button.dataset.username;
  const action = button.dataset.action;
  const permission = document.querySelector(`select[data-username="${CSS.escape(username)}"]`)?.value;
  if (action === "delete") {
    const confirmed = await confirmAction({
      title: "Delete account",
      body: `Permanently delete ${username}?`,
      confirmLabel: "Delete",
      danger: true,
    });
    if (!confirmed) return;
  }
  let result;
  if (action === "approve") {
    result = await api(`/admin/api/accounts/${encodeURIComponent(username)}/approve`, {
      method: "POST",
      body: JSON.stringify({ permission }),
    });
  } else if (action === "permission") {
    result = await api(`/admin/api/accounts/${encodeURIComponent(username)}/permission`, {
      method: "PATCH",
      body: JSON.stringify({ permission }),
    });
  } else if (action === "delete") {
    result = await api(`/admin/api/accounts/${encodeURIComponent(username)}`, { method: "DELETE" });
  }
  if (result && !result.response.ok) {
    const message = errorMessage(result.data, "Action failed.");
    showError("error", message);
    showToast(message, { variant: "error" });
    return;
  }
  const success = {
    approve: "Account approved.",
    permission: "Permission updated.",
    delete: "Account deleted.",
  }[action];
  if (success) showToast(success, { variant: "success" });
  if (page === "/admin/signup-requests") await loadPending();
  showPendingCount();
  if (page === "/admin/accounts") await loadAccounts();
}

document.addEventListener("DOMContentLoaded", async () => {
  mountOverlays();
  $("login-form")?.addEventListener("submit", onLogin);
  $("register-form")?.addEventListener("submit", onRegister);
  $("password-form")?.addEventListener("submit", onPassword);
  $("profile-form")?.addEventListener("submit", onProfile);
  $("cancel-config")?.addEventListener("click", () => $("config-modal").classList.add("hidden"));
  $("config-modal")?.addEventListener("click", (event) => {
    if (event.target.id === "config-modal") $("config-modal").classList.add("hidden");
  });
  $("cancel-matchmaking")?.addEventListener("click", () => $("matchmaking-modal").classList.add("hidden"));
  $("matchmaking-modal")?.addEventListener("click", (event) => {
    if (event.target.id === "matchmaking-modal") $("matchmaking-modal").classList.add("hidden");
  });
  $("cancel-transport")?.addEventListener("click", () => $("transport-modal").classList.add("hidden"));
  $("transport-modal")?.addEventListener("click", (event) => {
    if (event.target.id === "transport-modal") $("transport-modal").classList.add("hidden");
  });
  $("confirm-ok")?.addEventListener("click", () => closeConfirm(true));
  $("confirm-cancel")?.addEventListener("click", () => closeConfirm(false));
  $("confirm-modal")?.addEventListener("click", (event) => {
    if (event.target.id === "confirm-modal") closeConfirm(false);
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") closeOpenModals();
  });
  document.body.addEventListener("click", onAccountAction);
  document.body.addEventListener("change", onAccountToggle);

  try {
    if (page === "/admin/login" || page === "/admin/register") {
      const session = await me();
      if (session) {
        location.href = session.status === "pending" ? "/admin/pending-notice" : "/admin";
      }
      return;
    }
    if (page === "/admin/profile") {
      const session = await requireSession("pending-ok");
      if (session) fillProfile(session);
      return;
    }
    if (page === "/admin/password" || page === "/admin/pending-notice") {
      await requireSession("pending-ok");
      return;
    }
    if (page === "/admin") {
      const session = await requireSession("active");
      if (session) await loadDashboard(session);
      return;
    }
    if (page === "/admin/configuration") {
      const session = await requireSession("active");
      if (session) await loadConfiguration(session);
      return;
    }
    if (page === "/admin/transports") {
      const session = await requireSession("active");
      if (session) await loadTransports(session);
      return;
    }
    if (page === "/admin/matchmaking") {
      const session = await requireSession("active");
      if (session) await loadMatchmaking(session);
      return;
    }
    if (page === "/admin/accounts") {
      const session = await requireSession("root");
      if (session) await loadAccounts();
      return;
    }
    if (page === "/admin/signup-requests") {
      const session = await requireSession("root");
      if (session) await loadPending();
    }
  } catch (error) {
    const message = error.message || "Something went wrong.";
    showError("error", message);
    showToast(message, { variant: "error" });
  }
});
