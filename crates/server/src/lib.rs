//! In-process Ash Cloud server. Only startup and local lifecycle state are public.
mod admin;
pub mod backup;
mod http;
mod runtime;
use ash_cloud_storage as storage;

use ash_cloud_accounts::Accounts;
pub use ash_cloud_collaboration::TOKEN as COLLABORATION_TOKEN;
use ash_cloud_share::WriteLimits;
use http::{ApiError, Result};
pub use runtime::{instance, start, start_mobile_relay, start_mobile_web};
use serde::Deserialize;
use std::sync::Arc;
use storage::Db;

use ash_cloud_protocol::{InvalidLifetime, MAX_UPLOAD, MIB};

#[derive(Clone)]
struct App {
    db: Db,
    collaboration: ash_cloud_collaboration::Collaboration,
    maintenance: Arc<admin::maintenance::Maintenance>,
    network: Arc<runtime::Network>,
    accounts: Accounts,
    execution: http::execution::Hub,
    limits: Arc<WriteLimits>,
    uploads: Arc<tokio::sync::Semaphore>,
}

impl App {
    fn origin(&self, port: u16) -> String {
        let scheme = if self.network.tls.is_some() {
            "https"
        } else {
            "http"
        };
        format!("{scheme}://{}:{port}", self.network.ip)
    }
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.origin(self.network.port))
    }
}

#[derive(Deserialize)]
struct Lifetime {
    ttl: Option<i64>,
}
