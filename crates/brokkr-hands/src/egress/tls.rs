//! Authenticated upstream TLS (`rustls` + `webpki-roots`), per-connection
//! wall-clock deadlines, and active-socket shutdown tracking for the host-side
//! egress proxy (proposed decision 0146).

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use rustls_pki_types::ServerName;

use crate::hands_data::egress::EgressDenyReason;

use super::ssrf::{connect_pinned, resolve_system, resolve_with};
use super::{ProxyConfig, ProxySocket};

/// Total per-connection wall-clock deadline paired with the per-operation I/O
/// cap so slow-drip peers cannot hold a worker past `max_connection_duration`.
#[derive(Clone, Copy)]
pub(crate) struct ConnectionDeadline {
    started_at: Instant,
    duration: Duration,
    io_timeout: Duration,
}

impl ConnectionDeadline {
    pub(crate) fn start(config: &ProxyConfig) -> Self {
        Self {
            started_at: Instant::now(),
            duration: config.max_connection_duration,
            io_timeout: config.io_timeout,
        }
    }

    #[cfg(test)]
    pub(crate) fn expired_for_test() -> Self {
        Self {
            started_at: Instant::now(),
            duration: Duration::ZERO,
            io_timeout: Duration::from_millis(10),
        }
    }

    /// Remaining wall-clock budget capped by `cap`, or `None` once expired.
    pub(crate) fn remaining_capped(&self, cap: Duration) -> Option<Duration> {
        let remaining = self.duration.checked_sub(self.started_at.elapsed())?;
        (!remaining.is_zero()).then(|| remaining.min(cap))
    }

    /// Next per-operation socket timeout (`min(io_timeout, remaining)`).
    pub(crate) fn next_timeout(&self) -> Option<Duration> {
        self.remaining_capped(self.io_timeout)
    }

    /// Next per-operation socket timeout or `io::ErrorKind::TimedOut` once expired.
    pub(crate) fn timeout_or_err(&self) -> io::Result<Duration> {
        self.next_timeout()
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "connection deadline"))
    }
}

struct ActiveSocketsInner {
    closed: bool,
    next_id: u64,
    handles: BTreeMap<u64, ProxySocket>,
}

/// Thread-safe registry of live client and upstream sockets owned by a running
/// [`super::EgressProxy`].
pub(crate) struct ActiveSockets {
    inner: Mutex<ActiveSocketsInner>,
}

impl ActiveSockets {
    pub(crate) fn new() -> Self {
        Self {
            inner: Mutex::new(ActiveSocketsInner {
                closed: false,
                next_id: 0,
                handles: BTreeMap::new(),
            }),
        }
    }

    /// Register `handle` until the returned guard drops; if shutdown already
    /// ran, shut down `handle` immediately.
    pub(crate) fn register(registry: &Arc<Self>, handle: ProxySocket) -> ActiveSocketGuard {
        let mut guard = registry.inner.lock().expect("active sockets lock");
        if guard.closed {
            drop(guard);
            handle.shutdown();
            return ActiveSocketGuard {
                registry: Arc::clone(registry),
                id: None,
            };
        }
        let id = guard.next_id;
        guard.next_id += 1;
        guard.handles.insert(id, handle);
        ActiveSocketGuard {
            registry: Arc::clone(registry),
            id: Some(id),
        }
    }

    /// Whether proxy shutdown has already closed this socket registry.
    pub(crate) fn is_closed(&self) -> bool {
        self.inner.lock().expect("active sockets lock").closed
    }

    /// Mark the registry closed and immediately shut down every active socket.
    pub(crate) fn shutdown_all(&self) {
        let handles: Vec<ProxySocket> = {
            let mut guard = self.inner.lock().expect("active sockets lock");
            guard.closed = true;
            std::mem::take(&mut guard.handles).into_values().collect()
        };
        for handle in handles {
            handle.shutdown();
        }
    }
}

/// RAII registration removing an active socket handle when its connection ends.
pub(crate) struct ActiveSocketGuard {
    registry: Arc<ActiveSockets>,
    id: Option<u64>,
}

impl Drop for ActiveSocketGuard {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            let mut guard = self.registry.inner.lock().expect("active sockets lock");
            guard.handles.remove(&id);
        }
    }
}

/// Build the production `rustls` client configuration anchored strictly on
/// `webpki-roots` using the `ring` crypto provider.
pub(crate) fn default_tls_config() -> Arc<ClientConfig> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("ring supports default TLS versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
    Arc::new(config)
}

/// Convert a validated DNS hostname into a `rustls` SNI [`ServerName`].
pub(crate) fn server_name_for_host(host: &str) -> Result<ServerName<'static>, EgressDenyReason> {
    ServerName::try_from(host.to_string()).map_err(|_| EgressDenyReason::UpstreamTlsFailed)
}

/// Underlying `TcpStream` wrapper that recomputes `min(io_timeout, remaining)`
/// and propagates `set_read_timeout` / `set_write_timeout` errors on EVERY
/// single underlying syscall so multi-read loops inside `rustls`
/// (`ClientConnection::complete_io`, `StreamOwned::read`) can never loop past
/// `max_connection_duration`.
pub(crate) struct DeadlineTcpStream {
    tcp: TcpStream,
    deadline: ConnectionDeadline,
    wrote_upstream_bytes: bool,
}

impl DeadlineTcpStream {
    pub(crate) fn new(tcp: TcpStream, deadline: ConnectionDeadline) -> Self {
        Self {
            tcp,
            deadline,
            wrote_upstream_bytes: false,
        }
    }

    pub(crate) fn reset_wrote_upstream_bytes(&mut self) {
        self.wrote_upstream_bytes = false;
    }

    pub(crate) fn wrote_upstream_bytes(&self) -> bool {
        self.wrote_upstream_bytes
    }

    fn apply_read_deadline(&self) -> io::Result<()> {
        self.tcp
            .set_read_timeout(Some(self.deadline.timeout_or_err()?))
    }

    fn apply_write_deadline(&self) -> io::Result<()> {
        self.tcp
            .set_write_timeout(Some(self.deadline.timeout_or_err()?))
    }
}

impl Read for DeadlineTcpStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.apply_read_deadline()?;
        self.tcp.read(buf)
    }
}

impl Write for DeadlineTcpStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.apply_write_deadline()?;
        let written = self.tcp.write(buf)?;
        self.wrote_upstream_bytes |= written > 0;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.apply_write_deadline()?;
        self.tcp.flush()
    }
}

/// Connected upstream transport with per-syscall [`ConnectionDeadline`]
/// enforcement (authenticated TLS in production for TLS ports; plain TCP
/// strictly for credential-free port 80 or explicit `#[cfg(test)]` plain
/// fixtures).
pub(crate) enum UpstreamStream {
    Plain(DeadlineTcpStream),
    Tls(Box<StreamOwned<ClientConnection, DeadlineTcpStream>>),
}

impl UpstreamStream {
    /// Whether the TCP socket accepted any bytes during HTTP forwarding.
    /// TLS progress tracks the underlying records because rustls can accept
    /// plaintext into its buffer even when writing it to the socket fails.
    pub(crate) fn wrote_upstream_bytes(&self) -> bool {
        match self {
            Self::Plain(tcp) => tcp.wrote_upstream_bytes(),
            Self::Tls(tls) => tls.get_ref().wrote_upstream_bytes(),
        }
    }
}

impl Read for UpstreamStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(tcp) => tcp.read(buf),
            Self::Tls(tls) => tls.read(buf),
        }
    }
}

impl Write for UpstreamStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(tcp) => tcp.write(buf),
            Self::Tls(tls) => tls.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(tcp) => tcp.flush(),
            Self::Tls(tls) => tls.flush(),
        }
    }
}

/// Perform a verified `rustls` TLS handshake over an already-connected,
/// SSRF-pinned TCP socket before any HTTP request bytes are written.
pub(crate) fn complete_tls_handshake(
    tcp: TcpStream,
    host: &str,
    tls_config: &Arc<ClientConfig>,
    deadline: ConnectionDeadline,
) -> Result<UpstreamStream, EgressDenyReason> {
    let server_name = server_name_for_host(host)?;
    let mut conn = ClientConnection::new(Arc::clone(tls_config), server_name)
        .expect("valid rustls client configuration");
    let mut stream = DeadlineTcpStream::new(tcp, deadline);
    while conn.is_handshaking() {
        conn.complete_io(&mut stream)
            .map_err(|_| EgressDenyReason::UpstreamTlsFailed)?;
    }
    stream.reset_wrote_upstream_bytes();
    Ok(UpstreamStream::Tls(Box::new(StreamOwned::new(
        conn, stream,
    ))))
}

/// Upstream resolution, TLS negotiation, and dialing strategy.
///
/// Production builds compile ONLY [`UpstreamConnector::Direct`], which upgrades
/// non-80 TLS ports (including default `443`) to authenticated `rustls` TLS
/// anchored on `webpki-roots` and refuses credential injection over cleartext
/// port 80. Test-only loopback fixtures exist exclusively under `#[cfg(test)]`.
pub(crate) enum UpstreamConnector {
    Direct {
        tls_config: Arc<ClientConfig>,
    },
    #[cfg(test)]
    TestTls {
        routes: BTreeMap<(String, u16), Vec<SocketAddr>>,
        tls_config: Arc<ClientConfig>,
    },
    #[cfg(test)]
    TestPlain {
        routes: BTreeMap<(String, u16), Vec<SocketAddr>>,
        allow_cleartext_credentials: bool,
    },
}

impl UpstreamConnector {
    pub(crate) fn direct() -> Self {
        Self::Direct {
            tls_config: default_tls_config(),
        }
    }

    fn tls_config_for_port(&self, port: u16) -> Option<&Arc<ClientConfig>> {
        match self {
            Self::Direct { tls_config } => (port != 80).then_some(tls_config),
            #[cfg(test)]
            Self::TestTls { tls_config, .. } => Some(tls_config),
            #[cfg(test)]
            Self::TestPlain { .. } => None,
        }
    }

    /// Whether outbound connections to `port` run over authenticated TLS.
    pub(crate) fn uses_tls(&self, port: u16) -> bool {
        self.tls_config_for_port(port).is_some()
    }

    /// Refuse injecting credentials over cleartext TCP before dialing upstream.
    pub(crate) fn check_credential_transport(
        &self,
        port: u16,
        has_credential: bool,
    ) -> Result<(), EgressDenyReason> {
        if !has_credential || self.uses_tls(port) {
            return Ok(());
        }
        #[cfg(test)]
        if let Self::TestPlain {
            allow_cleartext_credentials: true,
            ..
        } = self
        {
            return Ok(());
        }
        Err(EgressDenyReason::CleartextCredentialRefused)
    }

    fn resolve(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, EgressDenyReason> {
        match self {
            Self::Direct { .. } => resolve_with(host, port, resolve_system),
            #[cfg(test)]
            Self::TestTls { routes, .. } | Self::TestPlain { routes, .. } => routes
                .get(&(host.to_string(), port))
                .cloned()
                .ok_or(EgressDenyReason::DnsResolutionFailed),
        }
    }

    pub(crate) fn connect(
        &self,
        host: &str,
        port: u16,
        connect_cap: Duration,
        deadline: ConnectionDeadline,
        active_sockets: &Arc<ActiveSockets>,
    ) -> Result<(UpstreamStream, ActiveSocketGuard), EgressDenyReason> {
        self.connect_with(
            (host, port),
            connect_cap,
            deadline,
            active_sockets,
            TcpStream::try_clone,
        )
    }

    pub(crate) fn connect_with(
        &self,
        target: (&str, u16),
        connect_cap: Duration,
        deadline: ConnectionDeadline,
        active_sockets: &Arc<ActiveSockets>,
        clone_tcp: impl FnOnce(&TcpStream) -> io::Result<TcpStream>,
    ) -> Result<(UpstreamStream, ActiveSocketGuard), EgressDenyReason> {
        let (host, port) = target;
        let _ = deadline
            .remaining_capped(connect_cap)
            .ok_or(EgressDenyReason::UpstreamConnectFailed)?;
        let addrs = self.resolve(host, port)?;
        let tcp = connect_pinned(&addrs, connect_cap, deadline, || active_sockets.is_closed())?;
        let cloned = clone_tcp(&tcp).map_err(|_| EgressDenyReason::UpstreamConnectFailed)?;
        let guard = ActiveSockets::register(active_sockets, ProxySocket::Tcp(cloned));
        let stream = match self.tls_config_for_port(port) {
            Some(tls_config) => complete_tls_handshake(tcp, host, tls_config, deadline)?,
            None => UpstreamStream::Plain(DeadlineTcpStream::new(tcp, deadline)),
        };
        Ok((stream, guard))
    }
}
