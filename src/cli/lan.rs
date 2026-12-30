use anyhow::{Context, Result};
use std::net::{IpAddr, Ipv4Addr, UdpSocket};

// A UDP connect asks the OS for its preferred route without sending a packet.
// Also enumerate interfaces so an offline Wi-Fi LAN works without a gateway.
pub fn detect_lan() -> Result<Ipv4Addr> {
    let route = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|socket| {
            socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9))?;
            socket.local_addr()
        })
        .ok()
        .map(|addr| addr.ip());
    let interfaces = match if_addrs::get_if_addrs() {
        Ok(interfaces) => interfaces,
        // Some Windows networking providers cannot enumerate adapters.
        Err(error) => {
            if let Some(IpAddr::V4(ip)) = route
                && ip.is_private()
            {
                return Ok(ip);
            }
            return Err(error)
                .context("Could not list network adapters. Specify --lan <IP> or --local");
        }
    };
    let candidates = interfaces.into_iter().filter_map(|interface| {
        let IpAddr::V4(ip) = interface.ip() else {
            return None;
        };
        (interface.is_oper_up() && !interface.is_p2p).then_some((interface.name, ip))
    });
    select_lan(candidates, route).context("No active private LAN IPv4 address. Connect to a LAN, specify --lan <IP>, or use --local for loopback only")
}

fn select_lan(
    candidates: impl Iterator<Item = (String, Ipv4Addr)>,
    route: Option<IpAddr>,
) -> Option<Ipv4Addr> {
    candidates
        .filter(|(_, ip)| ip.is_private())
        .min_by_key(|(name, ip)| {
            let name = name.to_ascii_lowercase();
            let virtual_adapter = [
                "utun",
                "tun",
                "tap",
                "wg",
                "tailscale",
                "docker",
                "bridge",
                "br-",
                "virbr",
                "vmnet",
                "veth",
                "vbox",
                "vpn",
                "zt",
            ]
            .iter()
            .any(|prefix| name.starts_with(prefix));
            (virtual_adapter, route != Some(IpAddr::V4(*ip)), *ip)
        })
        .map(|(_, ip)| ip)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prefer_real_lan_then_route_and_support_offline_networks() {
        let wifi = Ipv4Addr::new(192, 168, 2, 7);
        let eth = Ipv4Addr::new(10, 0, 1, 2);
        let vpn = Ipv4Addr::new(10, 0, 0, 1);
        let list = || {
            [
                ("en0".into(), wifi),
                ("eth0".into(), eth),
                ("utun1".into(), vpn),
                ("lo".into(), Ipv4Addr::LOCALHOST),
            ]
            .into_iter()
        };
        assert_eq!(select_lan(list(), Some(wifi.into())), Some(wifi));
        assert_eq!(select_lan(list(), Some(vpn.into())), Some(eth));
        assert_eq!(select_lan(list(), None), Some(eth));
        assert_eq!(
            select_lan(
                [("en0".into(), Ipv4Addr::new(203, 0, 113, 4))].into_iter(),
                None
            ),
            None
        );
    }
}
