use std::sync::Arc;

use game_relay_server::config::{
    AdminConfig, ConfigStore, MatchmakingSettings, StoreError, TransportSettings,
};
use tempfile::tempdir;

#[tokio::test]
async fn seeds_full_admin_config_when_database_is_empty() {
    let directory = tempdir().expect("create test state directory");
    let seed = AdminConfig {
        max_rooms: 12,
        max_players: 40,
        max_bots: 0,
        ..AdminConfig::default()
    };
    let store = ConfigStore::open(directory.path(), seed, MatchmakingSettings::default())
        .await
        .expect("open empty store");
    assert_eq!(store.admin(), seed);
    drop(store);

    let connection = rusqlite::Connection::open(directory.path().join("relay.sqlite"))
        .expect("open seeded sqlite");
    let count: i64 = connection
        .query_row("SELECT COUNT(*) FROM admin_overrides", [], |row| row.get(0))
        .expect("count overrides");
    assert_eq!(count, 12);
}

#[tokio::test]
async fn restores_admin_overrides() {
    let directory = tempdir().expect("create test state directory");
    let seed = AdminConfig::default();
    let store = ConfigStore::open(directory.path(), seed, MatchmakingSettings::default())
        .await
        .expect("open empty store");
    assert_eq!(store.admin(), seed);

    let old_room = store.admin();
    store
        .patch_admin(br#"{"MAX_ROOMS": 20, "ROOM_MAX_DURATION_SEC": 0}"#)
        .await
        .expect("save initial Admin overrides");
    store
        .patch_admin(br#"{"DIRECT_ROOMS_ENABLED": false}"#)
        .await
        .expect("save a partial update");
    drop(store);

    let ignored_seed = AdminConfig {
        room_max_players: 32,
        max_rooms: 99,
        ..seed
    };
    let reopened = ConfigStore::open(
        directory.path(),
        ignored_seed,
        MatchmakingSettings::default(),
    )
    .await
    .expect("reopen state");
    assert_eq!(
        reopened.admin(),
        AdminConfig {
            direct_rooms_enabled: false,
            max_rooms: 20,
            room_max_duration_sec: 0,
            ..seed
        }
    );
    assert_eq!(old_room, seed);
}

#[tokio::test]
async fn partial_patch_keeps_fields_that_were_not_sent() {
    let directory = tempdir().expect("create test state directory");
    let store = ConfigStore::open(
        directory.path(),
        AdminConfig::default(),
        MatchmakingSettings::default(),
    )
    .await
    .expect("open store");
    let before = store.admin();
    let patched = store
        .patch_admin(br#"{"MAX_ROOMS": 50}"#)
        .await
        .expect("patch one field");
    assert_eq!(patched.max_rooms, 50);
    assert_eq!(patched.max_players, before.max_players);
    assert_eq!(patched.max_bots, before.max_bots);
    assert_eq!(patched.auth_timeout_sec, before.auth_timeout_sec);
    assert_eq!(
        patched.room_empty_timeout_sec,
        before.room_empty_timeout_sec
    );
    drop(store);

    let reopened = ConfigStore::open(
        directory.path(),
        AdminConfig::default(),
        MatchmakingSettings::default(),
    )
    .await
    .expect("reopen store");
    assert_eq!(reopened.admin().max_rooms, 50);
    assert_eq!(reopened.admin().max_players, before.max_players);
}

#[tokio::test]
async fn backfills_missing_admin_keys_without_overwriting_existing_values() {
    let directory = tempdir().expect("create test state directory");
    let store = ConfigStore::open(
        directory.path(),
        AdminConfig::default(),
        MatchmakingSettings::default(),
    )
    .await
    .expect("open store");
    store
        .patch_admin(br#"{"MAX_ROOMS": 20}"#)
        .await
        .expect("save legacy override");
    drop(store);

    let connection =
        rusqlite::Connection::open(directory.path().join("relay.sqlite")).expect("open sqlite");
    connection
        .execute("DELETE FROM admin_overrides WHERE key != 'MAX_ROOMS'", [])
        .expect("simulate a partial legacy database");
    drop(connection);

    let seed = AdminConfig {
        max_rooms: 99,
        max_players: 40,
        auth_timeout_sec: 7,
        ..AdminConfig::default()
    };
    let reopened = ConfigStore::open(directory.path(), seed, MatchmakingSettings::default())
        .await
        .expect("reopen and backfill");
    assert_eq!(reopened.admin().max_rooms, 20);
    assert_eq!(reopened.admin().max_players, 40);
    assert_eq!(reopened.admin().auth_timeout_sec, 7);
}

#[tokio::test]
async fn rejects_entire_patch_when_any_value_is_invalid() {
    let directory = tempdir().expect("create test state directory");
    let store = ConfigStore::open(
        directory.path(),
        AdminConfig::default(),
        MatchmakingSettings::default(),
    )
    .await
    .expect("open store");
    let initial = store
        .patch_admin(br#"{"MAX_ROOMS": 40}"#)
        .await
        .expect("save initial state");
    let invalid_patches: &[(&[u8], StoreError)] = &[
        (
            br#"{"MAX_ROOMS": 60, "ROOM_MAX_PLAYERS": 65536}"#,
            StoreError::InvalidAdminValue,
        ),
        (br#"{"MAX_ROOMS": -1}"#, StoreError::InvalidAdminValue),
        (br#"{"ROOM_MAX_PLAYERS": 0}"#, StoreError::InvalidAdminValue),
        (br#"{"MAX_PLAYERS": 0}"#, StoreError::InvalidAdminValue),
        (
            br#"{"DIRECT_MASTER_JOIN_TIMEOUT_SEC": 0}"#,
            StoreError::InvalidAdminValue,
        ),
        (br#"{"AUTH_TIMEOUT_SEC": 0}"#, StoreError::InvalidAdminValue),
        (
            br#"{"ROOM_MAX_DURATION_SEC": 18446744073709551615}"#,
            StoreError::InvalidAdminValue,
        ),
        (
            br#"{"MAX_ROOMS": 60, "GAME_SERVER_SECRET": "test-only"}"#,
            StoreError::UnknownAdminKey,
        ),
        (
            br#"{"MATCHMAKING_ENABLED": false}"#,
            StoreError::UnknownAdminKey,
        ),
        (
            br#"{"DIRECT_ROOMS_ENABLED": null}"#,
            StoreError::InvalidPatch,
        ),
        (
            br#"{"MAX_ROOMS": 0, "MAX_ROOMS": 10}"#,
            StoreError::InvalidPatch,
        ),
        (br#"[]"#, StoreError::InvalidPatch),
    ];
    for (patch, expected) in invalid_patches {
        assert_eq!(
            store.patch_admin(patch).await.as_ref().err(),
            Some(expected)
        );
        assert_eq!(store.admin(), initial);
    }
    drop(store);
    let reopened = ConfigStore::open(
        directory.path(),
        AdminConfig::default(),
        MatchmakingSettings::default(),
    )
    .await
    .expect("reopen store");
    assert_eq!(reopened.admin(), initial);
}

#[tokio::test]
async fn failed_sqlite_write_leaves_loaded_state_and_allows_retry() {
    let directory = tempdir().expect("create test state directory");
    let store = ConfigStore::open(
        directory.path(),
        AdminConfig::default(),
        MatchmakingSettings::default(),
    )
    .await
    .expect("open store");
    let initial = store
        .patch_admin(br#"{"MAX_ROOMS": 30}"#)
        .await
        .expect("save Admin overrides");

    let db = directory.path().join("relay.sqlite");
    let locker = rusqlite::Connection::open(&db).expect("open locker");
    locker
        .busy_timeout(std::time::Duration::from_millis(100))
        .expect("locker timeout");
    locker
        .execute_batch("BEGIN EXCLUSIVE;")
        .expect("hold exclusive sqlite lock");
    assert_eq!(
        store.patch_admin(br#"{"MAX_ROOMS": 60}"#).await,
        Err(StoreError::WriteFailed)
    );
    assert_eq!(store.admin(), initial);
    locker
        .execute_batch("ROLLBACK;")
        .expect("release sqlite lock");

    store
        .patch_admin(br#"{"ROOM_MAX_PLAYERS": 10}"#)
        .await
        .expect("retry a write");
    drop(store);
    let reopened = ConfigStore::open(
        directory.path(),
        AdminConfig::default(),
        MatchmakingSettings::default(),
    )
    .await
    .expect("reopen store");
    assert_eq!(reopened.admin().max_rooms, 30);
    assert_eq!(reopened.admin().room_max_players, 10);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_reads_and_writes_stay_consistent() {
    let directory = tempdir().expect("create test state directory");
    let store = Arc::new(
        ConfigStore::open(
            directory.path(),
            AdminConfig::default(),
            MatchmakingSettings::default(),
        )
        .await
        .expect("open store"),
    );
    store
        .bootstrap_root(Some("relayroot"), Some("root-pass-1"))
        .await
        .expect("bootstrap root");

    let mut tasks = Vec::new();
    for index in 0..8 {
        let store = Arc::clone(&store);
        tasks.push(tokio::spawn(async move {
            for _ in 0..20 {
                let _ = store.admin();
                let _ = store.session("A".repeat(43).as_str()).await;
                if index == 0 {
                    store
                        .patch_admin(br#"{"MAX_ROOMS": 21}"#)
                        .await
                        .expect("patch during concurrent reads");
                }
            }
        }));
    }
    let login_store = Arc::clone(&store);
    tasks.push(tokio::spawn(async move {
        login_store
            .login_account("relayroot", "root-pass-1")
            .await
            .expect("login during concurrent reads");
    }));
    for task in tasks {
        task.await.expect("join concurrent task");
    }
    assert_eq!(store.admin().max_rooms, 21);
}

#[tokio::test]
async fn concurrent_patches_keep_cache_aligned_with_sqlite() {
    let directory = tempdir().expect("create test state directory");
    let store = Arc::new(
        ConfigStore::open(
            directory.path(),
            AdminConfig::default(),
            MatchmakingSettings::default(),
        )
        .await
        .expect("open store"),
    );
    let patches: [&[u8]; 5] = [
        br#"{"MAX_ROOMS": 31}"#,
        br#"{"MAX_PLAYERS": 41}"#,
        br#"{"MAX_BOTS": 2}"#,
        br#"{"AUTH_TIMEOUT_SEC": 12}"#,
        br#"{"ROOM_EMPTY_TIMEOUT_SEC": 45}"#,
    ];
    let mut tasks = Vec::new();
    for index in 0..8 {
        let store = Arc::clone(&store);
        tasks.push(tokio::spawn(async move {
            for round in 0..25 {
                store
                    .patch_admin(patches[(index + round) % patches.len()])
                    .await
                    .expect("concurrent patch");
                let _ = store.admin();
            }
        }));
    }
    for task in tasks {
        task.await.expect("join concurrent patch");
    }
    let cached = store.admin();
    drop(store);

    let reopened = ConfigStore::open(
        directory.path(),
        AdminConfig::default(),
        MatchmakingSettings::default(),
    )
    .await
    .expect("reopen store");
    assert_eq!(cached, reopened.admin());
}

fn sample_matchmaking() -> MatchmakingSettings {
    MatchmakingSettings {
        auto_register: true,
        region: Some("ap-southeast".into()),
        control_url: Some("https://relay-control.example".into()),
        servers_register_url: Some(
            "https://matchmaking.example/api/internal/servers/register".into(),
        ),
        servers_online_url: Some("https://matchmaking.example/api/internal/servers/online".into()),
        servers_offline_url: Some(
            "https://matchmaking.example/api/internal/servers/offline".into(),
        ),
        servers_deregister_url: Some(
            "https://matchmaking.example/api/internal/servers/deregister".into(),
        ),
        servers_match_end_url: Some(
            "https://matchmaking.example/api/internal/servers/match-end".into(),
        ),
        registration_key: Some(format!("mm_reg_{}", "A".repeat(43))),
    }
}

#[tokio::test]
async fn seeds_matchmaking_settings_when_database_is_empty() {
    let directory = tempdir().expect("create test state directory");
    let seed = sample_matchmaking();
    let store = ConfigStore::open(directory.path(), AdminConfig::default(), seed.clone())
        .await
        .expect("open empty store");
    assert_eq!(store.matchmaking_settings(), seed);
    drop(store);

    let ignored = MatchmakingSettings {
        auto_register: false,
        region: Some("eu-west".into()),
        ..sample_matchmaking()
    };
    let reopened = ConfigStore::open(directory.path(), AdminConfig::default(), ignored)
        .await
        .expect("reopen store");
    assert_eq!(reopened.matchmaking_settings(), seed);
}

#[tokio::test]
async fn sqlite_matchmaking_settings_win_over_later_seed() {
    let directory = tempdir().expect("create test state directory");
    let store = ConfigStore::open(
        directory.path(),
        AdminConfig::default(),
        MatchmakingSettings {
            auto_register: false,
            ..MatchmakingSettings::default()
        },
    )
    .await
    .expect("open store");
    store
        .save_matchmaking_settings(sample_matchmaking())
        .await
        .expect("save settings");
    drop(store);

    let reopened = ConfigStore::open(
        directory.path(),
        AdminConfig::default(),
        MatchmakingSettings {
            auto_register: false,
            region: Some("changed".into()),
            ..sample_matchmaking()
        },
    )
    .await
    .expect("reopen store");
    assert_eq!(reopened.matchmaking_settings(), sample_matchmaking());
}

#[tokio::test]
async fn control_url_comes_from_the_latest_seed() {
    let directory = tempdir().expect("create test state directory");
    let store = ConfigStore::open(
        directory.path(),
        AdminConfig::default(),
        sample_matchmaking(),
    )
    .await
    .expect("open store");
    drop(store);

    let reopened = ConfigStore::open(
        directory.path(),
        AdminConfig::default(),
        MatchmakingSettings {
            control_url: Some("https://relay-control-next.example".into()),
            region: Some("changed".into()),
            ..sample_matchmaking()
        },
    )
    .await
    .expect("reopen store");
    let settings = reopened.matchmaking_settings();
    assert_eq!(
        settings.control_url.as_deref(),
        Some("https://relay-control-next.example")
    );
    assert_eq!(settings.region.as_deref(), Some("ap-southeast"));
}

#[tokio::test]
async fn transport_settings_start_empty_and_survive_a_reopen() {
    let directory = tempdir().expect("create test state directory");
    let open = || {
        ConfigStore::open(
            directory.path(),
            AdminConfig::default(),
            MatchmakingSettings::default(),
        )
    };
    let store = open().await.expect("open store");
    assert_eq!(store.transports(), None);
    let settings = TransportSettings {
        enable_kcp: true,
        kcp_window: 256,
        ..TransportSettings::default()
    };
    store
        .save_transports(settings.clone())
        .await
        .expect("save transports");
    drop(store);

    let reopened = open().await.expect("reopen store");
    assert_eq!(reopened.transports(), Some(settings));
}

#[test]
fn transport_settings_name_the_value_that_is_refused() {
    let validate = |settings: TransportSettings| settings.validate(65536, 7778, 9000);
    let defaults = TransportSettings::default;
    assert_eq!(validate(defaults()), Ok(()));
    let cases = [
        (
            TransportSettings {
                enable_web_socket: false,
                ..defaults()
            },
            "ENABLE_WEB_SOCKET",
        ),
        (
            TransportSettings {
                ws_port: 9000,
                ..defaults()
            },
            "WS_PORT",
        ),
        (
            TransportSettings {
                enable_tcp: true,
                tcp_port: 7780,
                ..defaults()
            },
            "TCP_PORT",
        ),
        (
            TransportSettings {
                ws_allowed_origins: "not an origin".into(),
                ..defaults()
            },
            "WS_ALLOWED_ORIGINS",
        ),
        (
            TransportSettings {
                enable_kcp: true,
                kcp_mtu: 500,
                ..defaults()
            },
            "MAX_PACKET_SIZE_BYTES",
        ),
    ];
    for (settings, name) in cases {
        assert_eq!(validate(settings), Err(name));
    }
}

#[tokio::test]
async fn keeps_match_reports_until_removed() {
    let directory = tempdir().expect("create test state directory");
    let store = ConfigStore::open(
        directory.path(),
        AdminConfig::default(),
        sample_matchmaking(),
    )
    .await
    .expect("open empty store");
    for id in ["first", "second", "first"] {
        store.add_match_report(id.into()).await.expect("add");
    }
    drop(store);
    let store = ConfigStore::open(
        directory.path(),
        AdminConfig::default(),
        sample_matchmaking(),
    )
    .await
    .expect("reopen");
    assert_eq!(
        store.match_reports().await.expect("list"),
        ["first", "second"]
    );
    store
        .remove_match_report("first".into())
        .await
        .expect("remove");
    assert_eq!(store.match_reports().await.expect("list"), ["second"]);
}

#[tokio::test]
async fn keeps_match_data_with_its_report_and_upgrades_older_databases() {
    let directory = tempdir().expect("create test state directory");
    let open = || async {
        ConfigStore::open(
            directory.path(),
            AdminConfig::default(),
            sample_matchmaking(),
        )
        .await
        .expect("open store")
    };
    let store = open().await;
    store.add_match_report("old".into()).await.expect("add");
    drop(store);
    let database =
        rusqlite::Connection::open(directory.path().join("relay.sqlite")).expect("open db");
    database
        .execute("ALTER TABLE match_reports DROP COLUMN user_data", [])
        .expect("drop column");
    drop(database);

    let store = open().await;
    assert_eq!(store.match_data("old".into()).await.expect("read"), None);
    // The data may be saved before or after the report itself.
    for id in ["old", "new"] {
        store
            .save_match_data(id.into(), format!("{{\"id\":\"{id}\"}}"))
            .await
            .expect("save");
    }
    store.add_match_report("new".into()).await.expect("add");
    drop(store);
    let store = open().await;
    assert_eq!(store.match_reports().await.expect("list"), ["old", "new"]);
    for id in ["old", "new"] {
        assert_eq!(
            store.match_data(id.into()).await.expect("read"),
            Some(format!("{{\"id\":\"{id}\"}}"))
        );
    }
}

#[tokio::test]
async fn takes_the_match_end_url_from_the_seed_for_an_older_database() {
    let directory = tempdir().expect("create test state directory");
    drop(
        ConfigStore::open(
            directory.path(),
            AdminConfig::default(),
            sample_matchmaking(),
        )
        .await
        .expect("open empty store"),
    );
    rusqlite::Connection::open(directory.path().join("relay.sqlite"))
        .expect("open database")
        .execute_batch("ALTER TABLE matchmaking_settings DROP COLUMN servers_match_end_url")
        .expect("drop the new column");
    let store = ConfigStore::open(
        directory.path(),
        AdminConfig::default(),
        sample_matchmaking(),
    )
    .await
    .expect("upgrade");
    assert_eq!(store.matchmaking_settings(), sample_matchmaking());
}
