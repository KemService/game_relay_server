use serde_json::json;
use tempfile::tempdir;

use super::support::{RunningRelay, cookie_from, relay, request_json};

fn start_direct(data: &tempfile::TempDir) -> RunningRelay {
    RunningRelay::start(
        relay(data.path())
            .env("MATCHMAKING_ENABLED", "false")
            .env("DIRECT_ROOMS_ENABLED", "true"),
    )
}

fn login(server: &RunningRelay, username: &str, password: &str) -> (String, serde_json::Value) {
    request_json(
        "POST",
        server.control,
        "/admin/api/login",
        &json!({"username": username, "password": password}).to_string(),
        None,
        None,
        false,
    )
}

#[test]
fn bootstrap_root_login_and_cookie_ops_without_exposing_matchmaking_routes() {
    let data = tempdir().expect("create test state directory");
    let server = start_direct(&data);

    let (headers, body) = request_json(
        "GET",
        server.control,
        "/internal/health",
        "",
        None,
        None,
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 401 "));
    assert_eq!(body["code"], "UNAUTHORIZED");

    let (headers, me) = login(&server, "relayroot", "root-pass-1");
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(me["is_root"], true);
    let cookie = cookie_from(&headers);

    let (headers, health) = request_json(
        "GET",
        server.control,
        "/internal/health",
        "",
        None,
        Some(&cookie),
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(health["data"]["status"], "READY");

    let (headers, config) = request_json(
        "GET",
        server.control,
        "/internal/config",
        "",
        None,
        Some(&cookie),
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(config["MAX_ROOMS"], 200);
    assert_eq!(config["MAX_PLAYERS"], 500);
    assert_eq!(config["MAX_BOTS"], 500);
    assert_eq!(config["ROOM_EMPTY_TIMEOUT_SEC"], 15);
    assert_eq!(config["AUTH_TIMEOUT_SEC"], 10);

    let (headers, _) = request_json(
        "PATCH",
        server.control,
        "/internal/config",
        r#"{"MAX_ROOMS": 12}"#,
        None,
        Some(&cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 200 "));

    let (headers, _) = request_json(
        "POST",
        server.control,
        "/internal/rooms/accept",
        "{}",
        None,
        Some(&cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 404 "));

    let (headers, _) = request_json(
        "POST",
        server.control,
        "/admin/api/logout",
        "",
        None,
        Some(&cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 204 "));
    let (headers, _) = request_json(
        "GET",
        server.control,
        "/admin/api/me",
        "",
        None,
        Some(&cookie),
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 401 "));
}

#[test]
fn changing_root_password_env_does_not_override_stored_hash() {
    let data = tempdir().expect("create test state directory");
    {
        let server = start_direct(&data);
        let (headers, _) = login(&server, "relayroot", "root-pass-1");
        assert!(headers.starts_with("HTTP/1.1 200 "));
    }
    let server = RunningRelay::start(
        relay(data.path())
            .env("MATCHMAKING_ENABLED", "false")
            .env("ADMIN_ROOT_PASSWORD", "changed-pass-9"),
    );
    let (headers, _) = login(&server, "relayroot", "changed-pass-9");
    assert!(headers.starts_with("HTTP/1.1 401 "));
    let (headers, _) = login(&server, "relayroot", "root-pass-1");
    assert!(headers.starts_with("HTTP/1.1 200 "));
}

#[test]
fn pending_view_edit_and_root_account_flow() {
    let data = tempdir().expect("create test state directory");
    let server = start_direct(&data);

    let (headers, _) = request_json(
        "POST",
        server.control,
        "/admin/api/register",
        r#"{"username":"relayroot","password":"another-pass"}"#,
        None,
        None,
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 409 "));

    let (headers, _) = request_json(
        "POST",
        server.control,
        "/admin/api/register",
        r#"{"username":"viewer1","password":"viewer-pass"}"#,
        None,
        None,
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 201 "));

    let (headers, pending) = login(&server, "viewer1", "viewer-pass");
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(pending["status"], "pending");
    let pending_cookie = cookie_from(&headers);

    let (headers, me) = request_json(
        "GET",
        server.control,
        "/admin/api/me",
        "",
        None,
        Some(&pending_cookie),
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(me["status"], "pending");

    let (headers, _) = request_json(
        "GET",
        server.control,
        "/internal/health",
        "",
        None,
        Some(&pending_cookie),
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 403 "));

    let (headers, _) = request_json(
        "POST",
        server.control,
        "/admin/api/password",
        r#"{"current_password":"viewer-pass","new_password":"viewer-pass-2"}"#,
        None,
        Some(&pending_cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 204 "));

    let (root_headers, _) = login(&server, "relayroot", "root-pass-1");
    let root_cookie = cookie_from(&root_headers);
    let (headers, pending_list) = request_json(
        "GET",
        server.control,
        "/admin/api/accounts/pending",
        "",
        None,
        Some(&root_cookie),
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(pending_list["accounts"][0]["username"], "viewer1");

    let (headers, _) = request_json(
        "POST",
        server.control,
        "/admin/api/accounts/viewer1/approve",
        r#"{"permission":"view"}"#,
        None,
        Some(&root_cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 204 "));

    let (headers, pending_list) = request_json(
        "GET",
        server.control,
        "/admin/api/accounts/pending",
        "",
        None,
        Some(&root_cookie),
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(pending_list["accounts"].as_array().map(Vec::len), Some(0));

    let (headers, accounts) = request_json(
        "GET",
        server.control,
        "/admin/api/accounts",
        "",
        None,
        Some(&root_cookie),
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(accounts["accounts"][0]["username"], "viewer1");
    assert_eq!(accounts["accounts"][0]["permission"], "view");

    let (headers, _) = login(&server, "viewer1", "viewer-pass-2");
    assert!(headers.starts_with("HTTP/1.1 200 "));
    let view_cookie = cookie_from(&headers);
    let (headers, _) = request_json(
        "GET",
        server.control,
        "/internal/health",
        "",
        None,
        Some(&view_cookie),
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 200 "));
    let (headers, _) = request_json(
        "PATCH",
        server.control,
        "/internal/config",
        r#"{"MAX_ROOMS": 11}"#,
        None,
        Some(&view_cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 403 "));
    let (headers, _) = request_json(
        "POST",
        server.control,
        "/internal/drain",
        "{}",
        None,
        Some(&view_cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 403 "));

    let (headers, _) = request_json(
        "POST",
        server.control,
        "/admin/api/register",
        r#"{"username":"editor1","password":"editor-pass"}"#,
        None,
        None,
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 201 "));
    let (headers, _) = request_json(
        "POST",
        server.control,
        "/admin/api/accounts/editor1/approve",
        r#"{"permission":"edit"}"#,
        None,
        Some(&root_cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 204 "));
    let (headers, _) = login(&server, "editor1", "editor-pass");
    let edit_cookie = cookie_from(&headers);
    let (headers, patched) = request_json(
        "PATCH",
        server.control,
        "/internal/config",
        r#"{"MAX_ROOMS": 15}"#,
        None,
        Some(&edit_cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(patched["config"]["MAX_ROOMS"], 15);

    let (headers, _) = request_json(
        "POST",
        server.control,
        "/admin/api/password",
        r#"{"current_password":"wrong-pass","new_password":"editor-pass-2"}"#,
        None,
        Some(&edit_cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 401 "));
    let (headers, _) = request_json(
        "POST",
        server.control,
        "/admin/api/password",
        r#"{"current_password":"editor-pass","new_password":"editor-pass-2"}"#,
        None,
        Some(&edit_cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 204 "));
    let (headers, _) = login(&server, "editor1", "editor-pass");
    assert!(headers.starts_with("HTTP/1.1 401 "));
    let (headers, _) = login(&server, "editor1", "editor-pass-2");
    assert!(headers.starts_with("HTTP/1.1 200 "));

    let (headers, _) = request_json(
        "POST",
        server.control,
        "/admin/api/accounts/editor1/disable",
        "",
        None,
        Some(&root_cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 204 "));
    let (headers, _) = login(&server, "editor1", "editor-pass-2");
    assert!(headers.starts_with("HTTP/1.1 403 "));

    let (headers, _) = request_json(
        "DELETE",
        server.control,
        "/admin/api/accounts/viewer1",
        "",
        None,
        Some(&root_cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 204 "));
}

#[test]
fn matchmaking_bearer_still_reaches_shared_ops_apis() {
    let data = tempdir().expect("create test state directory");
    let server = RunningRelay::start(
        relay(data.path())
            .env("MATCHMAKING_ENABLED", "true")
            .env("CLIENT_HOST", "relay.example")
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
            .env("MM_REGISTRATION_KEY", format!("mm_reg_{}", "A".repeat(43))),
    );
    let code = (0..100)
        .find_map(|_| {
            let result = super::support::enrollment(data.path()).map(|row| row.0);
            if result.is_none() {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            result
        })
        .expect("enrollment code");
    let secret = "A".repeat(43);
    let (headers, _) = request_json(
        "POST",
        server.control,
        "/api/internal/matchmaking/verify",
        &json!({"server_secret": secret}).to_string(),
        Some(&code),
        None,
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 204 "));
    let (headers, health) = request_json(
        "GET",
        server.control,
        "/internal/health",
        "",
        Some(&secret),
        None,
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(health["success"], true);
}
