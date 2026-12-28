use std::{sync::Arc, time::Duration};

use axum::{
    Json,
    extract::{FromRequest, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::value::RawValue;
use tokio::time::{Instant, timeout};

use crate::{
    protocol::{ApiResult, ErrorCode},
    room::RoomError,
};

use super::{PublicState, error};

pub(super) struct CreateWindow {
    pub(super) started: Instant,
    pub(super) requests: u16,
}

impl CreateWindow {
    fn allow(&mut self, now: Instant) -> bool {
        const REQUESTS_PER_SECOND: u16 = 120;
        if now.duration_since(self.started) >= Duration::from_secs(1) {
            self.started = now;
            self.requests = 0;
        }
        if self.requests >= REQUESTS_PER_SECOND {
            return false;
        }
        self.requests += 1;
        true
    }
}

pub(super) async fn create_direct(
    State(state): State<Arc<PublicState>>,
    request: Request,
) -> Response {
    if !state.rooms.is_running() || state.paused() {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            ErrorCode::ServiceUnavailable,
        );
    }
    let admin = state.admin();
    if !admin.direct_rooms_enabled {
        return error(StatusCode::CONFLICT, ErrorCode::DirectRoomsDisabled);
    }
    let allowed = state
        .creates
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .allow(Instant::now());
    if !allowed {
        return error(StatusCode::TOO_MANY_REQUESTS, ErrorCode::RateLimited);
    }
    let Ok(Ok(Json(body))) = timeout(
        state.auth_timeout(),
        Json::<Box<RawValue>>::from_request(request, &state),
    )
    .await
    else {
        return error(StatusCode::BAD_REQUEST, ErrorCode::InvalidRequest);
    };
    if !body.get().starts_with('{') {
        return error(StatusCode::BAD_REQUEST, ErrorCode::InvalidRequest);
    }
    let Ok(DirectRoomRequest { max_players }) = serde_json::from_str(body.get()) else {
        return error(StatusCode::BAD_REQUEST, ErrorCode::InvalidRequest);
    };
    if max_players > admin.room_max_players {
        return error(StatusCode::BAD_REQUEST, ErrorCode::InvalidRequest);
    }
    match state.rooms.create_direct(admin, max_players) {
        Ok(created) => (
            StatusCode::CREATED,
            [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
            Json(ApiResult::success(Some(created))),
        )
            .into_response(),
        Err(RoomError::ServerFull) => error(StatusCode::CONFLICT, ErrorCode::ServerFull),
        Err(RoomError::DirectRoomsDisabled) => {
            error(StatusCode::CONFLICT, ErrorCode::DirectRoomsDisabled)
        }
        Err(RoomError::InvalidAllocation) => {
            error(StatusCode::BAD_REQUEST, ErrorCode::InvalidRequest)
        }
        Err(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            ErrorCode::ServiceUnavailable,
        ),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DirectRoomRequest {
    #[serde(default)]
    max_players: u16,
}
