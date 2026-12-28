use std::{
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    path::Path,
    process::{Child, Command, Output, Stdio},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

static RELAY_STARTUP: Mutex<()> = Mutex::new(());

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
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

pub(super) fn relay(data_dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_game_relay_server"));
    command
        .env_clear()
        .env("DATA_DIR", data_dir)
        .env("ADMIN_ROOT_USERNAME", "relayroot")
        .env("ADMIN_ROOT_PASSWORD", "root-pass-1")
        .env("MATCHMAKING_AUTO_REGISTER", "false");
    command
}

pub(super) fn sqlite(data_dir: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(data_dir.join("relay.sqlite")).expect("open relay.sqlite")
}

pub(super) fn enrollment(data_dir: &Path) -> Option<(String, Option<String>, bool)> {
    let connection = sqlite(data_dir);
    connection
        .query_row(
            "SELECT verification_code, server_secret, submitted FROM enrollment WHERE id = 1",
            [],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, i64>(2)? != 0,
                ))
            },
        )
        .ok()
}

pub(super) fn seed_enrollment(
    data_dir: &Path,
    verification_code: &str,
    server_secret: Option<&str>,
    submitted: bool,
) {
    std::fs::create_dir_all(data_dir).expect("create data dir");
    let connection = sqlite(data_dir);
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY);
             CREATE TABLE IF NOT EXISTS admin_overrides (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS enrollment (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                verification_code TEXT NOT NULL,
                server_secret TEXT,
                submitted INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS admission (id INTEGER PRIMARY KEY CHECK (id = 1), paused INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS admin_accounts (
                username TEXT PRIMARY KEY,
                password_hash TEXT NOT NULL,
                is_root INTEGER NOT NULL,
                status TEXT NOT NULL,
                permission TEXT,
                created_at TEXT NOT NULL,
                display_name TEXT NOT NULL DEFAULT '',
                email TEXT NOT NULL DEFAULT ''
             );
             CREATE TABLE IF NOT EXISTS admin_sessions (
                token TEXT PRIMARY KEY,
                username TEXT NOT NULL,
                expires_at INTEGER NOT NULL,
                FOREIGN KEY (username) REFERENCES admin_accounts(username) ON DELETE CASCADE
             );",
        )
        .expect("create sqlite schema");
    connection
        .execute(
            "INSERT INTO enrollment (id, verification_code, server_secret, submitted)
             VALUES (1, ?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET
                verification_code = excluded.verification_code,
                server_secret = excluded.server_secret,
                submitted = excluded.submitted",
            rusqlite::params![verification_code, server_secret, submitted as i64],
        )
        .expect("seed enrollment");
}

fn stored_ws_port(data_dir: &Path) -> u16 {
    let value: String = sqlite(data_dir)
        .query_row(
            "SELECT value FROM transport_settings WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .expect("stored transport settings");
    let settings: Value = serde_json::from_str(&value).expect("transport JSON");
    u16::try_from(settings["WS_PORT"].as_u64().expect("WS_PORT")).expect("port")
}

/// A further listener whose port is chosen together with the HTTP ports.
pub(super) enum Extra {
    Tcp(&'static str),
    Udp(&'static str),
}

enum Reservation {
    Tcp(TcpListener),
    Udp(UdpSocket),
}

impl Reservation {
    fn tcp() -> Self {
        Self::Tcp(TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve TCP port"))
    }

    fn udp() -> Self {
        Self::Udp(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve UDP port"))
    }

    fn address(&self) -> SocketAddr {
        match self {
            Self::Tcp(socket) => socket.local_addr(),
            Self::Udp(socket) => socket.local_addr(),
        }
        .expect("read reserved address")
    }
}

pub(super) struct RunningRelay {
    child: Option<Child>,
    pub(super) address: SocketAddr,
    pub(super) control: SocketAddr,
    /// The stored `WS_PORT`, which outlives a restart on the same `DATA_DIR`.
    pub(super) ws: SocketAddr,
}

impl RunningRelay {
    pub(super) fn start(command: &mut Command) -> Self {
        Self::start_inner(command, None).0
    }

    /// Starts a Relay with one more listener and returns that listener's address.
    pub(super) fn start_with(command: &mut Command, extra: Extra) -> (Self, SocketAddr) {
        let (server, address) = Self::start_inner(command, Some(extra));
        (server, address.expect("extra listener address"))
    }

    fn start_inner(command: &mut Command, extra: Option<Extra>) -> (Self, Option<SocketAddr>) {
        // Reserve and hand off ports for one fixture at a time. The child
        // binds them after the parent releases the reservations.
        let _startup = RELAY_STARTUP
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        // All reservations are held at once, so the ports are distinct.
        let reservation = Reservation::tcp();
        let address = reservation.address();
        let control_reservation = Reservation::tcp();
        let control = control_reservation.address();
        let ws_reservation = Reservation::tcp();
        let ws_port = ws_reservation.address().port();
        let extra = extra.map(|extra| {
            let (name, reservation) = match extra {
                Extra::Tcp(name) => (name, Reservation::tcp()),
                Extra::Udp(name) => (name, Reservation::udp()),
            };
            command.env(name, reservation.address().port().to_string());
            (reservation.address(), reservation)
        });
        command
            .env("BIND_ADDR", "127.0.0.1")
            .env("HTTP_PORT", address.port().to_string())
            .env("CONTROL_PORT", control.port().to_string())
            .env("WS_PORT", ws_port.to_string())
            .env("TOKIO_WORKER_THREADS", "2")
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        drop(reservation);
        drop(control_reservation);
        drop(ws_reservation);
        let data_dir = command
            .get_envs()
            .find_map(|(name, value)| (name == "DATA_DIR").then_some(value).flatten())
            .expect("DATA_DIR")
            .to_owned();
        let extra = extra.map(|(address, _reservation)| address);
        let child = command.spawn().expect("start Relay");
        let mut server = Self {
            child: Some(child),
            address,
            control,
            ws: address,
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
                server.ws.set_port(stored_ws_port(Path::new(&data_dir)));
                return (server, extra);
            }
            assert!(Instant::now() < deadline, "Relay did not start listening");
            thread::sleep(Duration::from_millis(10));
        }
    }

    pub(super) fn get(&self, route: &str) -> Value {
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

    pub(super) fn stop(mut self) -> Output {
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

pub(super) fn command(opcode: u8, payload: &[u8]) -> Message {
    Message::binary([&[opcode, 0, 0], payload].concat())
}

pub(super) fn post_direct(server: &RunningRelay, body: &str) -> (String, Value) {
    post_json(server.address, "/api/rooms/direct", body, None)
}

pub(super) fn post_json(
    address: SocketAddr,
    path: &str,
    body: &str,
    bearer: Option<&str>,
) -> (String, Value) {
    request_json("POST", address, path, body, bearer, None, false)
}

pub(super) fn get_control(server: &RunningRelay, path: &str, bearer: &str) -> Value {
    let (headers, payload) =
        request_json("GET", server.control, path, "", Some(bearer), None, false);
    assert!(headers.starts_with("HTTP/1.1 200 "));
    payload
}

pub(super) fn request_json(
    method: &str,
    address: SocketAddr,
    path: &str,
    body: &str,
    bearer: Option<&str>,
    cookie: Option<&str>,
    origin: bool,
) -> (String, Value) {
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
    let cookie = cookie.map_or_else(String::new, |token| {
        format!("Cookie: relay_admin={token}\r\n")
    });
    let origin = if origin {
        format!("Origin: http://{address}\r\n")
    } else {
        String::new()
    };
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{auth}{cookie}{origin}\r\n{body}",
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
        if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(body).unwrap_or(Value::Null)
        },
    )
}

pub(super) fn cookie_from(headers: &str) -> String {
    headers
        .lines()
        .find_map(|line| {
            let line = line.trim();
            line.strip_prefix("set-cookie: ")
                .or_else(|| line.strip_prefix("Set-Cookie: "))
        })
        .and_then(|value| value.split(';').next())
        .and_then(|pair| pair.strip_prefix("relay_admin="))
        .expect("session cookie")
        .to_owned()
}

pub(super) async fn direct_reply(socket: &mut ClientSocket, input: Message) -> Value {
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

pub(super) fn ws_command(opcode: u8, request_id: u32, data: Value) -> Message {
    command(
        opcode,
        json!({"request_id":request_id,"data":data})
            .to_string()
            .as_bytes(),
    )
}

pub(super) async fn room_event(socket: &mut ClientSocket, opcode: u8) -> Value {
    let Message::Binary(packet) = next_message(socket).await else {
        panic!("expected room event");
    };
    assert_eq!(&packet[..3], &[opcode, 0, 0]);
    serde_json::from_slice::<Value>(&packet[3..]).expect("event JSON")["data"].clone()
}

pub(super) type ClientSocket = WebSocketStream<MaybeTlsStream<AsyncTcpStream>>;
type Upgrade = Result<
    (
        ClientSocket,
        tokio_tungstenite::tungstenite::handshake::client::Response,
    ),
    WsError,
>;

pub(super) async fn connect_ws(
    server: &RunningRelay,
    subprotocol: Option<&str>,
    origin: Option<&str>,
) -> Upgrade {
    let mut request = format!("ws://{}/ws", server.ws)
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

pub(super) fn assert_upgrade_rejected(upgrade: Upgrade, status: StatusCode, code: &str) {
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

pub(super) async fn next_message(socket: &mut ClientSocket) -> Message {
    timeout(Duration::from_secs(3), socket.next())
        .await
        .expect("receive before deadline")
        .expect("WebSocket message")
        .expect("valid WebSocket message")
}

pub(super) async fn receive_close(socket: &mut ClientSocket) -> CloseCode {
    let Message::Close(Some(close)) = next_message(socket).await else {
        panic!("expected WebSocket close with code");
    };
    close.code
}

pub(super) async fn assert_ws_rejection(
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
