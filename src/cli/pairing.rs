//! Render desktop invites for the interactive CLI. Never put them in service.log or discovery.
use anyhow::{Context, Result};
use ash_cloud_protocol::{CODE_LIFETIME, PairingInvite};
use qrcode::{QrCode, render::unicode::Dense1x2};
use std::{
    io::{self, IsTerminal},
    net::Ipv4Addr,
};

fn render(invite: &PairingInvite) -> Result<String> {
    Ok(QrCode::new(invite.encode())?
        .render::<Dense1x2>()
        .quiet_zone(true)
        .build())
}

pub(super) fn display(ip: Ipv4Addr, port: u16, code: &str, force_qr: bool) -> Result<()> {
    let normalized = code.replace('-', "");
    let invite = PairingInvite::new(ip, port, &normalized)
        .filter(|_| code.len() == 23)
        .context("Invalid pairing response")?;
    let interactive = io::stdout().is_terminal();
    if interactive || force_qr {
        println!(
            "Pair a trusted device with {} (admin access)",
            invite.origin()
        );
        let qr = render(&invite)?;
        for line in qr.lines() {
            if interactive
                && std::env::var_os("NO_COLOR").is_none()
                && std::env::var("TERM").as_deref() != Ok("dumb")
            {
                println!("\x1b[30;107m{line}\x1b[0m");
            } else {
                println!("{line}");
            }
        }
    }
    println!(
        "Pairing code: {code}  (one use, {} minutes)",
        CODE_LIFETIME.as_secs() / 60
    );
    println!("In Ash, open Settings > Ash Cloud and use the QR image or enter the code.");
    println!("Run ash-cloud pair to get a new code.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fits_a_small_terminal_with_quiet_zone() {
        let invite = PairingInvite::new(
            Ipv4Addr::new(192, 168, 255, 254),
            65534,
            "Z0123456789ABCDEFGHJ",
        )
        .unwrap();
        let rendered = render(&invite).unwrap();
        assert!(rendered.lines().count() <= 21);
        assert!(rendered.lines().all(|line| line.chars().count() <= 42
            && line.starts_with("    ")
            && line.ends_with("    ")));
        assert!(rendered.lines().take(2).all(|line| line.trim().is_empty()));
        assert!(!rendered.trim().is_empty());
    }
}
