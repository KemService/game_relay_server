use std::{sync::Arc, time::Duration};

use bytes::Bytes;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::config::AdminConfig;
use crate::protocol::{Action, CloseReason};
use crate::room::{Admission, PeerId, RoomControl, RoomError, RoomHandle, RoomManager, RoomStage};

use super::{direct, guest, manager, wire_join, wire_request, wire_response};

#[tokio::test(start_paused = true)]
async fn reconnect_snapshot_tracks_master_migration_and_match_start() {
    let rooms = manager();
    let room = rooms
        .allocate(AdminConfig::default(), direct("1-ABCD"))
        .expect("reserve room");
    let (master, master_session, master_token, _master_events) = wire_join(
        &room,
        Admission::DirectMaster {
            join_token: "test-master-1-ABCD".into(),
        },
        Action::JoinDirectMaster,
    )
    .await;
    let (next, next_session, _, _next_events) =
        wire_join(&room, guest("1-ABCD"), Action::JoinDirectGuest).await;
    let (returning, returning_session, token, _returning_events) =
        wire_join(&room, guest("1-ABCD"), Action::JoinDirectGuest).await;
    room.disconnect(master, master_session, false).await;
    tokio::time::advance(Duration::from_secs(1)).await;
    room.disconnect(returning, returning_session, false).await;
    tokio::time::advance(Duration::from_secs(2)).await;
    assert!(room.snapshot().await.is_ok());
    assert!(rooms.by_reconnect_token(&master_token).is_none());
    room.control(next, Arc::clone(&next_session), RoomControl::RotateInvite)
        .await
        .expect("migrated Master rotates invite");
    room.control(next, Arc::clone(&next_session), RoomControl::Lock(true))
        .await
        .expect("lock lobby");
    let started = room
        .control(next, next_session, RoomControl::Start)
        .await
        .expect("start with reserved member")
        .expect("start data");
    rooms.set_draining(true);
    let (outbound, mut received) = mpsc::channel(8);
    let session = Arc::new(());
    assert_eq!(
        room.reconnect(
            returning,
            token.clone(),
            outbound,
            wire_request(Action::Reconnect, Arc::clone(&session))
        )
        .await,
        Ok(returning)
    );
    let snapshot = wire_response(received.try_recv().expect("snapshot before events"));
    assert_eq!(snapshot["master_peer_id"], next.get());
    assert_eq!(snapshot["peer_id"], returning.get());
    assert_eq!(snapshot["stage"], "in_match");
    assert_eq!(snapshot["locked"], true);
    assert_eq!(snapshot["started_at"], started["started_at"]);
    assert!(snapshot["start_deadline_at"].is_null());
    assert!(snapshot.get("invite_code").is_none());
    assert!(rooms.by_reconnect_token(&token).is_none());
    let renewed = snapshot["reconnect_token"].as_str().expect("renewed token");
    room.disconnect(returning, session, true).await;
    assert!(rooms.by_reconnect_token(renewed).is_some());
}

/// A started Direct match: the Master and one guest.
async fn started_match(
    rooms: &RoomManager,
) -> (
    RoomHandle,
    (PeerId, Arc<()>, String, mpsc::Receiver<Bytes>),
    (PeerId, Arc<()>, String, mpsc::Receiver<Bytes>),
) {
    let room = rooms
        .allocate(AdminConfig::default(), direct("1-ABCD"))
        .expect("reserve room");
    let master = wire_join(
        &room,
        Admission::DirectMaster {
            join_token: "test-master-1-ABCD".into(),
        },
        Action::JoinDirectMaster,
    )
    .await;
    let other = wire_join(&room, guest("1-ABCD"), Action::JoinDirectGuest).await;
    room.control(master.0, Arc::clone(&master.1), RoomControl::Start)
        .await
        .expect("start match");
    (room, master, other)
}

async fn rejoin(
    room: &RoomHandle,
    peer: PeerId,
    token: String,
) -> Result<(Arc<()>, Value, mpsc::Receiver<Bytes>), RoomError> {
    let (outbound, mut received) = mpsc::channel(16);
    let session = Arc::new(());
    let request = wire_request(Action::Reconnect, Arc::clone(&session));
    room.reconnect(peer, token, outbound, request).await?;
    let snapshot = wire_response(received.try_recv().expect("rejoin snapshot"));
    Ok((session, snapshot, received))
}

#[tokio::test(start_paused = true)]
async fn player_who_quits_a_match_can_rejoin_until_kicked() {
    let rooms = manager();
    let (
        room,
        (master, master_session, master_token, _),
        (other, other_session, token, mut events),
    ) = started_match(&rooms).await;

    // The Master quits on purpose: the role moves at once, the seat stays.
    room.disconnect(master, master_session, true).await;
    while events.try_recv().is_ok_and(|packet| packet[0] != 0x11) {}
    tokio::time::advance(Duration::from_secs(3600)).await;
    let (session, snapshot, _events) = rejoin(&room, master, master_token)
        .await
        .expect("rejoin after quitting");
    assert_eq!(snapshot["peer_id"], master.get());
    assert_eq!(snapshot["master_peer_id"], other.get());

    // A drop that outlasts the grace period keeps the seat too.
    let token_after_drop = snapshot["reconnect_token"]
        .as_str()
        .expect("renewed token")
        .to_owned();
    room.disconnect(master, session, false).await;
    tokio::time::advance(Duration::from_secs(60)).await;
    let (session, snapshot, _events) = rejoin(&room, master, token_after_drop)
        .await
        .expect("rejoin after the grace period");
    assert_eq!(snapshot["players"].as_array().expect("players").len(), 2);

    // The Master can still remove an absent player for good.
    let master_token = snapshot["reconnect_token"]
        .as_str()
        .expect("renewed token")
        .to_owned();
    room.disconnect(master, session, true).await;
    room.control(
        other,
        other_session,
        RoomControl::Kick {
            target: master,
            reason: String::new(),
        },
    )
    .await
    .expect("kick absent player");
    assert!(rooms.by_reconnect_token(&token).is_some());
    assert!(rooms.by_reconnect_token(&master_token).is_none());
}

#[tokio::test(start_paused = true)]
async fn match_is_cancelled_once_everyone_has_quit() {
    let rooms = manager();
    let (
        room,
        (master, master_session, master_token, _master_events),
        (other, other_session, token, _events),
    ) = started_match(&rooms).await;
    room.disconnect(master, master_session, true).await;
    room.disconnect(other, other_session, true).await;
    let snapshot_after = room.snapshot().await.expect("closed snapshot");
    assert_eq!(snapshot_after.stage, RoomStage::Closed);
    assert!(rooms.by_reconnect_token(&master_token).is_none());
    assert!(rooms.by_reconnect_token(&token).is_none());
    assert_eq!(rooms.reserved_rooms(), 0);
}

#[tokio::test(start_paused = true)]
async fn dropped_players_have_the_grace_period_before_the_match_is_cancelled() {
    let rooms = manager();
    let (
        room,
        (master, master_session, master_token, _master_events),
        (other, other_session, _, _events),
    ) = started_match(&rooms).await;
    room.disconnect(master, master_session, false).await;
    room.disconnect(other, other_session, false).await;
    tokio::time::advance(Duration::from_secs(2)).await;
    let (session, snapshot, _events) = rejoin(&room, master, master_token)
        .await
        .expect("rejoin within grace");
    room.disconnect(master, session, false).await;
    tokio::time::advance(Duration::from_secs(4)).await;
    let snapshot_after = room.snapshot().await.expect("closed snapshot");
    assert_eq!(snapshot_after.stage, RoomStage::Closed);
    let token = snapshot["reconnect_token"].as_str().expect("renewed token");
    assert!(rooms.by_reconnect_token(token).is_none());
}

#[tokio::test(start_paused = true)]
async fn reserved_member_keeps_capacity_until_kicked() {
    let rooms = manager();
    let room = rooms
        .allocate(
            AdminConfig {
                room_max_players: 2,
                ..AdminConfig::default()
            },
            direct("1-ABCD"),
        )
        .expect("reserve room");
    let (master, master_session, _, _master_events) = wire_join(
        &room,
        Admission::DirectMaster {
            join_token: "test-master-1-ABCD".into(),
        },
        Action::JoinDirectMaster,
    )
    .await;
    let (old_guest, session, token, _guest_events) =
        wire_join(&room, guest("1-ABCD"), Action::JoinDirectGuest).await;
    room.disconnect(old_guest, session, false).await;
    assert_eq!(rooms.counts().player_count, 1);
    let (outbound, _received) = mpsc::channel(8);
    assert_eq!(
        room.join(guest("1-ABCD"), outbound).await,
        Err(RoomError::RoomFull)
    );
    room.control(
        master,
        master_session,
        RoomControl::Kick {
            target: old_guest,
            reason: String::new(),
        },
    )
    .await
    .expect("kick reserved guest");
    assert!(rooms.by_reconnect_token(&token).is_none());
    let (new_guest, _, _, _events) =
        wire_join(&room, guest("1-ABCD"), Action::JoinDirectGuest).await;
    assert_ne!(old_guest, new_guest);
}

#[tokio::test]
async fn full_room_inbox_reports_busy_without_hiding_the_room() {
    let rooms = RoomManager {
        inbox_size: 1,
        ..manager()
    };
    let room = rooms
        .allocate(AdminConfig::default(), direct("1-ABCD"))
        .expect("reserve room");
    let mut queued = std::pin::pin!(room.snapshot());
    assert!(futures_util::poll!(&mut queued).is_pending());
    assert_eq!(
        room.close(CloseReason::ServerShutdown).await,
        Err(RoomError::Busy)
    );
    assert_eq!(rooms.reserved_rooms(), 1);
    assert_eq!(
        queued.await.expect("queued snapshot").stage,
        RoomStage::WaitingForFirstJoin
    );
    room.close(CloseReason::ServerShutdown)
        .await
        .expect("retry close");
    assert_eq!(rooms.reserved_rooms(), 0);
}

#[tokio::test]
async fn slow_chat_recipient_does_not_block_other_peers() {
    let rooms = manager();
    let room = rooms
        .allocate(AdminConfig::default(), direct("1-ABCD"))
        .expect("room");
    let (master, session, _, mut events) = wire_join(
        &room,
        Admission::DirectMaster {
            join_token: "test-master-1-ABCD".into(),
        },
        Action::JoinDirectMaster,
    )
    .await;
    let (quick, _, _, mut quick_events) =
        wire_join(&room, guest("1-ABCD"), Action::JoinDirectGuest).await;
    let (outbound, mut slow_events) = mpsc::channel(1);
    let slow = room
        .join_client(
            guest("1-ABCD"),
            outbound,
            wire_request(Action::JoinDirectGuest, Arc::new(())),
        )
        .await
        .expect("slow peer joins");
    assert_eq!(events.try_recv().expect("quick peer joins")[0], 0x10);
    assert_eq!(events.try_recv().expect("slow peer joins")[0], 0x10);
    assert_eq!(quick_events.try_recv().expect("slow peer joins")[0], 0x10);

    room.control(
        master,
        session,
        RoomControl::Chat {
            target: None,
            message: "hello".into(),
        },
    )
    .await
    .expect("broadcast succeeds with full recipient queue");
    assert_eq!(rooms.counts().player_count, 2);
    assert_eq!(
        room.snapshot().await.expect("room stays responsive").peers,
        [master, quick]
    );
    let chat = quick_events.try_recv().expect("quick peer receives chat");
    assert_eq!(chat[0], 0x27);
    let event: Value = serde_json::from_slice(&chat[3..]).expect("chat event");
    assert_eq!(event["data"]["sender_peer_id"], master.get());
    let left = quick_events.try_recv().expect("quick peer sees disconnect");
    let event: Value = serde_json::from_slice(&left[3..]).expect("leave event");
    assert_eq!(event["data"]["peer_id"], slow.get());
    assert_eq!(
        slow_events.try_recv().expect("original join snapshot")[0],
        0x06
    );
    assert!(matches!(
        slow_events.try_recv(),
        Err(mpsc::error::TryRecvError::Disconnected)
    ));
}
