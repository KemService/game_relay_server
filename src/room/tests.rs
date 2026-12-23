use super::*;
use serde_json::Value;
use tokio::sync::Barrier;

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
    assert!(rooms.by_reconnect_token(renewed).is_none());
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

#[tokio::test(start_paused = true)]
async fn accept_replay_keeps_original_ttl_and_drain_only_blocks_new_matches() {
    let rooms = manager();
    let admin = AdminConfig {
        max_rooms: 1,
        matchmaking_join_token_ttl_sec: 3,
        matchmaking_match_start_timeout_sec: 10,
        ..AdminConfig::default()
    };
    let roster = |suffix| {
        vec![
            MatchMember {
                player_id: Some("first".into()),
                team: 0,
                preferred: true,
                token: format!("first-{suffix}"),
            },
            MatchMember {
                player_id: Some("second".into()),
                team: 1,
                preferred: false,
                token: format!("second-{suffix}"),
            },
            MatchMember {
                player_id: None,
                team: 0,
                preferred: false,
                token: format!("bot-{suffix}"),
            },
        ]
    };
    let response = |ttl| AcceptedMatch {
        client_host: "relay.example".into(),
        client_port: 7778,
        token_ttl_seconds: ttl,
    };
    rooms
        .accept_match(admin, "match-1".into(), roster(1), response(3))
        .expect("accept first match");
    let room = rooms.by_match_id("match-1").expect("lookup match");
    assert_eq!(rooms.counts(), RoomCounts::default());
    let (first_room, first) = rooms.by_match_token("first-1").expect("first token");
    assert_eq!(first_room.id(), room.id());
    assert!(rooms.by_match_token("bot-1").is_none());
    let (outbound, _receiver) = mpsc::channel(1);
    rooms.set_draining(true);
    room.join(player(&first), outbound)
        .await
        .expect("join while draining");
    assert_eq!(
        rooms.counts(),
        RoomCounts {
            active_matches: 1,
            player_count: 1,
            bot_count: 1
        }
    );
    assert!(rooms.by_match_token("first-1").is_none());
    tokio::time::advance(Duration::from_secs(2)).await;
    let replay = rooms
        .accept_match(admin, "match-1".into(), roster(2), response(99))
        .expect("replay while draining");
    assert_eq!(replay.token_ttl_seconds, 3);
    assert!(rooms.by_match_token("second-2").is_none());
    assert!(matches!(
        rooms.accept_match(admin, "match-2".into(), roster(2), response(3)),
        Err(RoomError::Draining)
    ));
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(
        room.snapshot().await.expect("closed snapshot").stage,
        RoomStage::Closed
    );
    assert!(rooms.by_match_token("second-1").is_none());
    assert_eq!(rooms.counts(), RoomCounts::default());
    assert_eq!(rooms.reserved_rooms(), 0);
    assert_eq!(
        rooms
            .accept_match(admin, "match-1".into(), roster(2), response(99))
            .expect("replay closed room")
            .token_ttl_seconds,
        3
    );
    rooms.set_draining(false);
    assert!(
        rooms
            .accept_match(admin, "match-2".into(), roster(2), response(3))
            .is_ok()
    );
}

fn manager() -> RoomManager {
    RoomManager {
        registry: Arc::default(),
        inbox_size: 8,
        empty_timeout: Duration::from_secs(3),
        master_timeout: Duration::from_secs(2),
        reconnect_grace: Duration::from_secs(3),
        pre_master_capacity: 128,
        max_packet_size: 4096,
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_flows_compete_for_the_same_reserved_slot() {
    let rooms = manager();
    let admin = AdminConfig {
        max_rooms: 1,
        ..AdminConfig::default()
    };
    let barrier = Arc::new(Barrier::new(2));
    let spawn = |allocation| {
        let rooms = rooms.clone();
        let barrier = Arc::clone(&barrier);
        tokio::spawn(async move {
            barrier.wait().await;
            rooms.allocate(admin, allocation)
        })
    };
    let direct_task = spawn(direct("1-ABCD"));
    let matchmaking_task = spawn(matchmaking("match-1"));
    let first = direct_task.await.expect("direct task");
    let second = matchmaking_task.await.expect("matchmaking task");
    let winner = match (first, second) {
        (Ok(room), Err(RoomError::ServerFull)) | (Err(RoomError::ServerFull), Ok(room)) => room,
        _ => panic!("only one reservation may succeed"),
    };
    assert_eq!(rooms.reserved_rooms(), 1);
    assert_eq!(
        rooms.by_room_id(winner.id()).map(|room| room.id()),
        Some(winner.id())
    );
    let (first, second) = tokio::join!(
        winner.close(CloseReason::ServerShutdown),
        winner.close(CloseReason::ServerShutdown)
    );
    assert_eq!(first, Ok(()));
    assert_eq!(second, Ok(()));
    assert_eq!(rooms.reserved_rooms(), 0);
    assert!(rooms.by_room_id(winner.id()).is_none());
    assert!(rooms.by_invite_code("1-ABCD").is_none());
    assert!(rooms.by_match_id("match-1").is_none());
    let next = rooms
        .allocate(admin, matchmaking("match-1"))
        .expect("slot released");
    assert_ne!(next.id(), winner.id());
}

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
    assert!(rooms.by_invite_code("1-ABCD").is_none());
    assert!(rooms.by_room_id(room.id()).is_some());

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
    assert!(rooms.by_invite_code("1-ABCD").is_none());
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
async fn disabling_direct_creation_preserves_existing_admissions_and_matchmaking() {
    let rooms = manager();
    let admin = AdminConfig::default();
    let old = rooms
        .allocate(admin, direct("1-ABCD"))
        .expect("reserve existing room");
    let disabled = AdminConfig {
        direct_rooms_enabled: false,
        ..admin
    };
    assert!(matches!(
        rooms.create_direct(disabled, 0),
        Err(RoomError::DirectRoomsDisabled)
    ));
    assert!(rooms.allocate(disabled, matchmaking("match-1")).is_ok());
    let (outbound, _received) = mpsc::channel(1);
    assert!(
        old.join(
            Admission::DirectMaster {
                join_token: "test-master-1-ABCD".into()
            },
            outbound
        )
        .await
        .is_ok()
    );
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
