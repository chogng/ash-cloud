use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;
pub(crate) type Result<T> = std::result::Result<T, ApiError>;

#[derive(Debug)]
pub(crate) struct ApiError(pub(crate) StatusCode, pub(crate) &'static str);
impl ApiError {
    pub(crate) fn bad(message: &'static str) -> Self {
        Self(StatusCode::BAD_REQUEST, message)
    }
    pub(crate) fn missing() -> Self {
        Self(StatusCode::NOT_FOUND, "Not found")
    }
    pub(crate) fn conflict() -> Self {
        Self(StatusCode::CONFLICT, "Version conflict")
    }
    pub(crate) fn large() -> Self {
        Self(StatusCode::PAYLOAD_TOO_LARGE, "Upload too large")
    }
    pub(crate) fn internal() -> Self {
        Self(StatusCode::INTERNAL_SERVER_ERROR, "Storage error")
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error":self.1}))).into_response()
    }
}
impl From<ash_cloud_storage::Error> for ApiError {
    fn from(error: ash_cloud_storage::Error) -> Self {
        if matches!(error, ash_cloud_storage::Error::DeviceNameTaken) {
            return Self(
                StatusCode::CONFLICT,
                "Device name already in use in this account",
            );
        }
        if matches!(error, ash_cloud_storage::Error::ActiveRelease) {
            return Self(StatusCode::CONFLICT, "Cannot delete the active release");
        }
        if matches!(error, ash_cloud_storage::Error::Full) {
            return Self(
                StatusCode::INSUFFICIENT_STORAGE,
                "Storage quota or disk reserve reached",
            );
        }
        if matches!(error, ash_cloud_storage::Error::Missing) {
            return Self::missing();
        }
        eprintln!("Storage error: {error}");
        Self::internal()
    }
}
impl From<axum::extract::multipart::MultipartError> for ApiError {
    fn from(error: axum::extract::multipart::MultipartError) -> Self {
        Self(error.status(), "Invalid multipart upload")
    }
}
impl From<crate::InvalidLifetime> for ApiError {
    fn from(_: crate::InvalidLifetime) -> Self {
        Self::bad("ttl must be 0 to 31536000 seconds")
    }
}
