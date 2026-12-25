use std::time::Duration;

use serde_json::json;
use tempfile::tempdir;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use super::support::{
    RunningRelay, assert_ws_rejection, command, connect_ws, direct_reply, post_direct, relay,
};

#[tokio::test]
async fn direct_master_token_is_single_use_and_guest_waits_for_master() {
    let data = tempdir().expect("create test state directory");
    let server = RunningRelay::start(&mut relay(data.path()));
    let (headers, created) = post_direct(&server, r#"{"max_players":2}"#);
    assert!(headers.starts_with("HTTP/1.1 201 "));
    assert!(headers.contains("cache-control: no-store"));
    let created = &created["data"];
    let invite = created["invite_code"].as_str().expect("invite code");
    let (sequence, suffix) = invite.split_once('-').expect("invite code format");
    assert_eq!(sequence, "1");
    assert_eq!(suffix.len(), 4);
    assert!(
        suffix
            .bytes()
            .all(|byte| b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789".contains(&byte))
    );
    assert_eq!(created["token_ttl_seconds"], 60);

    let guest = |id| {
        command(
            0x03,
            json!({"request_id":id,"data":{"invite_code":invite}})
                .to_string()
                .as_bytes(),
        )
    };
    let mut early_guest = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("guest handshake")
        .0;
    assert_ws_rejection(
        &mut early_guest,
        guest(1),
        json!(1),
        json!("JOIN_DIRECT_GUEST"),
        "ROOM_NOT_READY",
        CloseCode::Policy,
    )
    .await;

    let master = |id| {
        command(
            0x02,
            json!({"request_id":id,"data":{"join_token":created["join_token"]}})
                .to_string()
                .as_bytes(),
        )
    };
    let mut first = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("first Master handshake")
        .0;
    let mut second = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("second Master handshake")
        .0;
    let (first_reply, second_reply) = tokio::join!(
        direct_reply(&mut first, master(10)),
        direct_reply(&mut second, master(11))
    );
    assert_eq!(first_reply["request_id"], 10);
    assert_eq!(second_reply["request_id"], 11);
    let (accepted, rejected) = match (
        first_reply["success"].as_bool(),
        second_reply["success"].as_bool(),
    ) {
        (Some(true), Some(false)) => (&first_reply, &second_reply),
        (Some(false), Some(true)) => (&second_reply, &first_reply),
        _ => panic!("one Master admission must succeed"),
    };
    assert_eq!(rejected["error_code"], "INVALID_TOKEN");
    assert_eq!(accepted["data"]["room_id"], created["room_id"]);
    assert_eq!(accepted["data"]["peer_id"], 1);
    assert_eq!(accepted["data"]["master_peer_id"], 1);
    assert_eq!(accepted["data"]["stage"], "waiting_for_players");
    assert!(
        accepted["data"]["start_deadline_at"]
            .as_str()
            .expect("deadline")
            .ends_with('Z')
    );

    let mut guest_socket = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("guest handshake")
        .0;
    let joined = direct_reply(&mut guest_socket, guest(12)).await;
    assert_eq!(joined["success"], true);
    assert_eq!(joined["data"]["room_id"], created["room_id"]);
    assert_eq!(joined["data"]["peer_id"], 2);
    assert_eq!(joined["data"]["master_peer_id"], 1);
    assert_eq!(
        joined["data"]["players"].as_array().expect("players").len(),
        2
    );
    assert_ne!(
        joined["data"]["reconnect_token"],
        accepted["data"]["reconnect_token"]
    );
    assert_eq!(
        joined["data"]["start_deadline_at"],
        accepted["data"]["start_deadline_at"]
    );
    let mut extra = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("extra guest handshake")
        .0;
    assert_ws_rejection(
        &mut extra,
        guest(13),
        json!(13),
        json!("JOIN_DIRECT_GUEST"),
        "ROOM_FULL",
        CloseCode::Policy,
    )
    .await;
}

#[tokio::test]
async fn direct_expiry_releases_capacity_and_invalidates_credentials() {
    let data = tempdir().expect("create test state directory");
    let server = RunningRelay::start(
        relay(data.path())
            .env("MAX_ROOMS", "1")
            .env("DIRECT_MASTER_JOIN_TIMEOUT_SEC", "1"),
    );
    let (headers, created) = post_direct(&server, "{}");
    assert!(headers.starts_with("HTTP/1.1 201 "));
    assert_eq!(created["data"]["token_ttl_seconds"], 1);
    let (headers, full) = post_direct(&server, r#"{"max_players":0}"#);
    assert!(headers.starts_with("HTTP/1.1 409 "));
    assert_eq!(full["error_code"], "SERVER_FULL");
    timeout(Duration::from_secs(3), async {
        loop {
            let (headers, reply) = post_direct(&server, "{}");
            if headers.starts_with("HTTP/1.1 201 ") {
                assert_ne!(reply["data"]["room_id"], created["data"]["room_id"]);
                break;
            }
            assert_eq!(reply["error_code"], "SERVER_FULL");
            tokio::time::sleep(Duration::from_millis(75)).await;
        }
    })
    .await
    .expect("release expired reservation");
    let mut socket = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("handshake")
        .0;
    let input = json!({"request_id":21,"data":{"join_token":created["data"]["join_token"]}});
    assert_ws_rejection(
        &mut socket,
        command(0x02, input.to_string().as_bytes()),
        json!(21),
        json!("JOIN_DIRECT_MASTER"),
        "INVALID_TOKEN",
        CloseCode::Policy,
    )
    .await;
}

#[test]
fn direct_creation_checks_json_body_and_mode_switch() {
    let data = tempdir().expect("create test state directory");
    let server = RunningRelay::start(relay(data.path()).env("ROOM_MAX_PLAYERS", "2"));
    let oversized = format!("{{{}}}", " ".repeat(4096));
    for body in [
        "[]",
        r#"{"max_players":null}"#,
        r#"{"max_players":3}"#,
        r#"{"max_players":1.0}"#,
        r#"{"max_players":1,"max_players":2}"#,
        oversized.as_str(),
    ] {
        let (headers, reply) = post_direct(&server, body);
        assert!(headers.starts_with("HTTP/1.1 400 "));
        assert_eq!(reply["error_code"], "INVALID_REQUEST");
    }
    let disabled_data = tempdir().expect("create test state directory");
    let disabled =
        RunningRelay::start(relay(disabled_data.path()).env("DIRECT_ROOMS_ENABLED", "false"));
    let (headers, reply) = post_direct(&disabled, "{}");
    assert!(headers.starts_with("HTTP/1.1 409 "));
    assert_eq!(reply["error_code"], "DIRECT_ROOMS_DISABLED");
}
