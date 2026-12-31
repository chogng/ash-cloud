//! Contracts shared by independent adapters. No service implementations or credentials live here.
use anyhow::Result;
#[cfg(feature = "calls")]
pub use ash_call_contract::{CallSnapshot, MediaState};
#[cfg(feature = "channels")]
pub use ash_collab_contract::channels::{ChannelMember, ChannelRole};
use async_trait::async_trait;
#[cfg(feature = "http")]
mod http;
#[cfg(feature = "http")]
pub use http::*;
#[cfg(any(feature = "channels", feature = "calls"))]
use sqlx::SqliteConnection;
#[cfg(feature = "calls")]
use std::sync::Arc;
#[cfg(feature = "calls")]
use tokio::sync::Mutex;

/// Membership is revalidated inside the same transaction that reads or
/// modifies a meeting. A grant alone never authorizes transcript access.
#[cfg(feature = "channels")]
#[async_trait]
pub trait ChannelAccess: Sync + Send {
    async fn grant(&self, token: &str, space: String, channel: String) -> Result<String>;
    async fn identity(
        &self,
        tx: &mut SqliteConnection,
        token: &str,
    ) -> Result<(String, ChannelMember)>;
    async fn members(&self, tx: &mut SqliteConnection, call: &str) -> Result<Vec<ChannelMember>>;
}

/// The call store owns its schema, including rotation in the withdrawal transaction.
#[cfg(feature = "calls")]
#[async_trait]
pub trait CallAccess: Sync + Send {
    async fn read(&self, credential: &str) -> Result<CallSnapshot>;
    fn operation_lock(&self, key: &str) -> Result<Arc<Mutex<()>>>;
    async fn snapshot(&self, tx: &mut SqliteConnection, id: &str) -> Result<CallSnapshot>;
    async fn rotate(&self, tx: &mut SqliteConnection, call: CallSnapshot) -> Result<()>;
}

#[derive(Debug)]
pub enum OpenError {
    Denied,
    Storage,
    Unavailable,
}
#[async_trait]
pub trait OpenCall: Send + Sync {
    async fn open_channel(&self, credential: &str) -> Result<(), OpenError>;
}

#[async_trait]
pub trait CallEvents: Sync + Send {
    async fn register(
        &self,
        call: &str,
        epoch: u64,
        participant: &str,
        member: &str,
        microphone: bool,
    ) -> Result<()>;
    async fn finish(&self, call: &str) -> Result<()>;
}

pub struct Participant {
    pub identity: String,
    pub microphones: Vec<String>,
}

/// Never expose a ticket via Debug or a generic status serializer.
pub struct Ticket {
    pub participant_id: String,
    pub server_url: String,
    pub token: String,
    pub expires_at: u64,
}

#[async_trait]
pub trait CallMedia: Send + Sync {
    async fn create_room(&self, room: &str) -> Result<()>;
    async fn delete_room(&self, room: &str) -> Result<()>;
    async fn join(
        &self,
        room: &str,
        participant: &str,
        microphone: bool,
        screen: bool,
    ) -> Result<Ticket>;
}

#[async_trait]
pub trait RecorderMedia: Send + Sync {
    async fn prepare(&self) -> Result<()>;
    async fn participants(&self, room: &str) -> Result<Vec<Participant>>;
    fn recorder(&self, room: &str, bot: &str) -> Result<Ticket>;
    async fn remove(&self, room: &str, bot: &str) -> Result<()>;
    async fn subscribe(&self, room: &str, bot: &str, tracks: Vec<String>) -> Result<()>;
}
