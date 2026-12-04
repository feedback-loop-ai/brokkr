//! PostgreSQL connection configuration parsed from `postgres://` URLs.
//!
//! Plaintext `postgres://` and `postgresql://` connections are restricted to
//! local and private hosts (decision 0134); remote and public multi-host
//! access goes through `https://` `HttpStore` (`#1463`).

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use crate::PgError;

/// Default PostgreSQL TCP port.
pub const DEFAULT_PORT: u16 = 5432;
/// Default TCP connect timeout.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Default TCP read/write timeout.
pub const DEFAULT_IO_TIMEOUT: Duration = Duration::from_secs(30);

macro_rules! admitted_ranges_text {
    () => {
        "loopback, RFC 1918 private, RFC 6598 shared, RFC 4193 unique-local, or link-local"
    };
}

macro_rules! remote_remedy_text {
    () => {
        "use a local TLS tunnel/proxy today, or planned https:// HttpStore (#1463) for remote/public access; decision 0134"
    };
}

pub(crate) const ERR_HOST_NOT_PRIVATE: &str = concat!(
    "plaintext postgres:// host must be a local or private address (",
    admitted_ranges_text!(),
    "; ",
    remote_remedy_text!(),
    ")",
);
pub(crate) const ERR_RESOLVED_HOST_NOT_PRIVATE: &str = concat!(
    "plaintext postgres:// host resolved to a non-private address (",
    admitted_ranges_text!(),
    "; ",
    remote_remedy_text!(),
    ")",
);
pub(crate) const ERR_SSLMODE_UNSUPPORTED: &str = concat!(
    "sslmode is not supported: plaintext postgres:// is restricted to local or private hosts (",
    remote_remedy_text!(),
    ")",
);
pub(crate) const ERR_NON_CANONICAL_IPV4: &str =
    "non-canonical IPv4 host literal is not allowed; use dotted-quad notation (decision 0134)";
pub(crate) const ERR_HOST_EMPTY_LABEL: &str =
    "host must not contain an empty label or trailing dot";
pub(crate) const ERR_INVALID_IPV6_HOST: &str = "invalid IPv6 host literal";
pub(crate) const ERR_IPV6_ZONE_ESCAPE: &str =
    "IPv6 zone identifier in URL must be escaped with %25 (RFC 6874)";
pub(crate) const ERR_IPV6_ZONE_LINK_LOCAL_ONLY: &str =
    "IPv6 zone identifier is only allowed for link-local (fe80::/10) addresses";
pub(crate) const ERR_IPV6_ZONE_INVALID: &str = "invalid IPv6 zone identifier";
pub(crate) const ERR_HOST_PERCENT_OUTSIDE_ZONE: &str =
    "host must not contain '%' outside a bracketed IPv6 zone";

/// Connection settings for [`crate::PgStore`] and its port adapters.
#[derive(Clone, PartialEq, Eq)]
pub struct PgConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: Option<String>,
    pub database: String,
    pub connect_timeout: Duration,
    pub io_timeout: Duration,
    search_path: Option<String>,
}

impl fmt::Debug for PgConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PgConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("user", &self.user)
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("database", &self.database)
            .field("connect_timeout", &self.connect_timeout)
            .field("io_timeout", &self.io_timeout)
            .field("search_path", &self.search_path)
            .finish()
    }
}

impl PgConfig {
    /// Parse a `postgres://` or `postgresql://` connection URL with
    /// `user[:password]@host[:port]/database` authority and path, refusing
    /// missing components, fragments, invalid percent-escapes, NUL bytes,
    /// non-IPv6 bracketed hosts, non-private/non-local IP literals,
    /// non-canonical `inet_aton` IPv4 spellings, trailing-dot hosts,
    /// malformed or non-link-local IPv6 zone identifiers (link-local
    /// `fe80::/10` accepts RFC 6874 `%25<zone>`), `sslmode`, or unknown query
    /// parameters (decision 0134).
    pub fn parse(url: &str) -> Result<Self, PgError> {
        if url.as_bytes().contains(&0) {
            return Err(PgError::InvalidUrl(
                "NUL byte not allowed in connection URL",
            ));
        }
        let rest = url
            .strip_prefix("postgres://")
            .or_else(|| url.strip_prefix("postgresql://"))
            .ok_or(PgError::InvalidUrl(
                "scheme must be postgres:// or postgresql://",
            ))?;
        if rest.contains('#') {
            return Err(PgError::InvalidUrl("URL fragment is not allowed"));
        }
        let (path_part, query) = match rest.split_once('?') {
            Some((left, right)) => (left, Some(right)),
            None => (rest, None),
        };
        let (authority, database) = parse_authority_and_db(path_part)?;
        let (userinfo, hostport) = authority
            .rsplit_once('@')
            .ok_or(PgError::InvalidUrl("missing user@host authority"))?;
        let (user, password) = parse_userinfo(userinfo)?;
        let (host, port) = parse_host_port(hostport)?;
        let (connect_timeout, io_timeout, search_path) = parse_query_options(query)?;
        Ok(Self {
            host,
            port,
            user,
            password,
            database,
            connect_timeout,
            io_timeout,
            search_path,
        })
    }

    /// Override the TCP connect timeout.
    pub fn with_connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    /// Override the TCP read/write timeout.
    pub fn with_io_timeout(mut self, timeout: Duration) -> Self {
        self.io_timeout = timeout;
        self
    }

    /// Set or replace the password, refusing NUL bytes so wire startup cannot
    /// truncate credentials.
    pub fn with_password(mut self, password: Option<String>) -> Result<Self, PgError> {
        if password
            .as_deref()
            .is_some_and(|p| p.as_bytes().contains(&0))
        {
            return Err(PgError::InvalidUrl("NUL byte not allowed in password"));
        }
        self.password = password;
        Ok(self)
    }

    fn formatted_host(&self) -> String {
        if self.host.contains(':') {
            if let Some((addr, zone)) = self.host.split_once('%') {
                format!("[{addr}%25{}]", percent_encode_component(zone))
            } else {
                format!("[{}]", self.host)
            }
        } else {
            percent_encode_component(&self.host)
        }
    }

    /// Format this target for operator diagnostics with any password redacted.
    pub fn redacted_url(&self) -> String {
        let encoded_user = percent_encode_component(&self.user);
        let auth = match &self.password {
            Some(_) => format!("{encoded_user}:***"),
            None => encoded_user,
        };
        let mut out = format!(
            "postgres://{auth}@{}:{}/{}",
            self.formatted_host(),
            self.port,
            percent_encode_component(&self.database),
        );
        if let Some(schema) = &self.search_path {
            use std::fmt::Write;
            let _ = write!(out, "?search_path={schema}");
        }
        out
    }

    /// Format this target for copy-pasteable operator command hints, omitting
    /// any password component so `PGPASSWORD` takes effect when the hint runs,
    /// percent-encoding URL components, and preserving connection options.
    pub fn hint_url(&self) -> String {
        use std::fmt::Write;
        let mut out = format!(
            "postgres://{}@{}:{}/{}",
            percent_encode_component(&self.user),
            self.formatted_host(),
            self.port,
            percent_encode_component(&self.database),
        );
        let mut sep = '?';
        if self.connect_timeout != DEFAULT_CONNECT_TIMEOUT {
            let _ = write!(
                out,
                "{sep}connect_timeout={}",
                self.connect_timeout.as_secs().max(1)
            );
            sep = '&';
        }
        if self.io_timeout != DEFAULT_IO_TIMEOUT {
            let _ = write!(out, "{sep}io_timeout={}", self.io_timeout.as_secs().max(1));
            sep = '&';
        }
        if let Some(schema) = &self.search_path {
            let _ = write!(out, "{sep}search_path={schema}");
        }
        out
    }

    pub(crate) fn host_port(&self) -> (&str, u16) {
        (&self.host, self.port)
    }

    pub(crate) fn search_path(&self) -> Option<&str> {
        self.search_path.as_deref()
    }
}

fn parse_authority_and_db(path_part: &str) -> Result<(&str, String), PgError> {
    let (authority, raw_db) = path_part
        .split_once('/')
        .ok_or(PgError::InvalidUrl("missing /database path"))?;
    if raw_db.is_empty() || raw_db.contains('/') {
        return Err(PgError::InvalidUrl(
            "database name must be a single segment",
        ));
    }
    Ok((authority, decode_cstr_component(raw_db)?))
}

fn parse_userinfo(userinfo: &str) -> Result<(String, Option<String>), PgError> {
    let (raw_user, raw_pass) = match userinfo.split_once(':') {
        Some((u, p)) => (u, Some(p)),
        None => (userinfo, None),
    };
    if raw_user.is_empty() {
        return Err(PgError::InvalidUrl("user must not be empty"));
    }
    let user = decode_cstr_component(raw_user)?;
    let password = raw_pass.map(decode_cstr_component).transpose()?;
    Ok((user, password))
}

/// Whether `ip` falls inside an admitted local or private range for plaintext
/// `postgres://` connections (decision 0134):
///
/// - IPv4 loopback (`127.0.0.0/8`), RFC 1918 private (`10/8`, `172.16/12`,
///   `192.168/16`), RFC 3927 link-local (`169.254/16`), and RFC 6598 shared
///   address space (`100.64/10`, CGNAT and private overlays such as Tailscale).
/// - IPv6 loopback (`::1`), RFC 4193 unique-local (`fc00::/7`), and RFC 4291
///   unicast link-local (`fe80::/10`).
/// - IPv4-mapped IPv6 (`::ffff:0:0/96`) is unwrapped and checked against the
///   IPv4 allowlist so public or unspecified IPv4 addresses cannot bypass via
///   an IPv6 literal.
///
/// Unspecified (`0.0.0.0`, `::`), broadcast, multicast, documentation, and
/// globally routable public addresses are refused.
pub(crate) fn is_private_or_local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_private_or_local_ipv4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_private_or_local_ipv4(v4),
            None => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
        },
    }
}

fn is_private_or_local_ipv4(v4: Ipv4Addr) -> bool {
    let [first, second, ..] = v4.octets();
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || (first == 100 && (64..=127).contains(&second))
}

// Callers (`validate_plaintext_host`) reject any empty dot-separated label
// first (pinned by `config_and_wire_refuse_numeric_ipv4_and_trailing_dot_hosts`),
// so `part` is non-empty here.
fn is_inet_aton_part(part: &str) -> bool {
    if let Some(hex) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
        !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit())
    } else {
        part.bytes().all(|b| b.is_ascii_digit())
    }
}

/// Detect non-canonical `inet_aton` numeric IPv4 spellings (1 to 4 dot-separated
/// decimal, octal, or `0x`/`0X` hex parts) after canonical `IpAddr` parsing
/// has already been attempted.
fn is_numeric_ipv4_spelling(host: &str) -> bool {
    let mut count = 0usize;
    for part in host.split('.') {
        count += 1;
        if count > 4 || !is_inet_aton_part(part) {
            return false;
        }
    }
    true
}

fn is_rfc3986_unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~')
}

/// Validate RFC 6874 `ZoneID = 1*( unreserved / pct-encoded )` on the raw
/// percent-encoded slice before decoding.
fn is_valid_ipv6_zone_id(raw_zone: &str) -> bool {
    let bytes = raw_zone.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let Some([hi, lo]) = bytes.get(i + 1..i + 3) else {
                return false;
            };
            if !hi.is_ascii_hexdigit() || !lo.is_ascii_hexdigit() {
                return false;
            }
            i += 3;
        } else if is_rfc3986_unreserved(bytes[i]) {
            i += 1;
        } else {
            return false;
        }
    }
    true
}

fn validate_zoned_ipv6(addr_part: &str, zone: &str) -> Result<(), PgError> {
    let v6 = addr_part
        .parse::<Ipv6Addr>()
        .map_err(|_| PgError::InvalidUrl(ERR_INVALID_IPV6_HOST))?;
    if !is_private_or_local_ip(IpAddr::V6(v6)) {
        return Err(PgError::InvalidUrl(ERR_HOST_NOT_PRIVATE));
    }
    if !v6.is_unicast_link_local() {
        return Err(PgError::InvalidUrl(ERR_IPV6_ZONE_LINK_LOCAL_ONLY));
    }
    if zone.is_empty() || zone.as_bytes().contains(&0) {
        return Err(PgError::InvalidUrl(ERR_IPV6_ZONE_INVALID));
    }
    Ok(())
}

/// Validate a plaintext `postgres://` host before DNS resolution or dialing
/// (decision 0134): refuse empty hosts, trailing dots, non-canonical
/// `inet_aton` IPv4 spellings, malformed or non-link-local IPv6 zone
/// identifiers, and any IPv4 or IPv6 literal outside
/// [`is_private_or_local_ip`]. Hostnames pass here and are checked again on
/// every resolved `SocketAddr` before any TCP connect.
pub(crate) fn validate_plaintext_host(host: &str) -> Result<(), PgError> {
    if host.is_empty() {
        return Err(PgError::InvalidUrl("host must not be empty"));
    }
    if let Some((addr_part, zone)) = host.split_once('%') {
        return validate_zoned_ipv6(addr_part, zone);
    }
    if host.split('.').any(str::is_empty) {
        return Err(PgError::InvalidUrl(ERR_HOST_EMPTY_LABEL));
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if !is_private_or_local_ip(ip) {
            return Err(PgError::InvalidUrl(ERR_HOST_NOT_PRIVATE));
        }
        return Ok(());
    }
    if is_numeric_ipv4_spelling(host) {
        return Err(PgError::InvalidUrl(ERR_NON_CANONICAL_IPV4));
    }
    Ok(())
}

fn parse_bracketed_ipv6_host(bracketed: &str) -> Result<String, PgError> {
    let host = if let Some((addr_part, after_pct)) = bracketed.split_once('%') {
        let raw_zone = after_pct
            .strip_prefix("25")
            .ok_or(PgError::InvalidUrl(ERR_IPV6_ZONE_ESCAPE))?;
        if !is_valid_ipv6_zone_id(raw_zone) {
            return Err(PgError::InvalidUrl(ERR_IPV6_ZONE_INVALID));
        }
        let zone = decode_cstr_component(raw_zone)?;
        format!("{addr_part}%{zone}")
    } else {
        bracketed
            .parse::<Ipv6Addr>()
            .map_err(|_| PgError::InvalidUrl(ERR_INVALID_IPV6_HOST))?;
        bracketed.to_string()
    };
    validate_plaintext_host(&host)?;
    Ok(host)
}

fn parse_host_port(hostport: &str) -> Result<(String, u16), PgError> {
    if let Some(after_open) = hostport.strip_prefix('[') {
        let (bracketed, rest) = after_open
            .split_once(']')
            .ok_or(PgError::InvalidUrl("unclosed IPv6 host bracket"))?;
        let host = parse_bracketed_ipv6_host(bracketed)?;
        let port = match rest {
            "" => DEFAULT_PORT,
            _ => parse_port(
                rest.strip_prefix(':')
                    .ok_or(PgError::InvalidUrl("expected :port after IPv6 host"))?,
            )?,
        };
        return Ok((host, port));
    }
    let (raw_host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, parse_port(p)?),
        None => (hostport, DEFAULT_PORT),
    };
    let host = decode_cstr_component(raw_host)?;
    if host.contains(':') {
        return Err(PgError::InvalidUrl(
            "IPv6 host must be enclosed in brackets",
        ));
    }
    if host.contains('%') {
        return Err(PgError::InvalidUrl(ERR_HOST_PERCENT_OUTSIDE_ZONE));
    }
    validate_plaintext_host(&host)?;
    Ok((host, port))
}

fn parse_port(raw: &str) -> Result<u16, PgError> {
    let port: u16 = raw
        .parse()
        .map_err(|_| PgError::InvalidUrl("invalid port number"))?;
    if port == 0 {
        return Err(PgError::InvalidUrl("port must be non-zero"));
    }
    Ok(port)
}

fn parse_query_options(
    query: Option<&str>,
) -> Result<(Duration, Duration, Option<String>), PgError> {
    let mut connect = DEFAULT_CONNECT_TIMEOUT;
    let mut io = DEFAULT_IO_TIMEOUT;
    let mut search_path = None;
    let Some(q) = query.filter(|s| !s.is_empty()) else {
        return Ok((connect, io, search_path));
    };
    for pair in q.split('&') {
        let (key, val) = pair
            .split_once('=')
            .ok_or(PgError::InvalidUrl("malformed query parameter"))?;
        match key {
            "connect_timeout" => connect = parse_timeout_secs(val)?,
            "io_timeout" => io = parse_timeout_secs(val)?,
            "search_path" => search_path = Some(validate_search_path(val)?),
            "sslmode" => return Err(PgError::InvalidUrl(ERR_SSLMODE_UNSUPPORTED)),
            _ => return Err(PgError::InvalidUrl("unsupported query parameter")),
        }
    }
    Ok((connect, io, search_path))
}

fn parse_timeout_secs(val: &str) -> Result<Duration, PgError> {
    let secs: u64 = val
        .parse()
        .map_err(|_| PgError::InvalidUrl("timeout parameter must be seconds"))?;
    if secs == 0 {
        return Err(PgError::InvalidUrl("timeout must be positive"));
    }
    Ok(Duration::from_secs(secs))
}

fn validate_search_path(val: &str) -> Result<String, PgError> {
    let bytes = val.as_bytes();
    let valid_start = bytes
        .first()
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_');
    let valid_rest = bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'_');
    if !valid_start || !valid_rest || bytes.len() > 63 {
        return Err(PgError::InvalidUrl(
            "search_path must be a simple PostgreSQL schema identifier",
        ));
    }
    Ok(val.to_string())
}

fn percent_encode_component(raw: &str) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(raw.len());
    for &b in raw.as_bytes() {
        if is_rfc3986_unreserved(b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn decode_cstr_component(raw: &str) -> Result<String, PgError> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hi = hex_nibble(bytes.get(i + 1).copied())?;
            let lo = hex_nibble(bytes.get(i + 2).copied())?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    if out.contains(&0) {
        return Err(PgError::InvalidUrl(
            "NUL byte not allowed in connection URL",
        ));
    }
    String::from_utf8(out).map_err(|_| PgError::InvalidUrl("invalid UTF-8 in percent-escape"))
}

fn hex_nibble(byte: Option<u8>) -> Result<u8, PgError> {
    match byte {
        Some(b'0'..=b'9') => Ok(byte.unwrap() - b'0'),
        Some(b'a'..=b'f') => Ok(byte.unwrap() - b'a' + 10),
        Some(b'A'..=b'F') => Ok(byte.unwrap() - b'A' + 10),
        _ => Err(PgError::InvalidUrl("invalid percent-encoding")),
    }
}
