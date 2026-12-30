//! Engine-owned kept HOME store, durable identity marker, and provider-confirmed
//! rejoin for Grok Build (decisions 0075 level 2 and 0161).

use std::{
    ffi::CStr,
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use brokkr_core::seat::{is_clean_transcript_path, is_grok_session_id, GROK_TRANSCRIPT_KIND};
use brokkr_protocol::{adapter_data::KEPT_SESSION_HOME, DeclaredTranscriptKind};
use rustix::fs::{
    flock, mkdirat, openat, renameat, statat, symlinkat, unlinkat, AtFlags, Dir, FileType,
    FlockOperation, Mode, OFlags,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{boxed, launch, session, PROVIDER};
use crate::{
    adapter_data::AdapterKind,
    adapters::{step::Emitted, LaunchHold, LaunchPlan, LaunchTerminal, RootSession},
    drivers::{
        durable_home::{open_dir, DurableHome, StoreOpenError},
        kept_rejoin::{masks, settle_launch, Decline, Rule},
        LaunchContext,
    },
    secret::BoundSecret,
    transcript::{Kind, Transcript},
};

pub(super) const VERSION: &str = "1.0.106";
pub(super) const STORE_PREFIX: &str = "grok-home-";
pub(super) const IDENTITY_FILE: &str = ".brokkr-identity";
const IDENTITY_LIMIT: u64 = 64 * 1024;

pub(super) const REJOIN: Rule = Rule::kept(
    AdapterKind::Grok,
    DeclaredTranscriptKind::GrokSession,
    VERSION,
);

#[derive(Debug, thiserror::Error)]
pub(super) enum StoreError {
    #[error("could not access grok's engine-owned session store: {}", .0.kind())]
    Io(#[from] io::Error),
    #[error(transparent)]
    Open(#[from] StoreOpenError),
    #[error("grok's offered session has no address under this run's engine-owned store")]
    Address,
    #[error("grok's kept session identity marker is missing or invalid")]
    Identity,
    #[error("grok's kept session identity exceeds the bound")]
    IdentityTooLarge,
    #[error("grok's kept session auth.json is not a symlink")]
    AuthNotSymlink,
    #[error("grok's kept session store .grok/sessions is not a directory")]
    SessionsNotDir,
    #[error("grok's kept session history is missing or changed before rejoin")]
    HistoryChanged,
    #[error("grok's session is already in use or its store cannot be locked: {0}")]
    Locked(rustix::io::Errno),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Identity {
    pub(super) session_id: String,
    pub(super) cwd: String,
    pub(super) history_bytes: usize,
    pub(super) history_sha256: String,
    pub(super) turns: u64,
    #[serde(default)]
    pub(super) boxed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) events_bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) events_sha256: Option<String>,
}

impl Identity {
    fn events(&self) -> Option<boxed::EventsPrefix<'_>> {
        Some(boxed::EventsPrefix {
            bytes_len: self.events_bytes?,
            sha256: self.events_sha256.as_deref()?,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target<'a> {
    provider_id: &'a str,
    persistence_locator: &'a str,
    persistence_home: &'a str,
}

impl<'a> Target<'a> {
    fn from_input(input: &'a Value) -> Result<Self, StoreError> {
        let value = input
            .pointer("/resume_context/owned_target")
            .ok_or(StoreError::Address)?;
        Self::deserialize(value).map_err(|_| StoreError::Address)
    }
}

pub(super) struct StoreLock(File);

impl StoreLock {
    fn acquire(file: File) -> Result<Self, StoreError> {
        flock(&file, FlockOperation::NonBlockingLockExclusive).map_err(StoreError::Locked)?;
        Ok(Self(file))
    }

    pub(super) fn dir(&self) -> &File {
        &self.0
    }
}

impl Drop for StoreLock {
    fn drop(&mut self) {
        let _ = flock(&self.0, FlockOperation::Unlock);
    }
}

pub(super) enum Start {
    Cold {
        id: String,
        home: PathBuf,
        lock: StoreLock,
    },
    Rejoin {
        home: PathBuf,
        identity: Identity,
        lock: StoreLock,
    },
}

impl Start {
    pub(super) fn cold(root: &DurableHome, id: String) -> Result<Self, StoreError> {
        let (home, _held) = root.create_store(STORE_PREFIX)?;
        let dir = root.open_store(&home, STORE_PREFIX)?;
        let lock = StoreLock::acquire(dir)?;
        Ok(Self::Cold { id, home, lock })
    }

    pub(super) fn cold_staged(
        root: &DurableHome,
        id: String,
        auth: &Path,
        config: Option<&str>,
    ) -> Result<Self, StoreError> {
        let cold = Self::cold(root, id)?;
        stage_kept_home(cold.lock().dir(), auth, config)?;
        Ok(cold)
    }

    pub(super) fn home(&self) -> &Path {
        match self {
            Self::Cold { home, .. } | Self::Rejoin { home, .. } => home,
        }
    }

    pub(super) fn lock(&self) -> &StoreLock {
        match self {
            Self::Cold { lock, .. } | Self::Rejoin { lock, .. } => lock,
        }
    }

    pub(super) fn expected_session(&self) -> &str {
        match self {
            Self::Cold { id, .. } => id,
            Self::Rejoin { identity, .. } => &identity.session_id,
        }
    }

    pub(super) fn rejoining(&self) -> Option<&str> {
        match self {
            Self::Cold { .. } => None,
            Self::Rejoin { identity, .. } => Some(&identity.session_id),
        }
    }

    pub(super) fn pre_turn(&self) -> Option<session::PreTurn<'_>> {
        match self {
            Self::Cold { .. } => None,
            Self::Rejoin { identity, .. } => Some(session::PreTurn {
                events: identity.events(),
                bytes_len: identity.history_bytes,
                sha256: &identity.history_sha256,
            }),
        }
    }

    pub(super) fn session_arg(&self) -> (&'static str, &str) {
        match self {
            Self::Cold { id, .. } => ("-s", id),
            Self::Rejoin { identity, .. } => ("-r", &identity.session_id),
        }
    }

    pub(super) fn write_identity(&self, identity: &Identity) -> Result<(), StoreError> {
        write_identity_in(self.lock(), identity)
    }
}

pub(super) struct KeptTurn {
    pub(super) start: Start,
    pub(super) transcript: bool,
    pub(super) qualify: bool,
    pub(super) version: Option<String>,
    pub(super) refusal: Option<Decline>,
    pub(super) root: DurableHome,
    pub(super) cold_id: String,
}

pub(super) enum TurnPlan {
    Kept(Box<KeptTurn>),
    Unretained { decline: Option<Decline> },
}

impl TurnPlan {
    pub(super) fn plan(
        ctx: &LaunchContext<'_>,
        probe: bool,
        resumes: bool,
        workdir: &str,
        auth: &Path,
        gate_config: Option<&str>,
        new_id: impl FnOnce() -> String,
    ) -> Result<Self, launch::Error> {
        let Some(home) = ctx.input.get(KEPT_SESSION_HOME).filter(|_| !probe) else {
            return Ok(Self::Unretained {
                decline: if ctx.session.is_some() {
                    assessment(ctx, resumes, None::<()>)?.1.err()
                } else {
                    None
                },
            });
        };
        let path = home
            .as_str()
            .filter(|text| is_clean_transcript_path(text))
            .map(Path::new)
            .ok_or(launch::Error::Target)?;
        let (transcript, standing) = assessment(ctx, resumes, Some(()))?;
        let root = DurableHome::open_for_launch(path, launch::Error::Target)?;
        root.check_site_for_launch(launch::Error::KeptSite)?;
        let qualify = standing.is_ok();
        let offered = ctx.session.map(|id| {
            REJOIN.offer(ctx.input, standing)?;
            open_offer(&root, id, ctx.input, workdir, auth, gate_config)
        });
        let cold_id = new_id();
        let (start, refusal) = match offered.transpose() {
            Ok(Some(start)) => (start, None),
            declined => (
                Start::cold_staged(&root, cold_id.clone(), auth, gate_config)?,
                declined.err(),
            ),
        };
        Ok(Self::Kept(Box::new(KeptTurn {
            start,
            transcript,
            qualify,
            version: None,
            refusal,
            root,
            cold_id,
        })))
    }

    pub(super) fn decline(&self) -> Option<&Decline> {
        match self {
            Self::Kept(kept) => kept.refusal.as_ref(),
            Self::Unretained { decline } => decline.as_ref(),
        }
    }

    pub(super) fn qualifies_rejoin(&self) -> bool {
        matches!(self, Self::Kept(kept) if kept.qualify)
    }

    pub(super) fn rejoining(&self) -> Option<&str> {
        match self {
            Self::Kept(kept) => kept.start.rejoining(),
            Self::Unretained { .. } => None,
        }
    }

    pub(super) fn expected_session(&self) -> Option<&str> {
        match self {
            Self::Kept(kept) => Some(kept.start.expected_session()),
            Self::Unretained { .. } => None,
        }
    }

    pub(super) fn pre_turn(&self) -> Option<session::PreTurn<'_>> {
        match self {
            Self::Kept(kept) => kept.start.pre_turn(),
            Self::Unretained { .. } => None,
        }
    }
}

fn assessment<H>(
    ctx: &LaunchContext<'_>,
    resumes: bool,
    home: Option<H>,
) -> Result<(bool, Result<H, Decline>), launch::Error> {
    let transcript = DeclaredTranscriptKind::read_from(ctx.input)
        .map_err(|_| launch::Error::Declaration)?
        == Some(REJOIN.kind);
    let assessment = REJOIN
        .assess(ctx.input, transcript, resumes, home)
        .map_err(|_| launch::Error::Declaration)?;
    Ok((transcript, assessment))
}

fn check_offer_identity(
    identity: &Identity,
    id: &str,
    workdir: &str,
    boxed: bool,
) -> Result<(), Decline> {
    if identity.boxed != boxed
        || identity.events_bytes.is_some() != boxed
        || identity.events_sha256.is_some() != boxed
        || identity.events_bytes == Some(0)
        || identity.session_id != id
        || identity.turns == 0
        || identity.history_bytes == 0
        || identity.history_sha256.len() != 64
    {
        return Err(Decline::instance_changed(StoreError::Identity));
    }
    if identity.cwd != workdir {
        return Err(Decline::Directory {
            kept: identity.cwd.clone().into(),
            attempt: workdir.into(),
        });
    }
    Ok(())
}

fn open_offer(
    root: &DurableHome,
    id: &str,
    input: &Value,
    workdir: &str,
    auth: &Path,
    gate_config: Option<&str>,
) -> Result<Start, Decline> {
    let target = Target::from_input(input).map_err(Decline::instance_changed)?;
    if target.provider_id != id || !is_grok_session_id(id) || target.persistence_locator != id {
        return Err(Decline::instance_changed(StoreError::Address));
    }
    let home = PathBuf::from(target.persistence_home);
    let dir = root
        .open_store(&home, STORE_PREFIX)
        .map_err(|error| Decline::instance_changed(StoreError::Open(error)))?;
    let lock = StoreLock::acquire(dir).map_err(Decline::instance_changed)?;
    let identity = read_identity_in(&lock).map_err(Decline::instance_changed)?;
    check_offer_identity(&identity, id, workdir, gate_config.is_none())?;
    let (path, bytes) = session::read_history_bytes(&home, id)
        .map_err(|_| Decline::instance_changed(StoreError::HistoryChanged))?;
    if bytes.len() != identity.history_bytes
        || session::sha256_hex(&bytes) != identity.history_sha256
    {
        return Err(Decline::instance_changed(StoreError::HistoryChanged));
    }
    if let Some(prefix) = identity.events() {
        prefix
            .verify_offer(&path)
            .map_err(Decline::instance_changed)?;
    }
    stage_kept_home(lock.dir(), auth, gate_config).map_err(Decline::instance_changed)?;
    Ok(Start::Rejoin {
        home,
        identity,
        lock,
    })
}

fn read_identity_in(lock: &StoreLock) -> Result<Identity, StoreError> {
    let fd = openat(
        lock.dir(),
        IDENTITY_FILE,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|_| StoreError::Identity)?;
    let file = File::from(fd);
    if !file.metadata()?.is_file() {
        return Err(StoreError::Identity);
    }
    let mut bytes = Vec::new();
    file.take(IDENTITY_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > IDENTITY_LIMIT {
        return Err(StoreError::Identity);
    }
    serde_json::from_slice(&bytes).map_err(|_| StoreError::Identity)
}

fn write_private_file(dir: &File, name: &str, bytes: &[u8]) -> Result<(), StoreError> {
    let fd = openat(
        dir,
        name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )
    .map_err(io::Error::from)?;
    let mut file = File::from(fd);
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn write_identity_in(lock: &StoreLock, identity: &Identity) -> Result<(), StoreError> {
    let mut bytes = serde_json::to_vec(identity).map_err(io::Error::other)?;
    bytes.push(b'\n');
    if bytes.len() as u64 > IDENTITY_LIMIT {
        return Err(StoreError::IdentityTooLarge);
    }
    let dir = lock.dir();
    let pending = ".brokkr-identity.tmp";
    write_private_file(dir, pending, &bytes)?;
    renameat(dir, pending, dir, IDENTITY_FILE).map_err(io::Error::from)?;
    dir.sync_all()?;
    Ok(())
}

fn scrub_dir(dir: &File, keep: &[&[u8]]) -> Result<(), StoreError> {
    let scan = open_dir(dir, ".")?;
    let mut remove = Vec::new();
    for entry in Dir::read_from(&scan).map_err(io::Error::from)? {
        let entry = entry.map_err(io::Error::from)?;
        let name = entry.file_name().to_bytes();
        if name == b"." || name == b".." || keep.contains(&name) {
            continue;
        }
        remove.push(entry.file_name().to_owned());
    }
    for name in remove {
        remove_entry(dir, &name)?;
    }
    Ok(())
}

fn remove_entry(parent: &File, name: &CStr) -> Result<(), StoreError> {
    let meta = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW).map_err(io::Error::from)?;
    if FileType::from_raw_mode(meta.st_mode) == FileType::Directory {
        let child = open_dir(parent, name)?;
        scrub_dir(&child, &[])?;
        unlinkat(parent, name, AtFlags::REMOVEDIR).map_err(io::Error::from)?;
    } else {
        unlinkat(parent, name, AtFlags::empty()).map_err(io::Error::from)?;
    }
    Ok(())
}

fn verify_sessions_dir(grok: &File) -> Result<(), StoreError> {
    match statat(grok, "sessions", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(meta) if FileType::from_raw_mode(meta.st_mode) == FileType::Directory => Ok(()),
        Err(rustix::io::Errno::NOENT) => Ok(()),
        _ => Err(StoreError::SessionsNotDir),
    }
}

fn ensure_grok_dir(dir: &File) -> Result<File, StoreError> {
    match mkdirat(dir, ".grok", Mode::RWXU) {
        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
        Err(error) => return Err(io::Error::from(error).into()),
    }
    open_dir(dir, ".grok").map_err(StoreError::from)
}

fn clear_auth_symlink(grok: &File) -> Result<(), StoreError> {
    match statat(grok, "auth.json", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(meta) if FileType::from_raw_mode(meta.st_mode) == FileType::Symlink => {
            unlinkat(grok, "auth.json", AtFlags::empty()).map_err(io::Error::from)?;
            Ok(())
        }
        Ok(_) => Err(StoreError::AuthNotSymlink),
        Err(rustix::io::Errno::NOENT) => Ok(()),
        Err(error) => Err(io::Error::from(error).into()),
    }
}

/// Scrub `$HOME` and `$HOME/.grok` to the strict Brokkr allowlist, then stage
/// `.grok/auth.json` and, for native hands, `.grok/config.toml` (0600)
/// without following symlinks on `.grok`, `.grok/sessions`, or `config.toml`.
pub(super) fn stage_kept_home(
    dir: &File,
    auth: &Path,
    config: Option<&str>,
) -> Result<(), StoreError> {
    scrub_dir(dir, &[IDENTITY_FILE.as_bytes(), b".grok"])?;
    let grok = ensure_grok_dir(dir)?;
    clear_auth_symlink(&grok)?;
    scrub_dir(&grok, &[b"sessions"])?;
    verify_sessions_dir(&grok)?;
    symlinkat(auth, &grok, "auth.json").map_err(io::Error::from)?;
    if let Some(config) = config {
        write_private_file(&grok, "config.toml", config.as_bytes())?;
    }
    Ok(())
}

pub(super) fn publish(
    kept: &KeptTurn,
    session_id: &str,
    cwd: &str,
    proof: &session::HistoryProof,
    session_meta: &mut Map<String, Value>,
    bindings: &[BoundSecret],
    emit: &mut dyn FnMut(&Emitted),
) -> Result<LaunchTerminal, launch::Error> {
    let mut launch = LaunchPlan::cold(
        Vec::new(),
        GROK_TRANSCRIPT_KIND,
        kept.refusal.as_ref().map(Decline::token),
    );
    launch.rejoining = kept.start.rejoining().map(str::to_owned);
    let mut hold = LaunchHold::new(PROVIDER, launch);
    let mut transcript = Transcript::none();
    let mut root = None;
    let mut address = None;
    if kept.transcript {
        transcript = Transcript::retained(
            Kind::GrokSession,
            kept.start.home().to_path_buf(),
            session_id,
        );
        let value = transcript.value();
        root = kept.version.clone().map(|version| {
            RootSession::new(GROK_TRANSCRIPT_KIND, session_id.to_owned(), version, true)
        });
        address = Some(value);
    }
    let has_root = root.is_some();
    hold.confirm_deferred(&crate::adapters::row::Ident::from_offered(session_id));
    let launch_row = hold.settle(root, address);
    if masks(AdapterKind::Grok, &launch_row, bindings)
        || masks(AdapterKind::Grok, &transcript.emitted(), bindings)
    {
        return Err(launch::Error::MaskedAddress);
    }
    if has_root {
        let turns = match &kept.start {
            Start::Cold { .. } => 1,
            Start::Rejoin { identity, .. } => identity.turns.saturating_add(1),
        };
        let next = Identity {
            session_id: session_id.to_owned(),
            cwd: cwd.to_owned(),
            boxed: proof.events.is_some(),
            events_bytes: proof.events.as_ref().map(|events| events.bytes_len),
            events_sha256: proof.events.as_ref().map(|events| events.sha256.clone()),
            history_bytes: proof.bytes_len,
            history_sha256: proof.sha256.clone(),
            turns,
        };
        kept.start.write_identity(&next)?;
    }
    settle_launch(&launch_row, &mut transcript, session_meta, emit);
    Ok(hold.terminal())
}
