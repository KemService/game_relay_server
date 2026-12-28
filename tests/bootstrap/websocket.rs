use std::time::Duration;

use serde_json::json;
use tempfile::tempdir;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::{
    Error as WsError, Message,
    http::{StatusCode, header},
    protocol::frame::coding::CloseCode,
};

use super::support::{
    RunningRelay, assert_upgrade_rejected, assert_ws_rejection, command, connect_ws, receive_close,
    relay,
};

#[tokio::test]
async fn websocket_checks_subprotocol_and_origin_before_upgrade() {
    let data = tempdir().expect("create test state directory");
    let server =
        RunningRelay::start(relay(data.path()).env("WS_ALLOWED_ORIGINS", "https://game.example"));
    for protocol in [None, Some("relay.v2"), Some("Relay.v1")] {
        assert_upgrade_rejected(
            connect_ws(&server, protocol, Some("https://game.example")).await,
            StatusCode::BAD_REQUEST,
            "UNSUPPORTED_VERSION",
        );
    }
    assert_upgrade_rejected(
        connect_ws(&server, Some("relay.v1"), Some("https://other.example")).await,
        StatusCode::FORBIDDEN,
        "INVALID_REQUEST",
    );

    let (mut socket, response) = connect_ws(
        &server,
        Some("relay.v2, relay.v1"),
        Some("https://game.example"),
    )
    .await
    .expect("select a supported offered subprotocol");
    assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
    assert_eq!(
        response.headers()[header::SEC_WEBSOCKET_PROTOCOL],
        "relay.v1"
    );
    assert_ws_rejection(
        &mut socket,
        command(
            0x04,
            br#"{"request_id":17,"data":{"reconnect_token":"test-only"}}"#,
        ),
        json!(17),
        json!("RECONNECT"),
        "INVALID_TOKEN",
        CloseCode::Policy,
    )
    .await;
    assert_upgrade_rejected(
        connect_ws(&server, None, Some("https://game.example")).await,
        StatusCode::BAD_REQUEST,
        "UNSUPPORTED_VERSION",
    );
}

#[tokio::test]
async fn websocket_limits_connections_and_releases_slots_on_auth_timeout() {
    let data = tempdir().expect("create test state directory");
    let server = RunningRelay::start(
        relay(data.path())
            .env("WS_MAX_CONNECTIONS", "1")
            .env("AUTH_TIMEOUT_SEC", "1"),
    );
    let (mut socket, _) = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("open first connection");
    assert_upgrade_rejected(
        connect_ws(&server, Some("relay.v1"), None).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "SERVICE_UNAVAILABLE",
    );
    assert_eq!(receive_close(&mut socket).await, CloseCode::Policy);
    timeout(Duration::from_secs(3), async {
        loop {
            match connect_ws(&server, Some("relay.v1"), None).await {
                Ok(_) => break,
                Err(WsError::Http(response))
                    if response.status() == StatusCode::SERVICE_UNAVAILABLE =>
                {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Err(error) => panic!("unexpected WebSocket failure: {error}"),
            }
        }
    })
    .await
    .expect("release connection slot");
}

#[tokio::test]
async fn websocket_rejects_invalid_and_oversized_first_messages() {
    let data = tempdir().expect("create test state directory");
    let server = RunningRelay::start(
        relay(data.path())
            .env("MAX_PACKET_SIZE_BYTES", "256")
            .env("PEER_OUTBOUND_QUEUE_SIZE", "1"),
    );
    let cases = [
        (
            Message::text("unexpected"),
            json!(null),
            json!(null),
            "INVALID_FRAME",
            CloseCode::Policy,
        ),
        (
            Message::binary(vec![0; 257]),
            json!(null),
            json!(null),
            "PACKET_TOO_LARGE",
            CloseCode::Size,
        ),
        (
            command(0x04, br#"{"request_id":22,"data":{}}"#),
            json!(22),
            json!("RECONNECT"),
            "INVALID_REQUEST",
            CloseCode::Policy,
        ),
        (
            command(0x1D, br#"{"request_id":23,"data":{}}"#),
            json!(23),
            json!("START_MATCH"),
            "NOT_AUTHENTICATED",
            CloseCode::Policy,
        ),
    ];
    for (message, id, action, code, close) in cases {
        let (mut socket, _) = connect_ws(&server, Some("relay.v1"), None)
            .await
            .expect("upgrade WebSocket");
        assert_ws_rejection(&mut socket, message, id, action, code, close).await;
    }
}
