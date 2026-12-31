//! Single-owner installation. Pairing grants content access, never device management.
use ash_cloud_auth::{Credentials, Pairing, PairingError, new_token, valid_token};
use ash_cloud_protocol::execution::Device as Identity;
pub use ash_cloud_storage::devices::Device;
use ash_cloud_storage::{self as storage, Actor, Db, now};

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
        Self {
            db: db.as_actor(Actor::Master),
            keys,
        }
    }

    pub fn is_master(&self, token: &str) -> bool {
        self.keys.is_master(token)
    }

    pub async fn authorize(&self, token: &str) -> storage::Result<bool> {
        Ok(self.identify(token).await?.is_some())
    }

    pub async fn identify(&self, token: &str) -> storage::Result<Option<Actor>> {
        if !valid_token(token) {
            return Ok(None);
        }
        if self.is_master(token) {
            return Ok(Some(Actor::Master));
        }
        let verifier = self.keys.verifier(token);
        let device = self
            .db
            .run(move |tx| tx.device_authorized(&verifier, now()))
            .await?;
        Ok(device.map(Actor::Device))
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

    /// Separate verifier domains keep execution identities out of all content
    /// endpoints and keep ordinary paired credentials out of the relay.
    pub async fn enroll(&self, pairing: &Pairing, code: &str) -> Result<Grant, Error> {
        let enrollment = pairing.consume_device(code)?;
        let token = new_token();
        let verifier = self.keys.execution_verifier(&token);
        let id = self
            .db
            .run(move |tx| {
                let id = tx.pair_device(&verifier, now())?;
                tx.enroll_device(&id, &enrollment.account, &enrollment.name)?;
                Ok(id)
            })
            .await?;
        Ok(Grant { id, token })
    }

    pub async fn execution_device(&self, token: &str) -> storage::Result<Option<Identity>> {
        if !valid_token(token) || self.is_master(token) {
            return Ok(None);
        }
        let verifier = self.keys.execution_verifier(token);
        self.db
            .run(move |tx| {
                let Some(id) = tx.device_authorized(&verifier, now())? else {
                    return Ok(None);
                };
                let (account, name) = tx.device_account(&id)?;
                Ok(Some(Identity { id, account, name }))
            })
            .await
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
    async fn execution_invitations_bind_an_account_without_content_authority() {
        use ash_cloud_protocol::execution::Enrollment;
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("cloud.sqlite3")).unwrap();
        let master = new_token();
        let accounts = Accounts::new(db, Credentials::new(master.clone()).unwrap());
        let pairing = Pairing::new("ca".into(), "leaf".into());
        let regular = pairing.issue().unwrap().replace('-', "");
        assert!(accounts.enroll(&pairing, &regular).await.is_err());
        let content = accounts.pair(&pairing, &regular).await.unwrap();
        for token in [&master, &content.token] {
            assert!(accounts.execution_device(token).await.unwrap().is_none());
        }
        let issue = |account: &str| {
            pairing
                .issue_device(Enrollment {
                    account: account.into(),
                    name: "mac".into(),
                })
                .unwrap()
                .replace('-', "")
        };
        let code = issue("studio");
        assert!(accounts.pair(&pairing, &code).await.is_err());
        let grant = accounts.enroll(&pairing, &code).await.unwrap();
        assert!(accounts.enroll(&pairing, &code).await.is_err());
        assert!(!accounts.authorize(&grant.token).await.unwrap());
        assert!(matches!(
            accounts.enroll(&pairing, &issue("studio")).await,
            Err(Error::Storage(storage::Error::DeviceNameTaken))
        ));
        assert_eq!(accounts.devices().await.unwrap().len(), 2);
        accounts
            .rename(grant.id.clone(), "other/mac".into())
            .await
            .unwrap();
        let me = accounts
            .execution_device(&grant.token)
            .await
            .unwrap()
            .unwrap();
        assert_eq!((me.account.as_str(), me.name.as_str()), ("studio", "mac"));
        accounts.enroll(&pairing, &issue("other")).await.unwrap();
        accounts.revoke(grant.id.clone()).await.unwrap();
        assert!(
            accounts
                .execution_device(&grant.token)
                .await
                .unwrap()
                .is_none()
        );
        let replacement = accounts.enroll(&pairing, &issue("studio")).await.unwrap();
        assert_ne!(replacement.id, grant.id);
    }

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
        let actor = accounts.identify(&grant.token).await.unwrap().unwrap();
        assert_eq!(actor, Actor::Device(grant.id.clone()));
        accounts
            .db
            .as_actor(actor)
            .run(|tx| tx.add_file("doc", "hidden", b"body", 1))
            .await
            .unwrap();
        accounts.revoke(grant.id.clone()).await.unwrap();
        accounts
            .db
            .run(move |tx| {
                tx.pair_device("unrelated", 2)?;
                let audit = tx.audit_entries(None, Some(&grant.id), 10)?;
                assert_eq!(
                    audit
                        .iter()
                        .map(|e| (e.action.as_str(), e.actor.as_str()))
                        .collect::<Vec<_>>(),
                    [
                        ("device.revoke", "master"),
                        ("file.upload", "device"),
                        ("device.rename", "master"),
                        ("device.pair", "pairing")
                    ]
                );
                assert_eq!(audit[1].device_id.as_ref(), Some(&grant.id));
                assert_eq!(audit[1].target.as_deref(), Some("doc"));
                assert_eq!(
                    tx.audit_entries(Some(audit[1].id), Some(&grant.id), 1)?[0].action,
                    "device.rename"
                );
                Ok(())
            })
            .await
            .unwrap();
        assert!(!accounts.authorize(&grant.token).await.unwrap());
    }
}
