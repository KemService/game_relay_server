//! UDP endpoint for KCP game clients.

use std::{
    collections::HashMap,
    future::Future,
    io,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use bytes::Bytes;
use tokio::{net::UdpSocket, sync::mpsc, time::sleep};

use crate::{
    config::KcpSettings,
    transport::{kcp_session, run_peer},
};

use super::{PublicState, Relay};

/// `IKCP_CMD_PUSH`, the only segment that may open a session.
const PUSH: u8 = 81;

type Key = (SocketAddr, u32);
type Sessions = Arc<Mutex<HashMap<Key, mpsc::Sender<Bytes>>>>;

/// Removes a session from the routing table when its task ends.
struct Route {
    sessions: Sessions,
    key: Key,
}

impl Drop for Route {
    fn drop(&mut self) {
        lock(&self.sessions).remove(&self.key);
    }
}

struct Endpoint {
    state: Arc<PublicState>,
    socket: Arc<UdpSocket>,
    sessions: Sessions,
    settings: KcpSettings,
}

impl Relay {
    /// Serves KCP peers in the same rooms as WebSocket peers.
    pub fn serve_kcp(
        &self,
        socket: UdpSocket,
    ) -> impl Future<Output = io::Result<()>> + Send + 'static + use<> {
        // Without KCP settings there is nothing to serve.
        let endpoint = self.0.startup.kcp.map(|settings| Endpoint {
            settings,
            state: Arc::clone(&self.0),
            socket: Arc::new(socket),
            sessions: Sessions::default(),
        });
        async move {
            let Some(endpoint) = endpoint else {
                return Err(io::Error::other("KCP is disabled"));
            };
            let mut buffer = vec![0; usize::from(u16::MAX)];
            loop {
                match endpoint.socket.recv_from(&mut buffer).await {
                    Ok((length, peer)) => endpoint.route(peer, &buffer[..length]),
                    // Windows reports an ICMP "port unreachable" this way.
                    Err(error) if error.kind() == io::ErrorKind::ConnectionReset => {}
                    Err(_) => sleep(Duration::from_millis(100)).await,
                }
            }
        }
    }
}

impl Endpoint {
    fn route(&self, peer: SocketAddr, datagram: &[u8]) {
        if datagram.len() < ::kcp::KCP_OVERHEAD {
            return;
        }
        let key = (peer, ::kcp::get_conv(datagram));
        let data = Bytes::copy_from_slice(datagram);
        let mut sessions = lock(&self.sessions);
        if let Some(session) = sessions.get(&key) {
            // A full queue drops the datagram and KCP retransmits it.
            let _ = session.try_send(data);
            return;
        }
        // Only the first data segment opens a session, so stragglers of a closed one do not.
        if datagram[4] != PUSH || ::kcp::get_sn(datagram) != 0 {
            return;
        }
        let Some(generation) = self.generation() else {
            return;
        };
        let Ok(permit) = Arc::clone(&self.state.kcp_slots).try_acquire_owned() else {
            return;
        };
        let (sender, datagrams) = mpsc::channel(self.settings.datagram_queue_size);
        let _ = sender.try_send(data);
        sessions.insert(key, sender);
        drop(sessions);

        let limits = self.state.session_limits(self.settings.connection);
        let (transport, driver) = kcp_session(
            Arc::clone(&self.socket),
            peer,
            key.1,
            datagrams,
            limits.max_packet_size,
            self.settings,
        );
        let route = Route {
            sessions: Arc::clone(&self.sessions),
            key,
        };
        let state = Arc::clone(&self.state);
        tokio::spawn(async move {
            let _held = (permit, route);
            tokio::join!(
                driver.run(),
                run_peer(transport, limits, &state.rooms, generation)
            );
        });
    }

    /// The shutdown signal for a new session, or `None` while the Relay is stopped.
    fn generation(&self) -> Option<tokio::sync::watch::Receiver<()>> {
        let lifecycle = self
            .state
            .lifecycle
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        (!lifecycle.shutting_down && self.state.rooms.is_running())
            .then(|| self.state.sessions.subscribe())
    }
}

fn lock(sessions: &Sessions) -> std::sync::MutexGuard<'_, HashMap<Key, mpsc::Sender<Bytes>>> {
    sessions.lock().unwrap_or_else(|error| error.into_inner())
}
