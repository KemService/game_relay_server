use std::sync::Arc;

use axum::{
    extract::{State, WebSocketUpgrade, ws::rejection::WebSocketUpgradeRejection},
    http::{HeaderMap, StatusCode, header},
    response::Response,
};

use crate::{
    config::AllowedOrigins,
    protocol::{ErrorCode, SUBPROTOCOL},
    transport::{WebSocketTransport, run_peer},
};

use super::{PublicState, error};

pub(super) async fn websocket(
    State(state): State<Arc<PublicState>>,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let generation = {
        let lifecycle = state
            .lifecycle
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if lifecycle.shutting_down || !state.rooms.is_running() {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                ErrorCode::ServiceUnavailable,
            );
        }
        state.sessions.subscribe()
    };
    let Ok(upgrade) = upgrade else {
        return error(StatusCode::BAD_REQUEST, ErrorCode::InvalidRequest);
    };
    let upgrade = upgrade.protocols([SUBPROTOCOL]);
    if upgrade.selected_protocol().is_none() {
        return error(StatusCode::BAD_REQUEST, ErrorCode::UnsupportedVersion);
    }
    if !origin_allowed(&headers, &state.startup.ws_allowed_origins) {
        return error(StatusCode::FORBIDDEN, ErrorCode::InvalidRequest);
    }
    let Ok(permit) = Arc::clone(&state.connections).try_acquire_owned() else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            ErrorCode::ServiceUnavailable,
        );
    };
    let limits = state.session_limits();
    let max = limits.max_packet_size;
    upgrade
        .max_message_size(max)
        .max_frame_size(max)
        .read_buffer_size(4096)
        .write_buffer_size(0)
        .max_write_buffer_size(max.max(125).saturating_add(14))
        .on_upgrade(move |socket| async move {
            let _permit = permit;
            run_peer(WebSocketTransport(socket), limits, &state.rooms, generation).await;
        })
}

fn origin_allowed(headers: &HeaderMap, policy: &AllowedOrigins) -> bool {
    let mut origins = headers.get_all(header::ORIGIN).iter();
    let Some(origin) = origins.next() else {
        // Native SDKs may omit Origin.
        return true;
    };
    origins.next().is_none()
        && match policy {
            AllowedOrigins::Any => true,
            AllowedOrigins::List(allowed) => allowed.iter().any(|candidate| origin == candidate),
        }
}
