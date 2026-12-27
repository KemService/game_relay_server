use std::{
    fs,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use futures_util::SinkExt;
use rustls::{
    ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
};
use serde_json::{Value, json};
use tempfile::tempdir;

use super::support::{
    ClientSocket, RunningRelay, connect_ws, direct_reply, next_message, post_json, relay,
    room_event, seed_enrollment, sqlite, ws_command,
};

const CODE: &str = "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC";
const SECRET: &str = "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";

#[derive(Clone, Debug)]
struct Seen {
    line: String,
    token: String,
    body: String,
}

/// Plays both Matchmaking and the user data API behind one TLS listener.
fn mock(certificate: Vec<u8>, key: Vec<u8>, seen: Arc<Mutex<Vec<Seen>>>) -> SocketAddr {
    let config = Arc::new(
        ServerConfig::builder_with_provider(
            Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
        )
        .with_safe_default_protocol_versions()
        .expect("TLS protocol versions")
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(certificate)],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)),
        )
        .expect("build mock TLS config"),
    );
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind mock");
    let address = listener.local_addr().expect("mock address");
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let Ok(connection) = ServerConnection::new(Arc::clone(&config)) else {
                continue;
            };
            let seen = Arc::clone(&seen);
            thread::spawn(move || serve(StreamOwned::new(connection, stream), &seen));
        }
    });
    address
}

fn serve(mut tls: impl Read + Write, seen: &Mutex<Vec<Seen>>) {
    let mut request = Vec::new();
    let mut buffer = [0; 1024];
    let (head, body) = loop {
        let Ok(read @ 1..) = tls.read(&mut buffer) else {
            return;
        };
        request.extend_from_slice(&buffer[..read]);
        let text = String::from_utf8_lossy(&request);
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = header(head, "content-length").parse().unwrap_or(0);
            if body.len() >= length {
                break (head.to_owned(), body.to_owned());
            }
        }
    };
    let line = head.lines().next().unwrap_or_default().to_owned();
    let entry = Seen {
        line: line.clone(),
        token: header(&head, "authorization").replace("Bearer ", ""),
        body,
    };
    let earlier = {
        let mut seen = seen.lock().expect("mock log");
        let earlier = seen.iter().filter(|other| other.line == line).count();
        seen.push(entry.clone());
        earlier
    };
    let (status, reply) = if line.starts_with("GET /api/v1/data ") {
        let mmr = if entry.token == "data-a" { 1 } else { 2 };
        (
            "200 OK",
            json!({"data":{"user_data":{"mmr":mmr},"version":1}}),
        )
    } else if line.starts_with("PUT /api/v1/data ") && earlier == 0 {
        (
            "409 Conflict",
            json!({"data":{"user_data":{"mmr":7},"version":5}}),
        )
    } else if line.starts_with("PUT /api/v1/data ") {
        ("200 OK", json!({"data":null}))
    } else if line.starts_with("POST /api/internal/servers/match-end ") && earlier == 0 {
        ("500 Internal Server Error", json!({}))
    } else {
        ("204 No Content", Value::Null)
    };
    let reply = if reply.is_null() {
        String::new()
    } else {
        reply.to_string()
    };
    let _ = tls.write_all(
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        )
        .as_bytes(),
    );
    let _ = tls.flush();
}

fn header(head: &str, name: &str) -> String {
    head.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim().to_owned())
        .unwrap_or_default()
}

async fn send(socket: &mut ClientSocket, opcode: u8, data: Value) -> Value {
    direct_reply(socket, ws_command(opcode, 2, data)).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shares_user_data_and_writes_changes_before_reporting_the_match_end() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let tls = tempdir().expect("TLS directory");
    let certificate =
        rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).expect("certificate");
    let ca = tls.path().join("ca.crt");
    fs::write(&ca, certificate.cert.pem()).expect("write trust anchor");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let address = mock(
        certificate.cert.der().to_vec(),
        certificate.key_pair.serialize_der(),
        Arc::clone(&seen),
    );
    let base = format!("https://127.0.0.1:{}", address.port());
    let url = |name: &str| format!("{base}/api/internal/servers/{name}");

    let data = tempdir().expect("state directory");
    seed_enrollment(data.path(), CODE, Some(SECRET), true);
    let server = RunningRelay::start(
        relay(data.path())
            .env("CLIENT_HOST", "relay.example")
            .env("CONTROL_URL", "https://relay.example:9000")
            .env("MM_CA_CERT_PATH", &ca)
            .env("MM_SERVERS_REGISTER_URL", url("register"))
            .env("MM_SERVERS_ONLINE_URL", url("online"))
            .env("MM_SERVERS_OFFLINE_URL", url("offline"))
            .env("MM_SERVERS_DEREGISTER_URL", url("deregister"))
            .env("MM_SERVERS_MATCH_END_URL", url("match-end"))
            .env("MM_REGISTRATION_KEY", format!("mm_reg_{}", "A".repeat(43))),
    );

    let player = |id: &str, master: bool| {
        json!({"player_id":id,"team":1,"is_bot":false,"is_room_master":master,
            "join_token":format!("join-{id}"),"data_token":format!("data-{id}"),
            "data_token_expires_at":"2030-01-01T00:00:00Z"})
    };
    let accept = json!({"match_id":"match-1","mode":"duel",
        "user_data_url":format!("{base}/api/v1/data"),
        "players":[player("a", true), player("b", false), player("absent", false)]});
    let (headers, _) = post_json(
        server.control,
        "/internal/rooms/accept",
        &accept.to_string(),
        Some(SECRET),
    );
    assert!(headers.starts_with("HTTP/1.1 200 "), "{headers}");

    let connect = async || {
        connect_ws(&server, Some("relay.v1"), None)
            .await
            .expect("handshake")
            .0
    };
    let mut master = connect().await;
    send(&mut master, 0x01, json!({"join_token":"join-a"})).await;
    let own = room_event(&mut master, 0x28).await;
    assert_eq!(
        own,
        json!({"player_id":"a","user_data":{"mmr":1},"error_code":null})
    );

    let mut guest = connect().await;
    let joined = send(&mut guest, 0x01, json!({"join_token":"join-b"})).await;
    assert_eq!(room_event(&mut guest, 0x28).await["player_id"], "a");
    assert_eq!(room_event(&mut guest, 0x28).await["user_data"]["mmr"], 2);
    room_event(&mut master, 0x10).await;
    assert_eq!(room_event(&mut master, 0x28).await["player_id"], "b");

    // A reconnect replays what the room has without reading again.
    drop(guest);
    room_event(&mut master, 0x11).await;
    let mut guest = connect().await;
    let token = joined["data"]["reconnect_token"].clone();
    send(&mut guest, 0x04, json!({"reconnect_token":token})).await;
    room_event(&mut guest, 0x28).await;
    room_event(&mut guest, 0x28).await;
    room_event(&mut master, 0x10).await;

    let update = |id: &str| json!({"player_id":id,"user_data":{"mmr":10}});
    let refused = send(&mut guest, 0x1F, update("a")).await;
    assert_eq!(refused["error_code"], "NOT_MASTER");
    let absent = send(&mut master, 0x1F, update("absent")).await;
    assert_eq!(absent["error_code"], "TARGET_NOT_FOUND");
    assert_eq!(send(&mut master, 0x1F, update("a")).await["success"], true);
    assert_eq!(room_event(&mut guest, 0x28).await["user_data"]["mmr"], 10);
    room_event(&mut master, 0x28).await;

    master
        .send(ws_command(0x14, 3, json!({})))
        .await
        .expect("close room");
    let _ = next_message(&mut master).await;

    let deadline = Instant::now() + Duration::from_secs(10);
    let pending = || -> i64 {
        sqlite(data.path())
            .query_row("SELECT COUNT(*) FROM match_reports", [], |row| row.get(0))
            .expect("count reports")
    };
    while pending() != 0 {
        assert!(Instant::now() < deadline, "{:?}", seen.lock().expect("log"));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let seen = seen.lock().expect("mock log").clone();
    let of = |prefix: &str| -> Vec<&Seen> {
        seen.iter().filter(|s| s.line.starts_with(prefix)).collect()
    };
    let reads: Vec<_> = of("GET ").iter().map(|s| s.token.as_str()).collect();
    assert_eq!(reads, ["data-a", "data-b"]);
    let writes = of("PUT ");
    assert_eq!(writes.len(), 2);
    for (write, version) in writes.iter().zip([1, 5]) {
        assert_eq!(write.token, "data-a");
        assert_eq!(
            serde_json::from_str::<Value>(&write.body).expect("PUT body"),
            json!({"user_data":{"mmr":10},"version":version})
        );
    }
    let ends = of("POST /api/internal/servers/match-end ");
    assert_eq!(ends.len(), 2);
    assert_eq!(ends[1].token, SECRET);
    assert_eq!(ends[1].body, r#"{"match_id":"match-1"}"#);
    let position = |prefix: &str| seen.iter().position(|s| s.line.starts_with(prefix));
    assert!(position("PUT ") < position("POST /api/internal/servers/match-end "));
}
