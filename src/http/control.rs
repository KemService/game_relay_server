use std::{collections::HashSet, sync::Arc};

use bytes::Bytes;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRequest, Path, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize, de::IgnoredAny};
use serde_json::value::RawValue;
use subtle::ConstantTimeEq;
use tokio::time::timeout;

use crate::{
    config::{AccountStatus, AdminConfig, AdminPermission, MatchmakingStatus, StoreError},
    room::{AcceptedMatch, MatchMember, RoomError},
};

use super::{
    PublicState, admin,
    lifecycle::Operation,
    listeners::ApplyError,
    reply::{envelope_failures, error, ok},
};

pub(super) fn router(state: Arc<PublicState>) -> Router {
    Router::new()
        .route("/internal/health", get(health))
        .route("/internal/config", get(get_config).patch(patch_config))
        .route("/internal/drain", post(drain))
        .route("/internal/resume", post(resume))
        .route("/internal/lifecycle/{operation}", post(lifecycle))
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .route_layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            authorize,
        ))
        .route(
            "/internal/rooms/accept",
            post(accept)
                .layer(DefaultBodyLimit::max(1024 * 1024))
                .route_layer(middleware::from_fn_with_state(
                    Arc::clone(&state),
                    authorize_matchmaking,
                )),
        )
        .route(
            "/api/internal/matchmaking/verify",
            post(verify).layer(DefaultBodyLimit::max(512)),
        )
        .merge(admin::router(Arc::clone(&state)))
        .layer(middleware::map_response(envelope_failures))
        .with_state(state)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AcceptRequest {
    match_id: String,
    mode: String,
    players: Vec<Box<RawValue>>,
    user_data_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AcceptPlayer {
    player_id: Option<String>,
    bot_id: Option<String>,
    team: i64,
    is_bot: bool,
    is_room_master: bool,
    join_token: String,
    data_token: Option<String>,
    #[serde(rename = "data_token_expires_at")]
    _data_token_expires_at: Option<IgnoredAny>,
}

async fn accept(State(state): State<Arc<PublicState>>, request: Request) -> Response {
    if state.store.matchmaking_status() == MatchmakingStatus::Unregistered {
        return StatusCode::NOT_FOUND.into_response();
    }
    if state.store.matchmaking_status() != MatchmakingStatus::Verified {
        return error(StatusCode::UNAUTHORIZED, "UNAUTHORIZED", "Unauthorized");
    }
    let startup = &state.startup;
    let Some(client_host) = &startup.client_host else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Service unavailable",
        );
    };
    let Ok(Ok(Json(body))) = timeout(
        state.auth_timeout(),
        Json::<Box<RawValue>>::from_request(request, &state),
    )
    .await
    else {
        return invalid();
    };
    if !body.get().starts_with('{') {
        return invalid();
    }
    let Ok(body) = serde_json::from_str::<AcceptRequest>(body.get()) else {
        return invalid();
    };
    let Some((match_id, members, user_data_url)) = validate(body) else {
        return invalid();
    };
    let admin = state.admin();
    let response = AcceptedMatch {
        client_host: client_host.clone(),
        client_port: state.client_port(),
        token_ttl_seconds: admin.matchmaking_join_token_ttl_sec,
    };
    // A paused Relay would hand out tokens that cannot be used.
    if state.paused() {
        return error(StatusCode::CONFLICT, "DRAINING", "Server is draining");
    }
    let accepted =
        state
            .rooms
            .accept_match(admin, match_id.clone(), members, user_data_url, response);
    match accepted {
        // Saved before answering, so the end of the match is reported even
        // after a restart.
        Ok(data) => match state.store.add_match_report(match_id).await {
            Ok(()) => ok(data),
            Err(_) => error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                "Internal error",
            ),
        },
        Err(RoomError::ServerFull) => error(StatusCode::CONFLICT, "SERVER_FULL", "Server is full"),
        Err(RoomError::Draining) => error(StatusCode::CONFLICT, "DRAINING", "Server is draining"),
        Err(RoomError::InvalidAllocation | RoomError::AlreadyAllocated) => invalid(),
        Err(RoomError::Unavailable) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Service unavailable",
        ),
        Err(_) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Internal error",
        ),
    }
}

async fn authorize(
    State(state): State<Arc<PublicState>>,
    request: Request,
    next: Next,
) -> Response {
    let secret = state.store.server_secret();
    if authorized(request.headers(), secret.as_deref()) {
        return next.run(request).await;
    }
    let Some(token) = admin::session_token(request.headers()) else {
        return error(StatusCode::UNAUTHORIZED, "UNAUTHORIZED", "Unauthorized");
    };
    let session = match state.store.session(&token).await {
        Ok(Some(session)) => session,
        Ok(None) => {
            return error(StatusCode::UNAUTHORIZED, "UNAUTHORIZED", "Unauthorized");
        }
        Err(_) => {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                "Internal error",
            );
        }
    };
    if session.status != AccountStatus::Active && !session.is_root {
        return error(StatusCode::FORBIDDEN, "FORBIDDEN", "Forbidden");
    }
    let view_only = !session.is_root && session.permission == Some(AdminPermission::View);
    let read = request.method() == Method::GET
        && matches!(
            request.uri().path(),
            "/internal/health" | "/internal/config"
        );
    if view_only && !read {
        return error(StatusCode::FORBIDDEN, "FORBIDDEN", "Forbidden");
    }
    if !session.is_root
        && session.permission != Some(AdminPermission::View)
        && session.permission != Some(AdminPermission::Edit)
    {
        return error(StatusCode::FORBIDDEN, "FORBIDDEN", "Forbidden");
    }
    if request.method() != Method::GET && !admin::same_origin(request.headers()) {
        return error(StatusCode::FORBIDDEN, "FORBIDDEN", "Forbidden");
    }
    next.run(request).await
}

async fn authorize_matchmaking(
    State(state): State<Arc<PublicState>>,
    request: Request,
    next: Next,
) -> Response {
    match state.store.matchmaking_status() {
        MatchmakingStatus::Unregistered => StatusCode::NOT_FOUND.into_response(),
        MatchmakingStatus::PendingVerify => {
            error(StatusCode::UNAUTHORIZED, "UNAUTHORIZED", "Unauthorized")
        }
        MatchmakingStatus::Verified => {
            let secret = state.store.server_secret();
            if authorized(request.headers(), secret.as_deref()) {
                next.run(request).await
            } else {
                error(StatusCode::UNAUTHORIZED, "UNAUTHORIZED", "Unauthorized")
            }
        }
    }
}

#[derive(Serialize)]
struct Health {
    active_matches: usize,
    player_count: usize,
    bot_count: usize,
    max_matches: usize,
    max_players: usize,
    max_bots: usize,
    status: &'static str,
}

async fn health(State(state): State<Arc<PublicState>>) -> Response {
    let max_matches = state.admin().max_rooms;
    let health = state.rooms.health();
    ok(Health {
        active_matches: health.counts.active_matches,
        player_count: health.counts.player_count,
        bot_count: health.counts.bot_count,
        max_matches,
        max_players: state.admin().max_players,
        max_bots: state.admin().max_bots,
        status: if health.draining {
            "DRAINING"
        } else if health.reserved_rooms >= max_matches || health.players_full {
            "FULL"
        } else {
            "READY"
        },
    })
}

async fn get_config(State(state): State<Arc<PublicState>>) -> Response {
    ok(state.admin())
}

#[derive(Serialize)]
struct ConfigResponse {
    config: AdminConfig,
}

async fn patch_config(State(state): State<Arc<PublicState>>, request: Request) -> Response {
    if !request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(';')
                .next()
                .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"))
        })
    {
        return invalid();
    }
    let Ok(Ok(body)) = timeout(state.auth_timeout(), Bytes::from_request(request, &state)).await
    else {
        return invalid();
    };
    match state.store.patch_admin(&body).await {
        Ok(config) => {
            state.apply_admin_runtime();
            ok(ConfigResponse { config })
        }
        Err(StoreError::InvalidPatch) => invalid(),
        Err(StoreError::UnknownAdminKey | StoreError::InvalidAdminValue) => error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_REQUEST",
            "Invalid configuration",
        ),
        _ => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Internal error",
        ),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verification {
    server_secret: String,
}

async fn verify(State(state): State<Arc<PublicState>>, request: Request) -> Response {
    if state.store.matchmaking_status() == MatchmakingStatus::Unregistered {
        return StatusCode::NOT_FOUND.into_response();
    }
    let verification_code = state.store.verification_code();
    if !authorized(request.headers(), verification_code.as_deref()) {
        return error(StatusCode::UNAUTHORIZED, "UNAUTHORIZED", "Unauthorized");
    }
    let Ok(Ok(Json(body))) = timeout(
        state.auth_timeout(),
        Json::<Box<RawValue>>::from_request(request, &state),
    )
    .await
    else {
        return invalid();
    };
    if !body.get().starts_with('{') {
        return invalid();
    }
    let Ok(body) = serde_json::from_str::<Verification>(body.get()) else {
        return invalid();
    };
    let blocked = {
        let Ok(lifecycle) = state.lifecycle.lock() else {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                "Internal error",
            );
        };
        lifecycle.shutting_down || !state.rooms.is_running()
    };
    if blocked {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Service unavailable",
        );
    }
    match state.store.verify_enrollment(body.server_secret).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(StoreError::InvalidEnrollment) => invalid(),
        Err(StoreError::SecretAlreadySet) => error(
            StatusCode::CONFLICT,
            "CONFLICT",
            "Credential already assigned",
        ),
        Err(_) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Internal error",
        ),
    }
}

async fn command(state: &Arc<PublicState>, request: Request) -> bool {
    let Ok(Ok(Json(raw))) = timeout(
        state.auth_timeout(),
        Json::<Box<RawValue>>::from_request(request, state),
    )
    .await
    else {
        return false;
    };
    serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(raw.get())
        .is_ok_and(|body| body.is_empty())
}

async fn drain(State(state): State<Arc<PublicState>>, request: Request) -> Response {
    admission(state, request, true).await
}

async fn resume(State(state): State<Arc<PublicState>>, request: Request) -> Response {
    admission(state, request, false).await
}

async fn admission(state: Arc<PublicState>, request: Request, paused: bool) -> Response {
    if !command(&state, request).await {
        return invalid();
    }
    let blocked = {
        let Ok(lifecycle) = state.lifecycle.lock() else {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                "Internal error",
            );
        };
        lifecycle.shutting_down || (!paused && !state.rooms.is_running())
    };
    if blocked {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Service unavailable",
        );
    }
    if state.store.save_admission(paused).await.is_err() {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Internal error",
        );
    }
    state.rooms.set_draining(paused);
    StatusCode::NO_CONTENT.into_response()
}

async fn lifecycle(
    State(state): State<Arc<PublicState>>,
    Path(operation): Path<String>,
    request: Request,
) -> Response {
    let operation = match operation.as_str() {
        "start" => Operation::Start,
        "stop" => Operation::Stop,
        "reset" => Operation::Reset,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    if !command(&state, request).await {
        return invalid();
    }
    let result = match operation {
        // Reset also applies the saved transport settings. It runs in its own
        // task so that a caller who hangs up cannot leave it half done.
        Operation::Reset => {
            let state = Arc::clone(&state);
            match tokio::spawn(async move { state.reset().await }).await {
                Ok(Ok(())) => Ok(()),
                Ok(Err(ApplyError::Room(error))) => Err(error),
                Ok(Err(ApplyError::Port(message))) => {
                    return error(StatusCode::CONFLICT, "CONFLICT", message);
                }
                _ => Err(RoomError::Unavailable),
            }
        }
        _ => state.transition(operation),
    };
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(RoomError::Busy) => error(StatusCode::CONFLICT, "SERVER_BUSY", "Server is busy"),
        Err(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Service unavailable",
        ),
    }
}

fn validate(request: AcceptRequest) -> Option<(String, Vec<MatchMember>, Option<String>)> {
    if request
        .user_data_url
        .as_deref()
        .is_some_and(|url| !user_data_url(url))
    {
        return None;
    }
    if !identifier(&request.match_id) || !identifier(&request.mode) || request.players.is_empty() {
        return None;
    }
    let mut bot_ids = HashSet::new();
    let mut members = Vec::with_capacity(request.players.len());
    for raw in request.players {
        if !raw.get().starts_with('{') {
            return None;
        }
        let player = serde_json::from_str::<AcceptPlayer>(raw.get()).ok()?;
        if player.join_token.trim().is_empty() || player.join_token.len() > 1024 {
            return None;
        }
        match (&player.player_id, player.bot_id, player.is_bot) {
            (Some(id), None, false) if identifier(id) => {}
            (None, Some(id), true) if !player.is_room_master && identifier(&id) => {
                if !bot_ids.insert(id) {
                    return None;
                }
            }
            _ => return None,
        }
        if player.data_token.as_ref().is_some_and(|token| {
            token.is_empty() || token.len() > 1024 || !token.bytes().all(|b| b.is_ascii_graphic())
        }) {
            return None;
        }
        members.push(MatchMember {
            player_id: player.player_id,
            team: player.team,
            preferred: player.is_room_master,
            token: player.join_token,
            data_token: player.data_token,
        });
    }
    Some((request.match_id, members, request.user_data_url))
}

fn user_data_url(value: &str) -> bool {
    value.len() <= 2048
        && url::Url::parse(value).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.username().is_empty()
                && url.password().is_none()
        })
}

fn identifier(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 255 && !value.chars().any(char::is_control)
}

fn authorized(headers: &HeaderMap, secret: Option<&str>) -> bool {
    const LIMIT: usize = 4096;
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let (Some(header), None, Some(secret)) = (values.next(), values.next(), secret) else {
        return false;
    };
    let Some((scheme, token)) = header.to_str().ok().and_then(|value| value.split_once(' ')) else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("Bearer")
        || token.is_empty()
        || token.len() > LIMIT
        || secret.len() > LIMIT
    {
        return false;
    }
    let mut candidate = [0u8; LIMIT];
    let mut expected = [0u8; LIMIT];
    candidate[..token.len()].copy_from_slice(token.as_bytes());
    expected[..secret.len()].copy_from_slice(secret.as_bytes());
    bool::from(candidate.ct_eq(&expected))
}

fn invalid() -> Response {
    error(
        StatusCode::BAD_REQUEST,
        "INVALID_REQUEST",
        "Invalid request",
    )
}
