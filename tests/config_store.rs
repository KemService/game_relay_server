use std::sync::Arc;

use game_relay_server::config::{AdminConfig, ConfigStore, StoreError};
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
    let store = ConfigStore::open(directory.path(), seed)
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
    let store = ConfigStore::open(directory.path(), seed)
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
    let reopened = ConfigStore::open(directory.path(), ignored_seed)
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
    let store = ConfigStore::open(directory.path(), AdminConfig::default())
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

    let reopened = ConfigStore::open(directory.path(), AdminConfig::default())
        .await
        .expect("reopen store");
    assert_eq!(reopened.admin().max_rooms, 50);
    assert_eq!(reopened.admin().max_players, before.max_players);
}

#[tokio::test]
async fn backfills_missing_admin_keys_without_overwriting_existing_values() {
    let directory = tempdir().expect("create test state directory");
    let store = ConfigStore::open(directory.path(), AdminConfig::default())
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
    let reopened = ConfigStore::open(directory.path(), seed)
        .await
        .expect("reopen and backfill");
    assert_eq!(reopened.admin().max_rooms, 20);
    assert_eq!(reopened.admin().max_players, 40);
    assert_eq!(reopened.admin().auth_timeout_sec, 7);
}

#[tokio::test]
async fn rejects_entire_patch_when_any_value_is_invalid() {
    let directory = tempdir().expect("create test state directory");
    let store = ConfigStore::open(directory.path(), AdminConfig::default())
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
    let reopened = ConfigStore::open(directory.path(), AdminConfig::default())
        .await
        .expect("reopen store");
    assert_eq!(reopened.admin(), initial);
}

#[tokio::test]
async fn failed_sqlite_write_leaves_loaded_state_and_allows_retry() {
    let directory = tempdir().expect("create test state directory");
    let store = ConfigStore::open(directory.path(), AdminConfig::default())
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
    let reopened = ConfigStore::open(directory.path(), AdminConfig::default())
        .await
        .expect("reopen store");
    assert_eq!(reopened.admin().max_rooms, 30);
    assert_eq!(reopened.admin().room_max_players, 10);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_reads_and_writes_stay_consistent() {
    let directory = tempdir().expect("create test state directory");
    let store = Arc::new(
        ConfigStore::open(directory.path(), AdminConfig::default())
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
