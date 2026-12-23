use super::*;
use serde_json::Value;
use tokio::sync::Barrier;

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
