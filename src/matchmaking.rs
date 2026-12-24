//! Outbound Matchmaking Admin calls.

use std::time::Duration;

use reqwest::{Client, StatusCode};
use serde_json::{Value, json};

use crate::config::MatchmakingConfig;

const REGISTER: &str = "/api/internal/servers/register";
const ONLINE: &str = "/api/internal/servers/online";
const DEREGISTER: &str = "/api/internal/servers/deregister";

pub(crate) fn client(config: &MatchmakingConfig) -> Result<Client, &'static str> {
    let mut builder = Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none());
    if let Some(path) = &config.ca_cert {
        let file = std::fs::read(path).map_err(|_| "MM_CA_CERT_PATH")?;
        let cert = reqwest::Certificate::from_pem(&file).map_err(|_| "MM_CA_CERT_PATH")?;
        builder = builder.add_root_certificate(cert);
    }
    builder.build().map_err(|_| "MM_REGISTER_URL")
}

pub(crate) enum RegisterError {
    Retry,
    Conflict,
    Rejected,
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
    post(
        client,
        config,
        REGISTER,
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
    post(client, config, ONLINE, secret, None, StatusCode::NO_CONTENT).await
}

pub(crate) async fn deregister(
    client: &Client,
    config: &MatchmakingConfig,
    secret: &str,
) -> Result<(), RegisterError> {
    post(
        client,
        config,
        DEREGISTER,
        secret,
        None,
        StatusCode::NO_CONTENT,
    )
    .await
}

async fn post(
    client: &Client,
    config: &MatchmakingConfig,
    path: &str,
    secret: &str,
    body: Option<Value>,
    expected: StatusCode,
) -> Result<(), RegisterError> {
    let url = config
        .register_url
        .join(path)
        .map_err(|_| RegisterError::Rejected)?;
    let mut request = client.post(url).bearer_auth(secret);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let status = request
        .send()
        .await
        .map_err(|_| RegisterError::Retry)?
        .status();
    if status == expected {
        return Ok(());
    }
    Err(match status {
        StatusCode::CONFLICT => RegisterError::Conflict,
        StatusCode::TOO_MANY_REQUESTS => RegisterError::Retry,
        status if status.is_server_error() => RegisterError::Retry,
        _ => RegisterError::Rejected,
    })
}
