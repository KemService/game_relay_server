use std::{net::SocketAddr, path::Path, time::Duration};

use serde_json::{Value, json};
use tempfile::tempdir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::{sleep, timeout},
};
use tokio_tungstenite::tungstenite::Message;

use super::support::{
    Extra, RunningRelay, command, connect_ws, direct_reply, next_message, post_direct, relay,
    ws_command,
};

fn start(data: &Path) -> (RunningRelay, SocketAddr) {
    RunningRelay::start_with(
        relay(data)
            .env("ENABLE_TCP", "true")
            .env("TCP_PING_INTERVAL_SEC", "1")
            .env("WS_PING_INTERVAL_SEC", "1")
            .env("RECONNECT_GRACE_SEC", "5"),
        Extra::Tcp("TCP_PORT"),
    )
}

pub(super) async fn connect(address: SocketAddr) -> TcpStream {
    TcpStream::connect(address).await.expect("connect TCP")
}

pub(super) async fn write(stream: &mut TcpStream, payload: &[u8]) {
    let length = u32::try_from(payload.len()).expect("test payload length");
    let message = [&length.to_be_bytes()[..], payload].concat();
    stream.write_all(&message).await.expect("write TCP message");
}

pub(super) async fn send(stream: &mut TcpStream, message: Message) {
    write(stream, &message.into_data()).await;
}

/// The next message, or `None` once the server has closed the socket.
pub(super) async fn read(stream: &mut TcpStream) -> Option<Vec<u8>> {
    timeout(Duration::from_secs(3), async {
        let mut header = [0; 4];
        stream.read_exact(&mut header).await.ok()?;
        let mut payload = vec![0; u32::from_be_bytes(header) as usize];
        stream.read_exact(&mut payload).await.ok()?;
        Some(payload)
    })
    .await
    .expect("receive before deadline")
}

/// The next message that is not a server keepalive.
pub(super) async fn read_packet(stream: &mut TcpStream) -> Vec<u8> {
    loop {
        let message = read(stream).await.expect("open TCP connection");
        if !message.is_empty() {
            return message;
        }
    }
}

pub(super) async fn read_json(stream: &mut TcpStream, opcode: u8) -> Value {
    let packet = read_packet(stream).await;
    assert_eq!(packet[0], opcode);
    serde_json::from_slice(&packet[3..]).expect("packet JSON")
}

async fn expect_close(stream: &mut TcpStream, code: u16) {
    assert_eq!(read_packet(stream).await, code.to_be_bytes());
    assert_eq!(read(stream).await, None);
}

#[test]
fn discovery_lists_tcp_only_when_enabled() {
    let data = tempdir().expect("create test state directory");
    let server = RunningRelay::start(&mut relay(data.path()));
    let protocols = server.get("/api/protocols")["data"]["protocols"].clone();
    assert_eq!(protocols.as_array().map(Vec::len), Some(1));
    drop(server);

    // The environment only seeds a new database.
    let data = tempdir().expect("create test state directory");
    let (server, address) = start(data.path());
    assert_eq!(
        server.get("/api/protocols")["data"]["protocols"][1],
        json!({"name":"tcp","port":address.port(),"secure":false,"subprotocol":"relay.v1"})
    );
}

#[tokio::test]
async fn tcp_and_websocket_peers_share_a_room() {
    let data = tempdir().expect("create test state directory");
    let (server, address) = start(data.path());
    let (_, created) = post_direct(&server, r#"{"max_players":2}"#);
    let created = &created["data"];

    let mut master = connect(address).await;
    let join = ws_command(0x02, 1, json!({"join_token":created["join_token"]}));
    send(&mut master, join).await;
    assert_eq!(read_json(&mut master, 0x06).await["success"], true);

    let (mut guest, _) = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("guest handshake");
    let join = ws_command(0x03, 2, json!({"invite_code":created["invite_code"]}));
    let joined = direct_reply(&mut guest, join).await;
    assert_eq!(joined["data"]["peer_id"], 2);
    read_json(&mut master, 0x10).await;

    send(&mut master, command(0x22, b"to-guest")).await;
    assert_eq!(
        next_message(&mut guest).await.into_data().as_ref(),
        b"\x22\x00\x01to-guest"
    );
    futures_util::SinkExt::send(&mut guest, command(0x20, b"to-master"))
        .await
        .expect("send relay");
    assert_eq!(read_packet(&mut master).await, b"\x20\x00\x02to-master");

    // Server keepalive, then the client's own.
    assert_eq!(read(&mut master).await, Some(Vec::new()));
    write(&mut master, &[]).await;
    send(&mut master, command(0x30, &7u64.to_be_bytes())).await;
    assert_eq!(read_packet(&mut master).await[0], 0x31);

    // A close with code 1000 releases the slot at once.
    write(&mut master, &1000u16.to_be_bytes()).await;
    // Mastership moves to the guest before the departure is announced.
    // WebSocket pings sent during the keepalive wait are skipped.
    let mut events = Vec::new();
    while events.len() < 2 {
        let message = next_message(&mut guest).await;
        if !message.is_ping() {
            events.push(message.into_data());
        }
    }
    assert_eq!(events[0][0], 0x13);
    assert_eq!(events[1][0], 0x11);
    let left: Value = serde_json::from_slice(&events[1][3..]).expect("event JSON");
    assert_eq!(left["data"]["reason"], "left");
}

#[tokio::test]
async fn dropped_tcp_peer_can_reconnect() {
    let data = tempdir().expect("create test state directory");
    let (server, address) = start(data.path());
    let (_, created) = post_direct(&server, r#"{"max_players":2}"#);

    let mut master = connect(address).await;
    let join = ws_command(0x02, 1, json!({"join_token":created["data"]["join_token"]}));
    send(&mut master, join).await;
    let joined = read_json(&mut master, 0x06).await;
    drop(master);

    // The slot is free only once the server has seen the socket close. Until
    // then RECONNECT is refused and leaves the token usable.
    let token = &joined["data"]["reconnect_token"];
    let (_again, reply) = timeout(Duration::from_secs(3), async {
        loop {
            let mut again = connect(address).await;
            send(
                &mut again,
                ws_command(0x04, 2, json!({"reconnect_token":token})),
            )
            .await;
            let reply = read_json(&mut again, 0x06).await;
            if reply["success"] == true {
                break (again, reply);
            }
            assert_eq!(reply["error_code"], "INVALID_TOKEN");
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("reconnect before deadline");
    assert_eq!(reply["data"]["peer_id"], joined["data"]["peer_id"]);
}

#[tokio::test]
async fn bad_tcp_messages_are_rejected() {
    let data = tempdir().expect("create test state directory");
    let (_server, address) = start(data.path());

    let mut oversized = connect(address).await;
    oversized
        .write_all(&u32::MAX.to_be_bytes())
        .await
        .expect("write length");
    let reply = read_json(&mut oversized, 0x06).await;
    assert_eq!(reply["error_code"], "PACKET_TOO_LARGE");
    expect_close(&mut oversized, 1009).await;

    let mut short = connect(address).await;
    write(&mut short, &[1]).await;
    let reply = read_json(&mut short, 0x06).await;
    assert_eq!(reply["error_code"], "INVALID_FRAME");
    expect_close(&mut short, 1008).await;

    let mut unauthenticated = connect(address).await;
    send(&mut unauthenticated, command(0x22, b"early")).await;
    let reply = read_json(&mut unauthenticated, 0x06).await;
    assert_eq!(reply["error_code"], "NOT_AUTHENTICATED");
    expect_close(&mut unauthenticated, 1008).await;
}

#[tokio::test]
async fn disabled_websocket_is_neither_served_nor_advertised() {
    let data = tempdir().expect("temporary data directory");
    let (server, address) = RunningRelay::start_with(
        relay(data.path())
            .env("ENABLE_WEB_SOCKET", "false")
            .env("ENABLE_TCP", "true"),
        Extra::Tcp("TCP_PORT"),
    );
    let client = reqwest::Client::new();

    let upgrade = client
        .get(format!("http://{}/ws", server.address))
        .send()
        .await
        .expect("request /ws");
    assert_eq!(upgrade.status(), reqwest::StatusCode::NOT_FOUND);
    assert!(TcpStream::connect(server.ws).await.is_err());
    let discovery: Value = client
        .get(format!("http://{}/api/protocols", server.address))
        .send()
        .await
        .expect("request discovery")
        .json()
        .await
        .expect("discovery JSON");
    let names: Vec<_> = discovery["data"]["protocols"]
        .as_array()
        .expect("protocol list")
        .iter()
        .map(|protocol| &protocol["name"])
        .collect();
    assert_eq!(names, [&json!("tcp")]);
    connect(address).await;
}

#[tokio::test]
async fn a_full_transport_does_not_block_another() {
    let data = tempdir().expect("create test state directory");
    let (server, address) = RunningRelay::start_with(
        relay(data.path())
            .env("ENABLE_TCP", "true")
            .env("TCP_MAX_CONNECTIONS", "1"),
        Extra::Tcp("TCP_PORT"),
    );

    let _first = connect(address).await;
    let mut second = connect(address).await;
    assert_eq!(read(&mut second).await, None);
    connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("WebSocket still accepts");
}
