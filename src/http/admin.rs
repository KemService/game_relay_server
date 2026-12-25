use std::net::SocketAddr;
use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, patch, post},
};
use serde::{Deserialize, Serialize};

use crate::config::{
    AccountError, AccountStatus, AdminAccount, AdminPermission, AdminSession, SESSION_TTL_SECS,
};

use super::PublicState;

const COOKIE: &str = "relay_admin";

const LOGIN_HTML: &str = include_str!("admin_ui/login.html");
const REGISTER_HTML: &str = include_str!("admin_ui/register.html");
const PASSWORD_HTML: &str = include_str!("admin_ui/password.html");
const PENDING_NOTICE_HTML: &str = include_str!("admin_ui/pending_notice.html");
const DASHBOARD_HTML: &str = include_str!("admin_ui/dashboard.html");
const ACCOUNTS_HTML: &str = include_str!("admin_ui/accounts.html");
const PENDING_HTML: &str = include_str!("admin_ui/pending.html");
const APP_CSS: &str = include_str!("admin_ui/app.css");
const APP_JS: &str = include_str!("admin_ui/app.js");

pub(super) fn router(state: Arc<PublicState>) -> Router<Arc<PublicState>> {
    Router::new()
        .route("/admin", get(dashboard_page))
        .route("/admin/login", get(login_page))
        .route("/admin/register", get(register_page))
        .route("/admin/password", get(password_page))
        .route("/admin/pending-notice", get(pending_notice_page))
        .route("/admin/accounts", get(accounts_page))
        .route("/admin/pending", get(pending_page))
        .route("/admin/app.css", get(css))
        .route("/admin/app.js", get(js))
        .route(
            "/admin/api/register",
            post(register).layer(DefaultBodyLimit::max(512)),
        )
        .route(
            "/admin/api/login",
            post(login).layer(DefaultBodyLimit::max(512)),
        )
        .route("/admin/api/logout", post(logout))
        .route("/admin/api/me", get(me))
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
        .with_state(state)
}

async fn login_page() -> Html<&'static str> {
    Html(LOGIN_HTML)
}
async fn register_page() -> Html<&'static str> {
    Html(REGISTER_HTML)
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
async fn accounts_page() -> Html<&'static str> {
    Html(ACCOUNTS_HTML)
}
async fn pending_page() -> Html<&'static str> {
    Html(PENDING_HTML)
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
    status: AccountStatus,
    permission: Option<AdminPermission>,
    is_root: bool,
}

#[derive(Serialize)]
struct AccountsResponse {
    accounts: Vec<AdminAccount>,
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
        .register_account(&body.username, &body.password)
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
            let mut response = Json(MeResponse {
                username: session.username,
                status: session.status,
                permission: session.permission,
                is_root: session.is_root,
            })
            .into_response();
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
        Ok(session) => Json(MeResponse {
            username: session.username,
            status: session.status,
            permission: session.permission,
            is_root: session.is_root,
        })
        .into_response(),
        Err(response) => response,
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

async fn list_accounts(State(state): State<Arc<PublicState>>, headers: HeaderMap) -> Response {
    if let Err(response) = require_root(&state, &headers).await {
        return response;
    }
    match state.store.list_accounts(false).await {
        Ok(accounts) => Json(AccountsResponse { accounts }).into_response(),
        Err(error) => account_error(error),
    }
}

async fn list_pending(State(state): State<Arc<PublicState>>, headers: HeaderMap) -> Response {
    if let Err(response) = require_root(&state, &headers).await {
        return response;
    }
    match state.store.list_accounts(true).await {
        Ok(accounts) => Json(AccountsResponse { accounts }).into_response(),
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
