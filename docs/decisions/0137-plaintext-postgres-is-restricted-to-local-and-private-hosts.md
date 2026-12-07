# 0137 — Plaintext postgres:// is restricted to local and private hosts

Status: accepted — operator ruled in chat 2026-12-06
Date: 2026-12-04

Built: built — #1516 (local/private host allowlist enforced in `brokkr-store-pg` at URL parse, pre-connect, and post-resolution `SocketAddr` boundaries, with explicit `sslmode` refusal)
Amends: 0128

## Context

Decision 0128 ruling 5 introduced `brokkr-store-pg` as a synchronous pure-std
PostgreSQL v3 wire client over `std::net::TcpStream` with zero third-party TLS
dependencies. Because the client speaks plaintext TCP (without TLS/SSL
negotiation), allowing arbitrary hosts in `postgres://` or `postgresql://` URLs
would permit credentials (cleartext passwords or `SCRAM-SHA-256` exchanges) and
journal payloads to traverse untrusted or public networks in the clear (#1516).

Remote and public multi-host access belongs behind an authenticated `https://`
store boundary (`brokkr-server` and `HttpStore`, #1463) rather than exposing a
plaintext PostgreSQL port across the public Internet.

## Rulings

1. **R1 — Admitted local and private address ranges only.**
   Plaintext `postgres://` and `postgresql://` connections are restricted to an
   explicit allowlist of local and private address ranges:
   - IPv4 loopback (`127.0.0.0/8`, RFC 1122),
   - IPv4 private networks (RFC 1918: `10/8`, `172.16/12`, `192.168/16`),
   - IPv4 link-local (RFC 3927: `169.254/16`),
   - IPv4 shared address space (RFC 6598: `100.64/10`, used by carrier-grade
     NAT and encrypted private overlays such as Tailscale),
   - IPv6 loopback (`::1`, RFC 4291),
   - IPv6 unique-local addresses (RFC 4193: `fc00::/7`),
   - IPv6 unicast link-local addresses (RFC 4291: `fe80::/10`), including
     RFC 6874 `%25<zone>` interface zone identifiers in URLs whose
     percent-decoded value is non-empty valid UTF-8 free of control characters
     (decoded to `<addr>%<zone>` for OS `ToSocketAddrs` resolution — which
     takes a UTF-8 `(&str, u16)` host — and re-encoded as `%25` in
     redacted/hint URLs; non-UTF-8 pct-encoded octets, control characters, and
     zone identifiers on non-link-local addresses are refused fail-closed).

   IPv4-mapped IPv6 addresses (`::ffff:0:0/96`) are unwrapped and judged against
   the IPv4 allowlist so a public or unspecified IPv4 address cannot bypass the
   guard through an IPv6 literal. All other addresses — including unspecified
   (`0.0.0.0`, `::`), broadcast, multicast, documentation, and globally routable
   public IPv4/IPv6 addresses — are refused fail-closed.

2. **R2 — Dual enforcement before resolution and on every resolved `SocketAddr`.**
   `PgConfig::parse` and `PgClient::connect` both validate the configured host
   string before any DNS resolution or TCP dial, rejecting disallowed IP
   literals, non-canonical `inet_aton` numeric IPv4 spellings (integer,
   shorthand, octal, or hex forms), trailing-dot and empty-label hosts (to
   prevent trailing-dot bypasses of IPv4 literal classification such as
   `8.8.8.8.` or `134744072.` and keep host spellings canonical before
   resolution), and malformed or non-link-local IPv6 zone identifiers
   immediately (even when `PgConfig.host` is mutated after parsing).
   After `ToSocketAddrs` resolution, `PgClient::connect` verifies every resolved
   `SocketAddr` against the allowlist before attempting any
   `TcpStream::connect_timeout`. If any resolved address is outside the
   allowlist — including mixed private-and-public address sets — connection
   fails closed with zero TCP connect attempts.

3. **R3 — Explicit `sslmode` refusal and credential-free diagnostics.**
   Query parameter `sslmode` is explicitly refused with a bounded diagnostic
   stating that `postgres://` is plaintext-only for local or private hosts,
   pointing operators to a local TLS tunnel or proxy today and to planned
   `https://` `HttpStore` (#1463) for remote/public multi-host access. All host
   and `sslmode` refusal errors return `PgError::InvalidUrl` with static
   diagnostic text and never echo passwords or raw credentials from the URL;
   empty-resolution protocol diagnostics bound the echoed host string and
   escape control characters.
