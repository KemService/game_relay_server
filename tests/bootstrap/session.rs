use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tempfile::tempdir;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::{Message, protocol::frame::coding::CloseCode};

use super::support::{
    RunningRelay, assert_ws_rejection, command, connect_ws, direct_reply, next_message,
    post_direct, receive_close, relay, room_event, ws_command,
};

#[tokio::test]
async fn reconnect_rotates_token_and_returns_latest_room_state_before_events() {
    let data = tempdir().expect("create test state directory");
    let server = RunningRelay::start(relay(data.path()).env("RECONNECT_GRACE_SEC", "5"));
    let (_, created) = post_direct(&server, r#"{"max_players":2}"#);
    let created = &created["data"];
    let (mut master, _) = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("Master handshake");
    let first = direct_reply(
        &mut master,
        ws_command(0x02, 1, json!({"join_token":created["join_token"]})),
    )
    .await;
    assert_eq!(first["success"], true);
    let (mut guest, _) = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("guest handshake");
    let joined = direct_reply(
        &mut guest,
        ws_command(0x03, 2, json!({"invite_code":created["invite_code"]})),
    )
    .await;
    assert_eq!(joined["data"]["peer_id"], 2);
    assert_eq!(room_event(&mut master, 0x10).await["reason"], "joined");
    drop(guest);
    assert_eq!(
        room_event(&mut master, 0x11).await["reason"],
        "disconnected"
    );

    let rotated = direct_reply(&mut master, ws_command(0x1B, 3, json!({}))).await;
    let new_code = &rotated["data"]["invite_code"];
    assert!(new_code.is_string());
    assert_ne!(new_code, &created["invite_code"]);
    assert_eq!(
        room_event(&mut master, 0x1C).await["invite_code"],
        *new_code
    );
    let (mut left, _) = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("first reconnect handshake");
    let (mut right, _) = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("second reconnect handshake");
    let reconnect = |id| {
        ws_command(
            0x04,
            id,
            json!({"reconnect_token":joined["data"]["reconnect_token"]}),
        )
    };
    let (a, b) = tokio::join!(
        direct_reply(&mut left, reconnect(4)),
        direct_reply(&mut right, reconnect(5))
    );
    let (mut active, success, failure) = match (a["success"].as_bool(), b["success"].as_bool()) {
        (Some(true), Some(false)) => (left, a, b),
        (Some(false), Some(true)) => (right, b, a),
        _ => panic!("exactly one reconnect must succeed"),
    };
    assert_eq!(failure["error_code"], "INVALID_TOKEN");
    assert_eq!(success["data"]["peer_id"], joined["data"]["peer_id"]);
    assert_eq!(success["data"]["room_id"], joined["data"]["room_id"]);
    assert_eq!(&success["data"]["invite_code"], new_code);
    assert_ne!(
        success["data"]["reconnect_token"],
        joined["data"]["reconnect_token"]
    );
    assert_eq!(room_event(&mut master, 0x10).await["reason"], "reconnected");
    let locked = direct_reply(&mut master, ws_command(0x18, 6, json!({}))).await;
    assert_eq!(locked["success"], true);
    room_event(&mut master, 0x1A).await;
    room_event(&mut active, 0x1A).await;
    let kicked = direct_reply(
        &mut master,
        ws_command(0x16, 7, json!({"target_peer_id":2})),
    )
    .await;
    assert_eq!(kicked["success"], true);
    assert_eq!(room_event(&mut active, 0x17).await["master_peer_id"], 1);
    assert_eq!(receive_close(&mut active).await, CloseCode::Library(4000));
    let (mut retry, _) = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("retry handshake");
    assert_ws_rejection(
        &mut retry,
        ws_command(
            0x04,
            8,
            json!({"reconnect_token":success["data"]["reconnect_token"]}),
        ),
        json!(8),
        json!("RECONNECT"),
        "INVALID_TOKEN",
        CloseCode::Policy,
    )
    .await;
}

#[tokio::test]
async fn routes_chat_and_gameplay_with_authenticated_sender_ids() {
    let data = tempdir().expect("create test state directory");
    let server = RunningRelay::start(&mut relay(data.path()));
    let (_, created) = post_direct(&server, r#"{"max_players":3}"#);
    let created = &created["data"];
    let open = || connect_ws(&server, Some("relay.v1"), None);
    let (mut master, _) = open().await.expect("Master handshake");
    let (mut guest, _) = open().await.expect("guest handshake");
    let (mut observer, _) = open().await.expect("observer handshake");
    let master_id = direct_reply(
        &mut master,
        ws_command(
            0x02,
            1,
            json!({
                "join_token": created["join_token"]
            }),
        ),
    )
    .await["data"]["peer_id"]
        .as_u64()
        .expect("Master ID");
    let guest_id = direct_reply(
        &mut guest,
        ws_command(
            0x03,
            1,
            json!({
                "invite_code": created["invite_code"]
            }),
        ),
    )
    .await["data"]["peer_id"]
        .as_u64()
        .expect("guest ID");
    room_event(&mut master, 0x10).await;
    assert_eq!(
        direct_reply(
            &mut observer,
            ws_command(
                0x03,
                1,
                json!({
                    "invite_code": created["invite_code"]
                })
            )
        )
        .await["success"],
        true
    );
    room_event(&mut master, 0x10).await;
    room_event(&mut guest, 0x10).await;

    let reply = direct_reply(&mut guest, ws_command(0x25, 2, json!({"message":"lobby"}))).await;
    assert_eq!(reply["request_id"], 2);
    assert_eq!(reply["success"], true);
    let chat = json!({"sender_peer_id":guest_id,"scope":"room","message":"lobby"});
    assert_eq!(room_event(&mut master, 0x27).await, chat);
    assert_eq!(room_event(&mut observer, 0x27).await, chat);

    let reply = direct_reply(&mut guest, command(0x22, &[7])).await;
    assert_eq!(reply["error_code"], "NOT_MASTER");
    guest
        .send(Message::Binary(vec![0x20, 0x12, 0x34, 0, 255, 17].into()))
        .await
        .expect("relay");
    let mut expected = vec![0x20];
    expected.extend((guest_id as u16).to_be_bytes());
    expected.extend([0, 255, 17]);
    assert_eq!(
        next_message(&mut master).await,
        Message::Binary(expected.into())
    );

    assert_eq!(
        direct_reply(&mut master, ws_command(0x1D, 2, json!({}))).await["success"],
        true
    );
    room_event(&mut master, 0x1E).await;
    room_event(&mut guest, 0x1E).await;
    room_event(&mut observer, 0x1E).await;
    let reply = direct_reply(
        &mut guest,
        ws_command(
            0x26,
            4,
            json!({
                "target_peer_id": master_id, "message": "private"
            }),
        ),
    )
    .await;
    assert_eq!(reply["success"], true);
    assert_eq!(
        room_event(&mut master, 0x27).await,
        json!({"sender_peer_id":guest_id,"scope":"private","message":"private"})
    );
    assert_eq!(
        direct_reply(
            &mut guest,
            ws_command(
                0x26,
                5,
                json!({
                    "target_peer_id":guest_id, "message":"self"
                })
            )
        )
        .await["error_code"],
        "TARGET_NOT_FOUND"
    );
    assert!(
        timeout(Duration::from_millis(100), observer.next())
            .await
            .is_err()
    );

    let (mut late, _) = open().await.expect("late guest handshake");
    assert_eq!(
        direct_reply(
            &mut late,
            ws_command(
                0x03,
                1,
                json!({
                    "invite_code": created["invite_code"]
                })
            )
        )
        .await["error_code"],
        "MATCH_ALREADY_STARTED"
    );
}
