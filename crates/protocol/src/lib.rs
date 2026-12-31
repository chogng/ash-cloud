//! Common v1 limits, link lifetimes and the LAN pairing contract. No storage, network or UI dependencies.
pub mod execution;
use std::{net::Ipv4Addr, time::Duration};

pub const MIB: usize = 1024 * 1024;
pub const MAX_UPLOAD: usize = 64 * MIB;
pub const MAX_SITE_FILES: usize = 2048;
pub const MAX_TTL_SECONDS: i64 = 31_536_000;
pub const DEFAULT_TTL_SECONDS: i64 = 604_800;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidLifetime;

impl std::fmt::Display for InvalidLifetime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ttl must be 0 to {MAX_TTL_SECONDS} seconds")
    }
}
impl std::error::Error for InvalidLifetime {}

pub fn deadline(ttl: Option<i64>, now: i64) -> Result<Option<i64>, InvalidLifetime> {
    match ttl.unwrap_or(DEFAULT_TTL_SECONDS) {
        0 => Ok(None),
        seconds @ 1..=MAX_TTL_SECONDS => now
            .checked_add(seconds * 1000)
            .map(Some)
            .ok_or(InvalidLifetime),
        _ => Err(InvalidLifetime),
    }
}

pub const CODE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
pub const CODE_LENGTH: usize = 20;
pub const CODE_LIFETIME: Duration = Duration::from_secs(300);
const PREFIX: &str = "ASH-CLOUD/1/PAIR/";

/// Secrets are deliberately excluded from Debug, Display and URL handling.
pub struct PairingInvite {
    ip: Ipv4Addr,
    port: u16,
    code: String,
}

impl PairingInvite {
    pub fn new(ip: Ipv4Addr, port: u16, code: &str) -> Option<Self> {
        if !ip.is_private()
            || !(1024..65535).contains(&port)
            || code.len() != CODE_LENGTH
            || !code.bytes().all(|b| CODE_ALPHABET.contains(&b))
        {
            return None;
        }
        Some(Self {
            ip,
            port,
            code: code.to_owned(),
        })
    }

    pub fn encode(&self) -> String {
        format!("{PREFIX}{}:{}/{}", self.ip, self.port, self.code)
    }

    pub fn decode(payload: &str) -> Option<Self> {
        if payload.len() > 64 {
            return None;
        }
        let (host, code) = payload.strip_prefix(PREFIX)?.split_once('/')?;
        let (ip, port) = host.split_once(':')?;
        let invite = Self::new(ip.parse().ok()?, port.parse().ok()?, code)?;
        (invite.encode() == payload).then_some(invite)
    }

    pub fn origin(&self) -> String {
        format!("https://{}:{}", self.ip, self.port)
    }
    pub fn code(&self) -> &str {
        &self.code
    }
}

pub fn proof_message(origin: &str, leaf_sha256: &str, ca_pem: &str) -> String {
    format!("ash-cloud-pair-v1\n{origin}\n{leaf_sha256}\n{ca_pem}")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_and_share_deadlines_use_the_same_limits() {
        assert_eq!(deadline(None, 123), Ok(Some(604_800_123)));
        assert_eq!(deadline(Some(0), 123), Ok(None));
        assert_eq!(deadline(Some(31_536_000), 0), Ok(Some(31_536_000_000)));
        assert!(deadline(Some(-1), 0).is_err());
        assert!(deadline(Some(31_536_001), 0).is_err());
        assert!(deadline(Some(1), i64::MAX).is_err());
    }

    const EXAMPLE: &str = "ASH-CLOUD/1/PAIR/192.168.1.10:8876/0123456789ABCDEFGHJK";

    #[test]
    fn canonical_v1_invite() {
        let invite = PairingInvite::decode(EXAMPLE).unwrap();
        assert_eq!(invite.encode(), EXAMPLE);
        assert_eq!(invite.origin(), "https://192.168.1.10:8876");
        assert_eq!(invite.code(), "0123456789ABCDEFGHJK");
    }

    #[test]
    fn reject_ambiguous_or_non_lan_targets() {
        for bad in [
            "example.com:8876",
            "127.0.0.1:8876",
            "203.0.113.1:8876",
            "192.168.0.1:65535",
            "10.0.0.1:443",
            "10.0.0.1:08876",
            "10.0.0.1:8876@other",
            "10.1:8876",
        ] {
            assert!(PairingInvite::decode(&EXAMPLE.replace("192.168.1.10:8876", bad)).is_none());
        }
        for bad in [
            EXAMPLE.replace("/1/", "/2/"),
            EXAMPLE.replace('K', "I"),
            EXAMPLE.replace('K', ""),
            format!("{EXAMPLE}\n"),
            EXAMPLE.to_lowercase(),
        ] {
            assert!(PairingInvite::decode(&bad).is_none());
        }
    }
}
