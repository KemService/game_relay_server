//! Outbound Matchmaking Admin calls.

use std::time::Duration;

use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use url::Url;

use std::path::Path;

use crate::config::MatchmakingConfig;

pub(crate) fn client(ca_cert: Option<&Path>) -> Result<Client, &'static str> {
    let mut builder = Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none());
    if let Some(path) = ca_cert {
        let file = std::fs::read(path).map_err(|_| "MM_CA_CERT_PATH")?;
        let cert = reqwest::Certificate::from_pem(&file).map_err(|_| "MM_CA_CERT_PATH")?;
        builder = builder.add_root_certificate(cert);
    }
    builder.build().map_err(|_| "MM_CA_CERT_PATH")
}

pub(crate) enum RegisterError {
    Retry,
    Conflict,
    Rejected,
    StaleCredential,
}

pub(crate) async fn register(
    client: &Client,
    config: &MatchmakingConfig,
    verification_code: &str,
) -> Result<(), RegisterError> {
    let callback = |path| {
        config
            .control_url
            .join(path)
            .map(String::from)
            .map_err(|_| RegisterError::Rejected)
    };
    let mut body = json!({
        "verification_code": verification_code,
        "health_url": callback("/internal/health")?,
        "accept_url": callback("/internal/rooms/accept")?,
        "config_url": callback("/internal/config")?,
        "drain_url": callback("/internal/drain")?,
        "resume_url": callback("/internal/resume")?,
        "start_url": callback("/internal/lifecycle/start")?,
        "stop_url": callback("/internal/lifecycle/stop")?,
        "reset_url": callback("/internal/lifecycle/reset")?,
    });
    if let Some(region) = &config.region {
        body["region"] = json!(region);
    }
    post_register(
        client,
        &config.servers_register_url,
        &config.registration_key,
        Some(body),
        StatusCode::CREATED,
    )
    .await
}

pub(crate) async fn online(
    client: &Client,
    config: &MatchmakingConfig,
    secret: &str,
) -> Result<(), RegisterError> {
    post_server_credential(
        client,
        &config.servers_online_url,
        secret,
        None,
        StatusCode::NO_CONTENT,
    )
    .await
}

pub(crate) async fn offline(
    client: &Client,
    config: &MatchmakingConfig,
    secret: &str,
) -> Result<(), RegisterError> {
    post_server_credential(
        client,
        &config.servers_offline_url,
        secret,
        None,
        StatusCode::NO_CONTENT,
    )
    .await
}

pub(crate) async fn deregister(
    client: &Client,
    config: &MatchmakingConfig,
    secret: &str,
) -> Result<(), RegisterError> {
    post_server_credential(
        client,
        &config.servers_deregister_url,
        secret,
        None,
        StatusCode::NO_CONTENT,
    )
    .await
}

/// `user_data` is the saved JSON object with `players`.
/// `Rejected` is final: Matchmaking will never take this report.
pub(crate) async fn match_end(
    client: &Client,
    config: &MatchmakingConfig,
    secret: &str,
    match_id: &str,
    user_data: Option<&str>,
) -> Result<(), RegisterError> {
    let body = match_end_body(match_id, user_data);
    let url = &config.servers_match_end_url;
    match send_post(client, url, secret, Some(body)).await? {
        StatusCode::NO_CONTENT => Ok(()),
        StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN => Err(RegisterError::Rejected),
        _ => Err(RegisterError::Retry),
    }
}

fn match_end_body(match_id: &str, saved: Option<&str>) -> Value {
    let mut body = saved
        .and_then(|fields| serde_json::from_str::<Value>(fields).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    // Reports saved before `players` hold two arrays paired by position.
    if let (Some(Value::Array(ids)), Some(Value::Array(data))) = (
        body.get("user_ids").cloned(),
        body.get("user_data").cloned(),
    ) {
        let players: Vec<_> = ids
            .into_iter()
            .zip(data)
            .map(|(user_id, user_data)| json!({"user_id": user_id, "user_data": user_data}))
            .collect();
        body = json!({ "players": players });
    }
    body["match_id"] = json!(match_id);
    body
}

async fn post_register(
    client: &Client,
    url: &Url,
    secret: &str,
    body: Option<Value>,
    expected: StatusCode,
) -> Result<(), RegisterError> {
    let status = send_post(client, url, secret, body).await?;
    if status == expected {
        return Ok(());
    }
    Err(map_register_status(status))
}

async fn post_server_credential(
    client: &Client,
    url: &Url,
    secret: &str,
    body: Option<Value>,
    expected: StatusCode,
) -> Result<(), RegisterError> {
    let status = send_post(client, url, secret, body).await?;
    if status == expected {
        return Ok(());
    }
    Err(map_server_credential_status(status))
}

async fn send_post(
    client: &Client,
    url: &Url,
    secret: &str,
    body: Option<Value>,
) -> Result<StatusCode, RegisterError> {
    let mut request = client.post(url.clone()).bearer_auth(secret);
    if let Some(body) = body {
        request = request.json(&body);
    }
    request
        .send()
        .await
        .map_err(|_| RegisterError::Retry)
        .map(|response| response.status())
}

fn map_register_status(status: StatusCode) -> RegisterError {
    match status {
        StatusCode::CONFLICT => RegisterError::Conflict,
        StatusCode::TOO_MANY_REQUESTS => RegisterError::Retry,
        status if status.is_server_error() => RegisterError::Retry,
        _ => RegisterError::Rejected,
    }
}

fn map_server_credential_status(status: StatusCode) -> RegisterError {
    match status {
        StatusCode::UNAUTHORIZED => RegisterError::StaleCredential,
        StatusCode::CONFLICT => RegisterError::Conflict,
        StatusCode::TOO_MANY_REQUESTS => RegisterError::Retry,
        status if status.is_server_error() => RegisterError::Retry,
        _ => RegisterError::Rejected,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_end_converts_reports_saved_in_the_old_format() {
        let expected = json!({"match_id":"m","players":[{"user_id":"a","user_data":{"mmr":1}}]});
        let old = r#"{"user_ids":["a"],"user_data":[{"mmr":1}]}"#;
        let new = r#"{"players":[{"user_id":"a","user_data":{"mmr":1}}]}"#;
        assert_eq!(match_end_body("m", Some(old)), expected);
        assert_eq!(match_end_body("m", Some(new)), expected);
        assert_eq!(match_end_body("m", None), json!({"match_id":"m"}));
    }

    #[test]
    fn register_rejects_unauthorized_without_stale_credential() {
        assert!(matches!(
            map_register_status(StatusCode::UNAUTHORIZED),
            RegisterError::Rejected
        ));
    }

    #[test]
    fn server_credential_unauthorized_is_stale() {
        assert!(matches!(
            map_server_credential_status(StatusCode::UNAUTHORIZED),
            RegisterError::StaleCredential
        ));
    }
}
