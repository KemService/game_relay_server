use std::{
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::Path,
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tempfile::tempdir;
use tokio::{net::TcpStream as AsyncTcpStream, time::timeout};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{
        Error as WsError, Message,
        client::IntoClientRequest,
        http::{HeaderValue, StatusCode, header},
        protocol::frame::coding::CloseCode,
    },
};

fn relay(data_dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_game_relay_server"));
    command.env_clear().env("DATA_DIR", data_dir);
    command
}

#[test]
fn defaults_to_info_and_honors_the_log_threshold() {
    let data = tempdir().expect("create test state directory");
    let default = RunningRelay::start(&mut relay(data.path()));
    assert_eq!(default.get("/healthz")["data"], json!({"status": "ok"}));
    let default = default.stop();
    assert!(String::from_utf8_lossy(&default.stderr).contains("[INFO]"));

    let quiet = RunningRelay::start(relay(data.path()).env("LOG_LEVEL", "warn")).stop();
    assert!(quiet.stderr.is_empty());
}

#[test]
fn invalid_log_level_reports_only_a_fixed_diagnostic() {
    let data = tempdir().expect("create test state directory");
    let output = relay(data.path())
        .env("LOG_LEVEL", "sensitive-invalid-value")
        .env("GAME_SERVER_SECRET", "test-game-secret")
        .env("MM_REGISTRATION_KEY", "test-registration-key")
        .env("RUST_BACKTRACE", "full")
        .output()
        .expect("start Relay with invalid logging configuration");

    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&output.stderr).trim_end(),
        "[ERROR] Invalid LOG_LEVEL. Expected debug, info, warn, or error."
    );
}

#[test]
fn direct_rooms_and_matchmaking_can_be_enabled_independently() {
    let data = tempdir().expect("create test state directory");
    let direct_only = RunningRelay::start(
        relay(data.path())
            .env("DIRECT_ROOMS_ENABLED", "true")
            .env("MATCHMAKING_ENABLED", "false")
            .env("ROOM_MAX_DURATION_SEC", "0"),
    );
    let discovery = direct_only.get("/api/protocols");
    assert_eq!(discovery["data"]["direct_rooms_enabled"], true);
    assert_eq!(discovery["data"]["matchmaking_enabled"], false);

    let matchmaking_only = RunningRelay::start(
        relay(data.path())
            .env("DIRECT_ROOMS_ENABLED", "false")
            .env("MATCHMAKING_ENABLED", "true")
            .env("GAME_SERVER_SECRET", "test-only")
            .env("CLIENT_HOST", "relay.example")
            .env("CLIENT_PORT", "7788")
            .env("PUBLIC_WS_SECURE", "true")
            .env("GAME_ID", "demo")
            .env("CONTROL_URL", "http://relay.example:9000")
            .env("MM_REGISTER_URL", "https://matchmaking.example")
            .env("MM_REGISTRATION_KEY", format!("mm_reg_{}", "A".repeat(43))),
    );
    assert_eq!(
        matchmaking_only.get("/api/protocols"),
        json!({
            "success": true, "error_code": null, "error_message": null,
            "data": {
                "direct_rooms_enabled": false, "matchmaking_enabled": true,
                "max_packet_size_bytes": 65536,
                "protocols": [{
                    "name": "ws", "path": "/ws", "port": 7788, "secure": true,
                    "subprotocol": "relay.v1"
                }]
            }
        })
    );
}

struct RunningRelay {
    child: Option<Child>,
    address: SocketAddr,
    control: SocketAddr,
}

impl RunningRelay {
    fn start(command: &mut Command) -> Self {
        let reservation = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve local port");
        let address = reservation.local_addr().expect("read local address");
        let control_reservation =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve control port");
        let control = control_reservation
            .local_addr()
            .expect("read control address");
        command
            .env("PUBLIC_LISTEN_ADDR", address.to_string())
            .env("CONTROL_LISTEN_ADDR", control.to_string())
            .env("TOKIO_WORKER_THREADS", "2")
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        drop(reservation);
        drop(control_reservation);
        let child = command.spawn().expect("start Relay");
        let mut server = Self {
            child: Some(child),
            address,
            control,
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let exited = server
                .child
                .as_mut()
                .expect("Relay child")
                .try_wait()
                .expect("check Relay");
            assert!(exited.is_none(), "Relay exited before listening");
            if TcpStream::connect_timeout(&address, Duration::from_millis(50)).is_ok() {
                return server;
            }
            assert!(Instant::now() < deadline, "Relay did not start listening");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn get(&self, route: &str) -> Value {
        let mut connection = TcpStream::connect_timeout(&self.address, Duration::from_secs(2))
            .expect("connect to Relay public HTTP");
        connection
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("set read timeout");
        connection
            .set_write_timeout(Some(Duration::from_secs(2)))
            .expect("set write timeout");
        write!(
            connection,
            "GET {route} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            self.address
        )
        .expect("send public HTTP request");
        let mut response = String::new();
        connection
            .read_to_string(&mut response)
            .expect("read public HTTP response");
        let (headers, body) = response
            .split_once("\r\n\r\n")
            .expect("split HTTP response");
        assert!(headers.starts_with("HTTP/1.1 200 "));
        serde_json::from_str(body).expect("decode public JSON response")
    }

    fn stop(mut self) -> Output {
        let mut child = self.child.take().expect("Relay child");
        child.kill().expect("stop Relay");
        child.wait_with_output().expect("collect Relay output")
    }
}

impl Drop for RunningRelay {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[test]
fn startup_requires_matchmaking_credentials_only_when_enabled() {
    let data = tempdir().expect("create test state directory");
    let output = relay(data.path())
        .env("MATCHMAKING_ENABLED", "true")
        .env("CLIENT_HOST", "relay.example")
        .output()
        .expect("start Relay without a required credential");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&output.stderr).trim_end(),
        "[ERROR] GAME_SERVER_SECRET is required when MATCHMAKING_ENABLED=true."
    );
}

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
            .env("MAX_CONNECTIONS", "1")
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

fn command(opcode: u8, payload: &[u8]) -> Message {
    Message::binary([&[opcode, 0, 0], payload].concat())
}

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
    let disabled = RunningRelay::start(relay(data.path()).env("DIRECT_ROOMS_ENABLED", "false"));
    let (headers, reply) = post_direct(&disabled, "{}");
    assert!(headers.starts_with("HTTP/1.1 409 "));
    assert_eq!(reply["error_code"], "DIRECT_ROOMS_DISABLED");
}

fn post_direct(server: &RunningRelay, body: &str) -> (String, Value) {
    post_json(server.address, "/api/rooms/direct", body, None)
}

fn post_json(address: SocketAddr, path: &str, body: &str, bearer: Option<&str>) -> (String, Value) {
    let limit = Some(Duration::from_secs(2));
    let mut connection =
        TcpStream::connect_timeout(&address, Duration::from_secs(2)).expect("connect to HTTP");
    connection
        .set_read_timeout(limit)
        .expect("set read timeout");
    connection
        .set_write_timeout(limit)
        .expect("set write timeout");
    let auth = bearer.map_or_else(String::new, |token| {
        format!("Authorization: Bearer {token}\r\n")
    });
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{auth}\r\n{body}",
        body.len()
    );
    connection
        .write_all(request.as_bytes())
        .expect("send HTTP request");
    let mut response = String::new();
    connection
        .read_to_string(&mut response)
        .expect("read create response");
    let (headers, body) = response
        .split_once("\r\n\r\n")
        .expect("split create response");
    (
        headers.to_owned(),
        serde_json::from_str(body).expect("decode create response"),
    )
}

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
            .env("MAX_ROOMS", "1"),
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
    let (headers, full) = post_json(server.control, PATH, &request.to_string(), Some(SECRET));
    assert!(headers.starts_with("HTTP/1.1 409 "));
    assert_eq!(full["code"], "SERVER_FULL");
    assert_eq!(post_direct(&server, "{}").1["error_code"], "SERVER_FULL");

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

async fn direct_reply(socket: &mut ClientSocket, input: Message) -> Value {
    timeout(Duration::from_secs(3), socket.send(input))
        .await
        .expect("send before deadline")
        .expect("send admission request");
    let Message::Binary(response) = next_message(socket).await else {
        panic!("expected binary response");
    };
    assert_eq!(response[0], 0x06);
    let reply: Value = serde_json::from_slice(&response[3..]).expect("decode admission response");
    if let Some(peer_id) = reply["data"]["peer_id"].as_u64() {
        assert_eq!(
            u64::from(u16::from_be_bytes([response[1], response[2]])),
            peer_id
        );
    }
    reply
}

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

fn ws_command(opcode: u8, request_id: u32, data: Value) -> Message {
    command(
        opcode,
        json!({"request_id":request_id,"data":data})
            .to_string()
            .as_bytes(),
    )
}

async fn room_event(socket: &mut ClientSocket, opcode: u8) -> Value {
    let Message::Binary(packet) = next_message(socket).await else {
        panic!("expected room event");
    };
    assert_eq!(&packet[..3], &[opcode, 0, 0]);
    serde_json::from_slice::<Value>(&packet[3..]).expect("event JSON")["data"].clone()
}

type ClientSocket = WebSocketStream<MaybeTlsStream<AsyncTcpStream>>;
type Upgrade = Result<
    (
        ClientSocket,
        tokio_tungstenite::tungstenite::handshake::client::Response,
    ),
    WsError,
>;

async fn connect_ws(
    server: &RunningRelay,
    subprotocol: Option<&str>,
    origin: Option<&str>,
) -> Upgrade {
    let mut request = format!("ws://{}/ws", server.address)
        .into_client_request()
        .expect("build WebSocket request");
    if let Some(subprotocol) = subprotocol {
        request.headers_mut().insert(
            header::SEC_WEBSOCKET_PROTOCOL,
            HeaderValue::from_str(subprotocol).expect("subprotocol header"),
        );
    }
    if let Some(origin) = origin {
        request.headers_mut().insert(
            header::ORIGIN,
            HeaderValue::from_str(origin).expect("Origin header"),
        );
    }
    timeout(Duration::from_secs(3), connect_async(request))
        .await
        .expect("finish WebSocket handshake before deadline")
}

fn assert_upgrade_rejected(upgrade: Upgrade, status: StatusCode, code: &str) {
    let Err(WsError::Http(response)) = upgrade else {
        panic!("expected an HTTP WebSocket rejection");
    };
    assert_eq!(response.status(), status);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
    let body: Value = serde_json::from_slice(response.body().as_deref().expect("HTTP body"))
        .expect("decode HTTP rejection");
    assert_eq!(body["success"], false);
    assert_eq!(body["error_code"], code);
    assert!(body["error_message"].is_string());
    assert!(
        body.as_object()
            .expect("rejection object")
            .contains_key("data")
    );
    assert!(body["data"].is_null());
}

async fn next_message(socket: &mut ClientSocket) -> Message {
    timeout(Duration::from_secs(3), socket.next())
        .await
        .expect("receive before deadline")
        .expect("WebSocket message")
        .expect("valid WebSocket message")
}

async fn receive_close(socket: &mut ClientSocket) -> CloseCode {
    let Message::Close(Some(close)) = next_message(socket).await else {
        panic!("expected WebSocket close with code");
    };
    close.code
}

async fn assert_ws_rejection(
    socket: &mut ClientSocket,
    input: Message,
    request_id: Value,
    action: Value,
    error_code: &str,
    close_code: CloseCode,
) {
    timeout(Duration::from_secs(3), socket.send(input))
        .await
        .expect("send before deadline")
        .expect("send first message");
    let Message::Binary(response) = next_message(socket).await else {
        panic!("expected a binary command response");
    };
    assert_eq!(&response[..3], &[0x06, 0, 0]);
    let json: Value = serde_json::from_slice(&response[3..]).expect("decode response");
    assert_eq!(json["request_id"], request_id);
    assert_eq!(json["action"], action);
    assert_eq!(json["error_code"], error_code);
    assert_eq!(json["success"], false);
    assert!(json["data"].is_null());
    assert!(
        !response
            .windows(b"test-only".len())
            .any(|window| window == b"test-only")
    );
    assert_eq!(receive_close(socket).await, close_code);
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
