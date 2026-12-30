//! Single-owner installation. Pairing grants content access, never device management.
use ash_cloud_auth::{Credentials, Pairing, PairingError, new_token, valid_token};
pub use ash_cloud_storage::devices::Device;
use ash_cloud_storage::{self as storage, Db, now};

#[derive(Clone)]
pub struct Accounts {
    db: Db,
    keys: Credentials,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Pairing(#[from] PairingError),
    #[error(transparent)]
    Storage(#[from] storage::Error),
    #[error("Expected a device name of 1 to 64 characters")]
    InvalidLabel,
}

/// Returned only on successful redemption. The bearer never enters storage.
pub struct Grant {
    pub id: String,
    pub token: String,
}

impl Accounts {
    pub fn new(db: Db, keys: Credentials) -> Self {
        Self { db, keys }
    }

    pub fn is_master(&self, token: &str) -> bool {
        self.keys.is_master(token)
    }

    pub async fn authorize(&self, token: &str) -> storage::Result<bool> {
        if !valid_token(token) {
            return Ok(false);
        }
        if self.is_master(token) {
            return Ok(true);
        }
        let verifier = self.keys.verifier(token);
        self.db
            .run(move |tx| tx.device_authorized(&verifier, now()))
            .await
    }

    pub async fn pair(&self, pairing: &Pairing, code: &str) -> Result<Grant, Error> {
        pairing.consume(code)?;
        let token = new_token();
        let verifier = self.keys.verifier(&token);
        let id = self
            .db
            .run(move |tx| tx.pair_device(&verifier, now()))
            .await?;
        Ok(Grant { id, token })
    }

    pub async fn devices(&self) -> storage::Result<Vec<Device>> {
        self.db.run(|tx| tx.devices()).await
    }

    pub async fn rename(&self, id: String, name: String) -> Result<(), Error> {
        let label = name.trim();
        if label.is_empty() || label.chars().count() > 64 || name.chars().any(char::is_control) {
            return Err(Error::InvalidLabel);
        }
        let label = label.to_owned();
        self.db.run(move |tx| tx.label_device(&id, &label)).await?;
        Ok(())
    }

    pub async fn revoke(&self, id: String) -> storage::Result<()> {
        self.db.run(move |tx| tx.revoke_device(&id)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_grant_can_be_named_and_revoked_but_never_becomes_master() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::open(&tmp.path().join("cloud.sqlite3")).unwrap();
        let accounts = Accounts::new(db, Credentials::new(new_token()).unwrap());
        let pairing = Pairing::new("ca".into(), "leaf".into());
        let code = pairing.issue().unwrap().replace('-', "");
        let grant = accounts.pair(&pairing, &code).await.unwrap();
        assert!(accounts.pair(&pairing, &code).await.is_err());
        assert!(accounts.authorize(&grant.token).await.unwrap());
        assert!(!accounts.is_master(&grant.token));
        assert!(
            accounts
                .rename(grant.id.clone(), "a\nb".into())
                .await
                .is_err()
        );
        accounts
            .rename(grant.id.clone(), " Work ".into())
            .await
            .unwrap();
        assert_eq!(accounts.devices().await.unwrap()[0].label, "Work");
        accounts.revoke(grant.id).await.unwrap();
        assert!(!accounts.authorize(&grant.token).await.unwrap());
    }
}
