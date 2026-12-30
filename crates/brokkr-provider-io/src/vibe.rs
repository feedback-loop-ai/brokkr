//! Only the host redeems Vibe's single-use OIDC refresh token. Every seat
//! stages under Vibe's lock and publishes only an access credential.
//! Child-writable data is never a source of host credentials.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use brokkr_drivers::services::vibe::{
    self as stage, read_bounded, read_bounded_regular, sha256, CLI_OIDC_KEY, CREDENTIAL_LIMIT,
    MAX_STAGED_REFRESH_BYTES, OIDC_FILE, SECRET_NAME,
};
use brokkr_drivers::services::{
    StagedRead, StagedRefreshError, StagedUpdate, VibeTurn, VibeTurnCoordinator,
};

const REFRESH_LOCK_FILE: &str = ".oidc_tokens.json.refresh.lock";
const REFRESH_RECORD: &str = ".oidc_tokens.json.brokkr-refresh";
const PREFLIGHT_REFRESH_WINDOW_SECS: f64 = 300.0;
const PROACTIVE_COOLDOWN_SECS: f64 = 60.0;
const WATCH_POLL_INTERVAL: Duration = Duration::from_millis(250);
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const DISCOVERY_LIMIT: u64 = 64 * 1024;
const TOKEN_RESPONSE_LIMIT: u64 = 256 * 1024;

struct RefreshRequest {
    issuer: String,
    client_id: String,
    refresh_token: String,
}

#[derive(Deserialize)]
struct OidcTokenResponse {
    access_token: String,
    #[serde(default, deserialize_with = "present_refresh_token")]
    refresh_token: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default)]
    expires_in: Option<f64>,
}

// Only omission or an exact echo confirms retention. A response with
// explicit null must leave the pre-POST reservation intact.
fn present_refresh_token<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<String>, D::Error> {
    String::deserialize(input).map(Some)
}

type RawObject = BTreeMap<String, Box<RawValue>>;
type SecretMask = (&'static str, Vec<u8>);

#[derive(Deserialize)]
struct OidcDiscovery {
    token_endpoint: String,
}

#[derive(Deserialize)]
struct JwtExp {
    exp: f64,
}

enum OidcDocument {
    Envelope {
        outer: RawObject,
        entries: RawObject,
        entry: RawObject,
    },
    Flat(RawObject),
}

impl OidcDocument {
    fn parse(raw: &[u8]) -> Option<Self> {
        let outer: RawObject = serde_json::from_slice(raw).ok()?;
        if let Some(entries_raw) = outer.get("entries") {
            let entries: RawObject = serde_json::from_str(entries_raw.get()).ok()?;
            let entry_raw = entries.get(CLI_OIDC_KEY)?;
            let inner: String = serde_json::from_str(entry_raw.get()).ok()?;
            let entry: RawObject = serde_json::from_str(&inner).ok()?;
            return Some(Self::Envelope {
                outer,
                entries,
                entry,
            });
        }
        Some(Self::Flat(outer))
    }

    fn entry(&self) -> &RawObject {
        match self {
            Self::Envelope { entry, .. } | Self::Flat(entry) => entry,
        }
    }

    fn entry_mut(&mut self) -> &mut RawObject {
        match self {
            Self::Envelope { entry, .. } | Self::Flat(entry) => entry,
        }
    }

    fn into_bytes(mut self, response: &OidcTokenResponse, now_secs: f64) -> Option<Vec<u8>> {
        if response.access_token.trim().is_empty() {
            return None;
        }
        update_entry(self.entry_mut(), response, now_secs);
        Some(self.encode())
    }

    fn encode(self) -> Vec<u8> {
        match self {
            Self::Envelope {
                mut outer,
                mut entries,
                entry,
            } => {
                let inner =
                    serde_json::to_string(&entry).expect("validated OIDC token entry serializes");
                entries.insert(CLI_OIDC_KEY.to_owned(), raw_string(&inner));
                let entries_json =
                    serde_json::to_string(&entries).expect("OIDC entries map serializes");
                outer.insert(
                    "entries".to_owned(),
                    RawValue::from_string(entries_json).expect("entries JSON is valid RawValue"),
                );
                serde_json::to_vec(&outer).expect("validated OIDC envelope serializes")
            }
            Self::Flat(entry) => {
                serde_json::to_vec(&entry).expect("validated flat OIDC entry serializes")
            }
        }
    }

    /// The measured file store uses a JSON string inside the entries map.
    /// Only the CLI entry belongs to this seat. Never copy other credentials.
    fn for_seat(mut self, refresh: &HashSet<String>) -> Result<stage::SeatDocument, stage::Error> {
        if let Self::Envelope { outer, entries, .. } = &mut self {
            outer.remove("refresh_token");
            entries.clear();
        }
        self.entry_mut().remove("refresh_token");
        stage::checked_seat(
            self.normalized()
                .ok_or(stage::Error::CredentialMalformed(OIDC_FILE))?,
            refresh,
        )
    }

    /// Compare the contents of both JSON layers, independent of formatting
    /// and object member order. Validation rejects duplicates before this.
    fn normalized(mut self) -> Option<Vec<u8>> {
        fn normalize(fields: &mut RawObject) -> Option<()> {
            let value = serde_json::to_value(&*fields).ok()?;
            *fields = serde_json::from_slice(&serde_json::to_vec(&value).ok()?).ok()?;
            Some(())
        }
        if let Self::Envelope { outer, .. } = &mut self {
            outer.remove("entries");
            normalize(outer)?;
        }
        normalize(self.entry_mut())?;
        Some(self.encode())
    }
}

fn raw_string(text: &str) -> Box<RawValue> {
    let encoded = serde_json::to_string(text).expect("JSON string serializes");
    RawValue::from_string(encoded).expect("JSON string is valid RawValue")
}

fn raw_f64(number: f64) -> Box<RawValue> {
    let encoded = serde_json::to_string(&number).expect("finite f64 serializes");
    RawValue::from_string(encoded).expect("finite f64 is valid RawValue")
}

fn field_str(entry: &RawObject, key: &str) -> Option<String> {
    let raw = entry.get(key)?;
    let value: String = serde_json::from_str(raw.get()).ok()?;
    (!value.trim().is_empty()).then_some(value)
}

fn field_f64(entry: &RawObject, key: &str) -> Option<f64> {
    let raw = entry.get(key)?;
    serde_json::from_str::<f64>(raw.get()).ok()
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
}

fn positive_finite(value: Option<f64>) -> Option<f64> {
    value.filter(|number| number.is_finite() && *number > 0.0)
}

fn effective_expiry(entry: &RawObject) -> Option<f64> {
    positive_finite(field_f64(entry, "expires_at"))
}

fn needs_refresh(doc: &OidcDocument, now_secs: f64, window_secs: f64) -> Option<RefreshRequest> {
    let entry = doc.entry();
    let expiry = effective_expiry(entry)?;
    if expiry > now_secs + window_secs {
        return None;
    }
    Some(RefreshRequest {
        issuer: field_str(entry, "issuer")?,
        client_id: field_str(entry, "client_id")?,
        refresh_token: field_str(entry, "refresh_token")?,
    })
}

fn jwt_exp(token: &str) -> Option<f64> {
    let payload = token.split('.').nth(1)?;
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .ok()?;
    let claims: JwtExp = serde_json::from_slice(&decoded).ok()?;
    Some(claims.exp)
}

fn update_entry(entry: &mut RawObject, response: &OidcTokenResponse, now_secs: f64) {
    entry.insert(
        "access_token".to_owned(),
        raw_string(&response.access_token),
    );
    if let Some(refresh_token) = non_empty(response.refresh_token.as_deref()) {
        entry.insert("refresh_token".to_owned(), raw_string(&refresh_token));
    }
    let expires_at = positive_finite(response.expires_in).map(|secs| now_secs + secs);
    if let Some(at) = expires_at {
        entry.insert("expires_at".to_owned(), raw_f64(at));
    } else {
        entry.remove("expires_at");
    }
    if let Some(id_token) = non_empty(response.id_token.as_deref()) {
        let id_exp = jwt_exp(&id_token).or(expires_at);
        entry.insert("id_token".to_owned(), raw_string(&id_token));
        if let Some(at) = id_exp {
            entry.insert("id_token_expires_at".to_owned(), raw_f64(at));
        } else {
            entry.remove("id_token_expires_at");
        }
    } else {
        entry.remove("id_token_expires_at");
    }
}

fn valid_host(host: &str) -> bool {
    if let Some(literal) = host.strip_prefix('[') {
        return literal
            .strip_suffix(']')
            .is_some_and(|ip| ip.parse::<std::net::Ipv6Addr>().is_ok());
    }
    let name = host.strip_suffix('.').unwrap_or(host);
    if name.len() > 253
        || !name.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return false;
    }
    !brokkr_core::egress::is_numeric_ipv4_spelling(name)
        || host.parse::<std::net::Ipv4Addr>().is_ok()
}

fn is_https_url(url: &str) -> bool {
    let Ok(uri) = url.parse::<ureq::http::Uri>() else {
        return false;
    };
    let Some(authority) = uri.authority() else {
        return false;
    };
    let host = authority.host();
    uri.scheme_str() == Some("https")
        && valid_host(host)
        && !authority.as_str().contains('@')
        && (authority.as_str() == host || authority.port_u16().is_some())
        && !url.contains([' ', '#'])
}

fn discover(
    req: &RefreshRequest,
) -> Option<impl FnOnce(&RefreshRequest) -> Option<OidcTokenResponse>> {
    discover_checked(req, is_https_url)
}

fn discover_checked(
    req: &RefreshRequest,
    allow_url: fn(&str) -> bool,
) -> Option<impl FnOnce(&RefreshRequest) -> Option<OidcTokenResponse>> {
    if !allow_url(&req.issuer) {
        return None;
    }
    let config = ureq::Agent::config_builder()
        .max_redirects(0)
        .timeout_global(Some(HTTP_TIMEOUT))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let discovery_url = format!(
        "{}/.well-known/openid-configuration",
        req.issuer.trim_end_matches('/')
    );
    let discovery: OidcDiscovery = agent
        .get(&discovery_url)
        .call()
        .ok()?
        .into_body()
        .with_config()
        .limit(DISCOVERY_LIMIT)
        .read_json()
        .ok()?;
    if !allow_url(&discovery.token_endpoint) {
        return None;
    }
    Some(move |req: &RefreshRequest| {
        let reply = agent
            .post(&discovery.token_endpoint)
            .send_form([
                ("grant_type", "refresh_token"),
                ("client_id", req.client_id.as_str()),
                ("refresh_token", req.refresh_token.as_str()),
            ])
            .ok()?;
        if reply.status() != 200 {
            return None;
        }
        let response: OidcTokenResponse = reply
            .into_body()
            .with_config()
            .limit(TOKEN_RESPONSE_LIMIT)
            .read_json()
            .ok()?;
        (!response.access_token.trim().is_empty()).then_some(response)
    })
}

fn open_refresh_lock(dir: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(dir.join(REFRESH_LOCK_FILE))
}

fn lock_refresh(dir: &Path) -> io::Result<File> {
    let file = open_refresh_lock(dir)?;
    file.lock()?;
    Ok(file)
}

fn try_lock_refresh(dir: &Path) -> Option<File> {
    let file = open_refresh_lock(dir).ok()?;
    file.try_lock().ok()?;
    Some(file)
}

fn read_regular_oidc(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    read_bounded(path, OIDC_FILE).ok()
}

fn atomic_replace_private(
    dir: &Path,
    name: &str,
    bytes: &[u8],
    unchanged: impl FnOnce(&Path) -> bool,
) -> io::Result<()> {
    let tmp_name = format!(
        ".{OIDC_FILE}.brokkr-sync-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    );
    let tmp_path = dir.join(tmp_name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(&tmp_path)?;
    let write_and_rename = || -> io::Result<()> {
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        let path = dir.join(name);
        if !unchanged(&path) {
            return Err(io::Error::other("OIDC credential changed during refresh"));
        }
        fs::rename(&tmp_path, path)
    };
    if let Err(err) = write_and_rename() {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

fn unix_now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock is at or after UNIX_EPOCH")
        .as_secs_f64()
}

/// An exchange can consume a token even if its response or the subsequent
/// host rename is lost. Reserve it durably before sending, under the same lock
/// as the host document. A fresh setup supplies a different token.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Redemption {
    #[serde(deserialize_with = "read_spent")]
    spent: VecDeque<[u8; 32]>,
    at: f64,
    #[serde(default)]
    issued_at: Option<f64>,
}

// Accept the original single-digest record without losing its reservation.
fn read_spent<'de, D: serde::Deserializer<'de>>(input: D) -> Result<VecDeque<[u8; 32]>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Spent {
        Legacy([u8; 32]),
        History(VecDeque<[u8; 32]>),
    }
    Ok(match Spent::deserialize(input)? {
        Spent::Legacy(digest) => VecDeque::from([digest]),
        Spent::History(history) => history,
    })
}

// Even the longest JSON encoding of 4096 SHA-256 digests fits the read bound.
const HISTORY_LIMIT: usize = 4096;

impl Redemption {
    fn eligible(dir: &Path, req: &RefreshRequest, now: f64, expiry: f64) -> Option<Self> {
        let path = dir.join(REFRESH_RECORD);
        if stage::existing(&path).ok()?.is_none() {
            return Some(Self {
                spent: VecDeque::new(),
                at: now,
                issued_at: None,
            });
        }
        let mut record: Self = serde_json::from_slice(&read_regular_oidc(&path)?).ok()?;
        // Discovery failures advance the shared cooldown, but only a
        // reservation starts a new observed access-token lifetime.
        let too_early = record.issued_at.is_some_and(|issued| {
            let lifetime = (expiry - issued).max(0.0);
            now < expiry - lifetime / 5.0
        });
        if record.spent.contains(&sha256(req.refresh_token.as_bytes()))
            || now < record.at + PROACTIVE_COOLDOWN_SECS
            || too_early
        {
            return None;
        }
        record.at = now;
        Some(record)
    }

    fn reserve(&mut self, dir: &Path, req: &RefreshRequest) -> Option<()> {
        while self.spent.len() >= HISTORY_LIMIT {
            self.spent.pop_front();
        }
        self.issued_at = Some(self.at);
        self.spent.push_back(sha256(req.refresh_token.as_bytes()));
        self.persist(dir)
    }

    fn persist(&self, dir: &Path) -> Option<()> {
        let record = serde_json::to_vec(self).expect("redemption serializes");
        atomic_replace_private(dir, REFRESH_RECORD, &record, |_| true).ok()
    }
}

struct SyncState {
    staged_digest: [u8; 32],
    seen_digests: HashSet<[u8; 32]>,
    masked_digests: HashSet<[u8; 32]>,
    pending_masks: Vec<SecretMask>,
    violation: Option<StagedRefreshError>,
}

impl SyncState {
    fn register(&mut self, digest: [u8; 32], secrets: Vec<SecretMask>) {
        if self.masked_digests.insert(digest) {
            self.pending_masks.extend(secrets);
        }
    }

    fn observe(&mut self, path: &Path) -> Option<[u8; 32]> {
        match self.check(path) {
            Ok(digest) => self.violation.is_none().then_some(digest),
            Err(error) => {
                self.violation.get_or_insert(error);
                None
            }
        }
    }

    fn check(&mut self, path: &Path) -> Result<[u8; 32], StagedRefreshError> {
        let bytes = read_bounded_regular(path, MAX_STAGED_REFRESH_BYTES)?;
        let digest = sha256(&bytes);
        if digest == self.staged_digest {
            return Ok(digest);
        }
        let invalid = || StagedRefreshError::InvalidContent {
            path: path.to_owned(),
        };
        match stage::read_oidc_secrets(&bytes) {
            StagedRead::Valid(secrets) => self.register(digest, secrets),
            StagedRead::Invalid { secrets } => {
                self.register(digest, secrets);
                return Err(invalid());
            }
            StagedRead::Unparseable => return Err(invalid()),
        }
        let normalized = OidcDocument::parse(&bytes)
            .and_then(OidcDocument::normalized)
            .ok_or_else(invalid)?;
        let identity = sha256(&normalized);
        if identity == self.staged_digest {
            // Use the actual bytes for CAS, keeping the published identity.
            return Ok(digest);
        }
        if self.seen_digests.contains(&identity) {
            return Err(StagedRefreshError::Reverted {
                path: path.to_owned(),
            });
        }
        Err(invalid())
    }
}

struct HostDocument {
    doc: OidcDocument,
    digest: [u8; 32],
    refresh: HashSet<String>,
}

impl HostDocument {
    fn into_seat(self) -> Option<stage::SeatDocument> {
        self.doc.for_seat(&self.refresh).ok()
    }
}

struct OidcSync {
    source_dir: PathBuf,
    staged_home: PathBuf,
    state: Mutex<SyncState>,
}

impl OidcSync {
    fn new(source_dir: PathBuf, staged_home: PathBuf, staged_digest: [u8; 32]) -> Self {
        Self {
            source_dir,
            staged_home,
            state: Mutex::new(SyncState {
                staged_digest,
                seen_digests: HashSet::from([staged_digest]),
                masked_digests: HashSet::new(),
                pending_masks: Vec::new(),
                violation: None,
            }),
        }
    }

    fn checkpoint(&self) -> StagedUpdate {
        let mut state = self.state.lock().expect("oidc sync state");
        state.observe(&self.staged_home.join(OIDC_FILE));
        StagedUpdate {
            secrets: std::mem::take(&mut state.pending_masks),
            violation: state.violation.clone(),
        }
    }

    /// The watcher and stream reader share this attempt's pending masks.
    /// Register before either rename. The reader drains before every row and
    /// after joining the watcher, even if the child has since changed the file.
    fn validated_host(&self, bytes: &[u8]) -> Option<HostDocument> {
        let digest = sha256(bytes);
        let (preview, refresh) = stage::inspect_oidc(bytes);
        self.state
            .lock()
            .expect("oidc sync state")
            .register(digest, preview.secrets);
        if preview.error.is_some() {
            return None;
        }
        Some(HostDocument {
            doc: OidcDocument::parse(bytes)?,
            digest,
            refresh,
        })
    }

    fn observe_staged(&self) -> Option<[u8; 32]> {
        self.state
            .lock()
            .expect("oidc sync state")
            .observe(&self.staged_home.join(OIDC_FILE))
    }

    fn coordinate<F>(
        &self,
        clock: impl FnOnce() -> f64,
        discover: impl FnOnce(&RefreshRequest) -> Option<F>,
    ) -> Option<()>
    where
        F: FnOnce(&RefreshRequest) -> Option<OidcTokenResponse>,
    {
        // Always acquire the host lock first. Never wait for a child-held lock.
        let host_lock = lock_refresh(&self.source_dir).ok()?;
        self.coordinate_locked(host_lock, clock(), discover)
    }

    fn coordinate_locked<F>(
        &self,
        _host_lock: File,
        now: f64,
        discover: impl FnOnce(&RefreshRequest) -> Option<F>,
    ) -> Option<()>
    where
        F: FnOnce(&RefreshRequest) -> Option<OidcTokenResponse>,
    {
        let _staged_lock = try_lock_refresh(&self.staged_home)?;
        let expected = self.observe_staged()?;
        let bytes = read_regular_oidc(&self.source_dir.join(OIDC_FILE))?;
        let host = self.validated_host(&bytes)?;
        let stage::SeatDocument {
            bytes: staged,
            secrets,
        } = self.refresh_if_due(host, now, discover)?;
        let digest = sha256(&staged);
        let mut state = self.state.lock().expect("oidc sync state");
        if state.violation.is_some() || state.seen_digests.contains(&digest) {
            return None;
        }
        state.register(digest, secrets);
        // The last CAS read is also an observation. Latch a substitution
        // made during the HTTP exchange even if the child later undoes it.
        atomic_replace_private(&self.staged_home, OIDC_FILE, &staged, |path| {
            state.observe(path) == Some(expected)
        })
        .ok()?;
        state.seen_digests.insert(digest);
        state.staged_digest = digest;
        Some(())
    }

    fn refresh_if_due<F>(
        &self,
        host: HostDocument,
        now: f64,
        discover: impl FnOnce(&RefreshRequest) -> Option<F>,
    ) -> Option<stage::SeatDocument>
    where
        F: FnOnce(&RefreshRequest) -> Option<OidcTokenResponse>,
    {
        let Some(req) = needs_refresh(&host.doc, now, PREFLIGHT_REFRESH_WINDOW_SECS) else {
            return host.into_seat();
        };
        let expiry = effective_expiry(host.doc.entry())?;
        let Some(mut record) = Redemption::eligible(&self.source_dir, &req, now, expiry) else {
            return host.into_seat();
        };
        let Some(send) = discover(&req) else {
            // Share the cooldown across lanes without spending an unsent token.
            record.persist(&self.source_dir)?;
            return host.into_seat();
        };
        record.reserve(&self.source_dir, &req)?;
        let Some(response) = send(&req) else {
            return host.into_seat();
        };
        let retained = response
            .refresh_token
            .as_deref()
            .is_none_or(|token| token == req.refresh_token);
        let seat = self.commit_refresh(host, response, now)?;
        // RFC 6749 §6 permits reuse only after a confirmed non-rotating
        // response and successful host CAS. Keep the shared cooldown.
        if retained {
            record.spent.pop_back();
            record.persist(&self.source_dir)?;
        }
        Some(seat)
    }

    fn commit_refresh(
        &self,
        host: HostDocument,
        response: OidcTokenResponse,
        now: f64,
    ) -> Option<stage::SeatDocument> {
        let leaves: Vec<_> = [
            Some(&response.access_token),
            response.refresh_token.as_ref(),
            response.id_token.as_ref(),
        ]
        .into_iter()
        .flatten()
        .map(|value| (SECRET_NAME, value.as_bytes().to_vec()))
        .collect();
        self.state
            .lock()
            .expect("oidc sync state")
            .pending_masks
            .extend(leaves);
        let refreshed = host.doc.into_bytes(&response, now)?;
        if refreshed.len() as u64 > CREDENTIAL_LIMIT {
            return None;
        }
        let mut updated = self.validated_host(&refreshed)?;
        // A later poll can only recover the new tokens from disk. Check the
        // projection against both generations before replacing the host file.
        updated.refresh.extend(host.refresh);
        let seat = updated.into_seat()?;
        atomic_replace_private(&self.source_dir, OIDC_FILE, &refreshed, |path| {
            read_regular_oidc(path).as_deref().map(sha256) == Some(host.digest)
        })
        .ok()?;
        Some(seat)
    }

    fn start_watch(self: &Arc<Self>) -> OidcWatchGuard {
        let (stop_tx, stop_rx) = mpsc::channel();
        let sync = Arc::clone(self);
        let worker = thread::Builder::new()
            .name("oidc-sync".to_owned())
            .spawn(move || {
                while matches!(
                    stop_rx.recv_timeout(WATCH_POLL_INTERVAL),
                    Err(RecvTimeoutError::Timeout)
                ) {
                    // A sibling can outlive this turn. Never block shutdown
                    // waiting for its lock, just retry on the next poll.
                    if let Some(lock) = try_lock_refresh(&sync.source_dir) {
                        sync.coordinate_locked(lock, unix_now_secs(), discover);
                    }
                }
            })
            .expect("spawn vibe oidc watcher");
        OidcWatchGuard {
            stop: Some(stop_tx),
            worker: Some(worker),
        }
    }
}

/// Stops and joins the one-way watcher on every exit path.
struct OidcWatchGuard {
    stop: Option<Sender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for OidcWatchGuard {
    fn drop(&mut self) {
        drop(self.stop.take());
        let _ = self.worker.take().expect("watch worker joined once").join();
    }
}

/// The host service for Vibe's file-backed OIDC login.
pub struct VibeOidc;

impl VibeTurnCoordinator for VibeOidc {
    fn preview(&self, source: &Path) -> Result<stage::OidcPreview, stage::Error> {
        Ok(stage::preview_oidc(source))
    }

    fn prepare(
        &self,
        source: &Path,
        home: &Path,
        mask: &dyn Fn(&str, Vec<u8>),
    ) -> Result<Box<dyn VibeTurn>, stage::Error> {
        let sync = prepare(source, home, mask)?;
        Ok(Box::new(Turn { sync, watch: None }))
    }
}

fn prepare(
    source: &Path,
    home: &Path,
    mask: &dyn Fn(&str, Vec<u8>),
) -> Result<Arc<OidcSync>, stage::Error> {
    let _lock = lock_refresh(source).map_err(stage::Error::Io)?;
    let (bytes, refresh) = stage::read_credentials(source, home, mask)?;
    let seat = OidcDocument::parse(&bytes)
        .ok_or(stage::Error::CredentialEmpty(OIDC_FILE))?
        .for_seat(&refresh)?;
    for (name, value) in seat.secrets {
        mask(name, value);
    }
    atomic_replace_private(home, OIDC_FILE, &seat.bytes, |_| true).map_err(stage::Error::Io)?;
    let digest = sha256(&seat.bytes);
    Ok(Arc::new(OidcSync::new(
        source.to_owned(),
        home.to_owned(),
        digest,
    )))
}

struct Turn {
    sync: Arc<OidcSync>,
    watch: Option<OidcWatchGuard>,
}

impl VibeTurn for Turn {
    fn coordinate(&mut self) {
        self.sync.coordinate(unix_now_secs, discover);
        self.watch = Some(self.sync.start_watch());
    }

    fn verifier(&self) -> Box<dyn Fn() -> StagedUpdate> {
        let sync = Arc::clone(&self.sync);
        Box::new(move || sync.checkpoint())
    }

    fn finalize(self: Box<Self>) {
        drop(self.watch);
    }
}

#[cfg(test)]
mod tests;
