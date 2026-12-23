use serde_json::json;
use tempfile::tempdir;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use super::support::{
    RunningRelay, assert_ws_rejection, command, connect_ws, direct_reply, get_control, post_direct,
    post_json, relay,
};

#[tokio::test]
async fn accepts_match_on_control_and_admits_only_original_human_tokens() {
    const PATH: &str = "/internal/rooms/accept";
    const SECRET: &str = "accept-test-secret";
    let data = tempdir().expect("create test state directory");
    let server = RunningRelay::start(
        relay(data.path())
            .env("MATCHMAKING_ENABLED", "true")
            .env("GAME_SERVER_SECRET", SECRET)
            .env("CLIENT_HOST", "relay.example")
            .env("CLIENT_PORT", "7789")
            .env("GAME_ID", "demo")
            .env("CONTROL_URL", "http://relay.example:9000")
            .env("MM_REGISTER_URL", "http://matchmaking.example")
            .env("MM_REGISTRATION_KEY", format!("mm_reg_{}", "A".repeat(43)))
            .env("MAX_ROOMS", "10")
            .env("MAX_PLAYERS", "2")
            .env("MAX_BOTS", "1"),
    );
    let mut request = json!({
        "match_id":"match-1", "game_id":"demo", "mode":"solo",
        "players":[
            {"player_id":"normal","team":1,"is_bot":false,"is_room_master":false,"join_token":"normal-token"},
            {"player_id":"preferred","team":2,"is_bot":false,"is_room_master":true,"join_token":"preferred-token"},
            {"bot_id":"test-bot","team":2,"is_bot":true,"is_room_master":false,"join_token":"bot-token"}
        ]
    });
    let body = request.to_string();
    assert!(
        post_json(server.address, PATH, &body, Some(SECRET))
            .0
            .starts_with("HTTP/1.1 404 ")
    );
    for auth in [None, Some("wrong")] {
        let (headers, payload) = post_json(server.control, PATH, &body, auth);
        assert!(headers.starts_with("HTTP/1.1 401 "));
        assert_eq!(payload["code"], "UNAUTHORIZED");
    }
    request["players"][0]["bot_id"] = json!("invalid");
    assert!(
        post_json(server.control, PATH, &request.to_string(), Some(SECRET))
            .0
            .starts_with("HTTP/1.1 400 ")
    );
    request["players"][0]
        .as_object_mut()
        .expect("player object")
        .remove("bot_id");
    let (headers, accepted) = post_json(server.control, PATH, &body, Some(SECRET));
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(
        accepted,
        json!({"success":true,"code":"OK","message":"Match accepted",
        "data":{"client_host":"relay.example","client_port":7789,"token_ttl_seconds":60}})
    );
    request["players"][0]["join_token"] = json!("replacement-token");
    assert_eq!(
        post_json(server.control, PATH, &request.to_string(), Some(SECRET)).1,
        accepted
    );
    request["match_id"] = json!("match-2");
    request["players"][1]["join_token"] = json!("second-preferred-token");
    request["players"][2]["join_token"] = json!("second-bot-token");
    let (headers, full) = post_json(server.control, PATH, &request.to_string(), Some(SECRET));
    assert!(headers.starts_with("HTTP/1.1 409 "));
    assert_eq!(full["code"], "SERVER_FULL");
    assert_eq!(
        post_direct(&server, r#"{"max_players":1}"#).1["error_code"],
        "SERVER_FULL"
    );
    assert_eq!(
        get_control(&server, "/internal/health", SECRET)["data"],
        json!({
            "active_matches":0, "max_matches":10, "player_count":0, "max_players":2,
            "bot_count":0, "max_bots":1, "status":"FULL"
        })
    );

    let join = |opcode, token: &str| {
        command(
            opcode,
            json!({"request_id":1,"data":{"join_token":token}})
                .to_string()
                .as_bytes(),
        )
    };
    for (opcode, token, action) in [
        (0x01, "replacement-token", "AUTH_JOIN"),
        (0x01, "bot-token", "AUTH_JOIN"),
        (0x02, "normal-token", "JOIN_DIRECT_MASTER"),
    ] {
        let mut socket = connect_ws(&server, Some("relay.v1"), None)
            .await
            .expect("handshake")
            .0;
        assert_ws_rejection(
            &mut socket,
            join(opcode, token),
            json!(1),
            json!(action),
            "INVALID_TOKEN",
            CloseCode::Policy,
        )
        .await;
    }
    let mut normal = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("handshake")
        .0;
    let waiting = direct_reply(&mut normal, join(0x01, "normal-token")).await;
    assert_eq!(waiting["data"]["room_type"], "matchmaking");
    assert_eq!(waiting["data"]["stage"], "waiting_for_players");
    assert!(waiting["data"]["master_peer_id"].is_null());
    assert_eq!(waiting["data"]["players"][0]["team"], 1);
    assert!(waiting["data"].get("invite_code").is_none());

    let mut preferred = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("handshake")
        .0;
    let started = direct_reply(&mut preferred, join(0x01, "preferred-token")).await;
    assert_eq!(started["data"]["room_id"], waiting["data"]["room_id"]);
    assert_eq!(started["data"]["master_peer_id"], 2);
    assert_eq!(started["data"]["stage"], "in_match");
    assert_eq!(
        get_control(&server, "/internal/health", SECRET)["data"],
        json!({
            "active_matches":1, "max_matches":10, "player_count":2, "max_players":2,
            "bot_count":1, "max_bots":1, "status":"FULL"
        })
    );
    assert_eq!(
        started["data"]["players"]
            .as_array()
            .expect("players")
            .len(),
        2
    );
    let mut replay = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("handshake")
        .0;
    assert_ws_rejection(
        &mut replay,
        join(0x01, "normal-token"),
        json!(1),
        json!("AUTH_JOIN"),
        "INVALID_TOKEN",
        CloseCode::Policy,
    )
    .await;
    let output = server.stop();
    assert!(!String::from_utf8_lossy(&output.stderr).contains("normal-token"));
    assert!(!String::from_utf8_lossy(&output.stderr).contains(SECRET));
}
