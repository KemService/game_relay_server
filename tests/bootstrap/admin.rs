use serde_json::json;
use tempfile::tempdir;

use super::support::{RunningRelay, cookie_from, relay, request_json, seed_enrollment};

fn start_direct(data: &tempfile::TempDir) -> RunningRelay {
    RunningRelay::start(
        relay(data.path())
            .env("MATCHMAKING_AUTO_REGISTER", "false")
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
    assert_eq!(body["error_code"], "UNAUTHORIZED");

    let (headers, me) = login(&server, "relayroot", "root-pass-1");
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(me["data"]["is_root"], true);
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
    assert_eq!(config["data"]["MAX_ROOMS"], 200);
    assert_eq!(config["data"]["MAX_PLAYERS"], 500);
    assert_eq!(config["data"]["MAX_BOTS"], 500);
    assert_eq!(config["data"]["ROOM_EMPTY_TIMEOUT_SEC"], 15);
    assert_eq!(config["data"]["AUTH_TIMEOUT_SEC"], 10);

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
fn failures_raised_outside_the_handlers_carry_the_envelope() {
    let data = tempdir().expect("create test state directory");
    let server = start_direct(&data);
    for (method, path, body, status, code) in [
        ("GET", "/nothing", "", "404", "NOT_FOUND"),
        ("PUT", "/admin/api/login", "", "405", "INVALID_REQUEST"),
        ("POST", "/admin/api/login", "{", "400", "INVALID_REQUEST"),
    ] {
        let (headers, reply) = request_json(method, server.control, path, body, None, None, false);
        assert!(
            headers.starts_with(&format!("HTTP/1.1 {status} ")),
            "{headers}"
        );
        assert_eq!(reply["success"], false);
        assert_eq!(reply["error_code"], code);
        assert!(reply["error_message"].is_string());
        assert!(reply["data"].is_null());
    }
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
            .env("MATCHMAKING_AUTO_REGISTER", "false")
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
        r#"{"username":"relayroot","password":"another-pass","display_name":"Relayroot","email":"relayroot@example.test"}"#,
        None,
        None,
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 409 "));

    let (headers, _) = request_json(
        "POST",
        server.control,
        "/admin/api/register",
        r#"{"username":"viewer1","password":"viewer-pass","display_name":"Viewer1","email":"viewer1@example.test"}"#,
        None,
        None,
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 201 "));

    let (headers, pending) = login(&server, "viewer1", "viewer-pass");
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(pending["data"]["status"], "pending");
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
    assert_eq!(me["data"]["status"], "pending");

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
    assert_eq!(pending_list["data"]["accounts"][0]["username"], "viewer1");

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
    assert_eq!(
        pending_list["data"]["accounts"].as_array().map(Vec::len),
        Some(0)
    );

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
    assert_eq!(accounts["data"]["accounts"][0]["username"], "viewer1");
    assert_eq!(accounts["data"]["accounts"][0]["permission"], "view");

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
        r#"{"username":"editor1","password":"editor-pass","display_name":"Editor1","email":"editor1@example.test"}"#,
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
    assert_eq!(patched["data"]["config"]["MAX_ROOMS"], 15);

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
    let code = "C".repeat(43);
    seed_enrollment(data.path(), &code, None, true);
    let server = RunningRelay::start(
        relay(data.path())
            .env("MATCHMAKING_AUTO_REGISTER", "false")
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
            .env(
                "MM_SERVERS_MATCH_END_URL",
                "https://matchmaking.example/api/internal/servers/match-end",
            )
            .env("MM_REGISTRATION_KEY", format!("mm_reg_{}", "A".repeat(43))),
    );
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

fn login_cookie(server: &RunningRelay) -> String {
    let (headers, _) = login(server, "relayroot", "root-pass-1");
    cookie_from(&headers)
}

#[test]
fn admin_matchmaking_get_hides_secrets_and_view_cannot_patch() {
    let data = tempdir().expect("create test state directory");
    let server = RunningRelay::start(
        relay(data.path())
            .env("MATCHMAKING_AUTO_REGISTER", "false")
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
            .env(
                "MM_SERVERS_MATCH_END_URL",
                "https://matchmaking.example/api/internal/servers/match-end",
            )
            .env("MM_REGISTRATION_KEY", format!("mm_reg_{}", "A".repeat(43))),
    );
    let cookie = login_cookie(&server);
    let (headers, body) = request_json(
        "GET",
        server.control,
        "/admin/api/matchmaking",
        "",
        None,
        Some(&cookie),
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(body["data"]["status"], "unregistered");
    assert_eq!(body["data"]["registration_key_set"], true);
    assert_eq!(body["data"]["MATCHMAKING_AUTO_REGISTER"], false);
    assert!(body["data"].get("MM_REGISTRATION_KEY").is_none());
    assert!(body["data"].get("MATCHMAKING_ENABLED").is_none());
    assert!(body["data"].get("CONTROL_URL").is_none());
    assert!(body["data"].get("verification_code").is_none());
    assert!(body["data"].get("server_secret").is_none());

    let (headers, _) = request_json(
        "PATCH",
        server.control,
        "/admin/api/matchmaking",
        r#"{"CONTROL_URL":"https://other.example"}"#,
        None,
        Some(&cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 400 ") || headers.starts_with("HTTP/1.1 422 "));

    let (headers, _) = request_json(
        "POST",
        server.control,
        "/admin/api/register",
        r#"{"username":"viewer1","password":"viewer-pass","display_name":"Viewer1","email":"viewer1@example.test"}"#,
        None,
        None,
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 201 "));
    let (headers, _) = request_json(
        "POST",
        server.control,
        "/admin/api/accounts/viewer1/approve",
        r#"{"permission":"view"}"#,
        None,
        Some(&cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 204 "));
    let (headers, _) = login(&server, "viewer1", "viewer-pass");
    let view_cookie = cookie_from(&headers);
    let (headers, _) = request_json(
        "PATCH",
        server.control,
        "/admin/api/matchmaking",
        r#"{"MATCHMAKING_AUTO_REGISTER":true}"#,
        None,
        Some(&view_cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 403 "));
}

#[test]
fn register_without_client_host_is_rejected() {
    let data = tempdir().expect("create test state directory");
    let server = RunningRelay::start(
        relay(data.path())
            .env("MATCHMAKING_AUTO_REGISTER", "false")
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
    let cookie = login_cookie(&server);
    let (headers, _) = request_json(
        "POST",
        server.control,
        "/admin/api/matchmaking/register",
        "{}",
        None,
        Some(&cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 422 "));
}

#[test]
fn pending_verify_allows_verify_and_rejects_accept() {
    let data = tempdir().expect("create test state directory");
    let code = "C".repeat(43);
    seed_enrollment(data.path(), &code, None, true);
    let server = RunningRelay::start(
        relay(data.path())
            .env("MATCHMAKING_AUTO_REGISTER", "false")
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
            .env(
                "MM_SERVERS_MATCH_END_URL",
                "https://matchmaking.example/api/internal/servers/match-end",
            )
            .env("MM_REGISTRATION_KEY", format!("mm_reg_{}", "A".repeat(43))),
    );
    assert_eq!(
        server.get("/api/protocols")["data"]["matchmaking_enabled"],
        false
    );
    let (headers, _) = request_json(
        "POST",
        server.control,
        "/internal/rooms/accept",
        "{}",
        Some(&"A".repeat(43)),
        None,
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 401 "));
    let (headers, body) = request_json(
        "GET",
        server.control,
        "/admin/api/matchmaking",
        "",
        None,
        Some(&login_cookie(&server)),
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(body["data"]["status"], "pending_verify");
}

#[test]
fn deregister_clears_local_enrollment_when_matchmaking_is_unreachable() {
    let data = tempdir().expect("create test state directory");
    let secret = "A".repeat(43);
    seed_enrollment(data.path(), &"C".repeat(43), Some(&secret), true);
    // Port 1 on loopback refuses at once. A made-up host name waits on DNS,
    // which can take longer than the HTTP read timeout.
    let server = RunningRelay::start(
        relay(data.path())
            .env("MATCHMAKING_AUTO_REGISTER", "true")
            .env("CLIENT_HOST", "relay.example")
            .env("CONTROL_URL", "https://relay.example:9000")
            .env(
                "MM_SERVERS_REGISTER_URL",
                "https://127.0.0.1:1/api/internal/servers/register",
            )
            .env(
                "MM_SERVERS_ONLINE_URL",
                "https://127.0.0.1:1/api/internal/servers/online",
            )
            .env(
                "MM_SERVERS_OFFLINE_URL",
                "https://127.0.0.1:1/api/internal/servers/offline",
            )
            .env(
                "MM_SERVERS_DEREGISTER_URL",
                "https://127.0.0.1:1/api/internal/servers/deregister",
            )
            .env(
                "MM_SERVERS_MATCH_END_URL",
                "https://127.0.0.1:1/api/internal/servers/match-end",
            )
            .env("MM_REGISTRATION_KEY", format!("mm_reg_{}", "A".repeat(43)))
            .env("REGISTER_RETRY_MAX", "0"),
    );
    let cookie = login_cookie(&server);
    let (headers, body) = request_json(
        "POST",
        server.control,
        "/admin/api/matchmaking/deregister",
        "{}",
        None,
        Some(&cookie),
        true,
    );
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(body["data"]["status"], "unregistered");
    assert!(body["data"]["warning"].as_str().is_some());
    let (headers, _) = request_json(
        "POST",
        server.control,
        "/internal/rooms/accept",
        "{}",
        Some(&secret),
        None,
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 404 "));
    std::thread::sleep(std::time::Duration::from_millis(200));
    let (headers, body) = request_json(
        "GET",
        server.control,
        "/admin/api/matchmaking",
        "",
        None,
        Some(&cookie),
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 200 "));
    assert_eq!(body["data"]["status"], "unregistered");
}

#[test]
fn profile_is_validated_stored_and_editable() {
    let data = tempdir().expect("create test state directory");
    let server = start_direct(&data);
    let send = |method: &str, path: &str, body: &str, cookie: Option<&str>, origin: bool| {
        request_json(method, server.control, path, body, None, cookie, origin)
    };

    for body in [
        r#"{"username":"player1","password":"player-pass"}"#,
        r#"{"username":"player1","password":"player-pass","display_name":"   ","email":"a@example.test"}"#,
        r#"{"username":"player1","password":"player-pass","display_name":"One","email":"a@localhost"}"#,
    ] {
        let (headers, _) = send("POST", "/admin/api/register", body, None, false);
        assert!(
            headers.starts_with("HTTP/1.1 400 ") || headers.starts_with("HTTP/1.1 422 "),
            "{body}"
        );
    }

    let (headers, _) = send(
        "POST",
        "/admin/api/register",
        r#"{"username":"player1","password":"player-pass","display_name":" Player One ","email":"one@example.test"}"#,
        None,
        false,
    );
    assert!(headers.starts_with("HTTP/1.1 201 "));
    let (headers, session) = login(&server, "player1", "player-pass");
    assert_eq!(session["data"]["display_name"], "Player One");
    let cookie = cookie_from(&headers);

    let change = r#"{"display_name":"Nguyễn Hưng","email":"hung@example.test"}"#;
    let (headers, _) = send("PATCH", "/admin/api/profile", change, Some(&cookie), false);
    assert!(headers.starts_with("HTTP/1.1 403 "));
    let (headers, _) = send("PATCH", "/admin/api/profile", change, None, true);
    assert!(headers.starts_with("HTTP/1.1 401 "));
    let (headers, _) = send("PATCH", "/admin/api/profile", change, Some(&cookie), true);
    assert!(headers.starts_with("HTTP/1.1 204 "));
    let (_, me) = send("GET", "/admin/api/me", "", Some(&cookie), false);
    assert_eq!(me["data"]["display_name"], "Nguyễn Hưng");
    assert_eq!(me["data"]["email"], "hung@example.test");

    let (headers, _) = login(&server, "relayroot", "root-pass-1");
    let root = cookie_from(&headers);
    let (_, pending) = send("GET", "/admin/api/accounts/pending", "", Some(&root), false);
    assert_eq!(
        pending["data"]["accounts"][0]["display_name"],
        "Nguyễn Hưng"
    );
    assert_eq!(pending["data"]["accounts"][0]["email"], "hung@example.test");
}

#[test]
fn account_lists_are_paged() {
    let data = tempdir().expect("create test state directory");
    let server = start_direct(&data);
    for name in ["user1", "user2", "user3"] {
        let body = format!(
            r#"{{"username":"{name}","password":"user-pass-1","display_name":"{name}","email":"{name}@example.test"}}"#
        );
        let (headers, _) = request_json(
            "POST",
            server.control,
            "/admin/api/register",
            &body,
            None,
            None,
            false,
        );
        assert!(headers.starts_with("HTTP/1.1 201 "));
    }
    let cookie = login_cookie(&server);
    let list = |query: &str| {
        let path = format!("/admin/api/accounts/pending{query}");
        request_json("GET", server.control, &path, "", None, Some(&cookie), false).1
    };

    let all = list("");
    assert_eq!(all["data"]["total"], 3);
    assert_eq!(all["data"]["per_page"], 20);
    assert_eq!(all["data"]["accounts"].as_array().map(Vec::len), Some(3));
    let second = list("?page=2&per_page=2");
    assert_eq!(second["data"]["total"], 3);
    assert_eq!(second["data"]["accounts"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        list("?page=9&per_page=2")["data"]["accounts"],
        serde_json::json!([])
    );
    assert_eq!(list("?per_page=1000")["data"]["per_page"], 100);
}
