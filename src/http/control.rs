use std::{collections::HashSet, sync::Arc};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRequest, Request, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use subtle::ConstantTimeEq;
use tokio::time::timeout;

use crate::room::{AcceptedMatch, MatchMember, RoomError};

use super::PublicState;

pub(super) fn router(state: Arc<PublicState>) -> Router {
    Router::new()
        .route(
            "/internal/rooms/accept",
            post(accept).layer(DefaultBodyLimit::max(1024 * 1024)),
        )
        .with_state(state)
}

#[derive(Deserialize)]
struct AcceptRequest {
    match_id: String,
    game_id: String,
    mode: String,
    players: Vec<Box<RawValue>>,
}

#[derive(Deserialize)]
struct AcceptPlayer {
    player_id: Option<String>,
    bot_id: Option<String>,
    team: i64,
    is_bot: bool,
    is_room_master: bool,
    join_token: String,
}

#[derive(Serialize)]
struct Envelope<T> {
    success: bool,
    code: &'static str,
    message: &'static str,
    data: Option<T>,
}

async fn accept(State(state): State<Arc<PublicState>>, request: Request) -> Response {
    let startup = &state.config.startup;
    if !authorized(request.headers(), startup.game_server_secret.as_deref()) {
        return error(StatusCode::UNAUTHORIZED, "UNAUTHORIZED", "Unauthorized");
    }
    let (Some(matchmaking), Some(client_host)) = (&startup.matchmaking, &startup.client_host)
    else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            "Service unavailable",
        );
    };
    let Ok(Ok(Json(body))) = timeout(
        state.session.auth_timeout,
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
    let admin = state.config.store.admin();
    let Some((match_id, members)) = validate(body, &matchmaking.game_id) else {
        return invalid();
    };
    let response = AcceptedMatch {
        client_host: client_host.clone(),
        client_port: startup.client_port,
        token_ttl_seconds: admin.matchmaking_join_token_ttl_sec,
    };
    match state.rooms.accept_match(admin, match_id, members, response) {
        Ok(data) => Json(Envelope {
            success: true,
            code: "OK",
            message: "Match accepted",
            data: Some(data),
        })
        .into_response(),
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

fn validate(request: AcceptRequest, game_id: &str) -> Option<(String, Vec<MatchMember>)> {
    if request.game_id != game_id
        || !identifier(&request.match_id)
        || !identifier(&request.mode)
        || request.players.is_empty()
    {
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
        members.push(MatchMember {
            player_id: player.player_id,
            team: player.team,
            preferred: player.is_room_master,
            token: player.join_token,
        });
    }
    Some((request.match_id, members))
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

fn error(status: StatusCode, code: &'static str, message: &'static str) -> Response {
    (
        status,
        Json(Envelope::<()> {
            success: false,
            code,
            message,
            data: None,
        }),
    )
        .into_response()
}
