use axum::{
    body::Bytes,
    http::{Method, Uri},
};
use serde::de::DeserializeOwned;
use std::time::Duration;
pub const POLL_TIMEOUT: Duration = Duration::from_secs(25);
pub const EXTERNAL_HOST_RECHECK: Duration = Duration::from_millis(250);
pub const DOCUMENTS: &str = "/v1/document-collaboration/rooms/";

pub struct Input<'a> {
    pub method: Method,
    pub uri: Uri,
    pub token: &'a str,
    pub bootstrap: bool,
    pub body: Bytes,
    pub json: bool,
}

impl Input<'_> {
    pub fn decode<T: DeserializeOwned>(&self) -> Option<T> {
        if !self.json {
            return None;
        }
        serde_json::from_slice(&self.body).ok()
    }

    pub fn cursor(&self, key: &str) -> Option<u64> {
        let (name, raw) = self.uri.query()?.split_once('=')?;
        let value = raw.parse::<u64>().ok()?;
        (name == key && value <= 9_007_199_254_740_991).then_some(value)
    }
}

/// Local console pagination. Domain queries own their filters and projections.
#[derive(Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Page {
    pub page: u32,
    pub filter: String,
}
impl Page {
    pub const SIZE: i64 = 12;
    pub fn offset(&self) -> i64 {
        i64::from(self.page) * Self::SIZE
    }
    pub fn result(
        &self,
        total: i64,
        metrics: serde_json::Value,
        items: Vec<serde_json::Value>,
    ) -> serde_json::Value {
        serde_json::json!({"total":total,"pageSize":Self::SIZE,"metrics":metrics,"items":items})
    }
}

pub fn unauthorized() -> axum::response::Response {
    use axum::{http::StatusCode, response::IntoResponse};
    (
        StatusCode::UNAUTHORIZED,
        [(axum::http::header::WWW_AUTHENTICATE, "Bearer")],
    )
        .into_response()
}
