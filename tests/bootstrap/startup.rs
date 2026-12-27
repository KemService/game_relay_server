use std::{net::TcpStream, time::Duration};

use serde_json::json;
use tempfile::tempdir;

use super::support::{RunningRelay, post_direct, relay};

#[test]
fn defaults_to_info_and_honors_the_log_threshold() {
    let data = tempdir().expect("create test state directory");
    let default = RunningRelay::start(&mut relay(data.path()));
    assert_eq!(default.get("/healthz")["data"], json!({"status": "ok"}));
    let default = default.stop();
    assert!(String::from_utf8_lossy(&default.stderr).contains("[INFO]"));

    let quiet = RunningRelay::start(relay(data.path()).env("LOG_LEVEL", "warn")).stop();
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
    let direct_data = tempdir().expect("create test state directory");
    let direct_only = RunningRelay::start(
        relay(direct_data.path())
            .env("DIRECT_ROOMS_ENABLED", "true")
            .env("MATCHMAKING_AUTO_REGISTER", "false")
            .env("ROOM_MAX_DURATION_SEC", "0"),
    );
    let discovery = direct_only.get("/api/protocols");
    assert_eq!(discovery["data"]["direct_rooms_enabled"], true);
    assert_eq!(discovery["data"]["matchmaking_enabled"], false);

    let matchmaking_data = tempdir().expect("create test state directory");
    let matchmaking_only = RunningRelay::start(
        relay(matchmaking_data.path())
            .env("DIRECT_ROOMS_ENABLED", "false")
            .env("MATCHMAKING_AUTO_REGISTER", "false")
            .env("CLIENT_HOST", "relay.example")
            .env("CLIENT_PORT", "7788")
            .env("PUBLIC_WS_SECURE", "true")
            .env("CONTROL_URL", "https://relay.example:9000")
            .env(
                "MM_SERVERS_REGISTER_URL",
                "https://matchmaking.example/api/internal/servers/register",
            )
            .env(
                "MM_SERVERS_ONLINE_URL",
                "https://matchmaking.example/api/internal/servers/online",
            )
            .env(
                "MM_SERVERS_OFFLINE_URL",
                "https://matchmaking.example/api/internal/servers/offline",
            )
            .env(
                "MM_SERVERS_DEREGISTER_URL",
                "https://matchmaking.example/api/internal/servers/deregister",
            )
            .env(
                "MM_SERVERS_MATCH_END_URL",
                "https://matchmaking.example/api/internal/servers/match-end",
            )
            .env("MM_REGISTRATION_KEY", format!("mm_reg_{}", "A".repeat(43))),
    );
    assert_eq!(
        matchmaking_only.get("/api/protocols"),
        json!({
            "success": true, "error_code": null, "error_message": null,
            "data": {
                "direct_rooms_enabled": false, "matchmaking_enabled": false,
                "max_packet_size_bytes": 65536,
                "protocols": [{
                    "name": "ws", "path": "/ws", "port": 7788, "secure": true,
                    "subprotocol": "relay.v1"
                }]
            }
        })
    );
}

#[test]
fn matchmaking_disabled_runs_direct_rooms_without_registration() {
    let data = tempdir().expect("create test state directory");
    let server = RunningRelay::start(
        relay(data.path())
            .env("DIRECT_ROOMS_ENABLED", "true")
            .env("MATCHMAKING_AUTO_REGISTER", "false"),
    );

    assert_eq!(server.get("/healthz")["data"], json!({"status": "ok"}));
    let discovery = server.get("/api/protocols");
    assert_eq!(discovery["data"]["direct_rooms_enabled"], true);
    assert_eq!(discovery["data"]["matchmaking_enabled"], false);

    let (headers, created) = post_direct(&server, r#"{"max_players":2}"#);
    assert!(headers.starts_with("HTTP/1.1 201 "));
    assert_eq!(created["success"], true);
    assert!(created["data"]["room_id"].as_str().is_some());
    assert!(created["data"]["join_token"].as_str().is_some());

    assert!(
        TcpStream::connect_timeout(&server.control, Duration::from_millis(200)).is_ok(),
        "control listener must stay open when Matchmaking is disabled"
    );
    let (login_headers, _) = super::support::request_json(
        "POST",
        server.control,
        "/admin/api/login",
        r#"{"username":"relayroot","password":"root-pass-1"}"#,
        None,
        None,
        false,
    );
    assert!(login_headers.starts_with("HTTP/1.1 200 "));
    let cookie = super::support::cookie_from(&login_headers);
    let (health_headers, health) = super::support::request_json(
        "GET",
        server.control,
        "/internal/health",
        "",
        None,
        Some(&cookie),
        false,
    );
    assert!(health_headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(health["data"]["status"], "READY");
    let (accept_headers, _) = super::support::request_json(
        "POST",
        server.control,
        "/internal/rooms/accept",
        "{}",
        None,
        Some(&cookie),
        true,
    );
    assert!(
        accept_headers.starts_with("HTTP/1.1 404 "),
        "accept must stay unmounted when Matchmaking is disabled: {accept_headers}"
    );
}

#[test]
fn auto_register_without_connection_settings_stays_unregistered() {
    let data = tempdir().expect("create test state directory");
    let server = RunningRelay::start(
        relay(data.path())
            .env("MATCHMAKING_AUTO_REGISTER", "true")
            .env("CLIENT_HOST", "relay.example"),
    );
    let discovery = server.get("/api/protocols");
    assert_eq!(discovery["data"]["matchmaking_enabled"], false);
    let (accept_headers, _) = super::support::request_json(
        "POST",
        server.control,
        "/internal/rooms/accept",
        "{}",
        None,
        None,
        false,
    );
    assert!(accept_headers.starts_with("HTTP/1.1 404 "));
}

#[test]
fn invalid_transport_settings_stop_startup() {
    let cases: [&[(&str, &str)]; 3] = [
        &[("ENABLE_WEB_SOCKET", "false")],
        &[("ENABLE_KCP", "true"), ("KCP_MTU", "49")],
        // 65536-byte packets do not fit in 127 fragments of a 500-byte MTU.
        &[("ENABLE_KCP", "true"), ("KCP_MTU", "500")],
    ];
    for (variables, field) in
        cases
            .into_iter()
            .zip(["ENABLE_WEB_SOCKET", "KCP_MTU", "MAX_PACKET_SIZE_BYTES"])
    {
        let data = tempdir().expect("create test state directory");
        let output = relay(data.path())
            .envs(variables.iter().copied())
            .output()
            .expect("start Relay with invalid transport settings");

        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains(field));
    }
}

#[test]
fn client_port_follows_the_websocket_port() {
    let data = tempdir().expect("create test state directory");
    let server = RunningRelay::start(&mut relay(data.path()));
    assert_eq!(
        server.get("/api/protocols")["data"]["protocols"][0]["port"],
        server.ws.port()
    );
}

#[test]
fn removed_variables_stop_startup() {
    let data = tempdir().expect("create test state directory");
    let output = relay(data.path())
        .env("CONTROL_LISTEN_ADDR", "127.0.0.1:9000")
        .output()
        .expect("start Relay with a removed variable");

    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&output.stderr).trim_end(),
        "[ERROR] CONTROL_LISTEN_ADDR was removed. Use CONTROL_BIND_ADDR and CONTROL_PORT."
    );
}
