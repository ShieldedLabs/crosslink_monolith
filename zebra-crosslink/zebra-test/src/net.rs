//! Network testing utility functions for Zebra.

use std::env;

/// The name of the env var that skips Zebra tests which need reliable,
/// fast network connectivity.
///
/// We use a constant so that the compiler detects typos.
const SKIP_NETWORK_TESTS: &str = "SKIP_NETWORK_TESTS";

/// The name of the env var that skips Zebra's IPv6 tests.
///
/// We use a constant so that the compiler detects typos.
const SKIP_IPV6_TESTS: &str = "SKIP_IPV6_TESTS";

/// Should we skip Zebra tests which need reliable, fast network connectivity?
#[deprecated(
    note = "Zebra's default tests only use localhost. Tests that need public peers belong in \
            the `live::` tier, which the default Nextest profile doesn't run."
)]
#[allow(clippy::print_stderr)]
pub fn zebra_skip_network_tests() -> bool {
    if env::var_os(SKIP_NETWORK_TESTS).is_some() {
        // This message is captured by the test runner, use
        // `cargo test -- --nocapture` to see it.
        eprintln!("Skipping network test because '$SKIP_NETWORK_TESTS' is set.");
        return true;
    }

    false
}

/// Should we skip Zebra tests which need a local IPv6 network stack and
/// IPv6 interface addresses?
///
#[allow(clippy::print_stderr)]
pub fn zebra_skip_ipv6_tests() -> bool {
    if env::var_os(SKIP_IPV6_TESTS).is_some() {
        eprintln!("Skipping IPv6 network test because '$SKIP_IPV6_TESTS' is set.");
        return true;
    }

    // TODO: if we separate "good and reliable" from "any network",
    //       also skip IPv6 tests when we're skipping all network tests.
    false
}

/// Returns the "magic" port number that tells the operating system to
/// choose a random unallocated port.
///
/// The OS chooses a different port each time it opens a connection or
/// listener with this magic port number.
///
/// Bind the real listener using this port, then query its local address while keeping it open.
/// Do not probe and release a temporary listener: another process can take the released port.
pub fn random_unallocated_port() -> u16 {
    0
}

/// Two different free TCP ports on `[::1]` for a test node's lightwallet_server: its gRPC
/// address and its readiness port, or `None` if either can't be bound.
///
/// The exception to [`random_unallocated_port`]'s rule: lightwallet_server refuses port 0, since
/// the node must know the port its own wallet reaches, and its default ports, the P2P port
/// + 10001 and + 10000, are the same in every test that listens on P2P port 0. Tests running side
/// by side then answered each other's readiness probes, and one that exited partway through an
/// answer cut another's short. Both listeners are held at once so the ports differ, then
/// released, so another process may take one before the node binds it; that race is accepted.
pub fn free_lightwalletd_ports() -> Option<(std::net::SocketAddr, u16)> {
    let grpc = std::net::TcpListener::bind("[::1]:0").ok()?;
    let ready = std::net::TcpListener::bind("[::1]:0").ok()?;
    Some((grpc.local_addr().ok()?, ready.local_addr().ok()?.port()))
}

/// A free UDP port for a test node's STP endpoint, as an address on `127.0.0.1`, or `None` if
/// none can be bound.
///
/// Another exception to [`random_unallocated_port`]'s rule, for the same reason as
/// [`free_lightwalletd_ports`]: the endpoint's default port, the P2P port + 10002, is shared by
/// every test on P2P port 0, and STP can't bind a taken UDP port. Off Linux the endpoint listens
/// on every interface at that port, so the port is taken from there: one free on 127.0.0.1 alone
/// was sometimes held on another interface by another process, and the node then failed to start.
pub fn free_stp_addr() -> Option<std::net::SocketAddr> {
    let free = std::net::UdpSocket::bind("[::]:0").ok()?.local_addr().ok()?;
    Some(std::net::SocketAddr::from(([127, 0, 0, 1], free.port())))
}
