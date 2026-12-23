use std::{path::Path, process::Command};

use tempfile::tempdir;

fn relay(data_dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_game_relay_server"));
    command.env_clear().env("DATA_DIR", data_dir);
    command
}

#[test]
fn defaults_to_info_and_honors_the_log_threshold() {
    let data = tempdir().expect("create test state directory");
    let default = relay(data.path())
        .output()
        .expect("start Relay with defaults");
    assert!(default.status.success());
    assert!(String::from_utf8_lossy(&default.stderr).contains("[INFO]"));

    let quiet = relay(data.path())
        .env("LOG_LEVEL", "warn")
        .output()
        .expect("start Relay with warn logging");
    assert!(quiet.status.success());
    assert!(quiet.stderr.is_empty());
}

#[test]
fn invalid_log_level_reports_only_a_fixed_diagnostic() {
    let data = tempdir().expect("create test state directory");
    let output = relay(data.path())
        .env("LOG_LEVEL", "sensitive-invalid-value")
        .env("GAME_SERVER_SECRET", "test-game-secret")
        .env("MM_REGISTRATION_KEY", "test-registration-key")
        .env("RUST_BACKTRACE", "full")
        .output()
        .expect("start Relay with invalid logging configuration");

    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&output.stderr).trim_end(),
        "[ERROR] Invalid LOG_LEVEL. Expected debug, info, warn, or error."
    );
}

#[test]
fn direct_rooms_and_matchmaking_can_be_enabled_independently() {
    let data = tempdir().expect("create test state directory");
    let direct_only = relay(data.path())
        .env("DIRECT_ROOMS_ENABLED", "true")
        .env("MATCHMAKING_ENABLED", "false")
        .env("ROOM_MAX_DURATION_SEC", "0")
        .output()
        .expect("start Relay with direct rooms only");
    assert!(direct_only.status.success());

    let matchmaking_only = relay(data.path())
        .env("DIRECT_ROOMS_ENABLED", "false")
        .env("MATCHMAKING_ENABLED", "true")
        .env("GAME_SERVER_SECRET", "test-only")
        .env("CLIENT_HOST", "relay.example")
        .env("GAME_ID", "demo")
        .env("CONTROL_URL", "http://relay.example:9000")
        .env("MM_REGISTER_URL", "https://matchmaking.example")
        .env("MM_REGISTRATION_KEY", format!("mm_reg_{}", "A".repeat(43)))
        .output()
        .expect("start Relay with Matchmaking only");
    assert!(matchmaking_only.status.success());
}

#[test]
fn startup_requires_matchmaking_credentials_only_when_enabled() {
    let data = tempdir().expect("create test state directory");
    let output = relay(data.path())
        .env("MATCHMAKING_ENABLED", "true")
        .env("CLIENT_HOST", "relay.example")
        .output()
        .expect("start Relay without a required credential");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&output.stderr).trim_end(),
        "[ERROR] GAME_SERVER_SECRET is required when MATCHMAKING_ENABLED=true."
    );
}
