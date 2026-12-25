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
];

const MATCHMAKING_LABELS = {
  REGION: "Region",
  MM_SERVERS_REGISTER_URL: "Register URL",
  MM_SERVERS_ONLINE_URL: "Online URL",
  MM_SERVERS_OFFLINE_URL: "Offline URL",
  MM_SERVERS_DEREGISTER_URL: "Deregister URL",
  MATCHMAKING_AUTO_REGISTER: "Auto-register",
  registration_key_set: "Registration key set",
};

const MATCHMAKING_STATUS = {
  unregistered: "Unregistered",
  pending_verify: "Registered, pending verify",
  verified: "Verified",
};

const LIFECYCLE_ACTIONS = [
  ["Drain", "/internal/drain", "secondary"],
  ["Resume", "/internal/resume", ""],
  ["Start", "/internal/lifecycle/start", ""],
  ["Stop", "/internal/lifecycle/stop", "danger"],
  ["Reset", "/internal/lifecycle/reset", "danger"],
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

function confirmAction({ title, body, confirmLabel, danger }) {
  const modal = $("confirm-modal");
  if (!modal) return Promise.resolve(window.confirm(body || title));
  $("confirm-title").textContent = title || "Confirm";
  $("confirm-body").textContent = body || "";
  const ok = $("confirm-ok");
  ok.textContent = confirmLabel || "Confirm";
  ok.className = danger ? "danger" : "";
  modal.classList.remove("hidden");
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
    try { data = JSON.parse(text); } catch { data = { message: text }; }
  }
  return { response, data };
}

function errorMessage(data, fallback) {
  return (data && (data.message || data.error_message)) || fallback;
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

function navLink(href, label) {
  const current = page === href ? ' aria-current="page"' : "";
  return `<a class="nav-item" href="${href}"${current}>${label}</a>`;
}

function renderNav(session) {
  const nav = $("nav");
  if (!nav || !session) return;
  const links = [];
  if (session.status === "active" || session.is_root) {
    links.push(navLink("/admin", "Home"));
    links.push(navLink("/admin/configuration", "Configuration"));
    links.push(navLink("/admin/transports", "Transports"));
    links.push(navLink("/admin/matchmaking", "Matchmaking"));
  }
  if (session.is_root) {
    links.push(navLink("/admin/accounts", "Accounts"));
    links.push(navLink("/admin/pending", "Pending"));
  }
  links.push(navLink("/admin/password", "Change password"));
  links.push('<a class="nav-item nav-logout" href="#" id="logout-link">Log out</a>');
  nav.innerHTML = links.join("");
  $("logout-link")?.addEventListener("click", (event) => {
    event.preventDefault();
    logout();
  });
  const chip = $("session-chip");
  if (chip) {
    const role = session.is_root ? "root" : (session.permission || session.status);
    chip.innerHTML = `<span>${escapeHtml(session.username)}</span><span class="badge">${escapeHtml(role)}</span>`;
  }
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
  renderNav(session);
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
  const { response, data } = await api("/admin/api/register", {
    method: "POST",
    body: JSON.stringify({
      username: $("username").value,
      password: $("password").value,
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
  return `<span class="badge ${kind}">${escapeHtml(value)}</span>`;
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

function renderHealth(health) {
  const data = health.data || {};
  const cards = [
    ["Status", healthBadge(data.status), true],
    ["Active matches", data.active_matches, false],
    ["Players", data.player_count, false],
    ["Bots", data.bot_count, false],
    ["Max matches", data.max_matches, false],
    ["Max players", data.max_players, false],
    ["Max bots", data.max_bots, false],
  ];
  $("health").innerHTML = cards.map(([label, value, rawHtml]) => `
    <div class="stat-card">
      <div class="muted">${label}</div>
      ${rawHtml ? `<div class="status-value">${value}</div>` : `<strong>${escapeHtml(formatValue(value))}</strong>`}
    </div>`).join("");
}

function renderConfig(config) {
  renderKv("config", CONFIG_FIELDS.map(([key]) => [CONFIG_LABELS[key] || key, config[key], key]));
}

async function loadDashboard(session) {
  showError("error", "");
  const health = await api("/internal/health");
  if (!health.response.ok) {
    const message = errorMessage(health.data, "Could not load server status.");
    showError("error", message);
    showToast(message, { variant: "error" });
    return;
  }
  renderHealth(health.data);
  const controls = $("controls");
  if (canEdit(session)) {
    controls.innerHTML = "";
    for (const [label, path, variant] of LIFECYCLE_ACTIONS) {
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = label;
      if (variant) button.className = variant;
      button.addEventListener("click", async () => {
        const prompt = LIFECYCLE_CONFIRM[path];
        if (prompt) {
          const confirmed = await confirmAction(prompt);
          if (!confirmed) return;
        }
        const result = await api(path, { method: "POST", body: "{}" });
        if (!result.response.ok) {
          const message = errorMessage(result.data, "Control command failed.");
          showError("error", message);
          showToast(message, { variant: "error" });
          return;
        }
        showToast(`${label} succeeded.`, { variant: "success" });
        await loadDashboard(session);
      });
      controls.appendChild(button);
    }
  } else {
    controls.innerHTML = "";
  }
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
    status.innerHTML = `<span class="muted">Status</span>${matchmakingBadge(data.status)}`;
  }
  renderKv("matchmaking", [
    [MATCHMAKING_LABELS.REGION, data.REGION || "", "REGION"],
    [MATCHMAKING_LABELS.MM_SERVERS_REGISTER_URL, data.MM_SERVERS_REGISTER_URL || "", "MM_SERVERS_REGISTER_URL"],
    [MATCHMAKING_LABELS.MM_SERVERS_ONLINE_URL, data.MM_SERVERS_ONLINE_URL || "", "MM_SERVERS_ONLINE_URL"],
    [MATCHMAKING_LABELS.MM_SERVERS_OFFLINE_URL, data.MM_SERVERS_OFFLINE_URL || "", "MM_SERVERS_OFFLINE_URL"],
    [MATCHMAKING_LABELS.MM_SERVERS_DEREGISTER_URL, data.MM_SERVERS_DEREGISTER_URL || "", "MM_SERVERS_DEREGISTER_URL"],
    [MATCHMAKING_LABELS.registration_key_set, data.registration_key_set, "registration_key_set"],
  ]);
  const controls = $("matchmaking-controls");
  controls.innerHTML = "";
  const auto = document.createElement("label");
  auto.className = "check-row";
  auto.innerHTML = `<input type="checkbox" id="auto-register" ${data.MATCHMAKING_AUTO_REGISTER ? "checked" : ""} ${canEdit(session) ? "" : "disabled"}> Auto-register`;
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
  deregister.className = "danger";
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
    if (data.status !== "unregistered") {
      const message = "Deregister before editing the connection.";
      showError("error", message);
      showToast(message, { variant: "error" });
      return;
    }
    openMatchmakingModal(data, session);
  });
  controls.appendChild(edit);
}

function openMatchmakingModal(data, session) {
  const form = $("matchmaking-form");
  form.innerHTML = MATCHMAKING_FIELDS.map(([key, label]) =>
    `<label for="mm-${key}">${escapeHtml(label)} <span class="env-key">${escapeHtml(key)}</span></label><input id="mm-${key}" name="${key}" type="text" value="${escapeHtml(data[key] || "")}">`
  ).join("") + `<label for="mm-key">Registration key <span class="env-key">MM_REGISTRATION_KEY</span></label><input id="mm-key" name="MM_REGISTRATION_KEY" type="password" placeholder="Leave blank to keep the current key" value="">`;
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

function openConfigModal(config, session) {
  const form = $("config-form");
  form.innerHTML = CONFIG_FIELDS.map(([key, type]) => {
    const label = CONFIG_LABELS[key] || key;
    if (type === "checkbox") {
      return `<label class="check-row"><input type="checkbox" name="${key}" ${config[key] ? "checked" : ""}> ${escapeHtml(label)} <span class="env-key">${escapeHtml(key)}</span></label>`;
    }
    return `<label for="${key}">${escapeHtml(label)} <span class="env-key">${escapeHtml(key)}</span></label><input id="${key}" name="${key}" type="number" value="${escapeHtml(config[key])}">`;
  }).join("");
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
    const card = document.createElement("section");
    card.className = "card";
    card.innerHTML = `
      <div class="card-head">
        <h2>${escapeHtml(transport.name)}</h2>
        <div class="status-chip">
          <span class="muted">Connections</span>
          <strong>${escapeHtml(status.connections)} / ${escapeHtml(status.max_connections)}</strong>
          <span class="badge ${kind}">${escapeHtml(label)}</span>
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
    const toolbar = card.querySelector(".toolbar");
    const enabled = data.saved[transport.enable];
    const patch = (body, success) => changeTransports(
      session, "/admin/api/transports", { method: "PATCH", body: JSON.stringify(body) }, success);
    toolbar.appendChild(enabled
      ? actionButton("Turn off", "danger", async () => {
        const confirmed = await confirmAction({
          title: `Turn off ${transport.name}`,
          body: `New ${transport.name} connections will be refused. Connected players keep playing. ${transport.offWarning || ""}`.trim(),
          confirmLabel: "Turn off",
          danger: true,
        });
        if (!confirmed) return;
        await patch({ [transport.enable]: false }, `${transport.name} turned off.`);
      })
      : actionButton("Turn on", "", () => patch({ [transport.enable]: true }, `${transport.name} turned on.`)));
    toolbar.appendChild(actionButton("Edit settings", "secondary", () => openTransportModal(transport, data, session)));
  }
}

function openTransportModal(transport, data, session) {
  const form = $("transport-form");
  $("transport-title").textContent = `Edit ${transport.name}`;
  form.innerHTML = transport.fields.map(([key, name, type]) => {
    const value = data.saved[key];
    if (type === "checkbox") {
      return `<label class="check-row"><input type="checkbox" name="${key}" ${value ? "checked" : ""}> ${escapeHtml(name)} <span class="env-key">${key}</span></label>`;
    }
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

async function loadAccounts() {
  const { response, data } = await api("/admin/api/accounts");
  if (!response.ok) {
    const message = errorMessage(data, "Could not load accounts.");
    showError("error", message);
    showToast(message, { variant: "error" });
    return;
  }
  const accounts = data.accounts || [];
  if (!accounts.length) {
    $("accounts").innerHTML = `<tr><td class="empty-state" colspan="4">No approved accounts.</td></tr>`;
    return;
  }
  $("accounts").innerHTML = accounts.map((account) => `
    <tr>
      <td>${escapeHtml(account.username)}</td>
      <td>
        <select data-username="${escapeHtml(account.username)}" class="permission">
          <option value="view" ${account.permission === "view" ? "selected" : ""}>view</option>
          <option value="edit" ${account.permission === "edit" ? "selected" : ""}>edit</option>
        </select>
      </td>
      <td>${statusBadge(account.status)}</td>
      <td>
        <div class="btn-group">
          <button type="button" class="secondary" data-action="permission" data-username="${escapeHtml(account.username)}">Change permission</button>
          ${account.status === "disabled"
            ? `<button type="button" data-action="enable" data-username="${escapeHtml(account.username)}">Enable</button>`
            : `<button type="button" class="secondary" data-action="disable" data-username="${escapeHtml(account.username)}">Disable</button>`}
          <button type="button" class="danger" data-action="delete" data-username="${escapeHtml(account.username)}">Delete</button>
        </div>
      </td>
    </tr>
  `).join("");
}

async function loadPending() {
  const { response, data } = await api("/admin/api/accounts/pending");
  if (!response.ok) {
    const message = errorMessage(data, "Could not load pending accounts.");
    showError("error", message);
    showToast(message, { variant: "error" });
    return;
  }
  const accounts = data.accounts || [];
  if (!accounts.length) {
    $("pending").innerHTML = `<tr><td class="empty-state" colspan="3">No pending registration requests.</td></tr>`;
    return;
  }
  $("pending").innerHTML = accounts.map((account) => `
    <tr>
      <td>${escapeHtml(account.username)}</td>
      <td>${escapeHtml(account.created_at)}</td>
      <td>
        <div class="btn-group">
          <select data-username="${escapeHtml(account.username)}" class="permission">
            <option value="view">view</option>
            <option value="edit">edit</option>
          </select>
          <button type="button" data-action="approve" data-username="${escapeHtml(account.username)}">Approve</button>
          <button type="button" class="danger" data-action="delete" data-username="${escapeHtml(account.username)}">Delete</button>
        </div>
      </td>
    </tr>
  `).join("");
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
  } else if (action === "disable" || action === "enable") {
    result = await api(`/admin/api/accounts/${encodeURIComponent(username)}/${action}`, { method: "POST" });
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
    disable: "Account disabled.",
    enable: "Account enabled.",
    delete: "Account deleted.",
  }[action];
  if (success) showToast(success, { variant: "success" });
  if (page === "/admin/pending") await loadPending();
  if (page === "/admin/accounts") await loadAccounts();
}

document.addEventListener("DOMContentLoaded", async () => {
  $("login-form")?.addEventListener("submit", onLogin);
  $("register-form")?.addEventListener("submit", onRegister);
  $("password-form")?.addEventListener("submit", onPassword);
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
  $("nav-toggle")?.addEventListener("click", () => {
    const open = document.body.classList.toggle("nav-open");
    $("nav-toggle").setAttribute("aria-expanded", String(open));
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") closeOpenModals();
  });
  document.body.addEventListener("click", onAccountAction);

  try {
    if (page === "/admin/login" || page === "/admin/register") {
      const session = await me();
      if (session) {
        location.href = session.status === "pending" ? "/admin/pending-notice" : "/admin";
      }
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
    if (page === "/admin/pending") {
      const session = await requireSession("root");
      if (session) await loadPending();
    }
  } catch (error) {
    const message = error.message || "Something went wrong.";
    showError("error", message);
    showToast(message, { variant: "error" });
  }
});
