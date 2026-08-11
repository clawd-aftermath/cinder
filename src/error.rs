use reqwest::{StatusCode, header::HeaderMap};
use serde_json::Value;
use thiserror::Error as ThisError;

#[derive(Debug, ThisError)]
pub enum Error {
    #[error("API request failed: {0}")]
    Api(#[from] ApiFailure),
    #[error("invalid configuration: {0}")]
    Config(String),
    #[error("HTTP transport failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("response did not match the native V2 schema: {0}")]
    Json(#[from] serde_json::Error),
    #[error("terminal error: {0}")]
    Io(#[from] std::io::Error),
    #[error("URL error: {0}")]
    Url(#[from] url::ParseError),
    #[error("WebSocket error: {0}")]
    WebSocket(#[from] tokio_tungstenite::tungstenite::Error),
}

#[derive(Clone, Debug, Eq, PartialEq, ThisError)]
#[error("{message} (HTTP {status})")]
pub struct ApiFailure {
    pub status: StatusCode,
    pub code: Option<String>,
    pub message: String,
    pub body: Option<String>,
}

impl ApiFailure {
    pub fn from_response(status: StatusCode, headers: &HeaderMap, text: String) -> Self {
        let parsed = serde_json::from_str::<Value>(&text).ok();
        let message = parsed
            .as_ref()
            .and_then(error_message)
            .or_else(|| header_text(headers, "x-error-message"))
            .or_else(|| (!text.trim().is_empty()).then(|| text.trim().to_owned()))
            .unwrap_or_else(|| format!("request failed with HTTP {status}"));
        Self {
            status,
            code: header_text(headers, "x-error-code").or_else(|| {
                parsed.as_ref().and_then(|value| {
                    value
                        .get("error_code")
                        .and_then(Value::as_i64)
                        .map(|code| code.to_string())
                })
            }),
            message,
            body: (!text.is_empty()).then_some(text),
        }
    }
}

fn error_message(value: &Value) -> Option<String> {
    match value {
        Value::String(message) => Some(message.clone()),
        Value::Object(object) => object
            .get("error")
            .or_else(|| object.get("message"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        _ => None,
    }
}

fn header_text(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty() && *value != "true")
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use reqwest::header::{HeaderMap, HeaderValue};

    use super::*;

    #[test]
    fn parses_documented_object_error() {
        let failure = ApiFailure::from_response(
            StatusCode::BAD_REQUEST,
            &HeaderMap::new(),
            r#"{"error_code":2019,"message":"bad market","short_message":null}"#.to_owned(),
        );
        assert_eq!(failure.code.as_deref(), Some("2019"));
        assert_eq!(failure.message, "bad market");
    }

    #[test]
    fn parses_preview_object_json_string_plain_text_and_headers() {
        let cases = [
            (r#"{"error":"preview rejected"}"#, "preview rejected"),
            (r#""Error 2019: invalid""#, "Error 2019: invalid"),
            ("Error with ID: #abc", "Error with ID: #abc"),
        ];
        for (body, expected) in cases {
            let failure = ApiFailure::from_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &HeaderMap::new(),
                body.to_owned(),
            );
            assert_eq!(failure.message, expected);
        }

        let mut headers = HeaderMap::new();
        headers.insert(
            "x-error-message",
            HeaderValue::from_static("header failure"),
        );
        let failure =
            ApiFailure::from_response(StatusCode::TOO_MANY_REQUESTS, &headers, String::new());
        assert_eq!(failure.message, "header failure");
    }
}
