//! The isolated VIBE_HOME and exact launch plan for one Mistral Vibe seat.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use brokkr_core::seat::is_agy_uuid;
use brokkr_protocol::adapter_data::{AdapterKind, KEPT_SESSION_HOME, VIBE_STAGE_ROOT};
use brokkr_protocol::DeclaredTranscriptKind;
use serde::Deserialize;

use crate::adapters::{self, mcp};
use crate::drivers::durable_home::{DurableHome, StoreOpenError};
use crate::drivers::kept_rejoin::{Decline, Rule};
use crate::drivers::secret_mask::AttemptSecrets;
use crate::drivers::{ArgvBuilder, LaunchContext};
use crate::services::{VibeTurn, VibeTurnCoordinator};

use super::stage::{self, BoxedHands, Credential};
use super::{PROVIDER, STORE_PREFIX, VERSION};

pub(crate) const REJOIN: Rule = Rule::kept(
    AdapterKind::Vibe,
    DeclaredTranscriptKind::VibeSession,
    VERSION,
);

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error(transparent)]
    Pin(#[from] super::models::Error),
    #[error("vibe does not admit these seat arguments")]
    Arguments,
    #[error("vibe launch composition refused: {0}")]
    Composition(String),
    #[error("{}", .0.at_launch())]
    Isolation(#[from] mcp::McpRefusal),
    #[error(transparent)]
    Credential(#[from] stage::Error),
    #[error("vibe could not resolve its working directory: {}", .0.kind())]
    Workdir(io::Error),
    #[error("vibe's working directory cannot be expressed as UTF-8")]
    WorkdirText,
    #[error("vibe could not stage its private launch: {}", .0.kind())]
    Stage(io::Error),
    #[error(transparent)]
    StageRoot(#[from] mcp::StageRootError),
    #[error("vibe could not place the kept session home: {0}")]
    Protected(#[from] brokkr_hands::protected::Unprotected),
    #[error("vibe cannot use the supplied kept session address")]
    Target,
    #[error("vibe could not open the kept session store: {}", .0.kind())]
    KeptStore(io::Error),
    #[error("vibe could not read its declared transcript or root kind")]
    Declaration,
    #[error("vibe could not read or write its kept session identity: {}", .0.kind())]
    Identity(io::Error),
}

/// A private launch directory that makes Vibe's read-only files writable
/// before driver cleanup. The engine owns its parent across group kills.
struct StageDir {
    dir: mcp::UltraStageDir,
}

impl StageDir {
    fn new(workdir: &str, input: &serde_json::Value, prefix: &str) -> Result<Self, Error> {
        let bound = input
            .get(VIBE_STAGE_ROOT)
            .map(|value| {
                value
                    .as_str()
                    .map(Path::new)
                    .ok_or(Error::Stage(io::ErrorKind::InvalidInput.into()))
            })
            .transpose()?;
        let dir = mcp::host_config::create_stage_dir(workdir, input, prefix, bound)?;
        Ok(Self { dir })
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }
}

impl Drop for StageDir {
    fn drop(&mut self) {
        stage::make_writable_tree(self.dir.path());
    }
}

struct KeptStore {
    path: PathBuf,
    _lease: File,
}

struct SessionChoice {
    offered: Option<String>,
    decline: Option<Decline>,
    session_id: String,
    kept: Option<KeptStore>,
    vibe_home: PathBuf,
    turn_ids: Vec<String>,
}

/// Whether a failed identity write left a stale marker that `Plan::drop`
/// must unlink after restoring write access.
#[derive(PartialEq, Eq)]
enum MarkerState {
    Clean,
    Poisoned,
}

/// The plan one launch owns; every field is settled before spawn.
pub(crate) struct Plan {
    pub(crate) pin: super::models::Pin,
    pub(crate) session_id: String,
    pub(crate) offered: Option<String>,
    pub(crate) decline: Option<Decline>,
    pub(crate) qualify: bool,
    pub(crate) transcript: bool,
    pub(crate) boxed: bool,
    pub(crate) directory: PathBuf,
    workdir: String,
    pub(crate) argv: Vec<String>,
    pub(crate) env: BTreeMap<String, OsString>,
    pub(crate) vibe_home: PathBuf,
    pub(crate) out_dir: PathBuf,
    durable: Option<DurableHome>,
    kept: Option<KeptStore>,
    poisoned_marker: MarkerState,
    credential: Credential,
    oidc: Option<ScopedTurn>,
    boxed_hands: Option<BoxedHands>,
    turn: StageDir,
    pub(crate) seen_turns: Vec<String>,
}

impl Drop for Plan {
    fn drop(&mut self) {
        if self.kept.is_some() {
            stage::make_writable_tree(&self.vibe_home);
            if self.poisoned_marker == MarkerState::Poisoned {
                let _ = super::session::invalidate(&self.vibe_home);
            }
        }
    }
}

struct PreparedTurn {
    isolated: mcp::Isolated,
    boxed_hands: Option<BoxedHands>,
    credential: Credential,
    pin: super::models::Pin,
    directory: PathBuf,
    workdir: String,
    turn: StageDir,
    prompt: PathBuf,
    out_dir: PathBuf,
}

fn prepare_turn(ctx: &LaunchContext<'_>) -> Result<PreparedTurn, Error> {
    // Register every secret source before any validation that can echo raw
    // seat input: the operator's API key and every string leaf of the OIDC
    // credential file (when present) join the attempt mask first.
    let env_key = std::env::var_os("MISTRAL_API_KEY");
    if let Some(key) = &env_key {
        ctx.secrets
            .add_mask_only("MISTRAL_API_KEY", stage::key_bytes(key));
    }
    let home = operator_home();
    let (isolated, boxed_hands) = admit(ctx)?;
    let boxed = boxed_hands.is_some();
    let credential = stage::resolve_credential_with(env_key, home.clone(), boxed)?;
    register_oidc_masks(&credential, home.as_deref(), ctx)?;
    let pin = super::models::Pin::read(ctx.seat.model.as_deref(), ctx.seat.effort.as_deref())?;
    let directory = working_directory(ctx.workdir)?;
    let workdir = directory.to_str().ok_or(Error::WorkdirText)?.to_owned();
    let turn = StageDir::new(ctx.workdir, ctx.input, "brokkr-vibe-turn-")?;
    let prompt = turn.path().join("prompt");
    let out_dir = turn.path().join("output");
    prepare_turn_dirs(turn.path())?;
    stage::write_private(&prompt, ctx.prompt.as_bytes()).map_err(Error::Stage)?;
    Ok(PreparedTurn {
        isolated,
        boxed_hands,
        credential,
        pin,
        directory,
        workdir,
        turn,
        prompt,
        out_dir,
    })
}

impl Plan {
    pub(crate) fn build(ctx: &LaunchContext<'_>, probe: bool) -> Result<Self, Error> {
        let prepared = prepare_turn(ctx)?;
        let (declared, durable) = declared_home(ctx, probe)?;
        let sealed = REJOIN
            .shape_for(ctx.input)
            .is_some_and(|shape| prepared.isolated.resumes_sealed(PROVIDER, shape));
        let standing = REJOIN
            .assess(ctx.input, declared, sealed, durable.as_ref())
            .map_err(|_| Error::Declaration)?;
        let qualify = standing.is_ok();
        let choice = choose_session(ctx, durable.as_ref(), &prepared, standing)?;
        let PreparedTurn {
            isolated: _,
            boxed_hands,
            credential,
            pin,
            directory,
            workdir,
            turn,
            prompt,
            out_dir,
        } = prepared;
        let boxed = boxed_hands.is_some();
        let oidc = stage_home(ctx, &choice.vibe_home, &credential, boxed_hands.as_ref())?;
        let env = stage::environment(turn.path(), &choice.vibe_home, &credential);
        let argv = build_argv(&ArgvSpec {
            bin: ctx.bin,
            directory: &directory,
            pin: &pin,
            prompt: &prompt,
            out_dir: &out_dir,
            session_id: &choice.session_id,
            offered: choice.offered.as_deref(),
            boxed,
        })?;
        let transcript = declared && choice.kept.is_some();
        let mut plan = Self {
            pin,
            session_id: choice.session_id,
            offered: choice.offered,
            decline: choice.decline,
            qualify,
            transcript,
            boxed,
            directory,
            workdir,
            argv,
            env,
            vibe_home: choice.vibe_home,
            out_dir,
            durable,
            kept: choice.kept,
            poisoned_marker: MarkerState::Clean,
            credential,
            oidc,
            boxed_hands,
            turn,
            seen_turns: choice.turn_ids,
        };
        if transcript {
            if let Err(error) = plan.persist_identity() {
                return Err(fail_identity(&mut plan, error));
            }
        }
        Ok(plan)
    }

    pub(crate) fn coordinate_oidc(&mut self) {
        if let Some(scope) = &mut self.oidc {
            scope.turn.as_mut().expect("active OIDC turn").coordinate();
        }
    }

    pub(crate) fn finish_oidc(&mut self) {
        drop(self.oidc.take());
    }

    fn persist_identity(&self) -> Result<(), Error> {
        let identity = super::session::Identity {
            session_id: self.session_id.clone(),
            workdir: self.workdir.clone(),
            model: self.pin.served.to_owned(),
            thinking: self.pin.effort.clone(),
            boxed: self.boxed,
            turn_ids: self.seen_turns.clone(),
        };
        super::session::write(&self.vibe_home, &identity).map_err(Error::Identity)
    }

    /// Remember one current-turn identifier as soon as the stream shows it,
    /// durably and before its checkpoints are emitted, so a later rejoin
    /// cannot replay and recount a turn whose stream then failed.
    pub(crate) fn record_turn_id(&mut self, observed: &str) -> Result<(), Error> {
        if !self.transcript || self.seen_turns.iter().any(|seen| seen == observed) {
            return Ok(());
        }
        self.seen_turns.push(observed.to_owned());
        match self.persist_identity() {
            Ok(()) => Ok(()),
            Err(error) => {
                self.seen_turns.pop();
                Err(fail_identity(self, error))
            }
        }
    }

    /// Replace an unqualified rejoin with a cold launch and a recorded decline,
    /// creating a fresh durable store when the site owns one.
    pub(crate) fn decline_rejoin(
        &mut self,
        bin: &str,
        ctx: &LaunchContext<'_>,
        reason: Decline,
    ) -> Result<(), Error> {
        if self.offered.is_none() {
            return Ok(());
        }
        // Drain the previous verifier before registering the cold turn's watcher.
        self.finish_oidc();
        self.offered = None;
        self.decline = Some(reason);
        self.session_id = super::new_session_id();
        self.qualify = false;
        let durable = self
            .durable
            .as_ref()
            .expect("an offered rejoin always has a durable home");
        let (path, fd) = durable
            .create_store(STORE_PREFIX)
            .map_err(Error::KeptStore)?;
        self.kept = Some(KeptStore {
            path: path.clone(),
            _lease: File::from(fd),
        });
        self.vibe_home = path;
        self.seen_turns.clear();
        self.env
            .insert("VIBE_HOME".into(), self.vibe_home.as_os_str().to_owned());
        let hands = self.boxed_hands.as_ref();
        self.oidc = stage_home(ctx, &self.vibe_home, &self.credential, hands)?;
        self.persist_identity()?;
        let prompt = self.turn.path().join("prompt");
        self.argv = build_argv(&ArgvSpec {
            bin,
            directory: &self.directory,
            pin: &self.pin,
            prompt: &prompt,
            out_dir: &self.out_dir,
            session_id: &self.session_id,
            offered: None,
            boxed: self.boxed,
        })?;
        Ok(())
    }
}

/// Invalidate a marker whose identity could not be written, keeping the
/// original write failure unless unlinking the marker itself fails, and mark
/// the plan poisoned when the marker could not be unlinked so its drop retries
/// after restoring the directory.
fn fail_identity(plan: &mut Plan, error: Error) -> Error {
    match invalidate_failed_identity(&plan.vibe_home, error) {
        Ok(error) => error,
        Err(unlink) => {
            plan.poisoned_marker = MarkerState::Poisoned;
            Error::Identity(unlink)
        }
    }
}

/// Remove a marker whose identity could not be written, treating an already
/// absent marker as invalidated so the original write failure is preserved.
fn invalidate_failed_identity(home: &Path, error: Error) -> Result<Error, io::Error> {
    match super::session::invalidate(home) {
        Ok(()) => Ok(error),
        Err(unlink) if unlink.kind() == io::ErrorKind::NotFound => Ok(error),
        Err(unlink) => Err(unlink),
    }
}

fn register_oidc_masks(
    credential: &Credential,
    home: Option<&Path>,
    ctx: &LaunchContext<'_>,
) -> Result<(), Error> {
    let (preview, required) = match credential {
        Credential::Oidc { source } => (coordinator(ctx)?.preview(source)?, true),
        Credential::ApiKey { .. } => {
            let Some(home) = home else {
                return Ok(());
            };
            (stage::preview_oidc(&home.join(".vibe")), false)
        }
    };
    for (name, bytes) in preview.secrets {
        ctx.secrets.add_mask_only(name, bytes);
    }
    if let Some(error) = preview.error {
        if required || !matches!(&error, stage::Error::Credential) {
            return Err(error.into());
        }
    }
    Ok(())
}

fn choose_session(
    ctx: &LaunchContext<'_>,
    durable: Option<&DurableHome>,
    prepared: &PreparedTurn,
    standing: Result<&DurableHome, Decline>,
) -> Result<SessionChoice, Error> {
    let mut choice = SessionChoice {
        offered: None,
        decline: None,
        session_id: super::new_session_id(),
        kept: None,
        vibe_home: PathBuf::new(),
        turn_ids: Vec::new(),
    };
    if let Some(id) = ctx.session {
        match rejoin_store(ctx, id, prepared, standing) {
            Ok((kept, turn_ids)) => {
                choice.offered = Some(id.to_owned());
                choice.session_id = id.to_owned();
                choice.kept = Some(kept);
                choice.turn_ids = turn_ids;
            }
            Err(reason) => choice.decline = Some(reason),
        }
    }
    if choice.kept.is_none() {
        if let Some(durable) = durable {
            let (path, fd) = durable
                .create_store(STORE_PREFIX)
                .map_err(Error::KeptStore)?;
            choice.kept = Some(KeptStore {
                path,
                _lease: File::from(fd),
            });
        }
    }
    choice.vibe_home = match &choice.kept {
        Some(kept) => kept.path.clone(),
        None => {
            let path = prepared.turn.path().join("vibe-home");
            fs::create_dir(&path).map_err(Error::Stage)?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).map_err(Error::Stage)?;
            path
        }
    };
    Ok(choice)
}

fn rejoin_store(
    ctx: &LaunchContext<'_>,
    id: &str,
    prepared: &PreparedTurn,
    standing: Result<&DurableHome, Decline>,
) -> Result<(KeptStore, Vec<String>), Decline> {
    if !is_agy_uuid(id) {
        return Err(Decline::instance_changed(io::Error::other(
            "vibe session id is not a lowercase UUID",
        )));
    }
    let home = REJOIN.offer(ctx.input, standing)?;
    let target = read_target(ctx.input).map_err(Decline::instance_changed)?;
    if target.provider_id != id || target.persistence_locator != id {
        return Err(Decline::instance_changed(io::Error::other(
            "vibe owned target names another session",
        )));
    }
    let path = PathBuf::from(&target.persistence_home);
    let lease = home
        .open_store(&path, STORE_PREFIX)
        .map_err(store_decline)?;
    let identity = super::session::read(&path).map_err(Decline::instance_changed)?;
    if identity.session_id != id
        || identity.workdir != prepared.workdir
        || identity.model != prepared.pin.served
        || identity.thinking != prepared.pin.effort
        || identity.boxed != prepared.boxed_hands.is_some()
    {
        return Err(Decline::instance_changed(io::Error::other(
            "vibe kept identity differs",
        )));
    }
    Ok((
        KeptStore {
            path,
            _lease: lease,
        },
        identity.turn_ids,
    ))
}

fn store_decline(error: StoreOpenError) -> Decline {
    match error {
        StoreOpenError::Address => {
            Decline::instance_changed(io::Error::other("vibe kept store address differs"))
        }
        StoreOpenError::Io(error) => Decline::instance_changed(error),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnedTarget {
    provider_id: String,
    persistence_locator: String,
    persistence_home: String,
}

fn read_target(input: &serde_json::Value) -> io::Result<OwnedTarget> {
    let value = input
        .pointer("/resume_context/owned_target")
        .ok_or_else(|| io::Error::other("vibe rejoin carries no owned target"))?;
    serde_json::from_value(value.clone()).map_err(io::Error::other)
}

fn declared_home(
    ctx: &LaunchContext<'_>,
    probe: bool,
) -> Result<(bool, Option<DurableHome>), Error> {
    let kind = DeclaredTranscriptKind::read_from(ctx.input).map_err(|_| Error::Declaration)?;
    let declared = !probe && kind == Some(DeclaredTranscriptKind::VibeSession);
    let home = ctx.input.get(KEPT_SESSION_HOME).filter(|_| declared);
    let durable = home
        .map(|value| {
            let path = value.as_str().ok_or(Error::Target)?;
            DurableHome::open_for_launch(Path::new(path), Error::Target)
        })
        .transpose()?;
    Ok((declared, durable))
}

fn admit(ctx: &LaunchContext<'_>) -> Result<(mcp::Isolated, Option<BoxedHands>), Error> {
    if !ctx.seat.passthrough.is_empty() {
        return Err(Error::Arguments);
    }
    let edge = mcp::Edge::new(ctx.input);
    let isolated = mcp::isolated(PROVIDER, &edge, ctx.seat.raw(), ctx.session.is_some())?;
    let composed = adapters::composed_launch(PROVIDER, ctx.seat.raw(), ctx.input)
        .map_err(Error::Composition)?;
    if !composed.managed.is_empty() {
        return Err(Error::Arguments);
    }
    let hands = mcp::boxed_hands(PROVIDER, &edge, &isolated, ctx.workdir)?;
    Ok((isolated, hands))
}

fn operator_home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

pub(super) fn working_directory(workdir: &str) -> Result<PathBuf, Error> {
    let path = Path::new(if workdir.is_empty() { "." } else { workdir });
    path.canonicalize().map_err(Error::Workdir)
}

fn prepare_turn_dirs(root: &Path) -> Result<(), Error> {
    for name in [
        "home",
        "xdg/config",
        "xdg/data",
        "xdg/cache",
        "xdg/state",
        "tmp",
        "output",
    ] {
        let path = root.join(name);
        fs::create_dir_all(&path).map_err(Error::Stage)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).map_err(Error::Stage)?;
    }
    Ok(())
}

fn coordinator<'a>(
    ctx: &'a LaunchContext<'_>,
) -> Result<&'a dyn VibeTurnCoordinator, stage::Error> {
    ctx.services
        .vibe
        .as_deref()
        .ok_or(stage::Error::MissingService)
}

/// Keep cleanup relative to the directory we staged, even if its path moves.
struct StagedCredentials(File);

impl Drop for StagedCredentials {
    fn drop(&mut self) {
        use rustix::fs::{unlinkat, AtFlags};
        let _ = self.0.set_permissions(fs::Permissions::from_mode(0o700));
        for name in stage::CREDENTIAL_FILES {
            let _ = unlinkat(&self.0, name, AtFlags::empty());
        }
    }
}

/// Finalize and drain the verifier before dropping the staged files, even
/// for an unstarted plan or a version decline.
struct ScopedTurn {
    _credentials: StagedCredentials,
    turn: Option<Box<dyn VibeTurn>>,
    secrets: AttemptSecrets,
}

impl Drop for ScopedTurn {
    fn drop(&mut self) {
        self.turn.take().expect("finalize OIDC once").finalize();
        self.secrets.refresh();
        self.secrets.unwatch_staged();
    }
}

fn stage_home(
    ctx: &LaunchContext<'_>,
    home: &Path,
    credential: &Credential,
    hands: Option<&BoxedHands>,
) -> Result<Option<ScopedTurn>, Error> {
    Ok(stage::apply(home, hands, || {
        let Credential::Oidc { source } = credential else {
            return Ok(None);
        };
        let credentials = StagedCredentials(File::open(home).map_err(stage::Error::Io)?);
        let secrets = ctx.secrets.clone();
        let turn = coordinator(ctx)?.prepare(source, home, &|name, bytes| {
            secrets.add_mask_only(name, bytes)
        })?;
        secrets.watch_coordinated(home.join(stage::OIDC_FILE), turn.verifier());
        Ok(Some(ScopedTurn {
            _credentials: credentials,
            turn: Some(turn),
            secrets,
        }))
    })?)
}

pub(super) struct ArgvSpec<'a> {
    pub(super) bin: &'a str,
    pub(super) directory: &'a Path,
    pub(super) pin: &'a super::models::Pin,
    pub(super) prompt: &'a Path,
    pub(super) out_dir: &'a Path,
    pub(super) session_id: &'a str,
    pub(super) offered: Option<&'a str>,
    pub(super) boxed: bool,
}

pub(super) fn build_argv(spec: &ArgvSpec<'_>) -> Result<Vec<String>, Error> {
    let cwd = spec.directory.to_str().ok_or(Error::WorkdirText)?;
    let prompt = spec.prompt.to_str().ok_or(Error::Target)?;
    let out_dir = spec.out_dir.to_str().ok_or(Error::Target)?;
    // --trust would activate project .vibe/config.toml, including its MCP servers.
    let mut argv = ArgvBuilder::new(spec.bin).args(["--workdir", cwd]);
    argv = match spec.offered {
        Some(id) => argv.args(["--resume", id]),
        None => argv
            .args(["--model", spec.pin.served, "--thinking", &spec.pin.effort])
            .args(["--session-id", spec.session_id]),
    };
    argv = argv
        .args(["--output", "streaming", "--output-dir", out_dir])
        .args(["--prompt-file", prompt]);
    argv = if spec.boxed {
        argv.args(["--auto-approve", "--enabled-tools", "brokkr*"])
    } else {
        argv.arg("--auto-approve")
    };
    Ok(argv.build())
}
