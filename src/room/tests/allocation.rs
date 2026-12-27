use std::{sync::Arc, time::Duration};

use tokio::sync::{Barrier, mpsc};

use crate::config::AdminConfig;
use crate::protocol::CloseReason;
use crate::room::{AcceptedMatch, Admission, MatchMember, RoomCounts, RoomError, RoomStage};

use super::{RoomManager, direct, manager, matchmaking, player};

#[tokio::test(start_paused = true)]
async fn accept_replay_keeps_original_ttl_and_drain_only_blocks_new_matches() {
    let rooms = RoomManager {
        max_players: Arc::new(std::sync::atomic::AtomicUsize::new(3)),
        max_bots: Arc::new(std::sync::atomic::AtomicUsize::new(1)),
        ..manager()
    };
    let admin = AdminConfig {
        max_rooms: 2,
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
                data_token: None,
            },
            MatchMember {
                player_id: Some("second".into()),
                team: 1,
                preferred: false,
                token: format!("second-{suffix}"),
                data_token: None,
            },
            MatchMember {
                player_id: None,
                team: 0,
                preferred: false,
                token: format!("bot-{suffix}"),
                data_token: None,
            },
        ]
    };
    let response = |ttl| AcceptedMatch {
        client_host: "relay.example".into(),
        client_port: 7778,
        token_ttl_seconds: ttl,
    };
    rooms
        .accept_match(admin, "match-1".into(), roster(1), None, response(3))
        .expect("accept first match");
    let room = rooms.by_match_id("match-1").expect("lookup match");
    assert_eq!(rooms.counts(), RoomCounts::default());
    let mut second = roster(2);
    second.remove(1);
    assert!(matches!(
        rooms.accept_match(admin, "match-2".into(), second, None, response(3)),
        Err(RoomError::ServerFull)
    ));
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
        .accept_match(admin, "match-1".into(), roster(2), None, response(99))
        .expect("replay while draining");
    assert_eq!(replay.token_ttl_seconds, 3);
    assert!(rooms.by_match_token("second-2").is_none());
    assert!(matches!(
        rooms.accept_match(admin, "match-2".into(), roster(2), None, response(3)),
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
            .accept_match(admin, "match-1".into(), roster(2), None, response(99))
            .expect("replay closed room")
            .token_ttl_seconds,
        3
    );
    rooms.set_draining(false);
    assert!(
        rooms
            .accept_match(admin, "match-2".into(), roster(2), None, response(3))
            .is_ok()
    );
}

#[tokio::test]
async fn accept_over_room_limit_is_full_and_reserves_nothing() {
    let rooms = manager();
    let admin = AdminConfig {
        room_max_players: 1,
        ..AdminConfig::default()
    };
    let roster = ["first", "second"]
        .into_iter()
        .map(|id| MatchMember {
            player_id: Some(id.into()),
            team: 0,
            preferred: false,
            token: format!("token-{id}"),
            data_token: None,
        })
        .collect();
    let response = AcceptedMatch {
        client_host: "relay.example".into(),
        client_port: 7778,
        token_ttl_seconds: 60,
    };
    assert!(matches!(
        rooms.accept_match(admin, "match-1".into(), roster, None, response),
        Err(RoomError::ServerFull)
    ));
    assert_eq!(rooms.reserved_rooms(), 0);
    assert!(rooms.by_match_token("token-first").is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_flows_compete_for_the_same_reserved_player_slots() {
    let rooms = RoomManager {
        max_players: Arc::new(std::sync::atomic::AtomicUsize::new(2)),
        ..manager()
    };
    let admin = AdminConfig {
        room_max_players: 2,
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
