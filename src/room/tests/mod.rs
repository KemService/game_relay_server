mod allocation;
mod lifecycle;
mod session;

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize},
    },
    time::Duration,
};

use bytes::Bytes;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::protocol::Action;
use crate::room::{Admission, Allocation, JoinRequest, PeerId, RoomHandle};

use super::RoomManager;

fn manager() -> RoomManager {
    RoomManager {
        registry: Arc::default(),
        max_players: Arc::new(AtomicUsize::new(500)),
        max_bots: Arc::new(AtomicUsize::new(500)),
        inbox_size: 8,
        empty_timeout_sec: Arc::new(AtomicU64::new(3)),
        master_timeout: Duration::from_secs(2),
        reconnect_grace: Duration::from_secs(3),
        pre_master_capacity: 128,
        max_packet_size: 4096,
        hub: Arc::new(
            crate::user_data::UserDataHub::new(None, crate::logging::Level::Error).unwrap(),
        ),
    }
}

fn direct(code: &str) -> Allocation {
    Allocation::Direct {
        invite_code: code.into(),
        join_token: format!("test-master-{code}"),
        max_players: 0,
    }
}

fn matchmaking(id: &str) -> Allocation {
    Allocation::Matchmaking {
        match_id: id.into(),
        players: vec!["first".into(), "second".into()],
    }
}

fn guest(code: &str) -> Admission {
    Admission::DirectGuest {
        invite_code: code.into(),
    }
}

fn player(id: &str) -> Admission {
    Admission::Matchmaking {
        player_id: id.into(),
    }
}

fn wire_request(action: Action, session: Arc<()>) -> JoinRequest {
    JoinRequest {
        action,
        session,
        request_id: std::num::NonZeroU32::MIN,
    }
}

fn wire_response(packet: Bytes) -> Value {
    assert_eq!(packet[0], 0x06);
    serde_json::from_slice::<Value>(&packet[3..]).expect("decode reply")["data"].clone()
}

async fn wire_join(
    room: &RoomHandle,
    admission: Admission,
    action: Action,
) -> (PeerId, Arc<()>, String, mpsc::Receiver<Bytes>) {
    let (outbound, mut received) = mpsc::channel(16);
    let session = Arc::new(());
    let peer = room
        .join_client(
            admission,
            outbound,
            wire_request(action, Arc::clone(&session)),
        )
        .await
        .expect("wire admission");
    let snapshot = wire_response(received.try_recv().expect("join snapshot"));
    let token = snapshot["reconnect_token"]
        .as_str()
        .expect("reconnect token")
        .to_owned();
    (peer, session, token, received)
}
