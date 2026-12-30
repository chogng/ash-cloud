//! Authorization, retry windows and version rules run in one storage transaction.
use super::snapshot;
use crate::Error;
use ash_cloud_protocol::deadline as expiry_for;
use ash_cloud_storage::{
    Db, Tx, digest, now,
    shares::{Record, Snapshot},
};
use regex::Regex;
use std::sync::LazyLock;

pub const SHARE_LIMIT: i64 = 512 * 1024 * 1024;
const WINDOW: i64 = 900_000;
static ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^[1-9][0-9]{12}-[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$",
    )
    .unwrap()
});

pub struct ShareId {
    value: String,
    issued: i64,
}

impl ShareId {
    pub fn parse(value: String) -> Result<Self, Error> {
        if !ID.is_match(&value) {
            return Err(Error::Missing);
        }
        let issued = value[..13].parse().map_err(|_| Error::Missing)?;
        Ok(Self { value, issued })
    }
}

pub enum Action {
    Inspect,
    Revoke,
    Renew {
        matched: Option<String>,
        ttl: Option<i64>,
    },
    Publish {
        matched: Option<String>,
        reader: Option<String>,
        ttl: Option<i64>,
        snapshot: snapshot::Snapshot,
    },
}

pub struct Change {
    pub id: ShareId,
    pub private: bool,
    pub owner: String,
    pub admin: bool,
    pub action: Action,
}

pub struct Metadata {
    pub version: String,
    pub created: i64,
    pub expires: Option<i64>,
}
pub enum Outcome {
    Deleted,
    Current(Metadata),
    Created(Metadata),
}

fn live(record: &Record, time: i64) -> Option<Metadata> {
    if record.expires.is_some_and(|t| t <= time) {
        return None;
    }
    Some(Metadata {
        version: record.validator()?,
        created: record.created,
        expires: record.expires,
    })
}

impl Change {
    pub async fn execute(self, db: &Db) -> Result<Outcome, Error> {
        db.transaction(move |tx| self.apply(tx, now())).await
    }

    fn apply(self, tx: &Tx<'_>, time: i64) -> Result<Outcome, Error> {
        let id = &self.id.value;
        let deadline = self.id.issued + WINDOW;
        let current = tx.share(id)?;
        if let Some(record) = &current {
            if record.private != self.private {
                return Err(Error::Missing);
            }
            let can_manage =
                self.admin && !self.private && !matches!(self.action, Action::Publish { .. });
            if record.owner != self.owner && !can_manage {
                return Err(Error::Forbidden);
            }
        }
        let existing = current.as_ref().and_then(|r| live(r, time));
        if matches!(self.action, Action::Inspect) {
            return existing.map(Outcome::Current).ok_or(Error::Missing);
        }
        let outside_window =
            self.id.issued > time + 300_000 || (current.is_none() && time >= deadline);
        if matches!(self.action, Action::Revoke) {
            if !outside_window {
                tx.revoke_share(id, self.private, &self.owner, time, deadline)?;
            }
            return Ok(Outcome::Deleted);
        }
        if outside_window || (current.is_some() && existing.is_none()) {
            return Err(Error::Gone);
        }
        match self.action {
            Action::Renew { matched, ttl } => {
                let mut metadata = existing.ok_or(Error::Gone)?;
                if matched.as_ref() != Some(&metadata.version) {
                    return Err(Error::Conflict);
                }
                if ttl.is_none() {
                    return Err(Error::MissingLifetime);
                }
                metadata.expires = expiry_for(ttl, time)?;
                metadata.version = tx.set_share_expiry(id, metadata.expires)?;
                Ok(Outcome::Current(metadata))
            }
            Action::Publish {
                matched,
                reader,
                ttl,
                snapshot,
            } => {
                if self.private != reader.is_some() || reader.as_ref() == Some(&self.owner) {
                    return Err(Error::InvalidReader);
                }
                if self.private && snapshot.kind != "chat" {
                    return Err(Error::Unsupported);
                }
                let expiry = expiry_for(ttl, time)?;
                let (created, expires) = if let (Some(record), Some(meta)) = (&current, existing) {
                    if record.reader == reader
                        && record.version.as_ref() == Some(&digest(&snapshot.bytes))
                    {
                        return Ok(Outcome::Current(meta));
                    }
                    if record.kind.as_deref() != Some("pages")
                        || snapshot.kind != "pages"
                        || matched.as_ref() != Some(&meta.version)
                    {
                        return Err(Error::Conflict);
                    }
                    (meta.created, meta.expires)
                } else {
                    if matched.is_some() {
                        return Err(Error::Conflict);
                    }
                    (time, expiry)
                };
                if tx.other_share_bytes(id, time)? + snapshot.bytes.len() as i64 > SHARE_LIMIT {
                    return Err(Error::Full);
                }
                let version = tx.put_share(Snapshot {
                    id,
                    private: self.private,
                    owner: &self.owner,
                    reader: reader.as_deref(),
                    created,
                    expires,
                    deadline,
                    kind: snapshot.kind,
                    title: &snapshot.title,
                    bytes: &snapshot.bytes,
                })?;
                let meta = Metadata {
                    version,
                    created,
                    expires,
                };
                Ok(if current.is_some() {
                    Outcome::Current(meta)
                } else {
                    Outcome::Created(meta)
                })
            }
            Action::Inspect | Action::Revoke => {
                unreachable!("reads and revocations are handled before the expiry check")
            }
        }
    }
}
