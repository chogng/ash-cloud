//! Discovery is unauthenticated. The desktop verifies the TLS leaf and the
//! installation CA against a one-time secret before sending anything private.
use super::mac;
use ash_cloud_protocol::execution::Enrollment;
use ash_cloud_protocol::{CODE_ALPHABET, CODE_LENGTH, CODE_LIFETIME, proof_message};
use std::{sync::Mutex, time::Instant};
use subtle::ConstantTimeEq;

#[derive(Debug, thiserror::Error)]
pub enum PairingError {
    #[error("Invalid or expired pairing code")]
    Denied,
    #[error("Pairing unavailable")]
    Unavailable,
}
type Result<T> = std::result::Result<T, PairingError>;

pub struct Pairing {
    ca: String,
    leaf: String,
    pending: Mutex<Option<Code>>,
}

struct Code {
    enrollment: Option<Enrollment>,
    value: String,
    expires: Instant,
    attempts: u8,
}

impl Pairing {
    pub fn new(ca: String, leaf: String) -> Self {
        Self {
            ca,
            leaf,
            pending: Mutex::default(),
        }
    }

    pub fn ca(&self) -> &str {
        &self.ca
    }

    pub fn issue(&self) -> Result<String> {
        self.issue_code(None)
    }

    pub fn issue_device(&self, enrollment: Enrollment) -> Result<String> {
        if !enrollment.valid() {
            return Err(PairingError::Denied);
        }
        self.issue_code(Some(enrollment))
    }

    fn issue_code(&self, enrollment: Option<Enrollment>) -> Result<String> {
        // The public proof can be checked offline. Use 100 random bits, never a numeric PIN.
        let value: String = rand::random::<[u8; CODE_LENGTH]>()
            .into_iter()
            .map(|b| CODE_ALPHABET[(b & 31) as usize] as char)
            .collect();
        let display = format!(
            "{}-{}-{}-{}",
            &value[..5],
            &value[5..10],
            &value[10..15],
            &value[15..]
        );
        *self.pending.lock().map_err(|_| PairingError::Unavailable)? = Some(Code {
            enrollment,
            value,
            expires: Instant::now() + CODE_LIFETIME,
            attempts: 5,
        });
        Ok(display)
    }

    pub fn pending(&self) -> Result<bool> {
        let pending = self.pending.lock().map_err(|_| PairingError::Unavailable)?;
        Ok(pending
            .as_ref()
            .is_some_and(|code| code.expires > Instant::now()))
    }

    pub fn cancel(&self) -> Result<()> {
        *self.pending.lock().map_err(|_| PairingError::Unavailable)? = None;
        Ok(())
    }

    pub fn proof(&self, origin: &str) -> Result<String> {
        let pending = self.pending.lock().map_err(|_| PairingError::Unavailable)?;
        let code = pending
            .as_ref()
            .filter(|code| code.expires > Instant::now())
            .ok_or(PairingError::Denied)?;
        Ok(mac(
            &code.value,
            &proof_message(origin, &self.leaf, &self.ca),
        ))
    }

    pub fn consume(&self, value: &str) -> Result<()> {
        self.consume_code(value, false).map(|_| ())
    }

    pub fn consume_device(&self, value: &str) -> Result<Enrollment> {
        self.consume_code(value, true)?.ok_or(PairingError::Denied)
    }

    fn consume_code(&self, value: &str, device: bool) -> Result<Option<Enrollment>> {
        let mut pending = self.pending.lock().map_err(|_| PairingError::Unavailable)?;
        let mut code = pending
            .take()
            .filter(|code| code.expires > Instant::now())
            .ok_or(PairingError::Denied)?;
        if code.enrollment.is_some() != device {
            *pending = Some(code);
            return Err(PairingError::Denied);
        }
        if bool::from(code.value.as_bytes().ct_eq(value.as_bytes())) {
            return Ok(code.enrollment);
        }
        code.attempts -= 1;
        if code.attempts > 0 {
            *pending = Some(code);
        }
        Err(PairingError::Denied)
    }
}

/// Authenticate the anonymous challenge with the out-of-band code before
/// trusting its CA. Redemption still requires a fresh, verified TLS connection.
pub fn verify_challenge(code: &str, origin: &str, leaf: &str, ca: &str, proof: &str) -> bool {
    let expected = mac(code, &proof_message(origin, leaf, ca));
    bool::from(expected.as_bytes().ct_eq(proof.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_expire_rotate_and_work_only_once() {
        let pairing = Pairing::new("ca".into(), "leaf".into());
        assert!(pairing.proof("origin").is_err());
        let first = pairing.issue().unwrap().replace('-', "");
        let second = pairing.issue().unwrap().replace('-', "");
        assert_ne!(
            pairing.proof("origin").unwrap(),
            pairing.proof("other").unwrap()
        );
        assert!(pairing.consume(&first).is_err());
        pairing.consume(&second).unwrap();
        assert!(pairing.consume(&second).is_err());
        assert!(pairing.proof("origin").is_err());
        let next = pairing.issue().unwrap().replace('-', "");
        for _ in 0..5 {
            assert!(pairing.consume("wrong").is_err());
        }
        assert!(pairing.consume(&next).is_err());
        let last = pairing.issue().unwrap().replace('-', "");
        pairing.pending.lock().unwrap().as_mut().unwrap().expires = Instant::now();
        assert!(pairing.proof("origin").is_err());
        assert!(pairing.consume(&last).is_err());
    }

    #[test]
    fn administrator_can_cancel_a_pending_invite() {
        let pairing = Pairing::new("ca".into(), "leaf".into());
        assert!(!pairing.pending().unwrap());
        let code = pairing.issue().unwrap().replace('-', "");
        assert!(pairing.pending().unwrap());
        pairing.cancel().unwrap();
        assert!(!pairing.pending().unwrap());
        assert!(pairing.consume(&code).is_err());
    }
}
