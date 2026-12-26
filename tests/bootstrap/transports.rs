use std::{net::SocketAddr, path::Path, time::Duration};

use serde_json::{Value, json};
use tempfile::tempdir;
use tokio::{net::TcpStream, time::sleep};
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, frame::coding::CloseCode};

use super::{
    kcp,
    support::{
        ClientSocket, Extra, RunningRelay, assert_upgrade_rejected, command, connect_ws,
        cookie_from, direct_reply, post_direct, relay, request_json, ws_command,
    },
    tcp,
};

struct Admin<'a> {
    server: &'a RunningRelay,
    cookie: String,
}

impl<'a> Admin<'a> {
    fn login(server: &'a RunningRelay, username: &str, password: &str) -> Self {
        let body = json!({"username":username,"password":password}).to_string();
        let (headers, _) = request_json(
            "POST",
            server.control,
            "/admin/api/login",
            &body,
            None,
            None,
            false,
        );
        assert!(headers.starts_with("HTTP/1.1 200 "), "{headers}");
        Self {
            server,
            cookie: cookie_from(&headers),
        }
    }

    fn root(server: &'a RunningRelay) -> Self {
        Self::login(server, "relayroot", "root-pass-1")
    }

    fn send(&self, method: &str, path: &str, body: &str) -> (u16, Value) {
        let (headers, payload) = request_json(
            method,
            self.server.control,
            path,
            body,
            None,
            Some(&self.cookie),
            true,
        );
        let status = headers
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .expect("status code");
        (status, payload)
    }

    fn get(&self) -> Value {
        let (status, body) = self.send("GET", "/admin/api/transports", "");
        assert_eq!(status, 200);
        body["data"].clone()
    }

    fn patch(&self, patch: Value) -> Value {
        let (status, body) = self.send("PATCH", "/admin/api/transports", &patch.to_string());
        assert_eq!(status, 200, "{body}");
        body["data"].clone()
    }

    fn post(&self, path: &str) -> u16 {
        self.send("POST", path, "{}").0
    }
}

fn start(data: &Path) -> (RunningRelay, SocketAddr) {
    RunningRelay::start_with(
        relay(data)
            .env("RECONNECT_GRACE_SEC", "5")
            .env("ROOM_EMPTY_TIMEOUT_SEC", "1"),
        Extra::Tcp("TCP_PORT"),
    )
}

fn protocol_names(server: &RunningRelay) -> Vec<String> {
    server.get("/api/protocols")["data"]["protocols"]
        .as_array()
        .expect("protocol list")
        .iter()
        .map(|protocol| protocol["name"].as_str().expect("name").to_owned())
        .collect()
}

async fn pong(stream: &mut TcpStream) {
    tcp::send(stream, command(0x30, &7u64.to_be_bytes())).await;
    assert_eq!(tcp::read_packet(stream).await[0], 0x31);
}

async fn create_room(server: &RunningRelay) -> (Value, ClientSocket) {
    let (_, created) = post_direct(server, r#"{"max_players":4}"#);
    let created = created["data"].clone();
    let join = ws_command(0x02, 1, json!({"join_token":created["join_token"]}));
    let (mut master, _) = connect_ws(server, Some("relay.v1"), None)
        .await
        .expect("master handshake");
    assert_eq!(direct_reply(&mut master, join).await["success"], true);
    (created, master)
}

#[tokio::test]
async fn switching_tcp_applies_at_once_and_keeps_connected_players() {
    let data = tempdir().expect("create test state directory");
    let (server, address) = start(data.path());
    let admin = Admin::root(&server);
    assert!(TcpStream::connect(address).await.is_err());

    let body = admin.patch(json!({"ENABLE_TCP":true}));
    assert_eq!(body["tcp"]["state"], "listening");
    assert_eq!(body["reset_required"], false);
    assert_eq!(protocol_names(&server), ["ws", "tcp"]);
    let (created, _master) = create_room(&server).await;
    let mut player = tcp::connect(address).await;
    let join = ws_command(0x03, 2, json!({"invite_code":created["invite_code"]}));
    tcp::send(&mut player, join).await;
    assert_eq!(tcp::read_json(&mut player, 0x06).await["success"], true);
    assert_eq!(admin.get()["tcp"]["connections"], 1);

    let body = admin.patch(json!({"ENABLE_TCP":false}));
    assert_eq!(body["tcp"]["state"], "disabled");
    assert_eq!(body["tcp"]["connections"], 1);
    assert_eq!(protocol_names(&server), ["ws"]);
    assert!(TcpStream::connect(address).await.is_err());
    pong(&mut player).await;

    admin.patch(json!({"ENABLE_TCP":true}));
    tcp::connect(address).await;
}

#[tokio::test]
async fn a_dropped_player_returns_over_another_transport() {
    let data = tempdir().expect("create test state directory");
    let (server, address) = start(data.path());
    let admin = Admin::root(&server);
    admin.patch(json!({"ENABLE_TCP":true}));
    let (created, _master) = create_room(&server).await;
    let mut player = tcp::connect(address).await;
    let join = ws_command(0x03, 2, json!({"invite_code":created["invite_code"]}));
    tcp::send(&mut player, join).await;
    let joined = tcp::read_json(&mut player, 0x06).await;
    admin.patch(json!({"ENABLE_TCP":false}));
    drop(player);
    sleep(Duration::from_millis(200)).await;

    let (mut again, _) = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("reconnect handshake");
    let token = &joined["data"]["reconnect_token"];
    let reply = direct_reply(
        &mut again,
        ws_command(0x04, 3, json!({"reconnect_token":token})),
    )
    .await;
    assert_eq!(reply["success"], true);
    assert_eq!(reply["data"]["peer_id"], joined["data"]["peer_id"]);
}

#[tokio::test]
async fn switching_websocket_closes_and_reopens_its_port() {
    let data = tempdir().expect("create test state directory");
    let (server, _) = start(data.path());
    let admin = Admin::root(&server);
    let (_created, mut player) = create_room(&server).await;

    admin.patch(json!({"ENABLE_TCP":true,"ENABLE_WEB_SOCKET":false}));
    assert!(TcpStream::connect(server.ws).await.is_err());
    assert_eq!(protocol_names(&server), ["tcp"]);
    let ping = command(0x30, &7u64.to_be_bytes());
    futures_util::SinkExt::send(&mut player, ping)
        .await
        .expect("send ping");
    loop {
        let message = super::support::next_message(&mut player).await;
        if !message.is_ping() {
            assert_eq!(message.into_data()[0], 0x31);
            break;
        }
    }

    admin.patch(json!({"ENABLE_WEB_SOCKET":true}));
    connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("WebSocket is back");
}

#[tokio::test]
async fn a_draining_kcp_socket_serves_old_sessions_and_can_resume() {
    let data = tempdir().expect("create test state directory");
    let (server, address) =
        RunningRelay::start_with(&mut relay(data.path()), Extra::Udp("KCP_PORT"));
    let admin = Admin::root(&server);
    admin.patch(json!({"ENABLE_KCP":true}));
    let (_, created) = post_direct(&server, r#"{"max_players":4}"#);
    let created = &created["data"];
    let mut player = kcp::Client::connect(address, 1).await;
    player.send_message(ws_command(
        0x02,
        1,
        json!({"join_token":created["join_token"]}),
    ));
    assert_eq!(player.read_json(0x06).await["success"], true);

    admin.patch(json!({"ENABLE_KCP":false}));
    player.send_message(command(0x30, &7u64.to_be_bytes()));
    assert_eq!(player.read_packet().await[0], 0x31);
    let join = ws_command(0x03, 2, json!({"invite_code":created["invite_code"]}));
    let mut refused = kcp::Client::connect(address, 2).await;
    refused.send_message(join.clone());
    sleep(Duration::from_millis(200)).await;
    assert_eq!(admin.get()["kcp"]["connections"], 1);

    admin.patch(json!({"ENABLE_KCP":true}));
    let mut accepted = kcp::Client::connect(address, 3).await;
    accepted.send_message(join);
    assert_eq!(accepted.read_json(0x06).await["success"], true);
}

#[tokio::test]
async fn pausing_refuses_new_connections_on_every_transport() {
    let data = tempdir().expect("create test state directory");
    let (server, address) = start(data.path());
    let admin = Admin::root(&server);
    admin.patch(json!({"ENABLE_TCP":true}));
    let mut player = tcp::connect(address).await;
    let (_, created) = post_direct(&server, r#"{"max_players":2}"#);
    let join = ws_command(0x02, 1, json!({"join_token":created["data"]["join_token"]}));
    tcp::send(&mut player, join).await;
    assert_eq!(tcp::read_json(&mut player, 0x06).await["success"], true);

    assert_eq!(admin.post("/admin/api/transports/pause"), 200);
    assert_eq!(admin.get()["paused"], true);
    assert!(protocol_names(&server).is_empty());
    assert_upgrade_rejected(
        connect_ws(&server, Some("relay.v1"), None).await,
        tokio_tungstenite::tungstenite::http::StatusCode::SERVICE_UNAVAILABLE,
        "SERVICE_UNAVAILABLE",
    );
    let mut refused = tcp::connect(address).await;
    assert_eq!(tcp::read(&mut refused).await, None);
    let (headers, _) = post_direct(&server, r#"{"max_players":2}"#);
    assert!(headers.starts_with("HTTP/1.1 503 "));
    pong(&mut player).await;

    assert_eq!(admin.post("/admin/api/transports/resume"), 200);
    connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("accepting again");
}

#[tokio::test]
async fn other_settings_wait_for_a_reset() {
    let data = tempdir().expect("create test state directory");
    let (server, address) = start(data.path());
    let admin = Admin::root(&server);
    admin.patch(json!({"ENABLE_TCP":true}));
    let next = {
        let free = std::net::TcpListener::bind("127.0.0.1:0").expect("free port");
        free.local_addr().expect("address")
    };

    let body = admin.patch(json!({"TCP_PORT":next.port(),"TCP_MAX_CONNECTIONS":1}));
    assert_eq!(body["reset_required"], true);
    assert_eq!(body["running"]["TCP_PORT"], address.port());
    assert_eq!(body["saved"]["TCP_PORT"], next.port());
    assert_eq!(body["tcp"]["max_connections"], 5000);
    assert!(TcpStream::connect(next).await.is_err());
    let mut player = tcp::connect(address).await;

    // An open room holds the Reset back, and nothing changes.
    let (_created, mut master) = create_room(&server).await;
    assert_eq!(admin.post("/internal/lifecycle/reset"), 409);
    assert_eq!(admin.get()["reset_required"], true);
    master
        .close(Some(CloseFrame {
            code: CloseCode::Normal,
            reason: "".into(),
        }))
        .await
        .expect("leave the room");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while admin.post("/internal/lifecycle/reset") != 204 {
        assert!(tokio::time::Instant::now() < deadline, "room never closed");
        sleep(Duration::from_millis(100)).await;
    }
    let body = admin.get();
    assert_eq!(body["reset_required"], false);
    assert_eq!(body["tcp"]["max_connections"], 1);
    assert!(TcpStream::connect(address).await.is_err());
    // The Reset ended the old session.
    while tcp::read(&mut player).await.is_some() {}
    let _first = tcp::connect(next).await;
    let mut second = tcp::connect(next).await;
    assert_eq!(tcp::read(&mut second).await, None);

    // A restart reads the same stored values, not the new environment.
    drop(server);
    let (server, _) = start(data.path());
    let body = Admin::root(&server).get();
    assert_eq!(body["running"]["TCP_PORT"], next.port());
    tcp::connect(next).await;
}

#[tokio::test]
async fn refused_changes_leave_the_settings_alone() {
    let data = tempdir().expect("create test state directory");
    let (server, _) = start(data.path());
    let admin = Admin::root(&server);
    let before = admin.get()["saved"].clone();
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").expect("occupy a port");
    let occupied = occupied
        .local_addr()
        .map(|a| (a, occupied))
        .expect("address");

    for (patch, status) in [
        (json!({"ENABLE_WEB_SOCKET":false}), 422),
        (json!({"TCP_IDLE_TIMEOUT_SEC":0}), 422),
        (json!({"UNKNOWN":1}), 422),
        (json!({"TCP_PORT":occupied.0.port()}), 409),
    ] {
        let (actual, _) = admin.send("PATCH", "/admin/api/transports", &patch.to_string());
        assert_eq!(actual, status, "{patch}");
    }
    assert_eq!(admin.get()["saved"], before);

    let account = r#"{"username":"viewer","password":"viewer-pass-1","display_name":"Viewer","email":"viewer@example.test"}"#;
    assert_eq!(admin.send("POST", "/admin/api/register", account).0, 201);
    assert_eq!(
        admin
            .send(
                "POST",
                "/admin/api/accounts/viewer/approve",
                r#"{"permission":"view"}"#
            )
            .0,
        204
    );
    let viewer = Admin::login(&server, "viewer", "viewer-pass-1");
    viewer.get();
    let (status, _) = viewer.send("PATCH", "/admin/api/transports", r#"{"ENABLE_TCP":true}"#);
    assert_eq!(status, 403);
    assert_eq!(viewer.post("/admin/api/transports/pause"), 403);
}
