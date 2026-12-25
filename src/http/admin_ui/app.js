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

const page = location.pathname;

function $(id) {
  return document.getElementById(id);
}

function showError(id, message) {
  const node = $(id);
  if (node) node.textContent = message || "";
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
  if (!response.ok) throw new Error(errorMessage(data, "Không đọc được phiên đăng nhập."));
  return data;
}

async function logout() {
  await api("/admin/api/logout", { method: "POST" });
  location.href = "/admin/login";
}

function renderNav(session) {
  const nav = $("nav");
  if (!nav || !session) return;
  const links = [];
  if (session.status === "active" || session.is_root) {
    links.push('<a href="/admin">Trang chủ</a>');
  }
  if (session.is_root) {
    links.push('<a href="/admin/accounts">Danh sách tài khoản</a>');
    links.push('<a href="/admin/pending">Chờ duyệt</a>');
  }
  links.push('<a href="/admin/password">Đổi mật khẩu</a>');
  links.push('<a href="#" id="logout-link">Đăng xuất</a>');
  nav.innerHTML = links.join("");
  $("logout-link")?.addEventListener("click", (event) => {
    event.preventDefault();
    logout();
  });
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
    showError("error", errorMessage(data, "Đăng nhập thất bại."));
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
    showError("error", errorMessage(data, "Đăng ký thất bại."));
    return;
  }
  location.href = "/admin/login";
}

async function onPassword(event) {
  event.preventDefault();
  showError("error", "");
  $("ok").textContent = "";
  if ($("new_password").value !== $("confirm_password").value) {
    showError("error", "Mật khẩu mới nhập lại không khớp.");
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
    showError("error", errorMessage(data, "Không đổi được mật khẩu."));
    return;
  }
  $("ok").textContent = "Đã đổi mật khẩu.";
  event.target.reset();
}

function renderHealth(health) {
  const data = health.data || {};
  $("health").innerHTML = [
    ["Trạng thái", data.status],
    ["Số trận", data.active_matches],
    ["Người chơi", data.player_count],
    ["Bot", data.bot_count],
    ["Giới hạn trận", data.max_matches],
    ["Giới hạn người chơi", data.max_players],
    ["Giới hạn bot", data.max_bots],
  ].map(([label, value]) => `<div class="stat"><div class="muted">${label}</div><strong>${value ?? ""}</strong></div>`).join("");
}

function renderConfig(config) {
  $("config").innerHTML = CONFIG_FIELDS.map(([key]) =>
    `<div class="row"><span class="muted">${key}</span><strong>${config[key]}</strong></div>`
  ).join("");
}

async function loadDashboard(session) {
  showError("error", "");
  const health = await api("/internal/health");
  if (!health.response.ok) {
    showError("error", errorMessage(health.data, "Không tải được trạng thái."));
    return;
  }
  const config = await api("/internal/config");
  if (!config.response.ok) {
    showError("error", errorMessage(config.data, "Không tải được cấu hình."));
    return;
  }
  renderHealth(health.data);
  renderConfig(config.data);
  const controls = $("controls");
  const edit = $("edit-config");
  if (canEdit(session)) {
    controls.innerHTML = "";
    for (const [label, path] of [
      ["Drain", "/internal/drain"],
      ["Resume", "/internal/resume"],
      ["Start", "/internal/lifecycle/start"],
      ["Stop", "/internal/lifecycle/stop"],
      ["Reset", "/internal/lifecycle/reset"],
    ]) {
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = label;
      button.addEventListener("click", async () => {
        const result = await api(path, { method: "POST", body: "{}" });
        if (!result.response.ok) {
          showError("error", errorMessage(result.data, "Lệnh điều khiển thất bại."));
          return;
        }
        await loadDashboard(session);
      });
      controls.appendChild(button);
    }
    edit.classList.remove("hidden");
    edit.onclick = () => openConfigModal(config.data, session);
  } else {
    controls.innerHTML = "";
    edit.classList.add("hidden");
  }
}

function openConfigModal(config, session) {
  const form = $("config-form");
  form.innerHTML = CONFIG_FIELDS.map(([key, type]) => {
    if (type === "checkbox") {
      return `<label><input type="checkbox" name="${key}" ${config[key] ? "checked" : ""}> ${key}</label>`;
    }
    return `<label for="${key}">${key}</label><input id="${key}" name="${key}" type="number" value="${config[key]}">`;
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
      $("config-error").textContent = errorMessage(result.data, "Cấu hình không hợp lệ.");
      return;
    }
    $("config-modal").classList.add("hidden");
    await loadDashboard(session);
  };
}

async function loadAccounts() {
  const { response, data } = await api("/admin/api/accounts");
  if (!response.ok) {
    showError("error", errorMessage(data, "Không tải được danh sách tài khoản."));
    return;
  }
  $("accounts").innerHTML = (data.accounts || []).map((account) => `
    <tr>
      <td>${account.username}</td>
      <td>
        <select data-username="${account.username}" class="permission">
          <option value="view" ${account.permission === "view" ? "selected" : ""}>view</option>
          <option value="edit" ${account.permission === "edit" ? "selected" : ""}>edit</option>
        </select>
      </td>
      <td>${account.status}</td>
      <td>
        <button type="button" data-action="permission" data-username="${account.username}">Đổi quyền</button>
        ${account.status === "disabled"
          ? `<button type="button" data-action="enable" data-username="${account.username}">Mở</button>`
          : `<button type="button" class="secondary" data-action="disable" data-username="${account.username}">Khóa</button>`}
        <button type="button" class="danger" data-action="delete" data-username="${account.username}">Xóa</button>
      </td>
    </tr>
  `).join("");
}

async function loadPending() {
  const { response, data } = await api("/admin/api/accounts/pending");
  if (!response.ok) {
    showError("error", errorMessage(data, "Không tải được hàng chờ."));
    return;
  }
  $("pending").innerHTML = (data.accounts || []).map((account) => `
    <tr>
      <td>${account.username}</td>
      <td>${account.created_at}</td>
      <td>
        <select data-username="${account.username}" class="permission">
          <option value="view">view</option>
          <option value="edit">edit</option>
        </select>
        <button type="button" data-action="approve" data-username="${account.username}">Duyệt</button>
        <button type="button" class="danger" data-action="delete" data-username="${account.username}">Xóa</button>
      </td>
    </tr>
  `).join("");
}

async function onAccountAction(event) {
  const button = event.target.closest("button[data-action]");
  if (!button) return;
  const username = button.dataset.username;
  const action = button.dataset.action;
  const permission = document.querySelector(`select[data-username="${username}"]`)?.value;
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
    showError("error", errorMessage(result.data, "Thao tác thất bại."));
    return;
  }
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
    showError("error", error.message || "Có lỗi xảy ra.");
  }
});
