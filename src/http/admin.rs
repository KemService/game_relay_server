use std::net::SocketAddr;
use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, patch, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::{
    AccountError, AccountStatus, AdminAccount, AdminPermission, AdminSession, MatchmakingStatus,
    MatchmakingUpdate, SESSION_TTL_SECS, TransportSettings, connection_fields_changed,
    validate_matchmaking_patch,
};

use super::lifecycle::RegisterMode;
use super::listeners::{ApplyError, Kind};

use super::PublicState;

const COOKIE: &str = "relay_admin";

const LOGIN_HTML: &str = include_str!("admin_ui/login.html");
const REGISTER_HTML: &str = include_str!("admin_ui/register.html");
const PASSWORD_HTML: &str = include_str!("admin_ui/password.html");
const PENDING_NOTICE_HTML: &str = include_str!("admin_ui/pending_notice.html");
const DASHBOARD_HTML: &str = include_str!("admin_ui/dashboard.html");
const CONFIGURATION_HTML: &str = include_str!("admin_ui/configuration.html");
const MATCHMAKING_HTML: &str = include_str!("admin_ui/matchmaking.html");
const TRANSPORTS_HTML: &str = include_str!("admin_ui/transports.html");
const ACCOUNTS_HTML: &str = include_str!("admin_ui/accounts.html");
const SIGNUP_REQUESTS_HTML: &str = include_str!("admin_ui/signup_requests.html");
const PROFILE_HTML: &str = include_str!("admin_ui/profile.html");
const APP_CSS: &str = include_str!("admin_ui/app.css");
const APP_JS: &str = include_str!("admin_ui/app.js");

pub(super) fn router(state: Arc<PublicState>) -> Router<Arc<PublicState>> {
    Router::new()
        .route("/admin", get(dashboard_page))
        .route("/admin/login", get(login_page))
        .route("/admin/register", get(register_page))
        .route("/admin/password", get(password_page))
        .route("/admin/profile", get(profile_page))
        .route("/admin/pending-notice", get(pending_notice_page))
        .route("/admin/configuration", get(configuration_page))
        .route("/admin/matchmaking", get(matchmaking_page))
        .route("/admin/transports", get(transports_page))
        .route("/admin/accounts", get(accounts_page))
        .route("/admin/signup-requests", get(signup_requests_page))
        .route("/admin/app.css", get(css))
        .route("/admin/app.js", get(js))
        .route(
            "/admin/api/register",
            post(register).layer(DefaultBodyLimit::max(2048)),
        )
        .route(
            "/admin/api/login",
            post(login).layer(DefaultBodyLimit::max(512)),
        )
        .route("/admin/api/logout", post(logout))
        .route("/admin/api/me", get(me))
        .route(
            "/admin/api/profile",
            patch(update_profile).layer(DefaultBodyLimit::max(2048)),
        )
        .route(
            "/admin/api/password",
            post(change_password).layer(DefaultBodyLimit::max(512)),
        )
        .route("/admin/api/accounts", get(list_accounts))
        .route("/admin/api/accounts/pending", get(list_pending))
        .route(
            "/admin/api/accounts/{username}/approve",
            post(approve).layer(DefaultBodyLimit::max(256)),
        )
        .route(
            "/admin/api/accounts/{username}/permission",
            patch(set_permission).layer(DefaultBodyLimit::max(256)),
        )
        .route("/admin/api/accounts/{username}/disable", post(disable))
        .route("/admin/api/accounts/{username}/enable", post(enable))
        .route("/admin/api/accounts/{username}", delete(remove_account))
        .route(
            "/admin/api/matchmaking",
            get(get_matchmaking).patch(patch_matchmaking),
        )
        .route(
            "/admin/api/matchmaking/register",
            post(register_matchmaking).layer(DefaultBodyLimit::max(64)),
        )
        .route(
            "/admin/api/matchmaking/deregister",
            post(deregister_matchmaking).layer(DefaultBodyLimit::max(64)),
        )
        .route(
            "/admin/api/transports",
            get(get_transports)
                .patch(patch_transports)
                .layer(DefaultBodyLimit::max(16 * 1024)),
        )
        .route(
            "/admin/api/transports/pause",
            post(pause_transports).layer(DefaultBodyLimit::max(64)),
        )
        .route(
            "/admin/api/transports/resume",
            post(resume_transports).layer(DefaultBodyLimit::max(64)),
        )
        .with_state(state)
}

async fn login_page() -> Html<&'static str> {
    Html(LOGIN_HTML)
}
async fn register_page() -> Html<&'static str> {
    Html(REGISTER_HTML)
}
async fn profile_page() -> Html<&'static str> {
    Html(PROFILE_HTML)
}
async fn password_page() -> Html<&'static str> {
    Html(PASSWORD_HTML)
}
async fn pending_notice_page() -> Html<&'static str> {
    Html(PENDING_NOTICE_HTML)
}
async fn dashboard_page() -> Html<&'static str> {
    Html(DASHBOARD_HTML)
}
async fn configuration_page() -> Html<&'static str> {
    Html(CONFIGURATION_HTML)
}
async fn matchmaking_page() -> Html<&'static str> {
    Html(MATCHMAKING_HTML)
}
async fn transports_page() -> Html<&'static str> {
    Html(TRANSPORTS_HTML)
}
async fn accounts_page() -> Html<&'static str> {
    Html(ACCOUNTS_HTML)
}
async fn signup_requests_page() -> Html<&'static str> {
    Html(SIGNUP_REQUESTS_HTML)
}
async fn css() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], APP_CSS)
}
async fn js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        APP_JS,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credentials {
    username: String,
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    username: String,
    password: String,
    display_name: String,
    email: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    display_name: String,
    email: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PasswordChange {
    current_password: String,
    new_password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PermissionBody {
    permission: String,
}

#[derive(Serialize)]
struct MeResponse {
    username: String,
    display_name: String,
    email: String,
    status: AccountStatus,
    permission: Option<AdminPermission>,
    is_root: bool,
}

impl From<AdminSession> for MeResponse {
    fn from(session: AdminSession) -> Self {
        Self {
            username: session.username,
            display_name: session.display_name,
            email: session.email,
            status: session.status,
            permission: session.permission,
            is_root: session.is_root,
        }
    }
}

#[derive(Serialize)]
struct AccountsResponse {
    accounts: Vec<AdminAccount>,
    total: u64,
    page: u32,
    per_page: u32,
}

#[derive(Deserialize)]
struct PageQuery {
    page: Option<u32>,
    per_page: Option<u32>,
}

#[derive(Serialize)]
struct ErrorBody {
    success: bool,
    code: &'static str,
    message: &'static str,
}

async fn register(
    State(state): State<Arc<PublicState>>,
    ConnectInfo(address): ConnectInfo<SocketAddr>,
    Json(body): Json<Registration>,
) -> Response {
    if !state.allow_auth(address.ip()) {
        return api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "RATE_LIMITED",
            "Too many requests",
        );
    }
    match state
        .store
        .register_account(
            &body.username,
            &body.password,
            &body.display_name,
            &body.email,
        )
        .await
    {
        Ok(()) => (
            StatusCode::CREATED,
            Json(serde_json::json!({
                "success": true,
                "status": "pending"
            })),
        )
            .into_response(),
        Err(error) => account_error(error),
    }
}

async fn login(
    State(state): State<Arc<PublicState>>,
    ConnectInfo(address): ConnectInfo<SocketAddr>,
    Json(body): Json<Credentials>,
) -> Response {
    if !state.allow_auth(address.ip()) {
        return api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "RATE_LIMITED",
            "Too many requests",
        );
    }
    match state
        .store
        .login_account(&body.username, &body.password)
        .await
    {
        Ok((session, token)) => {
            let mut response = Json(MeResponse::from(session)).into_response();
            if let Ok(cookie) = HeaderValue::from_str(&session_cookie(&token, SESSION_TTL_SECS)) {
                response.headers_mut().insert(header::SET_COOKIE, cookie);
            }
            response
        }
        Err(error) => account_error(error),
    }
}

async fn logout(State(state): State<Arc<PublicState>>, headers: HeaderMap) -> Response {
    if let Some(token) = session_token(&headers) {
        let _ = state.store.logout_session(&token).await;
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    if let Ok(cookie) = HeaderValue::from_str(&session_cookie("", 0)) {
        response.headers_mut().insert(header::SET_COOKIE, cookie);
    }
    response
}

async fn me(State(state): State<Arc<PublicState>>, headers: HeaderMap) -> Response {
    match require_session(&state, &headers).await {
        Ok(session) => Json(MeResponse::from(session)).into_response(),
        Err(response) => response,
    }
}

async fn update_profile(
    State(state): State<Arc<PublicState>>,
    headers: HeaderMap,
    Json(body): Json<Profile>,
) -> Response {
    let session = match require_session(&state, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !same_origin(&headers) {
        return api_error(StatusCode::FORBIDDEN, "FORBIDDEN", "Forbidden");
    }
    match state
        .store
        .update_profile(&session.username, &body.display_name, &body.email)
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => account_error(error),
    }
}

async fn change_password(
    State(state): State<Arc<PublicState>>,
    headers: HeaderMap,
    Json(body): Json<PasswordChange>,
) -> Response {
    let session = match require_session(&state, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !same_origin(&headers) {
        return api_error(StatusCode::FORBIDDEN, "FORBIDDEN", "Forbidden");
    }
    let Some(token) = session_token(&headers) else {
        return api_error(StatusCode::UNAUTHORIZED, "UNAUTHORIZED", "Unauthorized");
    };
    match state
        .store
        .change_password(
            &session.username,
            &body.current_password,
            &body.new_password,
            &token,
        )
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => account_error(error),
    }
}

async fn list_accounts(
    State(state): State<Arc<PublicState>>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Response {
    accounts_page_of(&state, &headers, query, false).await
}

async fn list_pending(
    State(state): State<Arc<PublicState>>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Response {
    accounts_page_of(&state, &headers, query, true).await
}

async fn accounts_page_of(
    state: &PublicState,
    headers: &HeaderMap,
    query: PageQuery,
    pending: bool,
) -> Response {
    if let Err(response) = require_root(state, headers).await {
        return response;
    }
    let page = query.page.unwrap_or(1).max(1);
    let per_page = query.per_page.unwrap_or(20).clamp(1, 100);
    match state.store.list_accounts(pending, page, per_page).await {
        Ok((accounts, total)) => Json(AccountsResponse {
            accounts,
            total,
            page,
            per_page,
        })
        .into_response(),
        Err(error) => account_error(error),
    }
}

async fn approve(
    State(state): State<Arc<PublicState>>,
    Path(username): Path<String>,
    headers: HeaderMap,
    Json(body): Json<PermissionBody>,
) -> Response {
    if let Err(response) = require_root_mut(&state, &headers).await {
        return response;
    }
    let Some(permission) = parse_permission(&body.permission) else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "INVALID_REQUEST",
            "Invalid request",
        );
    };
    match state.store.approve_account(&username, permission).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => account_error(error),
    }
}

async fn set_permission(
    State(state): State<Arc<PublicState>>,
    Path(username): Path<String>,
    headers: HeaderMap,
    Json(body): Json<PermissionBody>,
) -> Response {
    if let Err(response) = require_root_mut(&state, &headers).await {
        return response;
    }
    let Some(permission) = parse_permission(&body.permission) else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "INVALID_REQUEST",
            "Invalid request",
        );
    };
    match state.store.set_permission(&username, permission).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => account_error(error),
    }
}

async fn disable(
    State(state): State<Arc<PublicState>>,
    Path(username): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = require_root_mut(&state, &headers).await {
        return response;
    }
    match state.store.disable_account(&username).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => account_error(error),
    }
}

async fn enable(
    State(state): State<Arc<PublicState>>,
    Path(username): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = require_root_mut(&state, &headers).await {
        return response;
    }
    match state.store.enable_account(&username).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => account_error(error),
    }
}

async fn remove_account(
    State(state): State<Arc<PublicState>>,
    Path(username): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = require_root_mut(&state, &headers).await {
        return response;
    }
    match state.store.delete_account(&username).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => account_error(error),
    }
}

#[derive(Serialize)]
struct MatchmakingResponse {
    #[serde(rename = "MATCHMAKING_AUTO_REGISTER")]
    auto_register: bool,
    #[serde(rename = "REGION")]
    region: Option<String>,
    #[serde(rename = "MM_SERVERS_REGISTER_URL")]
    servers_register_url: Option<String>,
    #[serde(rename = "MM_SERVERS_ONLINE_URL")]
    servers_online_url: Option<String>,
    #[serde(rename = "MM_SERVERS_OFFLINE_URL")]
    servers_offline_url: Option<String>,
    #[serde(rename = "MM_SERVERS_DEREGISTER_URL")]
    servers_deregister_url: Option<String>,
    registration_key_set: bool,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    warning: Option<&'static str>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MatchmakingPatch {
    #[serde(rename = "MATCHMAKING_AUTO_REGISTER")]
    auto_register: Option<bool>,
    #[serde(rename = "REGION")]
    region: Option<String>,
    #[serde(rename = "MM_SERVERS_REGISTER_URL")]
    servers_register_url: Option<String>,
    #[serde(rename = "MM_SERVERS_ONLINE_URL")]
    servers_online_url: Option<String>,
    #[serde(rename = "MM_SERVERS_OFFLINE_URL")]
    servers_offline_url: Option<String>,
    #[serde(rename = "MM_SERVERS_DEREGISTER_URL")]
    servers_deregister_url: Option<String>,
    #[serde(rename = "MM_REGISTRATION_KEY")]
    registration_key: Option<String>,
}

fn matchmaking_response(state: &PublicState, warning: Option<&'static str>) -> MatchmakingResponse {
    let settings = state.matchmaking_settings();
    let registration_key_set = settings.registration_key_set();
    MatchmakingResponse {
        auto_register: settings.auto_register,
        region: settings.region,
        servers_register_url: settings.servers_register_url,
        servers_online_url: settings.servers_online_url,
        servers_offline_url: settings.servers_offline_url,
        servers_deregister_url: settings.servers_deregister_url,
        registration_key_set,
        status: state.store.matchmaking_status().as_str(),
        warning,
    }
}

async fn get_matchmaking(State(state): State<Arc<PublicState>>, headers: HeaderMap) -> Response {
    if let Err(response) = require_active(&state, &headers).await {
        return response;
    }
    Json(matchmaking_response(&state, None)).into_response()
}

async fn patch_matchmaking(
    State(state): State<Arc<PublicState>>,
    headers: HeaderMap,
    Json(body): Json<MatchmakingPatch>,
) -> Response {
    if let Err(response) = require_edit_mut(&state, &headers).await {
        return response;
    }
    let current = state.matchmaking_settings();
    let update = MatchmakingUpdate {
        auto_register: body.auto_register,
        region: body.region.map(Some),
        servers_register_url: body.servers_register_url,
        servers_online_url: body.servers_online_url,
        servers_offline_url: body.servers_offline_url,
        servers_deregister_url: body.servers_deregister_url,
        registration_key: body.registration_key,
    };
    let next = match validate_matchmaking_patch(&current, update) {
        Ok(next) => next,
        Err(_) => {
            return api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "INVALID_REQUEST",
                "Invalid configuration",
            );
        }
    };
    if connection_fields_changed(&current, &next)
        && state.store.matchmaking_status() != MatchmakingStatus::Unregistered
    {
        return api_error(
            StatusCode::CONFLICT,
            "CONFLICT",
            "Deregister before changing Matchmaking connection settings",
        );
    }
    let saved = match state.store.save_matchmaking_settings(next).await {
        Ok(saved) => saved,
        Err(_) => {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                "Internal error",
            );
        }
    };
    let became_auto = !current.auto_register && saved.auto_register;
    state.replace_matchmaking_settings(saved);
    if became_auto && state.store.matchmaking_status() == MatchmakingStatus::Unregistered {
        state
            .suppress_auto_register
            .store(false, std::sync::atomic::Ordering::Release);
        let _ = state.register(RegisterMode::Boot).await;
    }
    Json(matchmaking_response(&state, None)).into_response()
}

async fn register_matchmaking(
    State(state): State<Arc<PublicState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = require_edit_mut(&state, &headers).await {
        return response;
    }
    if matches!(
        state.store.matchmaking_status(),
        MatchmakingStatus::PendingVerify | MatchmakingStatus::Verified
    ) {
        return Json(matchmaking_response(&state, None)).into_response();
    }
    if state.startup.client_host.is_none() || !state.matchmaking_settings().connection_ready() {
        return api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_REQUEST",
            "CLIENT_HOST and Matchmaking connection settings are required",
        );
    }
    state
        .suppress_auto_register
        .store(false, std::sync::atomic::Ordering::Release);
    if !state.register(RegisterMode::Manual).await {
        return api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Matchmaking registration failed",
        );
    }
    Json(matchmaking_response(&state, None)).into_response()
}

async fn deregister_matchmaking(
    State(state): State<Arc<PublicState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = require_edit_mut(&state, &headers).await {
        return response;
    }
    match state.deregister_matchmaking().await {
        Ok(true) => Json(matchmaking_response(
            &state,
            Some("Matchmaking deregister failed; local enrollment was cleared"),
        ))
        .into_response(),
        Ok(false) => Json(matchmaking_response(&state, None)).into_response(),
        Err(()) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Internal error",
        ),
    }
}

#[derive(Serialize)]
struct TransportsResponse {
    saved: TransportSettings,
    /// What connections are accepted with until the next Reset.
    running: TransportSettings,
    reset_required: bool,
    paused: bool,
    websocket: TransportStatus,
    tcp: TransportStatus,
    kcp: TransportStatus,
}

#[derive(Serialize)]
struct TransportStatus {
    state: &'static str,
    connections: usize,
    max_connections: usize,
}

fn transports_response(state: &PublicState) -> Response {
    let Some(saved) = state.store.transports() else {
        return api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Internal error",
        );
    };
    let current = state.running();
    // Switches apply at once, so they never wait for a Reset.
    let running = TransportSettings {
        enable_web_socket: saved.enable_web_socket,
        enable_tcp: saved.enable_tcp,
        enable_kcp: saved.enable_kcp,
        ..current.settings.clone()
    };
    let status = |kind| TransportStatus {
        state: if !state.enabled(kind) {
            "disabled"
        } else if state.listening(kind) {
            "listening"
        } else {
            "error"
        },
        connections: state.connections(kind),
        max_connections: current.max_connections(kind),
    };
    Json(TransportsResponse {
        reset_required: saved != running,
        saved,
        running,
        paused: state.paused(),
        websocket: status(Kind::WebSocket),
        tcp: status(Kind::Tcp),
        kcp: status(Kind::Kcp),
    })
    .into_response()
}

async fn get_transports(State(state): State<Arc<PublicState>>, headers: HeaderMap) -> Response {
    if let Err(response) = require_active(&state, &headers).await {
        return response;
    }
    transports_response(&state)
}

async fn patch_transports(
    State(state): State<Arc<PublicState>>,
    headers: HeaderMap,
    Json(patch): Json<Map<String, Value>>,
) -> Response {
    if let Err(response) = require_edit_mut(&state, &headers).await {
        return response;
    }
    // Its own task, so that a caller who hangs up cannot leave it half applied.
    let task = {
        let state = Arc::clone(&state);
        tokio::spawn(async move { state.update_transports(&patch).await })
    };
    match task.await {
        Ok(Ok(())) => transports_response(&state),
        Ok(Err(ApplyError::Invalid("ENABLE_WEB_SOCKET"))) => api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_REQUEST",
            "At least one transport must stay enabled",
        ),
        Ok(Err(ApplyError::Invalid(name))) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({
                "success": false,
                "code": "INVALID_REQUEST",
                "message": format!("Invalid value for {name}"),
            })),
        )
            .into_response(),
        Ok(Err(ApplyError::Port(message))) => api_error(StatusCode::CONFLICT, "CONFLICT", message),
        _ => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Internal error",
        ),
    }
}

async fn pause_transports(State(state): State<Arc<PublicState>>, headers: HeaderMap) -> Response {
    if let Err(response) = require_edit_mut(&state, &headers).await {
        return response;
    }
    state.set_paused(true);
    transports_response(&state)
}

async fn resume_transports(State(state): State<Arc<PublicState>>, headers: HeaderMap) -> Response {
    if let Err(response) = require_edit_mut(&state, &headers).await {
        return response;
    }
    state.set_paused(false);
    transports_response(&state)
}

async fn require_active(
    state: &PublicState,
    headers: &HeaderMap,
) -> Result<AdminSession, Response> {
    let session = require_session(state, headers).await?;
    if session.status == AccountStatus::Active || session.is_root {
        Ok(session)
    } else {
        Err(api_error(StatusCode::FORBIDDEN, "FORBIDDEN", "Forbidden"))
    }
}

async fn require_edit_mut(
    state: &PublicState,
    headers: &HeaderMap,
) -> Result<AdminSession, Response> {
    if !same_origin(headers) {
        return Err(api_error(StatusCode::FORBIDDEN, "FORBIDDEN", "Forbidden"));
    }
    let session = require_active(state, headers).await?;
    if session.is_root || session.permission == Some(AdminPermission::Edit) {
        Ok(session)
    } else {
        Err(api_error(StatusCode::FORBIDDEN, "FORBIDDEN", "Forbidden"))
    }
}

async fn require_session(
    state: &PublicState,
    headers: &HeaderMap,
) -> Result<AdminSession, Response> {
    let Some(token) = session_token(headers) else {
        return Err(api_error(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
            "Unauthorized",
        ));
    };
    match state.store.session(&token).await {
        Ok(Some(session)) => Ok(session),
        Ok(None) => Err(api_error(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
            "Unauthorized",
        )),
        Err(_) => Err(api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Internal error",
        )),
    }
}

async fn require_root(state: &PublicState, headers: &HeaderMap) -> Result<AdminSession, Response> {
    let session = require_session(state, headers).await?;
    if session.is_root {
        Ok(session)
    } else {
        Err(api_error(StatusCode::FORBIDDEN, "FORBIDDEN", "Forbidden"))
    }
}

async fn require_root_mut(
    state: &PublicState,
    headers: &HeaderMap,
) -> Result<AdminSession, Response> {
    if !same_origin(headers) {
        return Err(api_error(StatusCode::FORBIDDEN, "FORBIDDEN", "Forbidden"));
    }
    require_root(state, headers).await
}

pub(super) fn session_token(headers: &HeaderMap) -> Option<String> {
    let cookie = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in cookie.split(';') {
        let part = part.trim();
        if let Some(value) = part.strip_prefix(&format!("{COOKIE}="))
            && crate::credentials::valid_token(value)
        {
            return Some(value.to_owned());
        }
    }
    None
}

pub(super) fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    origin == format!("http://{host}") || origin == format!("https://{host}")
}

fn session_cookie(token: &str, max_age: i64) -> String {
    format!("{COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}")
}

fn parse_permission(value: &str) -> Option<AdminPermission> {
    match value {
        "view" => Some(AdminPermission::View),
        "edit" => Some(AdminPermission::Edit),
        _ => None,
    }
}

fn account_error(error: AccountError) -> Response {
    match error {
        AccountError::InvalidUsername | AccountError::InvalidPassword => api_error(
            StatusCode::BAD_REQUEST,
            "INVALID_REQUEST",
            "Invalid request",
        ),
        AccountError::InvalidDisplayName => api_error(
            StatusCode::BAD_REQUEST,
            "INVALID_REQUEST",
            "Display name must be 1 to 64 characters",
        ),
        AccountError::InvalidEmail => api_error(
            StatusCode::BAD_REQUEST,
            "INVALID_REQUEST",
            "Email address is invalid",
        ),
        AccountError::UsernameTaken => api_error(
            StatusCode::CONFLICT,
            "CONFLICT",
            "Username already registered",
        ),
        AccountError::InvalidCredentials => {
            api_error(StatusCode::UNAUTHORIZED, "UNAUTHORIZED", "Unauthorized")
        }
        AccountError::Disabled | AccountError::Forbidden => {
            api_error(StatusCode::FORBIDDEN, "FORBIDDEN", "Forbidden")
        }
        AccountError::NotFound => api_error(StatusCode::NOT_FOUND, "NOT_FOUND", "Not found"),
        AccountError::ReadFailed | AccountError::WriteFailed => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Internal error",
        ),
    }
}

fn api_error(status: StatusCode, code: &'static str, message: &'static str) -> Response {
    (
        status,
        Json(ErrorBody {
            success: false,
            code,
            message,
        }),
    )
        .into_response()
}
