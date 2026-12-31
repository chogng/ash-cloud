//! Installation credentials and pairing proofs. No database or HTTP dependencies.
mod pairing;
use hmac::{Hmac, Mac};
pub use pairing::{Pairing, PairingError, verify_challenge};
use sha2::Sha256;
use std::sync::Arc;
use subtle::ConstantTimeEq;

pub fn new_token() -> String {
    hex::encode(rand::random::<[u8; 32]>())
}

pub fn valid_token(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn bearer(header: &str) -> Option<&str> {
    header.strip_prefix("Bearer ").filter(|s| valid_token(s))
}

#[derive(Clone)]
pub struct Credentials(Arc<str>);
impl Credentials {
    pub fn new(master: String) -> Option<Self> {
        valid_token(&master).then(|| Self(master.into()))
    }
    pub fn is_master(&self, token: &str) -> bool {
        bool::from(self.0.as_bytes().ct_eq(token.as_bytes()))
    }
    pub fn execution_verifier(&self, token: &str) -> String {
        mac(&self.0, &format!("ash-cloud-execution-v1\n{token}"))
    }

    /// Changing the master key invalidates every device verifier.
    pub fn verifier(&self, token: &str) -> String {
        mac(&self.0, &format!("ash-cloud-device-v1\n{token}"))
    }
}

fn mac(key: &str, data: &str) -> String {
    let mut hmac =
        Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC accepts any key size");
    hmac.update(data.as_bytes());
    hex::encode(hmac.finalize().into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tokens_and_verifiers_are_installation_specific() {
        let secret = new_token();
        let keys = Credentials::new(secret.clone()).unwrap();
        let other = Credentials::new(new_token()).unwrap();
        let device = new_token();
        assert!(keys.is_master(&secret) && !keys.is_master(&device));
        assert_ne!(keys.verifier(&device), other.verifier(&device));
        assert!(bearer(&format!("Bearer {device}")).is_some());
        assert!(bearer("Bearer short").is_none());
        assert!(bearer(&format!("Basic {secret}")).is_none());
    }
}
