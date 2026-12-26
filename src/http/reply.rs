//! The envelope every HTTP response body on the control port uses.
//! Game clients use `ApiResult` instead.

use std::borrow::Cow;

use axum::{
    Json,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Serialize;

#[derive(Serialize)]
struct Envelope<T> {
    success: bool,
    error_code: &'static str,
    error_message: Cow<'static, str>,
    data: Option<T>,
}

/// `200` with `data`.
pub(super) fn ok<T: Serialize>(data: T) -> Response {
    Json(Envelope {
        success: true,
        error_code: "",
        error_message: Cow::Borrowed(""),
        data: Some(data),
    })
    .into_response()
}

/// A failure, with `data` null.
pub(super) fn error(
    status: StatusCode,
    code: &'static str,
    message: impl Into<Cow<'static, str>>,
) -> Response {
    (
        status,
        Json(Envelope::<()> {
            success: false,
            error_code: code,
            error_message: message.into(),
            data: None,
        }),
    )
        .into_response()
}

/// Puts the envelope on failures that reach here without one: unknown routes,
/// wrong methods and extractor rejections. Status and other headers are kept.
pub(super) async fn envelope_failures(response: Response) -> Response {
    let status = response.status();
    let json = response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|value| value == "application/json");
    if json || !(status.is_client_error() || status.is_server_error()) {
        return response;
    }
    let (code, message) = match status {
        StatusCode::NOT_FOUND => ("NOT_FOUND", "Not found"),
        status if status.is_client_error() => ("INVALID_REQUEST", "Invalid request"),
        _ => ("INTERNAL_ERROR", "Internal error"),
    };
    let (mut parts, _) = response.into_parts();
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    Response::from_parts(parts, error(status, code, message).into_body())
}
