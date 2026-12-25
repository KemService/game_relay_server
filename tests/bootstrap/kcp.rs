use std::{
    io,
    net::{Ipv4Addr, SocketAddr, UdpSocket as StdUdpSocket},
    path::Path,
    sync::Arc,
    time::Duration,
};

use kcp::Kcp;
use serde_json::{Value, json};
use tempfile::tempdir;
use tokio::{
    net::UdpSocket,
    time::{Instant, timeout},
};
use tokio_tungstenite::tungstenite::Message;

use super::support::{
    ClientSocket, RunningRelay, command, connect_ws, direct_reply, next_message, post_direct,
    relay, ws_command,
};

fn start(data: &Path) -> (RunningRelay, SocketAddr) {
    let reservation = StdUdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve UDP port");
    let address = reservation.local_addr().expect("read UDP address");
    drop(reservation);
    let server = RunningRelay::start(
        relay(data)
            .env("ENABLE_KCP", "true")
            .env("KCP_LISTEN_ADDR", address.to_string())
            .env("WS_PING_INTERVAL_SEC", "1")
            .env("RECONNECT_GRACE_SEC", "5"),
    );
    (server, address)
}

struct Datagrams(Arc<UdpSocket>);

impl io::Write for Datagrams {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let _ = self.0.try_send(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A minimal client built on a plain KCP control block.
struct Client {
    socket: Arc<UdpSocket>,
    kcp: Kcp<Datagrams>,
    started: Instant,
}

impl Client {
    async fn connect(address: SocketAddr, conv: u32) -> Self {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("bind client");
        socket.connect(address).await.expect("connect client");
        socket.writable().await.expect("writable client");
        let socket = Arc::new(socket);
        let mut kcp = Kcp::new(conv, Datagrams(Arc::clone(&socket)));
        kcp.set_nodelay(true, 10, 2, true);
        Self {
            socket,
            kcp,
            started: Instant::now(),
        }
    }

    fn tick(&mut self) {
        let now = self.started.elapsed().as_millis() as u32;
        self.kcp.update(now).expect("update KCP");
        self.kcp.flush().expect("flush KCP");
    }

    fn send(&mut self, data: &[u8]) {
        self.kcp.send(data).expect("queue KCP message");
        self.tick();
    }

    fn send_message(&mut self, message: Message) {
        self.send(&message.into_data());
    }

    async fn read(&mut self) -> Vec<u8> {
        timeout(Duration::from_secs(3), async {
            let mut datagram = [0; 2048];
            loop {
                if let Ok(size) = self.kcp.peeksize() {
                    let mut message = vec![0; size];
                    self.kcp.recv(&mut message).expect("read KCP message");
                    self.tick();
                    return message;
                }
                if let Ok(received) =
                    timeout(Duration::from_millis(10), self.socket.recv(&mut datagram)).await
                {
                    let length = received.expect("receive datagram");
                    self.kcp.input(&datagram[..length]).expect("input KCP");
                }
                self.tick();
            }
        })
        .await
        .expect("receive before deadline")
    }

    /// Keeps KCP acknowledging and retransmitting while the test waits for something else.
    async fn drive<T>(&mut self, future: impl Future<Output = T>) -> T {
        let mut future = std::pin::pin!(future);
        let mut datagram = [0; 2048];
        loop {
            tokio::select! {
                output = &mut future => return output,
                received = self.socket.recv(&mut datagram) => {
                    let length = received.expect("receive datagram");
                    self.kcp.input(&datagram[..length]).expect("input KCP");
                }
                _ = tokio::time::sleep(Duration::from_millis(10)) => {}
            }
            self.tick();
        }
    }

    /// The next message that is not a server keepalive.
    async fn read_packet(&mut self) -> Vec<u8> {
        loop {
            let message = self.read().await;
            if message.len() > 1 {
                return message;
            }
        }
    }

    async fn read_json(&mut self, opcode: u8) -> Value {
        let packet = self.read_packet().await;
        assert_eq!(packet[0], opcode);
        serde_json::from_slice(&packet[3..]).expect("packet JSON")
    }
}

/// The next WebSocket message, skipping the server's pings.
async fn next_data(socket: &mut ClientSocket) -> Vec<u8> {
    loop {
        let message = next_message(socket).await;
        if !message.is_ping() {
            return message.into_data().to_vec();
        }
    }
}

#[tokio::test]
async fn kcp_and_websocket_peers_share_a_room() {
    let data = tempdir().expect("create test state directory");
    let (server, address) = start(data.path());
    assert_eq!(
        server.get("/api/protocols")["data"]["protocols"][1],
        json!({"name":"kcp","port":address.port(),"secure":false,"subprotocol":"relay.v1"})
    );
    let (_, created) = post_direct(&server, r#"{"max_players":2}"#);
    let created = &created["data"];

    let mut master = Client::connect(address, 7).await;
    let join = ws_command(0x02, 1, json!({"join_token":created["join_token"]}));
    master.send_message(join);
    assert_eq!(master.read_json(0x06).await["success"], true);

    let (mut guest, _) = connect_ws(&server, Some("relay.v1"), None)
        .await
        .expect("guest handshake");
    let join = ws_command(0x03, 2, json!({"invite_code":created["invite_code"]}));
    assert_eq!(direct_reply(&mut guest, join).await["data"]["peer_id"], 2);
    master.read_json(0x10).await;

    // Larger than one datagram in both directions, so KCP fragments it.
    let large = vec![0x5A; 50_000];
    master.send_message(command(0x22, &large));
    let received = master.drive(next_data(&mut guest)).await;
    assert_eq!(&received[..3], &[0x22, 0, 1]);
    assert_eq!(&received[3..], large.as_slice());
    futures_util::SinkExt::send(&mut guest, command(0x20, &large))
        .await
        .expect("send relay");
    let received = master.read_packet().await;
    assert_eq!(&received[..3], &[0x20, 0, 2]);
    assert_eq!(&received[3..], large.as_slice());

    // Server keepalive, then the client's own.
    assert_eq!(master.read().await, [0]);
    master.send(&[0]);
    master.send_message(command(0x30, &7u64.to_be_bytes()));
    assert_eq!(master.read_packet().await[0], 0x31);

    master.send(&1000u16.to_be_bytes());
    let events = master
        .drive(async { [next_data(&mut guest).await, next_data(&mut guest).await] })
        .await;
    assert_eq!(events[0][0], 0x13);
    assert_eq!(events[1][0], 0x11);
}

#[tokio::test]
async fn closed_kcp_peer_can_reconnect() {
    let data = tempdir().expect("create test state directory");
    let (server, address) = start(data.path());
    let (_, created) = post_direct(&server, r#"{"max_players":2}"#);

    let mut master = Client::connect(address, 1).await;
    let join = ws_command(0x02, 1, json!({"join_token":created["data"]["join_token"]}));
    master.send_message(join);
    let joined = master.read_json(0x06).await;
    // Any code but 1000 keeps the slot. A round trip shows the server has processed it.
    master.send(&1001u16.to_be_bytes());
    tokio::time::sleep(Duration::from_millis(200)).await;

    let mut again = Client::connect(address, 2).await;
    let token = &joined["data"]["reconnect_token"];
    again.send_message(ws_command(0x04, 2, json!({"reconnect_token":token})));
    let reply = again.read_json(0x06).await;
    assert_eq!(reply["success"], true);
    assert_eq!(reply["data"]["peer_id"], joined["data"]["peer_id"]);
}

#[tokio::test]
async fn kcp_rejects_bad_input() {
    let data = tempdir().expect("create test state directory");
    let (_server, address) = start(data.path());

    // Noise that is not KCP must not disturb the endpoint.
    let noise = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bind noise");
    for length in [0, 5, 24, 100] {
        noise
            .send_to(&vec![0xFF; length], address)
            .await
            .expect("send noise");
    }

    let mut client = Client::connect(address, 3).await;
    client.send_message(command(0x22, b"early"));
    assert_eq!(
        client.read_json(0x06).await["error_code"],
        "NOT_AUTHENTICATED"
    );
    assert_eq!(client.read_packet().await, 1008u16.to_be_bytes());

    let mut oversized = Client::connect(address, 4).await;
    oversized.send(&vec![0; 70_000]);
    assert_eq!(
        oversized.read_json(0x06).await["error_code"],
        "PACKET_TOO_LARGE"
    );
    assert_eq!(oversized.read_packet().await, 1009u16.to_be_bytes());
}
