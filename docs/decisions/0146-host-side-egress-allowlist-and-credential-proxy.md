# 0146 — Host-side domain-allowlist and credential-injecting egress proxy

Status: proposed
Date: 2026-12-08

Built: built — Slices A1 and A2 (#1609). Slice B (microvm) remains out of scope.
Amends: 0012

## Context

Brokkr's bubblewrap sandbox (`brokkr-hands`) has historically exposed network
egress only as a coarse boolean switch (`hands.network: false` with
`--unshare-net` vs `hands.network: true` sharing the host network). Under
decision 0043, that switch leaves no middle ground for bounded API access.
Meanwhile, sealed secret bindings (decision 0012; `#1461`) inject raw secret
values into the child process environment at spawn time, meaning a seat with
network access can read its own secret value and exfiltrate it to arbitrary
hosts.

Issue `#1609` advances `#216` ("The network inside the namespace box is a list,
not a switch") and `#1461` in incremental slices:
- **Slice A1 (built):** pure closed egress allowlist and credential-binding
  policy model plus shared private/local/SSRF IP classifier in
  `brokkr-core::egress` (re-exported via `brokkr-protocol::hands_data::egress`
  and shared with `brokkr-store-pg`), together with the bounded, TLS-backed
  host-side `EgressProxy` library seam in `brokkr-hands::egress` reusing the
  workspace's existing `rustls`, `rustls-pki-types`, `webpki-roots`, and
  `zeroize` crates with zero new registry packages in `Cargo.lock`.
- **Slice A2 (built):** wiring `hands.egress` through recipe/bundle schemas,
  run manifests, engine launch (`--unshare-net` socket mount), and journal
  decision recording.
- **Slice B (`boundary: microvm`):** remains outside this decision so the proxy
  contract stays tight and independently provable.

## Proposed rulings

1. **R1 — Pure closed egress policy, canonical digest, and shared IP classifier
   (`brokkr-core::egress`).**
   An `EgressPolicy` is a closed JSON document (`deny_unknown_fields`, parsed
   through `canonical::parse_strict` so duplicate keys fail closed per
   decision 0065) containing ordered `EgressRule` entries. Each rule pins:
   - a canonical lowercase ASCII DNS hostname (`<= 253` bytes, valid RFC 1035
     labels `1..=63` bytes), refusing wildcards (`*`), uppercase, trailing dots,
     empty labels, control characters, whitespace, IPv4/IPv6 literals, and
     non-canonical `inet_aton` numeric IPv4 spellings;
   - an explicit non-empty deduplicated port list (default `[443]`, refusing
     port `0`);
   - an optional non-empty closed `HttpMethod` set (`GET`, `HEAD`, `POST`,
     `PUT`, `PATCH`, `DELETE`, `OPTIONS` — `CONNECT` and `TRACE` are excluded
     and refused fail-closed);
   - optional non-empty segment-bounded HTTP path prefixes starting with `/`,
     refusing `.`/`..` dot-segments, backslashes, queries, fragments, control
     characters, and percent-encoded `%2e`/`%2f`/`%5c` traversal encodings;
   - an optional `CredentialBinding` (`header_name`, optional `scheme`,
     `secret_name` matching `[A-Z][A-Z0-9_]*` and refusing reserved proxy
     discovery names `HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY`, and
     `EGRESS_PROXY_SOCKET` case-insensitively, and optional explicit
     `placeholder_token` of 8-256 printable non-whitespace ASCII bytes),
     refusing framing, routing, hop-by-hop, and `Expect` header targets.

   `EgressPolicy::canonical_json` and `EgressPolicy::canonical_digest` derive
   canonical JSON directly from a normalized `EgressPolicy` copy (sorted ports
   and path prefixes, sorted keys, omitted `None` optionals) so new policy
   fields cannot silently drift out of manifest pinning while non-adopting
   bundles omit egress fields and stay byte-identical.
   `brokkr-core::egress::is_private_or_local_ipv4_octets` and
   `is_private_or_local_ipv6_segments` are the single shared pure home for
   decision 0137's private/local IP predicate (used by `brokkr-store-pg`), and
   `is_blocked_egress_ipv4_octets` / `is_blocked_egress_ipv6_segments` build on
   them for SSRF defense without pulling `std::net` into `brokkr-core`.
   `brokkr-protocol::hands_data::egress` re-exports the pure model for
   `brokkr-hands` without adding a direct crate edge.

2. **R2 — Fail-closed SSRF defense, DNS-rebinding pinning, and authenticated
   upstream TLS (`brokkr-hands::egress`).**
   The host proxy resolves upstream DNS itself and refuses connecting if the
   resolved address set is empty or if **any** resolved `SocketAddr` falls in a
   blocked non-public range: IPv4 loopback (`127.0.0.0/8`), RFC 1918 private
   (`10/8`, `172.16/12`, `192.168/16`), RFC 6598 shared (`100.64/10`),
   link-local and cloud metadata (`169.254/16`), unspecified and this-network
   (`0.0.0.0/8`), broadcast (`255.255.255.255`), multicast (`224.0.0.0/4`),
   documentation, 6to4 relay anycast, and reserved ranges (`192.0.0.0/24`,
   `192.0.2.0/24`, `192.88.99.0/24`, `198.18.0.0/15`, `198.51.100.0/24`,
   `203.0.113.0/24`, `240.0.0.0/4`), IPv6 loopback (`::1`), unspecified (`::`),
   multicast (`ff00::/8`), unique-local (`fc00::/7`), link-local (`fe80::/10`),
   documentation (`2001:db8::/32` and RFC 9637 `3fff::/20`), benchmarking (`2001:2::/48`), discard-only
   (`100::/64`), deprecated site-local (`fec0::/10`), NAT64 well-known
   (`64:ff9b::/96`), RFC 8215 local-use NAT64 (`64:ff9b:1::/48`), Teredo
   (`2001::/32`), 6to4 (`2002::/16`), IPv4-compatible (`::/96`), and
   IPv4-mapped IPv6 (`::ffff:0:0/96`) unwrapped against the IPv4 classifier.
   Mixed public-and-private resolution sets fail closed.

   **Transport model:**
   - **Client → host proxy leg:** local plain HTTP/1.1 over either a private
     `0600` Unix-domain socket inside a `0700` runtime directory (bind-mounted
     at `/run/brokkr-egress.sock` strictly when `hands.network == false` with
     `--unshare-net` active) or an ephemeral loopback TCP socket
     (`127.0.0.1:0`).
   - **Host proxy → upstream leg:** connects directly to the pinned,
     SSRF-validated `SocketAddr` list via `TcpStream::connect_timeout`
     (recomputing remaining wall-clock budget and checking proxy shutdown
     before each address attempt). The blocking stdlib DNS lookup through
     `std::net::ToSocketAddrs` cannot be cancelled portably. A stalled lookup
     can exceed `max_connection_duration` and delay shutdown while the proxy
     joins that worker. The proxy wraps a connected socket in a per-syscall
     `DeadlineTcpStream` and
     performs an authenticated `rustls::ClientConnection` TLS handshake
     verified against `webpki_roots::TLS_SERVER_ROOTS` with SNI (`ServerName`)
     matching the allowlisted hostname before writing any request bytes
     (upgrading client `http://` requests targeting TLS ports such as default
     `443` to upstream HTTPS).
   - **Cleartext credential refusal:** credential injection over cleartext HTTP
     (port 80) is refused fail-closed (`CleartextCredentialRefused`) before
     dialing upstream or writing any byte. Loopback test fixtures (both
     loopback TLS and explicit test-only plain HTTP) exist strictly under
     `#[cfg(test)]` and are never compiled into production binaries.

3. **R3 — Bounded HTTP/1.1 hardening, smuggling defense, body secret scanning,
   amendment to decision 0012, and typed decision evidence.**
   `EgressProxy` enforces bounded header/body/response caps, non-zero connect
   and I/O timeouts, and a non-zero connection duration capped at 24 hours.
   Startup refuses request header limits over 1 MiB and request body limits
   over 16 MiB. Per-connection deadlines are (`min(io_timeout, remaining_deadline)`)
   recomputed on every underlying read/write syscall (including inside `rustls`
   handshake and record reads) with timeout errors propagated rather than
   ignored, active-socket `Shutdown::Both` cancellation on `shutdown`/`Drop`,
   non-blocking `accept()` with a short backoff (including on `EMFILE`/`ENFILE`)
   and a shutdown wake that requires no new descriptor, fail-closed worker
   spawn and socket-clone errors, concurrency limits,
   single-hop `Connection: close` forwarding with zero automatic redirects,
   RFC 9110 `Expect: 100-continue` handling (writing `HTTP/1.1 100 Continue`
   to the waiting client once admitted with non-zero `Content-Length`, while
   stripping `Expect` upstream and refusing unsupported `Expect` values),
   RFC 9110 bodyless `HEAD`, `204`, and `304` response handling (never
   rejecting their `Content-Length` against `max_response_body_bytes` or
   reading body bytes), bounded `1xx` interim response skipping (refusing
   `101 Switching Protocols` and excessive `1xx` chains), and bare CR/LF/NUL
   refusal on both request and upstream response lines. Both parsers require
   RFC 9110 token syntax for field names. Client `Connection`
   headers nominating framing, routing, authentication, or configured
   credential headers (`content-length`, `transfer-encoding`, `host`,
   `authorization`, `proxy-authorization`, `expect`, or any rule credential
   header) are refused fail-closed (`400 Bad Request` / `MalformedRequest`)
   before dialing upstream.

   Placeholders are resolved order-independently in two passes across all rules:
   explicit operator-supplied placeholders are refused without echoing either
   value if they share any contiguous byte substring of length
   `>= min(6, placeholder.len(), secret.len())` with any bound secret (catching exact equality, full containment of short secrets, and prefix/suffix/internal fragment reuse such as `example-secret` without false-positiving on 4-byte delimiter fragments like `-val`) (via constant-time byte comparison); auto-generated
   placeholders (`brokkr-egress-tok-<uuid-v4>`) draw 122 bits of independent
   CSPRNG entropy (immune from deriving secret bytes) and are additionally
   checked against verbatim bound-secret containment so they never trip the
   raw-secret scanner. `SeatEgressConfig`'s `Debug` redacts placeholder tokens
   and environment values. Inbound raw request headers, the final serialized
   ordinary outbound headers (before injecting the authorized rule's own
   credential header, blocking canonical-whitespace reconstruction such as
   `X-Test:marker` → `X-Test: marker`), and the full bounded outbound request
   body (buffered into a `Zeroizing<Vec<u8>>` pre-allocated to `Content-Length`
   through a `Zeroizing<[u8; 8192]>` stack buffer) are all scanned against
   every bound secret across all rules — including credential-free rules —
   refusing `RawCredentialRejected` before a single byte leaves the host.

   **Amendment to decision 0012:** `brokkr-hands::secret::append_egress_header`
   is added as the second controlled plaintext egress alongside
   `Secret::expose_for_spawn` (`bind_environment`). It writes exclusively into
   a `Zeroizing<Vec<u8>>` owned by `brokkr-hands/src/egress/http.rs`
   (`build_outbound_head`), pre-allocated with `reserve_exact` before copying
   secret bytes so the vector never reallocates while holding plaintext secret
   bytes, dropped immediately after writing to the upstream socket, and
   CI-pinned in `machine_proof` to a single production call site.

   Once a final response head has been written to the client, any subsequent
   upstream truncation or response-size overflow closes the client socket
   immediately without appending a second HTTP response; a client-side write
   disconnect after the upstream already delivered a valid final status closes
   the client socket while still recording `Allowed` with the real upstream
   status rather than misreporting `UpstreamProtocolError`. Secret-redacted
   `EgressDecision` records use typed `Option<EgressTarget>` (`host`, `port` —
   never sentinel host strings or port `0`). Denials omit the target when the
   sanitized host contains a bound secret. A zero-byte upstream write failure
   is a pre-egress `Denied`. Once data has been written to the upstream socket
   during forwarding, an upstream failure records `UpstreamFailedAfterEgress`.

   **Explicit Slice A1 HTTP framing limits (for Slice A2 ruling):** upstream
   responses carrying `Transfer-Encoding` (including `Transfer-Encoding:
   chunked`) are refused fail-closed (`UpstreamProtocolError` / `502 Bad
   Gateway`) rather than decoded; close-delimited upstream responses (no
   `Content-Length` and no `Transfer-Encoding`) terminate at upstream EOF. In
   TLS, rustls returns `UnexpectedEof` if the transport closes without
   `close_notify`. The proxy closes the client socket and records
   `UpstreamFailedAfterEgress` with `UpstreamProtocolError`. Plain HTTP has
   no equivalent authenticated close. Exceeding `max_response_body_bytes`
   closes the client socket and records `UpstreamFailedAfterEgress` with
   `ResponseTooLarge`.

## Addendum 2026-12-28 — Namespace launch (Slice A2, proposed)

An inline workspace site or its agent may declare the following hands.

```json
{
  "kind": "workspace",
  "network": false,
  "egress": {
    "rules": [{
      "host": "api.example.org",
      "methods": ["GET"],
      "path_prefixes": ["/v1"],
      "credential": {
        "header_name": "Authorization",
        "scheme": "Bearer",
        "secret_name": "DOCS_TOKEN"
      }
    }]
  }
}
```

Only the namespace boundary can enforce this transport. Direct networking
stays disabled. A proxied site has external reach for replay and for the
rule excluding networked hands beside an MCP capability. The canonical
policy digest is a virtual file at `./@egress/<site>` in the existing manifest
`files` map. The closed `hands` projection stays unchanged. A site without
a policy has no such pin and starts no listener.

The rule itself binds a host store name. Ordinary seat `secrets` remain
incompatible with hands under 0043. A harness route credential using the
same name refuses launch. Each site gets its own engine-owned proxy. Only
the socket identity and opaque placeholders travel in its sealed reach,
so an MCP server can rebuild the box even if the harness clears its
environment. Bubblewrap mounts the held socket descriptor with
`--unshare-net` active. A client can use the example policy as follows.

```sh
curl --unix-socket "$EGRESS_PROXY_SOCKET" \
  -H "Authorization: Bearer $DOCS_TOKEN" http://api.example.org:443/v1/items
```

The local leg uses plain HTTP over the socket. The proxy authenticates the
upstream over TLS and substitutes the bound value only on a matching rule.
With credentials bound it buffers the bounded response and refuses a raw
credential reflected in the headers or body before returning any bytes.
The A1 framing limits above still apply.

On completion the engine joins the proxy and removes its private socket
directory. An abandoned launch drops the same guard. When requests were
denied, the engine writes an `egress-denied` marker on `effect/checkpointed`.
The event payload carries `egress.site` and `egress.denied` counts keyed by
typed denial reason alongside the closed checkpoint. These counts continue
after the detail log fills. No request text or credential enters that evidence.

## Addendum 2026-12-28 — Slice A2 review (proposed)

Policy, rule and credential objects require named fields. Placeholder names
must leave the host and box environment controls intact, including Git
identity, toolchain, loader, temporary directory and proxy settings.
The proxy also reserves every harness home in the container forwarding
list and Pi's separate `PI_CODING_AGENT_DIR` so a placeholder cannot
redirect driver credential lookup.
The proxy replaces client `Accept-Encoding` with `identity` and refuses
any other response content coding before sending the head. It reserves
space for the entire bounded scan before writing response bytes. Blocked
reflections count as denials while the detailed log still records that
the request reached the upstream.

Each panel worker shuts down its listener and releases credentials as soon
as its driver ends. The coordinator journals the counts in member order.
Only the matching in-flight attempt can receive a denial checkpoint.
Between attempts, a cooldown probe reports the same redacted counts on
the engine diagnostic stream. The engine authorship field distinguishes
this marker from a driver's ordinary `egress-denied` telemetry.

Site policy pins remain in the run manifest. The base recipe digest
excludes those virtual entries so a crew's choice of agent cannot change
the identity of the recipe (decision 0136 ruling 7).

## Addendum 2026-12-28 — Namespace environment and failed attempts (proposed)

Only the namespace builder sets the socket and placeholder variables inside
the box. The host driver keeps its own environment, including Vibe's choice
of OIDC when no API key is set. Policy validation reserves the provider and
telemetry settings shared with driver binding checks, harness prefixes, and
variables that control code loading or certificate trust.

The proxy reserves the response head limit before reading. Header fields
and connection tokens borrow from wiped storage. A failed driver or panel
checkpoint write still closes the listener and releases credentials. The
engine returns the original store error without writing a denial checkpoint.
