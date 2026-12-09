//! Fail-closed SSRF and private-address defense for the host-side egress proxy
//! (proposed decision 0146, sharing decision 0137's IP classification via
//! `brokkr-core`).
//!
//! Upstream DNS is resolved on the host, every resolved `SocketAddr` is checked
//! against [`is_blocked_ip`] (failing closed if any address is non-public),
//! and outbound TCP connections dial the validated `SocketAddr` directly to pin
//! against DNS rebinding.

use std::io;
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::hands_data::egress::{
    is_blocked_egress_ipv4_octets, is_blocked_egress_ipv6_segments, EgressDenyReason,
};

use super::tls::ConnectionDeadline;

/// Whether `ip` is a non-public, private, local, translation, or reserved
/// address that the egress proxy must refuse to dial (fail-closed SSRF
/// defense, proposed decision 0146).
pub(super) fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_egress_ipv4_octets(v4.octets()),
        IpAddr::V6(v6) => is_blocked_egress_ipv6_segments(v6.segments()),
    }
}

/// Verify that a resolved address set is non-empty and contains zero blocked
/// IP addresses. Mixed public-and-private sets fail closed.
pub(crate) fn validate_resolved_addrs(addrs: &[SocketAddr]) -> Result<(), EgressDenyReason> {
    if addrs.is_empty() {
        return Err(EgressDenyReason::DnsResolutionFailed);
    }
    if addrs.iter().any(|addr| is_blocked_ip(addr.ip())) {
        return Err(EgressDenyReason::BlockedResolvedIp);
    }
    Ok(())
}

/// Resolve `host:port` through `resolve` and verify every returned
/// `SocketAddr` against [`validate_resolved_addrs`].
pub(crate) fn resolve_with<F>(
    host: &str,
    port: u16,
    resolve: F,
) -> Result<Vec<SocketAddr>, EgressDenyReason>
where
    F: FnOnce(&str, u16) -> io::Result<Vec<SocketAddr>>,
{
    let addrs = resolve(host, port).map_err(|_| EgressDenyReason::DnsResolutionFailed)?;
    validate_resolved_addrs(&addrs)?;
    Ok(addrs)
}

/// Resolve `host:port` via the operating system resolver.
pub(crate) fn resolve_system(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    (host, port).to_socket_addrs().map(Iterator::collect)
}

/// Connect directly to the first reachable validated `SocketAddr` (pinning
/// against DNS rebinding — no second DNS resolution occurs), recomputing
/// remaining wall-clock budget before every address attempt and stopping
/// immediately if cancellation was requested or the deadline expired.
pub(crate) fn connect_pinned(
    addrs: &[SocketAddr],
    connect_cap: Duration,
    deadline: ConnectionDeadline,
    is_cancelled: impl Fn() -> bool,
) -> Result<TcpStream, EgressDenyReason> {
    for addr in addrs {
        if is_cancelled() {
            return Err(EgressDenyReason::UpstreamConnectFailed);
        }
        let Some(timeout) = deadline.remaining_capped(connect_cap) else {
            return Err(EgressDenyReason::UpstreamConnectFailed);
        };
        if let Ok(stream) = TcpStream::connect_timeout(addr, timeout) {
            return Ok(stream);
        }
    }
    Err(EgressDenyReason::UpstreamConnectFailed)
}
