use std::process::Command;

fn relay() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_game_relay_server"));
    command.env_remove("LOG_LEVEL");
    command
}

#[test]
fn defaults_to_info_and_honors_the_log_threshold() {
    let default = relay().output().expect("start Relay with defaults");
    assert!(default.status.success());
    assert!(String::from_utf8_lossy(&default.stderr).contains("[INFO]"));

    let quiet = relay()
        .env("LOG_LEVEL", "warn")
        .output()
        .expect("start Relay with warn logging");
    assert!(quiet.status.success());
    assert!(quiet.stderr.is_empty());
}

#[test]
fn invalid_log_level_reports_only_a_fixed_diagnostic() {
    let output = relay()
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
