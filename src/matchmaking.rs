//! Outbound Matchmaking Admin calls.

use std::time::Duration;

use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::MatchmakingConfig;

const REGISTER: &str = "/api/internal/servers/register";
const DEREGISTER: &str = "/api/internal/servers/deregister";

pub(crate) fn client() -> Result<Client, reqwest::Error> {
    Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
}

#[derive(Deserialize)]
pub(crate) struct Registration {
    pub server_id: String,
    pub admission_paused: bool,
}

pub(crate) enum RegisterError {
    Retry,
    MissingId,
    Rejected,
}

pub(crate) async fn register(
    client: &Client,
    config: &MatchmakingConfig,
    server_id: Option<&str>,
) -> Result<Registration, RegisterError> {
    let callback = |path| {
        config
            .control_url
            .join(path)
            .map(String::from)
            .map_err(|_| RegisterError::Rejected)
    };
    let mut body = json!({
        "game_id": config.game_id,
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
    if let Some(id) = server_id {
        body["server_id"] = json!(id);
    }
    let mut response = post(client, config, REGISTER, body).await?;
    let expected = if server_id.is_some() {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    let status = response.status();
    if status != expected {
        return Err(if status == StatusCode::NOT_FOUND && server_id.is_some() {
            RegisterError::MissingId
        } else if status.is_server_error()
            || matches!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY | StatusCode::TOO_MANY_REQUESTS
            )
        {
            RegisterError::Retry
        } else {
            RegisterError::Rejected
        });
    }
    const MAX_RESPONSE_BYTES: usize = 16 * 1024;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| RegisterError::Retry)? {
        if chunk.len() > MAX_RESPONSE_BYTES - body.len() {
            return Err(RegisterError::Rejected);
        }
        body.extend_from_slice(&chunk);
    }
    let registered: Registration =
        serde_json::from_slice(&body).map_err(|_| RegisterError::Rejected)?;
    if server_id.is_some_and(|id| id != registered.server_id) {
        return Err(RegisterError::Rejected);
    }
    Ok(registered)
}

pub(crate) async fn deregister(
    client: &Client,
    config: &MatchmakingConfig,
    server_id: &str,
) -> bool {
    matches!(post(client, config, DEREGISTER, json!({"server_id": server_id})).await,
        Ok(response) if response.status() == StatusCode::OK)
}

async fn post(
    client: &Client,
    config: &MatchmakingConfig,
    path: &str,
    body: Value,
) -> Result<reqwest::Response, RegisterError> {
    let url = config
        .register_url
        .join(path)
        .map_err(|_| RegisterError::Rejected)?;
    client
        .post(url)
        .bearer_auth(&config.registration_key)
        .json(&body)
        .send()
        .await
        .map_err(|_| RegisterError::Retry)
}
