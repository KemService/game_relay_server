//! Accept loop for raw TCP game clients.

use std::{sync::Arc, time::Duration};

use tokio::{
    net::{TcpListener, TcpStream},
    time::sleep,
};

use crate::transport::{TcpTransport, run_peer};

use super::{PublicState, listeners::Kind};

/// Serves TCP peers in the same rooms as WebSocket peers, until aborted.
pub(super) async fn serve(state: Arc<PublicState>, listener: TcpListener) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => admit(&state, stream),
            // Usually descriptor exhaustion; back off instead of spinning.
            Err(_) => sleep(Duration::from_millis(100)).await,
        }
    }
}

/// Starts a session, or drops the socket when the Relay cannot take it.
fn admit(state: &Arc<PublicState>, stream: TcpStream) {
    if !state.accepting(Kind::Tcp) {
        return;
    }
    let running = state.running();
    let settings = running.tcp;
    let generation = {
        let lifecycle = state
            .lifecycle
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if lifecycle.shutting_down || !state.rooms.is_running() {
            return;
        }
        state.sessions.subscribe()
    };
    let Ok(permit) = Arc::clone(running.slots(Kind::Tcp)).try_acquire_owned() else {
        return;
    };
    let limits = state.session_limits(settings.connection);
    let state = Arc::clone(state);
    tokio::spawn(async move {
        let _permit = permit;
        let transport = TcpTransport {
            stream,
            max_packet_size: limits.max_packet_size,
            nodelay: settings.nodelay,
        };
        run_peer(transport, limits, &state.rooms, generation).await;
    });
}
