//! What several of tenderlink's integration tests share.

use std::net::{Ipv4Addr, Ipv6Addr, UdpSocket};

/// A UDP port free on every address of both families, where a transport listens. It comes from
/// below the range the system assigns from: a port the system had assigned and taken back goes at
/// once to another test's socket, which binds port 0, before the transport binds it again. The same
/// picker as `transport::tests::free_port`.
pub fn free_port() -> u16 {
    static NEXT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
    loop {
        let step = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let port = 20000 + (std::process::id() as u16).wrapping_mul(61).wrapping_add(step) % 12000;
        // Each socket closes before the next opens: Linux's wildcard takes both families.
        let v6 = UdpSocket::bind((Ipv6Addr::UNSPECIFIED, port)).is_ok();
        if v6 && UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).is_ok() {
            return port;
        }
    }
}
