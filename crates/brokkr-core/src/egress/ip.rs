//! Pure IP address classification over raw IPv4 octets (`[u8; 4]`) and IPv6
//! segments (`[u16; 8]`), shared between plaintext local/private store
//! admission (decision 0137) and fail-closed host-side egress SSRF blocking
//! (proposed decision 0146).
//!
//! Uses only primitive integer arrays so `brokkr-core` stays free of `std::net`
//! (decision 0071 ruling 1).

/// Whether an IPv4 address (`[a, b, c, d]`) falls inside an admitted local or
/// private range (decision 0137):
///
/// - loopback (`127.0.0.0/8`),
/// - RFC 1918 private (`10/8`, `172.16/12`, `192.168/16`),
/// - RFC 3927 link-local (`169.254/16`),
/// - RFC 6598 shared address space (`100.64/10`).
pub fn is_private_or_local_ipv4_octets(octets: [u8; 4]) -> bool {
    let [a, b, _, _] = octets;
    let loopback = a == 127;
    let rfc1918 = a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168);
    let link_local = a == 169 && b == 254;
    let shared_cgnat = a == 100 && (64..=127).contains(&b);
    loopback || rfc1918 || link_local || shared_cgnat
}

/// Whether an IPv6 address (eight 16-bit segments) falls inside an admitted
/// local or private range (decision 0137):
///
/// - loopback (`::1`),
/// - RFC 4193 unique-local (`fc00::/7`),
/// - RFC 4291 unicast link-local (`fe80::/10`),
/// - IPv4-mapped IPv6 (`::ffff:0:0/96`) unwrapped against
///   [`is_private_or_local_ipv4_octets`].
pub fn is_private_or_local_ipv6_segments(segments: [u16; 8]) -> bool {
    if let Some(octets) = ipv4_mapped_octets(segments) {
        return is_private_or_local_ipv4_octets(octets);
    }
    is_private_or_local_native_ipv6(segments)
}

const BLOCKED_IPV4_SLASH24: [(u8, u8, u8); 5] = [
    (192, 0, 0),    // RFC 6890 IETF protocol assignments
    (192, 0, 2),    // RFC 5737 TEST-NET-1 documentation
    (192, 88, 99),  // RFC 3068 / RFC 7526 6to4 relay anycast
    (198, 51, 100), // RFC 5737 TEST-NET-2 documentation
    (203, 0, 113),  // RFC 5737 TEST-NET-3 documentation
];

/// Whether an IPv4 address (`[a, b, c, d]`) is non-public and must be refused
/// by the host-side egress proxy (proposed decision 0146):
///
/// Builds on [`is_private_or_local_ipv4_octets`] and additionally blocks
/// unspecified/this-network (`0.0.0.0/8`), multicast (`224.0.0.0/4`), reserved
/// and broadcast (`240.0.0.0/4`), documentation (`192.0.2/24`, `198.51.100/24`,
/// `203.0.113/24`), IETF protocol assignments (`192.0.0/24`), 6to4 relay
/// anycast (`192.88.99/24`), and benchmarking (`198.18/15`).
pub fn is_blocked_egress_ipv4_octets(octets: [u8; 4]) -> bool {
    let [a, b, c, _] = octets;
    let this_network = a == 0;
    let multicast = (a & 0xf0) == 224;
    let reserved_or_broadcast = a >= 240;
    let benchmarking = a == 198 && (b == 18 || b == 19);
    let special_slash24 = BLOCKED_IPV4_SLASH24.contains(&(a, b, c));
    is_private_or_local_ipv4_octets(octets)
        || this_network
        || multicast
        || reserved_or_broadcast
        || benchmarking
        || special_slash24
}

/// Whether an IPv6 address (eight 16-bit segments) is non-public and must be
/// refused by the host-side egress proxy (proposed decision 0146):
///
/// Builds on [`is_private_or_local_ipv6_segments`] and additionally blocks
/// multicast (`ff00::/8`), documentation (`2001:db8::/32` and `3fff::/20`), benchmarking
/// (`2001:2::/48`), discard-only (`100::/64`), deprecated site-local
/// (`fec0::/10`), NAT64 well-known prefix (`64:ff9b::/96`), RFC 8215 local-use
/// NAT64 (`64:ff9b:1::/48`), Teredo (`2001::/32`), 6to4 (`2002::/16`),
/// IPv4-compatible (`::/96`, including `::`), and IPv4-mapped (`::ffff:0:0/96`)
/// unwrapped against [`is_blocked_egress_ipv4_octets`].
pub fn is_blocked_egress_ipv6_segments(segments: [u16; 8]) -> bool {
    if let Some(octets) = ipv4_mapped_octets(segments) {
        return is_blocked_egress_ipv4_octets(octets);
    }
    is_private_or_local_native_ipv6(segments)
        || is_special_purpose_ipv6(segments)
        || is_translation_ipv6(segments)
}

fn is_special_purpose_ipv6(segments: [u16; 8]) -> bool {
    let multicast = (segments[0] & 0xff00) == 0xff00;
    let documentation =
        segments[..2] == [0x2001, 0x0db8] || (segments[0] == 0x3fff && (segments[1] & 0xf000) == 0);
    let benchmarking = segments[..3] == [0x2001, 0x0002, 0x0000];
    let discard_only = segments[..4] == [0x0100, 0, 0, 0];
    let deprecated_site_local = (segments[0] & 0xffc0) == 0xfec0;
    multicast || documentation || benchmarking || discard_only || deprecated_site_local
}

fn is_translation_ipv6(segments: [u16; 8]) -> bool {
    let nat64_well_known = segments[..6] == [0x0064, 0xff9b, 0, 0, 0, 0];
    let nat64_local = segments[..3] == [0x0064, 0xff9b, 0x0001];
    let teredo = segments[..2] == [0x2001, 0x0000];
    let six_to_four = segments[0] == 0x2002;
    let ipv4_compatible = segments[..6] == [0; 6];
    nat64_well_known || nat64_local || teredo || six_to_four || ipv4_compatible
}

fn is_private_or_local_native_ipv6(segments: [u16; 8]) -> bool {
    let loopback = segments == [0, 0, 0, 0, 0, 0, 0, 1];
    let unique_local = (segments[0] & 0xfe00) == 0xfc00;
    let link_local = (segments[0] & 0xffc0) == 0xfe80;
    loopback || unique_local || link_local
}

fn ipv4_mapped_octets(segments: [u16; 8]) -> Option<[u8; 4]> {
    (segments[..6] == [0, 0, 0, 0, 0, 0xffff]).then(|| {
        let [a, b] = segments[6].to_be_bytes();
        let [c, d] = segments[7].to_be_bytes();
        [a, b, c, d]
    })
}

fn is_inet_aton_part(part: &str) -> bool {
    if let Some(hex) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
        !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit())
    } else {
        part.bytes().all(|b| b.is_ascii_digit())
    }
}

/// Detect canonical dotted-quad IPv4 literals and non-canonical `inet_aton`
/// numeric IPv4 spellings (1 to 4 decimal, octal, or `0x`/`0X` hex parts).
///
/// Callers reject empty labels first, so every dot-separated `part` is
/// non-empty here.
pub fn is_numeric_ipv4_spelling(host: &str) -> bool {
    let mut count = 0usize;
    for part in host.split('.') {
        count += 1;
        if count > 4 || !is_inet_aton_part(part) {
            return false;
        }
    }
    true
}
