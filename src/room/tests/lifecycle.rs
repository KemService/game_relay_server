use std::time::Duration;

use bytes::Bytes;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::config::AdminConfig;
use crate::protocol::CloseReason;
use crate::room::{Admission, RoomError, RoomStage};

use super::{direct, guest, manager, matchmaking, player};

#[tokio::test(start_paused = true)]
async fn direct_room_serializes_guest_admission_and_start() {
    let rooms = manager();
    let room = rooms
        .allocate(AdminConfig::default(), direct("1-ABCD"))
        .expect("reserve room");
    assert_eq!(
        room.snapshot().await.expect("snapshot").stage,
        RoomStage::WaitingForFirstJoin
    );
    let (master_out, mut master_in) = mpsc::channel(1);
    assert_eq!(
        room.join(guest("1-ABCD"), master_out.clone()).await,
        Err(RoomError::RoomNotReady)
    );
    let master = room
        .join(
            Admission::DirectMaster {
                join_token: "test-master-1-ABCD".into(),
            },
            master_out.clone(),
        )
        .await
        .expect("join Master");
    assert_eq!(master.get(), 1);
    assert_eq!(
        room.join(
            Admission::DirectMaster {
                join_token: "test-master-1-ABCD".into()
            },
            master_out.clone()
        )
        .await,
        Err(RoomError::InvalidAdmission)
    );
    let (guest_out, _guest_in) = mpsc::channel(1);
    let (before, start, after) = tokio::join!(
        room.join(guest("1-ABCD"), guest_out.clone()),
        room.start(master),
        room.join(guest("1-ABCD"), guest_out)
    );
    let guest = before.expect("guest queued before start");
    let started = start.expect("Master can start");
    assert_eq!(after, Err(RoomError::MatchAlreadyStarted));
    assert_eq!(room.start(master).await, Ok(started));
    let snapshot = room.snapshot().await.expect("snapshot");
    assert_eq!(snapshot.stage, RoomStage::InMatch);
    assert_eq!(snapshot.peers, [master, guest]);
    assert!(matches!(
        rooms.guest_room("1-ABCD"),
        Err(RoomError::MatchAlreadyStarted)
    ));
    assert_eq!(rooms.reserved_rooms(), 1);

    // A full peer queue must not delay closure or slot release.
    master_out
        .try_send(Bytes::from_static(b"queued"))
        .expect("fill outbound");
    room.close(CloseReason::MasterClosed).await.expect("close");
    assert_eq!(
        master_in.try_recv().expect("existing packet").as_ref(),
        b"queued"
    );
    assert_eq!(rooms.reserved_rooms(), 0);
}

#[tokio::test(start_paused = true)]
async fn matchmaking_starts_only_with_the_complete_roster_and_uses_match_time() {
    let rooms = manager();
    let admin = AdminConfig {
        room_max_duration_sec: 4,
        ..AdminConfig::default()
    };
    let room = rooms
        .allocate(admin, matchmaking("match-1"))
        .expect("reserve room");
    assert_eq!(
        rooms.by_match_id("match-1").map(|room| room.id()),
        Some(room.id())
    );
    assert!(matches!(
        rooms.allocate(admin, matchmaking("match-1")),
        Err(RoomError::AlreadyAllocated)
    ));
    let (outbound, mut received) = mpsc::channel(1);
    let first = room
        .join(player("first"), outbound.clone())
        .await
        .expect("first join");
    assert_eq!(
        room.join(player("first"), outbound.clone()).await,
        Err(RoomError::InvalidAdmission)
    );
    assert_eq!(room.start(first).await, Err(RoomError::ModeNotAllowed));
    assert_eq!(
        room.snapshot().await.expect("snapshot").stage,
        RoomStage::Lobby
    );
    tokio::time::advance(Duration::from_secs(10)).await;
    let (other, _other_in) = mpsc::channel(1);
    room.join(player("second"), other)
        .await
        .expect("complete roster");
    assert_eq!(
        room.snapshot().await.expect("snapshot").stage,
        RoomStage::InMatch
    );
    tokio::time::advance(Duration::from_secs(3)).await;
    assert_eq!(
        room.snapshot().await.expect("snapshot").stage,
        RoomStage::InMatch
    );
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(
        room.snapshot().await.expect("closed snapshot").stage,
        RoomStage::Closed
    );
    assert!(rooms.by_match_id("match-1").is_none());
    let packet = received.try_recv().expect("close event");
    assert_eq!(&packet[..3], &[0x15, 0, 0]);
    let data: Value = serde_json::from_slice(&packet[3..]).expect("event JSON");
    assert_eq!(data["data"]["reason"], "max_duration");
}

#[tokio::test(start_paused = true)]
async fn timers_remove_reservations_and_expired_admissions() {
    let rooms = manager();
    let admin = AdminConfig {
        direct_master_join_timeout_sec: 2,
        direct_match_start_timeout_sec: 4,
        matchmaking_join_token_ttl_sec: 5,
        matchmaking_match_start_timeout_sec: 20,
        room_max_duration_sec: 0,
        ..AdminConfig::default()
    };
    let abandoned = rooms
        .allocate(admin, direct("1-ABCD"))
        .expect("reserve abandoned room");
    let lobby = rooms
        .allocate(admin, direct("2-ABCD"))
        .expect("reserve lobby");
    let incomplete = rooms
        .allocate(admin, matchmaking("match-1"))
        .expect("reserve match");
    let (outbound, mut lobby_in) = mpsc::channel(1);
    lobby
        .join(
            Admission::DirectMaster {
                join_token: "test-master-2-ABCD".into(),
            },
            outbound,
        )
        .await
        .expect("join Master");
    let (outbound, mut match_in) = mpsc::channel(1);
    incomplete
        .join(player("first"), outbound)
        .await
        .expect("partial roster");

    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(
        abandoned.snapshot().await.expect("closed snapshot").stage,
        RoomStage::Closed
    );
    assert!(matches!(
        rooms.guest_room("1-ABCD"),
        Err(RoomError::NotFound)
    ));
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(
        lobby.snapshot().await.expect("closed snapshot").stage,
        RoomStage::Closed
    );
    let packet = lobby_in.try_recv().expect("lobby close event");
    assert_eq!(
        serde_json::from_slice::<Value>(&packet[3..]).expect("event JSON")["data"]["reason"],
        "start_timeout"
    );
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(
        incomplete.snapshot().await.expect("closed snapshot").stage,
        RoomStage::Closed
    );
    let packet = match_in.try_recv().expect("match close event");
    assert_eq!(
        serde_json::from_slice::<Value>(&packet[3..]).expect("event JSON")["data"]["reason"],
        "join_timeout"
    );
    assert_eq!(rooms.reserved_rooms(), 0);
}

#[tokio::test(start_paused = true)]
async fn unlimited_match_closes_only_after_empty_timeout() {
    let rooms = manager();
    let admin = AdminConfig {
        room_max_duration_sec: 0,
        ..AdminConfig::default()
    };
    let room = rooms
        .allocate(admin, direct("1-ABCD"))
        .expect("reserve room");
    let (outbound, _received) = mpsc::channel(1);
    let peer = room
        .join(
            Admission::DirectMaster {
                join_token: "test-master-1-ABCD".into(),
            },
            outbound,
        )
        .await
        .expect("join");
    room.start(peer).await.expect("start alone");
    tokio::time::advance(Duration::from_secs(10_000)).await;
    assert_eq!(
        room.snapshot().await.expect("snapshot").stage,
        RoomStage::InMatch
    );
    room.leave(peer).await.expect("leave");
    tokio::time::advance(Duration::from_secs(2)).await;
    room.leave(peer).await.expect("repeat leave");
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(
        room.snapshot().await.expect("closed snapshot").stage,
        RoomStage::Closed
    );
    assert_eq!(rooms.reserved_rooms(), 0);
}
