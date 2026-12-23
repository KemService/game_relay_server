use std::fs;

use game_relay_server::config::{AdminConfig, ConfigStore, StoreError};
use tempfile::tempdir;

#[test]
fn restores_registration_id_and_admin_overrides() {
    let directory = tempdir().expect("create test state directory");
    let baseline = AdminConfig::default();
    let mut store = ConfigStore::open(directory.path(), baseline).expect("open empty store");
    assert_eq!(store.admin(), baseline);
    assert_eq!(store.server_id(), None);

    let old_room = store.admin();
    store
        .save_server_id("relay-test-01")
        .expect("save assigned ID");
    store
        .patch_admin(br#"{"MAX_ROOMS": 20, "ROOM_MAX_DURATION_SEC": 0}"#)
        .expect("save initial Admin overrides");
    store
        .patch_admin(br#"{"DIRECT_ROOMS_ENABLED": false}"#)
        .expect("save a partial update");
    drop(store);

    let new_baseline = AdminConfig {
        room_max_players: 32,
        ..baseline
    };
    let reopened = ConfigStore::open(directory.path(), new_baseline).expect("reopen state");
    assert_eq!(reopened.server_id(), Some("relay-test-01"));
    assert_eq!(
        reopened.admin(),
        AdminConfig {
            direct_rooms_enabled: false,
            max_rooms: 20,
            room_max_duration_sec: 0,
            ..new_baseline
        }
    );
    assert_eq!(old_room, baseline);
}

#[test]
fn rejects_entire_patch_when_any_value_is_invalid() {
    let directory = tempdir().expect("create test state directory");
    let mut store =
        ConfigStore::open(directory.path(), AdminConfig::default()).expect("open store");
    let initial = store
        .patch_admin(br#"{"MAX_ROOMS": 40}"#)
        .expect("save initial state");
    let invalid_patches: &[(&[u8], StoreError)] = &[
        (
            br#"{"MAX_ROOMS": 60, "ROOM_MAX_PLAYERS": 65536}"#,
            StoreError::InvalidAdminValue,
        ),
        (br#"{"MAX_ROOMS": -1}"#, StoreError::InvalidAdminValue),
        (br#"{"ROOM_MAX_PLAYERS": 0}"#, StoreError::InvalidAdminValue),
        (
            br#"{"DIRECT_MASTER_JOIN_TIMEOUT_SEC": 0}"#,
            StoreError::InvalidAdminValue,
        ),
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
        assert_eq!(store.patch_admin(patch).as_ref().err(), Some(expected));
        assert_eq!(store.admin(), initial);
    }
    let reopened =
        ConfigStore::open(directory.path(), AdminConfig::default()).expect("reopen store");
    assert_eq!(reopened.admin(), initial);
}

#[test]
fn failed_atomic_replacement_leaves_loaded_state_and_allows_retry() {
    let directory = tempdir().expect("create test state directory");
    let mut store =
        ConfigStore::open(directory.path(), AdminConfig::default()).expect("open store");
    let initial = store
        .patch_admin(br#"{"MAX_ROOMS": 30}"#)
        .expect("save Admin overrides");
    store
        .save_server_id("relay-test-01")
        .expect("save assigned ID");

    // Force the rename to fail even when the test runs as an administrator.
    for file in ["admin_config.json", "server_id"] {
        let target = directory.path().join(file);
        let backup = directory.path().join(format!("{file}.bak"));
        fs::rename(&target, &backup).expect("set aside the existing state file");
        fs::create_dir(&target).expect("block replacement");
    }
    assert_eq!(
        store.patch_admin(br#"{"MAX_ROOMS": 60}"#),
        Err(StoreError::WriteFailed)
    );
    assert_eq!(
        store.save_server_id("relay-test-02"),
        Err(StoreError::WriteFailed)
    );
    assert_eq!(store.admin(), initial);
    assert_eq!(store.server_id(), Some("relay-test-01"));
    for file in ["admin_config.json", "server_id"] {
        let target = directory.path().join(file);
        let backup = directory.path().join(format!("{file}.bak"));
        fs::remove_dir(&target).expect("unblock replacement");
        fs::rename(backup, &target).expect("restore the existing state file");
    }

    store
        .patch_admin(br#"{"ROOM_MAX_PLAYERS": 10}"#)
        .expect("retry a write");
    let reopened =
        ConfigStore::open(directory.path(), AdminConfig::default()).expect("reopen store");
    assert_eq!(reopened.admin().max_rooms, 30);
    assert_eq!(reopened.admin().room_max_players, 10);
    assert_eq!(reopened.server_id(), Some("relay-test-01"));
}
