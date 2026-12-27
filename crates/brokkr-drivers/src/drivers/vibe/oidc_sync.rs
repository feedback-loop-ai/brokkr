//! Serialized compare-and-swap sync and concurrent refresh coordination for
//! Mistral Vibe OIDC tokens.
//!
//! Mistral Vibe 3.2.7 uses OAuth 2.1 refresh-token rotation: when a boxed seat
//! renews its short-lived access or ID token inside its ephemeral `VIBE_HOME`,
//! Mistral's OIDC server invalidates the previous `refresh_token`.
//!
//! This module coordinates host `~/.vibe/oidc_tokens.json` and each boxed
//! seat's isolated `VIBE_HOME/oidc_tokens.json` under Vibe's own cross-process
//! lock (`.oidc_tokens.json.refresh.lock`):
//! 1. **Pre-flight & mid-run refresh coordination**: under the host lock, when
//!    an access or ID token is near expiry, exactly one seat performs an
//!    OAuth 2.1 refresh and atomically updates `~/.vibe/oidc_tokens.json`;
//!    concurrent siblings observe the refreshed document and propagate it
//!    atomically into their private `VIBE_HOME` while registering its secrets
//!    in their redaction mask.
//! 2. **Live & exit compare-and-swap write-back**: whenever a seat's child
//!    rotates `VIBE_HOME/oidc_tokens.json`, a live watcher and every exit path
//!    (including signal, error, timeout, and cancellation) validate the rotated
//!    document and atomically replace `~/.vibe/oidc_tokens.json` (`0600`,
//!    `O_NOFOLLOW`) only when the host file still holds the last synced digest,
//!    never clobbering a concurrent `vibe --setup` or sibling rotation.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::drivers::secret_mask::{sha256, StagedRead};

use super::stage::{parse_oidc, read_bounded, read_oidc_secrets, CREDENTIAL_LIMIT, OIDC_FILE};

const REFRESH_LOCK_FILE: &str = ".oidc_tokens.json.refresh.lock";
const CLI_OIDC_KEY: &str = "cli-oidc:v1:tokens";
/// Proactively refresh when `expires_at` or `id_token_expires_at` is within
/// ten minutes so concurrent boxed seats do not race on a single-use token.
pub(crate) const PREFLIGHT_REFRESH_WINDOW_SECS: f64 = 600.0;
const PROACTIVE_COOLDOWN: Duration = Duration::from_secs(60);
const WATCH_POLL_INTERVAL: Duration = Duration::from_millis(250);
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const DISCOVERY_LIMIT: u64 = 64 * 1024;
const TOKEN_RESPONSE_LIMIT: u64 = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RefreshRequest {
    pub(crate) issuer: String,
    pub(crate) client_id: String,
    pub(crate) refresh_token: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct OidcTokenResponse {
    pub(crate) access_token: String,
    #[serde(default)]
    pub(crate) refresh_token: Option<String>,
    #[serde(default)]
    pub(crate) id_token: Option<String>,
    #[serde(default)]
    pub(crate) expires_in: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SyncOutcome {
    Unchanged,
    PushedToHost,
    PulledFromHost,
    HostMoved,
}

type RawObject = BTreeMap<String, Box<RawValue>>;
type SecretMask = (&'static str, Vec<u8>);
type ValidOidc = (Vec<u8>, Vec<SecretMask>);
type SharedRefresher = Arc<dyn Fn(&RefreshRequest) -> Option<OidcTokenResponse> + Send + Sync>;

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

    fn into_bytes(self, response: &OidcTokenResponse, now_secs: f64) -> Option<Vec<u8>> {
        if response.access_token.trim().is_empty() {
            return None;
        }
        match self {
            Self::Envelope {
                mut outer,
                mut entries,
                mut entry,
            } => {
                update_entry(&mut entry, response, now_secs);
                let inner =
                    serde_json::to_string(&entry).expect("validated OIDC token entry serializes");
                entries.insert(CLI_OIDC_KEY.to_owned(), raw_string(&inner));
                let entries_json =
                    serde_json::to_string(&entries).expect("OIDC entries map serializes");
                outer.insert(
                    "entries".to_owned(),
                    RawValue::from_string(entries_json).expect("entries JSON is valid RawValue"),
                );
                Some(serde_json::to_vec(&outer).expect("validated OIDC envelope serializes"))
            }
            Self::Flat(mut entry) => {
                update_entry(&mut entry, response, now_secs);
                Some(serde_json::to_vec(&entry).expect("validated flat OIDC entry serializes"))
            }
        }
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
    match (
        field_f64(entry, "expires_at"),
        field_f64(entry, "id_token_expires_at"),
    ) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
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

fn is_https_url(url: &str) -> bool {
    url.starts_with("https://")
}

fn http_refresh(req: &RefreshRequest) -> Option<OidcTokenResponse> {
    http_refresh_checked(req, is_https_url)
}

fn http_refresh_checked(
    req: &RefreshRequest,
    allow_url: fn(&str) -> bool,
) -> Option<OidcTokenResponse> {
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
    let response: OidcTokenResponse = agent
        .post(&discovery.token_endpoint)
        .send_form([
            ("grant_type", "refresh_token"),
            ("client_id", req.client_id.as_str()),
            ("refresh_token", req.refresh_token.as_str()),
        ])
        .ok()?
        .into_body()
        .with_config()
        .limit(TOKEN_RESPONSE_LIMIT)
        .read_json()
        .ok()?;
    (!response.access_token.trim().is_empty()).then_some(response)
}

fn same_oidc_identity(host_bytes: &[u8], staged_bytes: &[u8]) -> bool {
    let (Some(host_doc), Some(staged_doc)) = (
        OidcDocument::parse(host_bytes),
        OidcDocument::parse(staged_bytes),
    ) else {
        return false;
    };
    let (host, staged) = (host_doc.entry(), staged_doc.entry());
    field_str(host, "issuer") == field_str(staged, "issuer")
        && field_str(host, "client_id") == field_str(staged, "client_id")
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

pub(super) fn lock_refresh(dir: &Path) -> io::Result<File> {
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

fn atomic_replace_private(dir: &Path, bytes: &[u8]) -> io::Result<()> {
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
        fs::rename(&tmp_path, dir.join(OIDC_FILE))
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

fn read_valid_oidc(path: &Path) -> Option<ValidOidc> {
    let bytes = read_regular_oidc(path)?;
    let StagedRead::Valid(secrets) = read_oidc_secrets(&bytes) else {
        return None;
    };
    Some((bytes, secrets))
}

struct SyncState {
    synced_digest: [u8; 32],
    seen_digests: HashSet<[u8; 32]>,
    masked_digests: HashSet<[u8; 32]>,
    pending_host_digest: Option<[u8; 32]>,
    pending_masks: Vec<(&'static str, Vec<u8>)>,
    last_proactive: Option<Instant>,
    reverted: bool,
}

impl SyncState {
    fn queue_masks(&mut self, digest: [u8; 32], secrets: Vec<SecretMask>) {
        if self.masked_digests.insert(digest) {
            self.pending_masks.extend(secrets);
        }
    }
}

enum RefreshOutcome {
    NotRefreshed,
    UpdatedHost(ValidOidc),
    HostWriteFailed(ValidOidc),
}

/// Coordinates host `~/.vibe/oidc_tokens.json` and one boxed seat's isolated
/// `VIBE_HOME/oidc_tokens.json` across pre-flight refresh, live rotation,
/// sibling catch-up, and exit write-back.
pub(crate) struct OidcSync {
    source_dir: PathBuf,
    staged_home: PathBuf,
    state: Mutex<SyncState>,
}

impl OidcSync {
    pub(crate) fn new(source_dir: PathBuf, staged_home: PathBuf, initial_digest: [u8; 32]) -> Self {
        let mut seen_digests = HashSet::new();
        seen_digests.insert(initial_digest);
        Self {
            source_dir,
            staged_home,
            state: Mutex::new(SyncState {
                synced_digest: initial_digest,
                seen_digests,
                masked_digests: HashSet::new(),
                pending_host_digest: None,
                pending_masks: Vec::new(),
                last_proactive: None,
                reverted: false,
            }),
        }
    }

    /// Latch that staged credential verification observed a reversion so no
    /// subsequent sync or drop can promote a refused document to the host.
    pub(crate) fn latch_reverted(&self) {
        self.state.lock().expect("oidc sync state").reverted = true;
    }

    /// Coordinate pre-flight OIDC freshness under the host refresh lock before
    /// spawning Vibe: refresh once if near expiry, then pull any newer host
    /// document into the seat's isolated `VIBE_HOME`.
    pub(crate) fn prepare_for_turn(&self) -> bool {
        self.prepare_for_turn_with(unix_now_secs(), &http_refresh)
    }

    pub(crate) fn prepare_for_turn_with(
        &self,
        now_secs: f64,
        refresh: &dyn Fn(&RefreshRequest) -> Option<OidcTokenResponse>,
    ) -> bool {
        matches!(
            self.locked_pull_or_refresh(now_secs, Instant::now(), true, refresh),
            SyncOutcome::PulledFromHost
        )
    }

    /// Compare-and-swap write-back from `staged_home` to `source_dir` under
    /// `.oidc_tokens.json.refresh.lock`. Safe to call multiple times: advances
    /// the tracked digest on each successful sync so multi-rotation runs keep
    /// working and repeated calls are fast no-ops.
    pub(crate) fn sync_to_host(&self) -> bool {
        matches!(self.push_staged_to_host(), PushResult::Pushed)
    }

    /// Run one bi-directional coordination step while the child is running:
    /// push any local rotation to the host first, otherwise pull a sibling's
    /// rotation or perform a locked proactive refresh when near expiry.
    pub(crate) fn coordinate_step_with(
        &self,
        now_secs: f64,
        now_mono: Instant,
        refresh: &dyn Fn(&RefreshRequest) -> Option<OidcTokenResponse>,
    ) -> SyncOutcome {
        match self.push_staged_to_host() {
            PushResult::Pushed => return SyncOutcome::PushedToHost,
            PushResult::HostMoved => return SyncOutcome::HostMoved,
            PushResult::NoChange => {}
        }
        let Some(host_preview) = read_regular_oidc(&self.source_dir.join(OIDC_FILE)) else {
            return SyncOutcome::Unchanged;
        };
        let (synced_digest, can_proactive, reverted) = {
            let state = self.state.lock().expect("oidc sync state");
            let ready = state
                .last_proactive
                .is_none_or(|prev| now_mono.saturating_duration_since(prev) >= PROACTIVE_COOLDOWN);
            (state.synced_digest, ready, state.reverted)
        };
        if reverted {
            return SyncOutcome::Unchanged;
        }
        let host_changed = sha256(&host_preview) != synced_digest;
        let near_expiry = can_proactive
            && OidcDocument::parse(&host_preview)
                .and_then(|doc| needs_refresh(&doc, now_secs, PREFLIGHT_REFRESH_WINDOW_SECS))
                .is_some();
        if !host_changed && !near_expiry {
            return SyncOutcome::Unchanged;
        }
        self.locked_pull_or_refresh(now_secs, now_mono, can_proactive, refresh)
    }

    fn locked_pull_or_refresh(
        &self,
        now_secs: f64,
        now_mono: Instant,
        can_proactive: bool,
        refresh: &dyn Fn(&RefreshRequest) -> Option<OidcTokenResponse>,
    ) -> SyncOutcome {
        // Lock order everywhere: host lock (Level 1), then non-blocking staged
        // lock (Level 2). Using `try_lock` on child-writable `staged_home`
        // prevents a stalled or malicious child holding the staged lock from
        // deadlocking parent-child stdout reading or starving sibling seats
        // waiting on the host lock.
        let Ok(_host_lock) = lock_refresh(&self.source_dir) else {
            return SyncOutcome::Unchanged;
        };
        let Some(_staged_lock) = try_lock_refresh(&self.staged_home) else {
            return SyncOutcome::Unchanged;
        };
        let Some(staged_now) = read_regular_oidc(&self.staged_home.join(OIDC_FILE)) else {
            return SyncOutcome::Unchanged;
        };
        let staged_digest = sha256(&staged_now);
        let expected_digest = {
            let state = self.state.lock().expect("oidc sync state");
            if state.reverted {
                return SyncOutcome::Unchanged;
            }
            state.synced_digest
        };
        if staged_digest != expected_digest {
            // The child rotated the staged file while we waited for the lock;
            // do not redeem the old host refresh token — push the rotation instead.
            return match self.push_staged_to_host_locked() {
                PushResult::Pushed => SyncOutcome::PushedToHost,
                PushResult::HostMoved => SyncOutcome::HostMoved,
                PushResult::NoChange => SyncOutcome::Unchanged,
            };
        }
        let Some((mut host_bytes, mut secrets)) = read_valid_oidc(&self.source_dir.join(OIDC_FILE))
        else {
            return SyncOutcome::Unchanged;
        };
        let mut advance_synced = true;
        if can_proactive {
            match self.refresh_host_if_needed(&host_bytes, now_secs, now_mono, refresh) {
                RefreshOutcome::NotRefreshed => {}
                RefreshOutcome::UpdatedHost((refreshed, refreshed_secrets)) => {
                    host_bytes = refreshed;
                    secrets = refreshed_secrets;
                }
                RefreshOutcome::HostWriteFailed((refreshed, refreshed_secrets)) => {
                    host_bytes = refreshed;
                    secrets = refreshed_secrets;
                    advance_synced = false;
                }
            }
        }
        if self.pull_host_into_staged_locked(&host_bytes, secrets, advance_synced) {
            SyncOutcome::PulledFromHost
        } else {
            SyncOutcome::Unchanged
        }
    }

    fn refresh_host_if_needed(
        &self,
        host_bytes: &[u8],
        now_secs: f64,
        now_mono: Instant,
        refresh: &dyn Fn(&RefreshRequest) -> Option<OidcTokenResponse>,
    ) -> RefreshOutcome {
        let Some(doc) = OidcDocument::parse(host_bytes) else {
            return RefreshOutcome::NotRefreshed;
        };
        let Some(req) = needs_refresh(&doc, now_secs, PREFLIGHT_REFRESH_WINDOW_SECS) else {
            return RefreshOutcome::NotRefreshed;
        };
        self.state.lock().expect("oidc sync state").last_proactive = Some(now_mono);
        let Some(response) = refresh(&req) else {
            return RefreshOutcome::NotRefreshed;
        };
        let Some(refreshed) = doc.into_bytes(&response, now_secs) else {
            return RefreshOutcome::NotRefreshed;
        };
        if refreshed.len() as u64 > CREDENTIAL_LIMIT {
            return RefreshOutcome::NotRefreshed;
        }
        // Invariant: `OidcDocument::parse` + `into_bytes` preserves the JSON
        // object/envelope structure and only succeeds when `access_token` is a
        // non-empty string, which always satisfies `parse_oidc` (covered by
        // `document_parsing_expiry_and_flat_refresh_edge_cases`).
        let secrets =
            parse_oidc(&refreshed, OIDC_FILE).expect("serialized refreshed OIDC doc is valid");
        match atomic_replace_private(&self.source_dir, &refreshed) {
            Ok(()) => RefreshOutcome::UpdatedHost((refreshed, secrets)),
            Err(err) => {
                eprintln!(
                    "vibe oidc refresh: failed to update host credential ({}), preserving rotated token in staged home",
                    err.kind()
                );
                RefreshOutcome::HostWriteFailed((refreshed, secrets))
            }
        }
    }

    fn push_staged_to_host(&self) -> PushResult {
        if self.state.lock().expect("oidc sync state").reverted {
            return PushResult::NoChange;
        }
        let Some(staged_preview) = read_regular_oidc(&self.staged_home.join(OIDC_FILE)) else {
            return PushResult::NoChange;
        };
        if sha256(&staged_preview) == self.state.lock().expect("oidc sync state").synced_digest {
            return PushResult::NoChange;
        }
        // Lock order: host lock (Level 1), then non-blocking staged lock (Level 2).
        let Ok(_host_lock) = lock_refresh(&self.source_dir) else {
            return PushResult::NoChange;
        };
        let Some(_staged_lock) = try_lock_refresh(&self.staged_home) else {
            return PushResult::NoChange;
        };
        self.push_staged_to_host_locked()
    }

    fn push_staged_to_host_locked(&self) -> PushResult {
        let Some(staged) = read_regular_oidc(&self.staged_home.join(OIDC_FILE)) else {
            return PushResult::NoChange;
        };
        let staged_digest = sha256(&staged);
        let expected_digest = {
            let mut state = self.state.lock().expect("oidc sync state");
            if state.reverted || staged_digest == state.synced_digest {
                return PushResult::NoChange;
            }
            if state.seen_digests.contains(&staged_digest)
                && state.pending_host_digest != Some(staged_digest)
            {
                state.reverted = true;
                return PushResult::NoChange;
            }
            state.synced_digest
        };
        let StagedRead::Valid(secrets) = read_oidc_secrets(&staged) else {
            return PushResult::NoChange;
        };
        // Queue pushed secrets (deduplicated by digest) before writing so every
        // rotated token stays masked without unbounded growth on retries.
        self.state
            .lock()
            .expect("oidc sync state")
            .queue_masks(staged_digest, secrets);
        let Some(current) = read_regular_oidc(&self.source_dir.join(OIDC_FILE)) else {
            return PushResult::NoChange;
        };
        if sha256(&current) != expected_digest {
            return PushResult::HostMoved;
        }
        if !same_oidc_identity(&current, &staged) {
            self.latch_reverted();
            return PushResult::NoChange;
        }
        if atomic_replace_private(&self.source_dir, &staged).is_err() {
            return PushResult::NoChange;
        }
        let mut state = self.state.lock().expect("oidc sync state");
        state.synced_digest = staged_digest;
        state.seen_digests.insert(staged_digest);
        state.pending_host_digest = None;
        PushResult::Pushed
    }

    #[cfg(test)]
    fn pull_host_into_staged(
        &self,
        host_bytes: &[u8],
        secrets: Vec<(&'static str, Vec<u8>)>,
    ) -> bool {
        let Some(_staged_lock) = try_lock_refresh(&self.staged_home) else {
            return false;
        };
        self.pull_host_into_staged_locked(host_bytes, secrets, true)
    }

    fn pull_host_into_staged_locked(
        &self,
        host_bytes: &[u8],
        secrets: Vec<(&'static str, Vec<u8>)>,
        advance_synced: bool,
    ) -> bool {
        let host_digest = sha256(host_bytes);
        let expected_digest = {
            let state = self.state.lock().expect("oidc sync state");
            if state.reverted || state.seen_digests.contains(&host_digest) {
                return false;
            }
            state.synced_digest
        };
        let Some(staged_now) = read_regular_oidc(&self.staged_home.join(OIDC_FILE)) else {
            return false;
        };
        if sha256(&staged_now) != expected_digest {
            return false;
        }
        // Record secrets before exposing the refreshed file to the child so no
        // byte read by the child can escape redaction even across rapid rotations.
        self.state
            .lock()
            .expect("oidc sync state")
            .queue_masks(host_digest, secrets);
        if atomic_replace_private(&self.staged_home, host_bytes).is_err() {
            return false;
        }
        let mut state = self.state.lock().expect("oidc sync state");
        state.seen_digests.insert(host_digest);
        if advance_synced {
            state.synced_digest = host_digest;
            state.pending_host_digest = None;
        } else {
            state.pending_host_digest = Some(host_digest);
        }
        true
    }

    /// Drain all secrets collected from host-to-staged sibling propagations so
    /// the caller can register them with `AttemptSecrets`.
    pub(crate) fn drain_masks(&self) -> Vec<(&'static str, Vec<u8>)> {
        let mut state = self.state.lock().expect("oidc sync state");
        std::mem::take(&mut state.pending_masks)
    }

    /// Spawn a background watcher that keeps `staged_home` and `source_dir` in
    /// sync while the child runs, ensuring rotated tokens reach the host before
    /// any timeout or cancellation kill.
    pub(crate) fn start_watch(self: &Arc<Self>) -> OidcWatchGuard {
        self.start_watch_with(WATCH_POLL_INTERVAL, Arc::new(http_refresh))
    }

    pub(crate) fn start_watch_with(
        self: &Arc<Self>,
        interval: Duration,
        refresh: SharedRefresher,
    ) -> OidcWatchGuard {
        let (stop_tx, stop_rx) = mpsc::channel();
        let sync = Arc::clone(self);
        let worker = thread::Builder::new()
            .name("vibe-oidc-sync".to_owned())
            .spawn(move || {
                while matches!(
                    stop_rx.recv_timeout(interval),
                    Err(RecvTimeoutError::Timeout)
                ) {
                    let _ = sync.coordinate_step_with(unix_now_secs(), Instant::now(), &*refresh);
                }
            })
            .expect("spawn vibe oidc watcher");
        OidcWatchGuard {
            stop: Some(stop_tx),
            sync: Arc::clone(self),
            worker: Some(worker),
        }
    }
}

enum PushResult {
    NoChange,
    Pushed,
    HostMoved,
}

/// Stops and joins the live OIDC sync watcher on drop and performs one final
/// authoritative outbound compare-and-swap sync to the host.
pub(crate) struct OidcWatchGuard {
    stop: Option<Sender<()>>,
    sync: Arc<OidcSync>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for OidcWatchGuard {
    fn drop(&mut self) {
        drop(self.stop.take());
        let _ = self.worker.take().expect("watch worker joined once").join();
        self.sync.sync_to_host();
    }
}

/// Write a validated, rotated `oidc_tokens.json` from `staged_home` back to
/// `source_dir` if and only if:
/// 1. The staged file exists, is a valid OIDC document, and differs from
///    `initial_digest`.
/// 2. Under `.oidc_tokens.json.refresh.lock`, the operator's `oidc_tokens.json`
///    is still a regular file whose digest equals `initial_digest`.
///
/// Returns `true` when the operator's file was updated.
#[cfg(test)]
pub(crate) fn sync_refreshed_oidc(
    source_dir: &Path,
    staged_home: &Path,
    initial_digest: [u8; 32],
) -> bool {
    OidcSync::new(
        source_dir.to_path_buf(),
        staged_home.to_path_buf(),
        initial_digest,
    )
    .sync_to_host()
}

#[cfg(test)]
pub(crate) mod tests;
