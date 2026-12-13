//! Host-side bounded domain-allowlist and credential-injecting egress proxy
//! (proposed decision 0146, #1609 slice A1).
//!
//! Starts an ephemeral loopback TCP listener (`127.0.0.1:0`) or private
//! `0600` Unix-domain socket inside a `0700` runtime directory before seat
//! launch, enforces fail-closed host/port/method/path allowlists, SSRF
//! private-address blocking with DNS-rebinding pinning, authenticated upstream
//! TLS (`rustls` + `webpki-roots`), strict header/body/response limits,
//! per-connection wall-clock deadlines, hop-by-hop and smuggling defenses,
//! outbound request body secret scanning, no automatic cross-origin redirects,
//! and opaque-placeholder-to-secret header substitution. All threads and
//! sockets are cleanly shut down, joined, and removed on shutdown or drop.

pub(crate) mod handoff;
mod http;
mod response;
mod ssrf;
mod tls;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tls_tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, Permissions};
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tempfile::TempDir;
use thiserror::Error;
use uuid::Uuid;

pub use crate::hands_data::egress::{
    CredentialBinding, EgressDecision, EgressDenyReason, EgressPolicy, EgressPolicyError,
    EgressRequest, EgressTarget, HttpMethod, RuleMatch,
};
use crate::hands_data::egress::{EgressEvidence, EgressRecord};
use crate::hands_data::HandsSpec;
use crate::secret::{self, BoundSecret, EgressSecretError};

use self::tls::{ActiveSocketGuard, ActiveSockets, ConnectionDeadline, UpstreamConnector};

/// Fixed in-sandbox mount path for the host-side Unix-domain egress socket
/// inside `--unshare-net` namespace boxes (zero direct-network exposure).
pub const SANDBOX_EGRESS_SOCKET: &str = "/run/brokkr-egress.sock";

const ACCEPT_RETRY: Duration = Duration::from_millis(10);
const MAX_CONNECTION_DURATION: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_HEADER_BYTES: usize = 1024 * 1024;
const MAX_REQUEST_BODY_BYTES: u64 = 16 * 1024 * 1024;

/// Bounded runtime limits for [`EgressProxy`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyConfig {
    pub max_header_bytes: usize,
    pub max_header_count: usize,
    pub max_request_body_bytes: u64,
    pub max_response_header_bytes: usize,
    pub max_response_body_bytes: u64,
    pub connect_timeout: Duration,
    pub io_timeout: Duration,
    pub max_connection_duration: Duration,
    pub max_decision_records: usize,
    pub max_concurrent_connections: usize,
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            max_header_bytes: 16 * 1024,
            max_header_count: 64,
            max_request_body_bytes: 4 * 1024 * 1024,
            max_response_header_bytes: 32 * 1024,
            max_response_body_bytes: 16 * 1024 * 1024,
            connect_timeout: Duration::from_secs(5),
            io_timeout: Duration::from_secs(15),
            max_connection_duration: Duration::from_secs(60),
            max_decision_records: 1024,
            max_concurrent_connections: 32,
        }
    }
}

/// Listener transport chosen when starting [`EgressProxy`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyListen {
    /// Ephemeral loopback TCP socket (`127.0.0.1:0`).
    Loopback,
    /// Private `0600` Unix-domain socket inside a `0700` runtime directory,
    /// suitable for bind-mounting into `--unshare-net` namespace boxes.
    Unix,
}

/// Bound host-side address of a running [`EgressProxy`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProxyEndpoint {
    LoopbackTcp(SocketAddr),
    UnixSocket(PathBuf),
}

/// Snapshot of bounded, secret-redacted egress decisions observed by the proxy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxySummary {
    pub decisions: Vec<EgressDecision>,
    pub dropped_decisions: usize,
}

/// Seat-side proxy and opaque-placeholder configuration derived from a running
/// [`EgressProxy`]. Carries zero raw secret bytes; [`fmt::Debug`] redacts
/// placeholder tokens and environment values.
#[derive(Clone, PartialEq, Eq)]
pub struct SeatEgressConfig {
    pub endpoint: ProxyEndpoint,
    pub env: Vec<(String, String)>,
    placeholders: BTreeMap<String, String>,
}

impl fmt::Debug for SeatEgressConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let env_keys: Vec<&str> = self.env.iter().map(|(k, _)| k.as_str()).collect();
        let placeholder_names: Vec<&str> = self.placeholders.keys().map(String::as_str).collect();
        f.debug_struct("SeatEgressConfig")
            .field("endpoint", &self.endpoint)
            .field("env_keys", &env_keys)
            .field("placeholder_names", &placeholder_names)
            .finish()
    }
}

impl SeatEgressConfig {
    /// Return bubblewrap bind-mount arguments exposing a host Unix-domain
    /// egress socket at [`SANDBOX_EGRESS_SOCKET`] strictly when `spec.network`
    /// is `false` (`--unshare-net` active: zero direct-network exposure).
    pub fn bwrap_mount_args(&self, spec: &HandsSpec) -> Result<Vec<String>, EgressProxyError> {
        let host_socket = self.unix_socket(spec)?;
        Ok(vec![
            "--bind".to_string(),
            host_socket.to_string_lossy().into_owned(),
            SANDBOX_EGRESS_SOCKET.to_string(),
        ])
    }

    /// Pass the namespace wrapper its proxy mount and placeholder environment.
    /// The wrapper clears the entire outer environment before entering the box.
    pub fn namespace_handoff(
        &self,
        spec: &HandsSpec,
    ) -> Result<(&'static str, String), EgressProxyError> {
        handoff::Handoff::encode(self.unix_socket(spec)?, &self.env)
    }

    fn unix_socket(&self, spec: &HandsSpec) -> Result<&std::path::Path, EgressProxyError> {
        if spec.network {
            return Err(EgressProxyError::DirectNetworkEnabled);
        }
        let ProxyEndpoint::UnixSocket(socket) = &self.endpoint else {
            return Err(EgressProxyError::NotUnixEndpoint);
        };
        Ok(socket)
    }

    /// Replace `{{egress:HTTP_PROXY}}` / `{{egress:SOCKET}}` and
    /// `{{egress_placeholder:SECRET_NAME}}` hooks in a seat base-URL or
    /// command template using only the proxy endpoint and opaque placeholders
    /// (never raw secret bytes).
    pub fn substitute_placeholders(&self, template: &str) -> String {
        let mut out = template.to_string();
        match &self.endpoint {
            ProxyEndpoint::LoopbackTcp(addr) => {
                out = out.replace("{{egress:HTTP_PROXY}}", &format!("http://{addr}"));
            }
            ProxyEndpoint::UnixSocket(_) => {
                out = out.replace("{{egress:SOCKET}}", SANDBOX_EGRESS_SOCKET);
            }
        }
        for (secret_name, placeholder) in &self.placeholders {
            let needle = format!("{{{{egress_placeholder:{secret_name}}}}}");
            out = out.replace(&needle, placeholder);
        }
        out
    }

    /// Merge this seat configuration into an environment vector, replacing any
    /// pre-existing entry with the same key.
    pub fn apply_to_env(&self, target: &mut Vec<(String, String)>) {
        for (key, value) in &self.env {
            target.retain(|(existing, _)| existing != key);
            target.push((key.clone(), value.clone()));
        }
    }

    /// Look up the opaque placeholder token assigned to `secret_name`.
    pub fn placeholder_for(&self, secret_name: &str) -> Option<&str> {
        self.placeholders.get(secret_name).map(String::as_str)
    }
}

/// Typed startup and wiring errors for [`EgressProxy`] (decision 0071 ruling 8).
#[derive(Debug, Error)]
pub enum EgressProxyError {
    #[error(transparent)]
    Policy(#[from] EgressPolicyError),
    #[error("{reason}")]
    InvalidSecretName { reason: String },
    #[error("egress credential rule references unbound secret '{secret_name}'")]
    MissingSecret { secret_name: String },
    #[error("egress secret '{secret_name}' is empty or contains header control characters")]
    InvalidSecretValue { secret_name: String },
    #[error("conflicting explicit placeholder tokens configured for secret '{secret_name}'")]
    ConflictingPlaceholders { secret_name: String },
    #[error("egress rule {first} shadows rule {second}'s credential binding")]
    ShadowedCredential { first: usize, second: usize },
    #[error("egress placeholder token for secret '{secret_name}' overlaps a bound secret value")]
    UnsafePlaceholder { secret_name: String },
    #[error("namespace egress socket requires hands.network=false (--unshare-net active)")]
    DirectNetworkEnabled,
    #[error("namespace egress socket mount requires ProxyListen::Unix endpoint")]
    NotUnixEndpoint,
    #[error("invalid egress proxy configuration: {detail}")]
    InvalidConfig { detail: &'static str },
    #[error("egress proxy I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub(crate) struct ResolvedCredential {
    pub(crate) header_name: String,
    pub(crate) scheme: Option<String>,
    pub(crate) secret_index: usize,
    pub(crate) expected_header_value: String,
}

pub(crate) struct ProxyState {
    pub(crate) policy: EgressPolicy,
    pub(crate) secrets: Vec<BoundSecret>,
    pub(crate) resolved_credentials: Vec<Option<ResolvedCredential>>,
    pub(crate) credential_header_names: Vec<String>,
    pub(crate) active_placeholders: Vec<String>,
    pub(crate) config: ProxyConfig,
    pub(crate) connector: UpstreamConnector,
    pub(crate) active_sockets: Arc<ActiveSockets>,
    log: Mutex<EgressEvidence>,
    active_connections: AtomicUsize,
}

impl ProxyState {
    fn new(
        policy: EgressPolicy,
        secrets: Vec<BoundSecret>,
        config: ProxyConfig,
        connector: UpstreamConnector,
    ) -> Result<(Self, BTreeMap<String, String>), EgressProxyError> {
        let ResolvedPolicyCredentials {
            resolved: resolved_credentials,
            credential_header_names,
            placeholders,
        } = resolve_policy_credentials(&policy, &secrets)?;
        let active_placeholders = placeholders.values().cloned().collect();
        let state = Self {
            policy,
            secrets,
            resolved_credentials,
            credential_header_names,
            active_placeholders,
            config,
            connector,
            active_sockets: Arc::new(ActiveSockets::new()),
            log: Mutex::new(EgressEvidence::default()),
            active_connections: AtomicUsize::new(0),
        };
        Ok((state, placeholders))
    }

    pub(crate) fn record(&self, record: EgressRecord) {
        let mut guard = self.log.lock().expect("egress decision log lock");
        if guard.decisions.len() < self.config.max_decision_records {
            guard.decisions.push(record);
        } else {
            guard.dropped.record(&record.decision);
        }
    }

    fn snapshot(&self) -> ProxySummary {
        let guard = self.log.lock().expect("egress decision log lock");
        let dropped = guard.dropped;
        ProxySummary {
            decisions: guard
                .decisions
                .iter()
                .map(|record| record.decision.clone())
                .collect(),
            dropped_decisions: dropped.total() as usize,
        }
    }
}

enum BoundListener {
    Tcp(TcpListener),
    Unix(UnixListener),
}

/// Running host-side bounded egress proxy.
///
/// Automatically shuts down the listener and active sockets, joins the accept
/// and worker threads, wipes held secret buffers, and removes any private Unix
/// socket directory when [`Self::shutdown`] is called or when dropped.
pub struct EgressProxy {
    endpoint: ProxyEndpoint,
    placeholders: BTreeMap<String, String>,
    state: Arc<ProxyState>,
    shutdown_flag: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
    _unix_dir: Option<TempDir>,
}

impl fmt::Debug for EgressProxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EgressProxy")
            .field("endpoint", &self.endpoint)
            .field("rule_count", &self.state.policy.rules.len())
            .finish()
    }
}

impl EgressProxy {
    /// Validate `policy` and `secrets`, bind the host-side listener, and start
    /// serving egress requests on bounded background workers with authenticated
    /// upstream TLS (`rustls` + `webpki-roots`).
    pub fn start(
        policy: EgressPolicy,
        secrets: Vec<BoundSecret>,
        listen: ProxyListen,
        config: ProxyConfig,
    ) -> Result<Self, EgressProxyError> {
        Self::start_with_connector(policy, secrets, listen, config, UpstreamConnector::direct())
    }

    #[cfg(test)]
    pub(crate) fn start_for_test(
        policy: EgressPolicy,
        secrets: Vec<BoundSecret>,
        listen: ProxyListen,
        config: ProxyConfig,
        routes: BTreeMap<(String, u16), Vec<SocketAddr>>,
    ) -> Result<Self, EgressProxyError> {
        Self::start_with_connector(
            policy,
            secrets,
            listen,
            config,
            UpstreamConnector::TestPlain {
                routes,
                allow_cleartext_credentials: true,
            },
        )
    }

    #[cfg(test)]
    pub(crate) fn start_for_test_tls(
        policy: EgressPolicy,
        secrets: Vec<BoundSecret>,
        listen: ProxyListen,
        config: ProxyConfig,
        routes: BTreeMap<(String, u16), Vec<SocketAddr>>,
        tls_config: Arc<rustls::ClientConfig>,
    ) -> Result<Self, EgressProxyError> {
        Self::start_with_connector(
            policy,
            secrets,
            listen,
            config,
            UpstreamConnector::TestTls { routes, tls_config },
        )
    }

    fn start_with_connector(
        policy: EgressPolicy,
        secrets: Vec<BoundSecret>,
        listen: ProxyListen,
        config: ProxyConfig,
        connector: UpstreamConnector,
    ) -> Result<Self, EgressProxyError> {
        validate_config(&config)?;
        policy.validate()?;
        let (state, placeholders) = ProxyState::new(policy, secrets, config, connector)?;
        let state = Arc::new(state);
        let (listener, endpoint, unix_dir) = bind_listener(listen)?;
        let shutdown_flag = Arc::new(AtomicBool::new(false));
        let loop_state = Arc::clone(&state);
        let loop_flag = Arc::clone(&shutdown_flag);
        let accept_thread = thread::Builder::new()
            .name("brokkr-egress-proxy".to_string())
            .spawn(move || accept_loop(listener, loop_state, loop_flag))?;
        Ok(Self {
            endpoint,
            placeholders,
            state,
            shutdown_flag,
            accept_thread: Some(accept_thread),
            _unix_dir: unix_dir,
        })
    }

    /// Host-side endpoint where the proxy is listening.
    pub fn endpoint(&self) -> &ProxyEndpoint {
        &self.endpoint
    }

    /// Derive seat-side proxy environment variables and opaque placeholder
    /// bindings (zero raw secrets).
    pub fn seat_config(&self) -> SeatEgressConfig {
        let mut env = Vec::new();
        match &self.endpoint {
            ProxyEndpoint::LoopbackTcp(addr) => {
                let url = format!("http://{addr}");
                env.push(("HTTP_PROXY".to_string(), url.clone()));
                env.push(("http_proxy".to_string(), url));
                env.push(("NO_PROXY".to_string(), String::new()));
                env.push(("no_proxy".to_string(), String::new()));
            }
            ProxyEndpoint::UnixSocket(_) => {
                env.push((
                    "EGRESS_PROXY_SOCKET".to_string(),
                    SANDBOX_EGRESS_SOCKET.to_string(),
                ));
            }
        }
        for (secret_name, placeholder) in &self.placeholders {
            env.push((secret_name.clone(), placeholder.clone()));
        }
        SeatEgressConfig {
            endpoint: self.endpoint.clone(),
            env,
            placeholders: self.placeholders.clone(),
        }
    }

    /// Read a snapshot of the bounded secret-redacted decision log.
    pub fn decisions(&self) -> ProxySummary {
        self.state.snapshot()
    }

    /// Cleanly stop the proxy, shut down active sockets, join all threads,
    /// remove any private Unix socket directory, and return the final decision
    /// summary.
    pub fn shutdown(mut self) -> ProxySummary {
        self.stop_and_join();
        self.state.snapshot()
    }

    /// Stop the attempt proxy and take its typed journal evidence.
    pub fn shutdown_evidence(mut self) -> EgressEvidence {
        self.stop_and_join();
        std::mem::take(&mut *self.state.log.lock().expect("egress decision log lock"))
    }

    fn stop_and_join(&mut self) {
        self.shutdown_flag.store(true, Ordering::SeqCst);
        self.state.active_sockets.shutdown_all();
        if let Some(handle) = self.accept_thread.take() {
            handle.thread().unpark();
            let _ = handle.join();
        }
    }
}

impl Drop for EgressProxy {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

fn validate_config(config: &ProxyConfig) -> Result<(), EgressProxyError> {
    if config.connect_timeout.is_zero()
        || config.io_timeout.is_zero()
        || config.max_connection_duration.is_zero()
    {
        return Err(EgressProxyError::InvalidConfig {
            detail: "timeouts and max_connection_duration must be non-zero",
        });
    }
    if config.max_connection_duration > MAX_CONNECTION_DURATION {
        return Err(EgressProxyError::InvalidConfig {
            detail: "max_connection_duration exceeds 24 hours",
        });
    }
    if config.max_header_bytes > MAX_HEADER_BYTES {
        return Err(EgressProxyError::InvalidConfig {
            detail: "max_header_bytes exceeds 1 MiB",
        });
    }
    if config.max_request_body_bytes > MAX_REQUEST_BODY_BYTES {
        return Err(EgressProxyError::InvalidConfig {
            detail: "max_request_body_bytes exceeds 16 MiB",
        });
    }
    Ok(())
}

fn bind_listener(
    listen: ProxyListen,
) -> Result<(BoundListener, ProxyEndpoint, Option<TempDir>), EgressProxyError> {
    match listen {
        ProxyListen::Loopback => {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            listener.set_nonblocking(true)?;
            let addr = listener.local_addr()?;
            Ok((
                BoundListener::Tcp(listener),
                ProxyEndpoint::LoopbackTcp(addr),
                None,
            ))
        }
        ProxyListen::Unix => {
            let dir = tempfile::Builder::new()
                .prefix("brokkr-egress-")
                .tempdir()?;
            fs::set_permissions(dir.path(), Permissions::from_mode(0o700))?;
            let sock_path = dir.path().join("egress.sock");
            let listener = UnixListener::bind(&sock_path)?;
            listener.set_nonblocking(true)?;
            fs::set_permissions(&sock_path, Permissions::from_mode(0o600))?;
            Ok((
                BoundListener::Unix(listener),
                ProxyEndpoint::UnixSocket(sock_path),
                Some(dir),
            ))
        }
    }
}

struct ResolvedPolicyCredentials {
    resolved: Vec<Option<ResolvedCredential>>,
    credential_header_names: Vec<String>,
    placeholders: BTreeMap<String, String>,
}

/// Resolve credential bindings and placeholders in two order-independent
/// passes: Pass 1 validates every referenced secret and collects explicit
/// placeholder tokens (refusing distinct explicit tokens for the same secret);
/// Pass 2 generates random opaque tokens for secrets with no explicit token
/// and verifies no placeholder overlaps any bound secret value.
fn resolve_policy_credentials(
    policy: &EgressPolicy,
    secrets: &[BoundSecret],
) -> Result<ResolvedPolicyCredentials, EgressProxyError> {
    let mut secret_indices: Vec<Option<usize>> = Vec::with_capacity(policy.rules.len());
    let mut placeholders = explicit_placeholders(policy)?;
    let mut header_names: BTreeSet<String> = BTreeSet::new();

    for rule in &policy.rules {
        let Some(cred) = &rule.credential else {
            secret_indices.push(None);
            continue;
        };
        let secret_index = resolve_secret_index(&cred.secret_name, secrets)?;
        secret_indices.push(Some(secret_index));
        header_names.insert(cred.header_name.to_ascii_lowercase());
    }

    for (secret_name, token) in &placeholders {
        if secret::placeholder_overlaps_bound_secret(token.as_bytes(), secrets) {
            return Err(EgressProxyError::UnsafePlaceholder {
                secret_name: secret_name.clone(),
            });
        }
    }

    for rule in &policy.rules {
        if let Some(cred) = &rule.credential {
            if !placeholders.contains_key(&cred.secret_name) {
                let token = format!("brokkr-egress-tok-{}", Uuid::new_v4());
                if secret::contains_bound_secret(token.as_bytes(), secrets) {
                    return Err(EgressProxyError::UnsafePlaceholder {
                        secret_name: cred.secret_name.clone(),
                    });
                }
                placeholders.insert(cred.secret_name.clone(), token);
            }
        }
    }

    let resolved = policy
        .rules
        .iter()
        .zip(secret_indices)
        .map(|(rule, secret_index)| {
            let (cred, secret_index) = (rule.credential.as_ref()?, secret_index?);
            let token = &placeholders[&cred.secret_name];
            let expected_header_value = match &cred.scheme {
                Some(scheme) => format!("{scheme} {token}"),
                None => token.clone(),
            };
            Some(ResolvedCredential {
                header_name: cred.header_name.clone(),
                scheme: cred.scheme.clone(),
                secret_index,
                expected_header_value,
            })
        })
        .collect();

    Ok(ResolvedPolicyCredentials {
        resolved,
        credential_header_names: header_names.into_iter().collect(),
        placeholders,
    })
}

fn resolve_secret_index(
    secret_name: &str,
    secrets: &[BoundSecret],
) -> Result<usize, EgressProxyError> {
    secret::resolve_egress_secret_index(secret_name, secrets).map_err(|err| match err {
        EgressSecretError::Missing => EgressProxyError::MissingSecret {
            secret_name: secret_name.to_string(),
        },
        EgressSecretError::InvalidHeaderValue => EgressProxyError::InvalidSecretValue {
            secret_name: secret_name.to_string(),
        },
    })
}

/// Validate credential names and explicit tokens that share a binding,
/// before a bundle pins the policy or the proxy resolves its credentials.
pub fn validate_credential_bindings(policy: &EgressPolicy) -> Result<(), EgressProxyError> {
    explicit_placeholders(policy).map(drop)
}

fn explicit_placeholders(
    policy: &EgressPolicy,
) -> Result<BTreeMap<String, String>, EgressProxyError> {
    let mut placeholders = BTreeMap::new();
    for credential in policy
        .rules
        .iter()
        .filter_map(|rule| rule.credential.as_ref())
    {
        secret::validate_name(&credential.secret_name)
            .map_err(|reason| EgressProxyError::InvalidSecretName { reason })?;
        record_explicit_placeholder(&mut placeholders, credential)?;
    }
    check_shadowed_credentials(policy)?;
    Ok(placeholders)
}

fn check_shadowed_credentials(policy: &EgressPolicy) -> Result<(), EgressProxyError> {
    for (second, later) in policy.rules.iter().enumerate() {
        let Some(binding) = &later.credential else {
            continue;
        };
        for (first, earlier) in policy.rules[..second].iter().enumerate() {
            if !earlier.subsumes(later) {
                continue;
            }
            let same_binding = earlier.credential.as_ref().is_some_and(|prior| {
                prior.header_name.eq_ignore_ascii_case(&binding.header_name)
                    && prior.secret_name == binding.secret_name
                    && prior.scheme == binding.scheme
            });
            if !same_binding {
                return Err(EgressProxyError::ShadowedCredential { first, second });
            }
        }
    }
    Ok(())
}

fn record_explicit_placeholder(
    placeholders: &mut BTreeMap<String, String>,
    cred: &CredentialBinding,
) -> Result<(), EgressProxyError> {
    let Some(explicit) = &cred.placeholder_token else {
        return Ok(());
    };
    if let Some(existing) = placeholders.get(&cred.secret_name) {
        if explicit != existing {
            return Err(EgressProxyError::ConflictingPlaceholders {
                secret_name: cred.secret_name.clone(),
            });
        }
        return Ok(());
    }
    placeholders.insert(cred.secret_name.clone(), explicit.clone());
    Ok(())
}

struct ActiveConnectionGuard {
    state: Arc<ProxyState>,
}

impl Drop for ActiveConnectionGuard {
    fn drop(&mut self) {
        self.state.active_connections.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Socket shared by the client I/O and active-connection shutdown paths.
pub(crate) enum ProxySocket {
    Tcp(TcpStream),
    Unix(UnixStream),
}

impl ProxySocket {
    pub(crate) fn set_read_timeout(&self, timeout: Duration) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.set_read_timeout(Some(timeout)),
            Self::Unix(s) => s.set_read_timeout(Some(timeout)),
        }
    }

    pub(crate) fn set_write_timeout(&self, timeout: Duration) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.set_write_timeout(Some(timeout)),
            Self::Unix(s) => s.set_write_timeout(Some(timeout)),
        }
    }

    pub(crate) fn shutdown(&self) {
        match self {
            Self::Tcp(s) => {
                let _ = s.shutdown(Shutdown::Both);
            }
            Self::Unix(s) => {
                let _ = s.shutdown(Shutdown::Both);
            }
        }
    }

    pub(crate) fn clone_shutdown_handle(&self) -> io::Result<Self> {
        match self {
            Self::Tcp(s) => s.try_clone().map(Self::Tcp),
            Self::Unix(s) => s.try_clone().map(Self::Unix),
        }
    }

    fn set_blocking(&self) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.set_nonblocking(false),
            Self::Unix(s) => s.set_nonblocking(false),
        }
    }
}

/// Client socket wrapper enforcing a total per-connection [`ConnectionDeadline`]
/// on every read and write, propagating socket timeout errors cleanly.
#[derive(Clone)]
pub(crate) struct DeadlinedClient {
    stream: Arc<ProxySocket>,
    deadline: ConnectionDeadline,
}

impl DeadlinedClient {
    pub(crate) fn new(stream: ProxySocket, deadline: ConnectionDeadline) -> Self {
        Self {
            stream: Arc::new(stream),
            deadline,
        }
    }

    pub(crate) fn shutdown(&self) {
        self.stream.shutdown();
    }

    fn apply_read_deadline(&self) -> io::Result<()> {
        self.stream
            .set_read_timeout(self.deadline.timeout_or_err()?)
    }

    fn apply_write_deadline(&self) -> io::Result<()> {
        self.stream
            .set_write_timeout(self.deadline.timeout_or_err()?)
    }
}

impl Read for DeadlinedClient {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.apply_read_deadline()?;
        match self.stream.as_ref() {
            ProxySocket::Tcp(s) => Read::read(&mut { s }, buf),
            ProxySocket::Unix(s) => Read::read(&mut { s }, buf),
        }
    }
}

impl Write for DeadlinedClient {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.apply_write_deadline()?;
        match self.stream.as_ref() {
            ProxySocket::Tcp(s) => Write::write(&mut { s }, buf),
            ProxySocket::Unix(s) => Write::write(&mut { s }, buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.apply_write_deadline()?;
        match self.stream.as_ref() {
            ProxySocket::Tcp(s) => Write::flush(&mut { s }),
            ProxySocket::Unix(s) => Write::flush(&mut { s }),
        }
    }
}

fn accept_client(listener: &BoundListener) -> io::Result<ProxySocket> {
    let accepted = match listener {
        BoundListener::Tcp(tcp) => tcp.accept().map(|(s, _)| ProxySocket::Tcp(s)),
        BoundListener::Unix(unix) => unix.accept().map(|(s, _)| ProxySocket::Unix(s)),
    };
    accepted.and_then(|stream| stream.set_blocking().map(|()| stream))
}

fn is_transient_accept_error(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::ConnectionAborted | io::ErrorKind::WouldBlock
    ) || matches!(err.raw_os_error(), Some(libc::EMFILE | libc::ENFILE))
}

fn accept_loop(listener: BoundListener, state: Arc<ProxyState>, shutdown: Arc<AtomicBool>) {
    let mut next = || accept_client(&listener);
    accept_loop_with(&mut next, state, shutdown);
}

pub(crate) fn accept_loop_with(
    accept_next: &mut dyn FnMut() -> io::Result<ProxySocket>,
    state: Arc<ProxyState>,
    shutdown: Arc<AtomicBool>,
) {
    let mut workers: Vec<JoinHandle<()>> = Vec::new();
    loop {
        workers.retain(|h| !h.is_finished());
        match accept_next() {
            Ok(stream) if !shutdown.load(Ordering::SeqCst) => {
                dispatch_worker(stream, &state, &mut workers);
            }
            Ok(_) => break,
            Err(err) if !shutdown.load(Ordering::SeqCst) && is_transient_accept_error(&err) => {
                thread::park_timeout(ACCEPT_RETRY);
            }
            Err(_) => break,
        }
    }
    for handle in workers {
        let _ = handle.join();
    }
}

fn dispatch_worker(
    stream: ProxySocket,
    state: &Arc<ProxyState>,
    workers: &mut Vec<JoinHandle<()>>,
) {
    dispatch_worker_with(
        stream,
        state,
        workers,
        ProxySocket::clone_shutdown_handle,
        spawn_worker,
    );
}

struct ProxyWorker {
    client: DeadlinedClient,
    connection: ActiveConnectionGuard,
    _socket: ActiveSocketGuard,
}

fn spawn_worker(worker: ProxyWorker) -> io::Result<JoinHandle<()>> {
    thread::Builder::new().spawn(move || {
        let ProxyWorker {
            client,
            connection,
            _socket,
        } = worker;
        let deadline = client.deadline;
        http::handle_client(client, deadline, &connection.state);
    })
}

fn dispatch_worker_with(
    stream: ProxySocket,
    state: &Arc<ProxyState>,
    workers: &mut Vec<JoinHandle<()>>,
    clone_handle: impl FnOnce(&ProxySocket) -> io::Result<ProxySocket>,
    spawn: impl FnOnce(ProxyWorker) -> io::Result<JoinHandle<()>>,
) {
    let prev = state.active_connections.fetch_add(1, Ordering::SeqCst);
    let connection = ActiveConnectionGuard {
        state: Arc::clone(state),
    };
    let mut client = DeadlinedClient::new(stream, ConnectionDeadline::start(&state.config));
    if prev >= state.config.max_concurrent_connections {
        reject_over_capacity(&mut client, state);
        return;
    }
    let Ok(shutdown_handle) = clone_handle(&client.stream) else {
        reject_over_capacity(&mut client, state);
        return;
    };
    let socket = ActiveSockets::register(&state.active_sockets, shutdown_handle);
    let worker = ProxyWorker {
        client: client.clone(),
        connection,
        _socket: socket,
    };
    match spawn(worker) {
        Ok(handle) => workers.push(handle),
        Err(_) => reject_over_capacity(&mut client, state),
    }
}

fn reject_over_capacity(client: &mut DeadlinedClient, state: &ProxyState) {
    http::deny_and_reply(
        client,
        state,
        None,
        EgressDenyReason::ConcurrencyLimitReached,
    );
}
