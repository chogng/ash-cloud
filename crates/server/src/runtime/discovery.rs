//! A scoped LAN hint only. The client still verifies HTTPS and asks the user to select a server.
use std::net::{Ipv4Addr, SocketAddr};
use tokio::net::UdpSocket;

const GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 77, 76);
const PORT: u16 = 48876;

fn reply(packet: &[u8], port: u16) -> Option<String> {
    let nonce = std::str::from_utf8(packet)
        .ok()?
        .strip_prefix("ASH-CLOUD/1 DISCOVER ")?;
    if nonce.len() != 32 || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("ASH-CLOUD/1 {nonce} {port}"))
}

pub async fn listen(ip: Ipv4Addr, port: u16) -> std::io::Result<()> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT)).await?;
    socket.join_multicast_v4(GROUP, ip)?;
    // Unicast from the selected address, even on multi-homed hosts.
    let sender = UdpSocket::bind((ip, 0)).await?;
    sender.set_ttl(1)?;
    // Winsock reports an error on a truncated datagram. Ignore oversized
    // requests without terminating discovery for subsequent clients.
    let mut buffer = vec![0u8; 65_535];
    loop {
        let (size, peer) = socket.recv_from(&mut buffer).await?;
        if size <= 128
            && let SocketAddr::V4(addr) = peer
            && addr.ip().is_private()
            && addr.port() >= 1024
            && let Some(message) = reply(&buffer[..size], port)
        {
            let _ = sender.send_to(message.as_bytes(), peer).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replies_only_to_exact_versioned_requests() {
        assert_eq!(
            reply(
                b"ASH-CLOUD/1 DISCOVER 0123456789abcdef0123456789abcdef",
                8976
            )
            .unwrap(),
            "ASH-CLOUD/1 0123456789abcdef0123456789abcdef 8976"
        );
        for bad in [
            "",
            "ASH-CLOUD/2 DISCOVER 0123456789abcdef0123456789abcdef",
            "ASH-CLOUD/1 DISCOVER 0123456789abcdef0123456789abcdef ",
            "ASH-CLOUD/1 DISCOVER 0123456789abcdef0123456789abcdeg",
        ] {
            assert!(reply(bad.as_bytes(), 8876).is_none());
        }
    }
}
