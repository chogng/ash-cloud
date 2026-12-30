use crate::{ApiError, App, Result};
use axum::http::{HeaderMap, StatusCode, header};

impl App {
    pub(crate) async fn content_actor(
        &self,
        headers: &HeaderMap,
    ) -> Result<Option<crate::storage::Actor>> {
        let Ok(token) = bearer(headers) else {
            return Ok(None);
        };
        Ok(self.accounts.identify(token).await?)
    }
    pub(crate) fn master(&self, headers: &HeaderMap) -> bool {
        bearer(headers).is_ok_and(|token| self.accounts.is_master(token))
    }
}

pub(super) fn bearer(headers: &HeaderMap) -> Result<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(ash_cloud_auth::bearer)
        .ok_or(ApiError(
            StatusCode::UNAUTHORIZED,
            "Bearer credential required",
        ))
}
