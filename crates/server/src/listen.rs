//! Which addresses the server may listen on. Whoever gets in can run commands
//! here, and the connection itself is not encrypted, so by default only this
//! computer and its private Tailscale network can reach it.

use std::net::{IpAddr, Ipv4Addr};

/// Tailscale gives out 100.64.0.0/10 and fd7a:115c:a1e0::/48.
fn is_tailscale(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => address.octets()[0] == 100 && address.octets()[1] & 0xc0 == 64,
        IpAddr::V6(address) => address.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

pub fn is_private(address: IpAddr) -> bool {
    address.is_loopback() || is_tailscale(address)
}

pub const DEFAULT: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_computer_and_tailscale_are_private() {
        for inside in [
            "127.0.0.1",
            "::1",
            "100.64.0.1",
            "100.127.9.9",
            "fd7a:115c:a1e0::5",
        ] {
            assert!(is_private(inside.parse().unwrap()), "{inside}");
        }
        for outside in [
            "0.0.0.0",
            "::",
            "192.168.1.2",
            "100.128.0.1",
            "100.63.0.1",
            "8.8.8.8",
        ] {
            assert!(!is_private(outside.parse().unwrap()), "{outside}");
        }
    }
}
