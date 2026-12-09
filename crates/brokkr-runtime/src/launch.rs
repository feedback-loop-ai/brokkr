//! One admission for start, resume and rerun (#350), shared by the CLI and
//! decision 0068's dispatcher. It returns an admitted, undriven engine.
//!
//! Before any new journal row or guarded seat exists, refuse dispatch/map
//! conflicts, uninstalled recipes, moved world crossings, unboxable bundles
//! and invalid or mismatched dispatch envelopes. Envelopes are checked before
//! opening the journal, so their refusal precedes store contention. Continued
//! runs use the engine's typed manifest reader to refuse Looper lineage,
//! including malformed claims; entry/dispatch conflicts precede journal reads.
//!
//! World::load fences crossings when reading a named map; start and rerun
//! fence again at admission because a queued world's files may have moved.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use brokkr_core::dispatch::DispatchError;
use brokkr_core::realms::{Boundary, Realm};
use brokkr_store::ports::DynJournal;
use brokkr_store::{Claim, Generation, Store, StoreError};
use serde_json::Value;
use thiserror::Error;

use crate::admission::HostError;
use crate::boundary::{refuse_unboxable, Unboxable};
use crate::bundle::{CompileError, RealmLaw};
use crate::capabilities::{CapabilityContext, UNMAPPED};
use crate::engine::EngineStore;
use crate::places::{state_of, Layout, Places, PlacesError, Shelves};
use crate::realms::{World, WorldError};
use crate::{Bundle, Engine, EngineError};

mod admit;
mod queued;
mod secrets;
mod state;

pub(crate) use queued::HeldAndNow;
pub use queued::{Encoding, HeldWorld, MapSource, QueuedLaunch};
pub use secrets::{started_secrets_store, JsonKind, SecretsPinError, StartedSecretsStore};
use state::StartTarget;
pub use state::{dispatched_run_state, RunStateSource};

/// What every launch is asked with.
#[derive(Debug, Clone)]
pub struct LaunchRequest {
    /// The tree a map's crossings are resolved against (decision 0023),
    /// whose [`Places`] name the agents, the adapters and the run-local
    /// state: a folder's root, or a library's working directory.
    pub workspace: PathBuf,
    /// The bundle to compile.
    pub bundle: BundleSource,
    /// The project shelf the operator selected, `--recipes-dir`, which the
    /// bundle composes across in place of the workspace's own (#697 ruling
    /// 3); `None` composes across the workspace's.
    pub shelf: Option<PathBuf>,
    /// The journal the run is written to; created when absent.
    pub journal: PathBuf,
    /// The operated repository. When `None`, a new run's bundle compiles
    /// in the realm the map names for the workspace, while the engine
    /// operates the directory it is constructed in (#368): one tree for
    /// the CLI, whose workspace is that directory. A caller whose
    /// workspace is elsewhere names the repository.
    pub repo: Option<PathBuf>,
    /// The operator's secrets store override (decision 0012).
    pub secrets: Option<PathBuf>,
    /// The search path a boundary's tool is looked for on.
    pub host_path: OsString,
    /// Optional launch crew and/or per-seat overrides (decision 0136, Slice 1).
    pub crew: Option<crate::bundle::CrewRequest>,
}

impl LaunchRequest {
    /// The repository a new run's bundle compiles for and its world is
    /// pinned for: the one named, else the workspace.
    fn operated(&self) -> &Path {
        self.repo.as_deref().unwrap_or(&self.workspace)
    }
}

/// Where the bundle a launch compiles comes from. It is resolved inside
/// the launch, at the point each entry point always resolved it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum BundleSource {
    /// A bundle directory, as named.
    Dir(PathBuf),
    /// A recipe installed under `recipes_dir`.
    Recipe { name: String, recipes_dir: PathBuf },
}

impl BundleSource {
    /// The directory to compile: a recipe that is not installed is
    /// refused.
    pub fn resolve(&self) -> Result<PathBuf, LaunchError> {
        match self {
            BundleSource::Dir(dir) => Ok(dir.clone()),
            BundleSource::Recipe { name, recipes_dir } => {
                let dir = recipes_dir.join(name);
                match dir.is_dir() {
                    true => Ok(dir),
                    false => Err(LaunchError::RecipeNotFound {
                        name: name.clone(),
                        recipes_dir: recipes_dir.clone(),
                    }),
                }
            }
        }
    }
}

/// The map a new run starts under (decision 0023 ruling 3).
#[derive(Debug, Default)]
pub enum RunMap {
    /// No map is in effect: the run has no world.
    #[default]
    Unmapped,
    /// A map lying in the workspace: adopted, but not an instruction.
    Ambient(World),
    /// The map the operator named with `--realms`.
    Named(World),
}

impl RunMap {
    fn world(&self) -> Option<&World> {
        match self {
            RunMap::Unmapped => None,
            RunMap::Ambient(world) | RunMap::Named(world) => Some(world),
        }
    }

    fn into_world(self) -> Option<World> {
        match self {
            RunMap::Unmapped => None,
            RunMap::Ambient(world) | RunMap::Named(world) => Some(world),
        }
    }
}

/// What a NEW run adds to its request.
#[derive(Debug, Default)]
pub struct NewRun {
    pub entry: Option<EntryRequest>,
    pub feature: String,
    /// The map the run is started under.
    pub map: RunMap,
    /// A Looper dispatch envelope to start the run under.
    pub dispatch: Option<PathBuf>,
    /// The queue claim a dispatcher starts this run under, with the
    /// generation that took it (decision 0095 rulings 4, 5 and 8): the
    /// start is fenced by it and the run's manifest pins it. A direct
    /// `brokkr run` and [`QueuedLaunch::rebuild`] give none.
    pub claim: Option<(Claim, Generation)>,
}

/// A requested run entry, with selectors already resolved to canonical ids.
#[derive(Debug, Clone)]
pub struct EntryRequest {
    pub phase: String,
    pub continues: Vec<String>,
}

/// Why a launch refused, with the operator's text.
#[derive(Debug, Error)]
pub enum LaunchError {
    #[error("--dispatch and --enter cannot be combined: a Looper-bound run takes no entry")]
    EntryWithDispatch,
    /// A queue claim beside a Looper dispatch, whose run-manifest/v2
    /// carries no `queue_entry` and whose start runs no claim's fence.
    #[error(
        "a queue claim cannot start a run with --dispatch: its run-manifest/v2 carries no \
         queue_entry, so the queue holds such an entry (decision 0095 ruling 4); nothing was \
         started"
    )]
    ClaimWithDispatch,
    #[error(transparent)]
    Entry(#[from] crate::bundle::entry::EntryError),
    #[error(transparent)]
    Record(#[from] brokkr_core::entry::EntryRead),
    #[error("continued run '{run_id}' is missing")]
    ContinuedMissing { run_id: String },
    #[error("continued run '{run_id}' is Looper-bound: its start pinned the run-manifest/v2 lineage, which a chain may not name")]
    ContinuedLooperBound { run_id: String },
    #[error("continued run '{run_id}' is unreadable: its pinned manifest claims the run-manifest/v2 lineage and does not read")]
    ContinuedUnreadable {
        run_id: String,
        #[source]
        source: DispatchError,
    },
    #[error("continued run '{run_id}' is not concluded: {}", .status.as_str())]
    ContinuedNotConcluded {
        run_id: String,
        status: brokkr_core::Status,
    },
    #[error("entry at '{phase}' cannot be queued: queued-launch/v1 carries no entry")]
    QueuedEntry { phase: String },

    /// A Looper-bound run pins a run-manifest/v2, which carries no world,
    /// so a map the operator NAMED is refused rather than half-honoured.
    #[error(
        "a run with --dispatch cannot pin the map named by --realms: the \
         Looper-bound run-manifest/v2 lineage carries no world, and dropping \
         the map silently would leave the run unable to say which one it \
         believed in. Run without --dispatch, or without --realms, until a \
         jointly agreed v2-lineage manifest version exists"
    )]
    RealmsWithDispatch,
    #[error(
        "recipe '{name}' not found under {}; install it with \
         `brokkr library recipes add <source> --name {name}`",
        recipes_dir.display()
    )]
    RecipeNotFound { name: String, recipes_dir: PathBuf },
    #[error(transparent)]
    Unboxable(#[from] Unboxable),
    #[error("reading dispatch {}", path.display())]
    ReadDispatch {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("parsing forge-dispatch/v2")]
    ParseDispatch(#[source] serde_json::Error),
    /// A launch that cannot be written as a queue entry (decision 0068).
    #[error("writing a queued launch")]
    EncodeQueued(#[source] serde_json::Error),
    /// A queue entry's payload this brokkr cannot read as a launch.
    #[error("reading a queued launch")]
    DecodeQueued(#[source] serde_json::Error),
    /// A queued launch's workspace that its paths cannot be anchored to.
    #[error(
        "a queued launch names its workspace absolutely, and {} is relative",
        .0.display()
    )]
    QueuedWorkspaceRelative(PathBuf),
    /// A launch selecting a project shelf other than its workspace's own,
    /// which no queued launch holds (#697 ruling 3).
    #[error(
        "--recipes-dir selects the project shelf {}, and a queued launch composes only across \
         its workspace's own, {} (#697): queued-launch/v1 holds no selected shelf, so the entry \
         would be admitted and started across the workspace's shelf instead; queue it without \
         --recipes-dir, or start it with `brokkr run`; nothing was queued",
        .shelf.display(),
        .own.display()
    )]
    QueuedShelf { shelf: PathBuf, own: PathBuf },
    /// A queued recipe on a shelf the admitting process stands as neither
    /// its workspace's project shelf nor its personal shelf (#697 rulings 2
    /// and 5), whose layers' origins no compile here could judge.
    #[error(
        "queued recipe '{name}' stands on the shelf {}, which is neither its workspace's project \
         shelf, {}, nor the personal shelf this process places ({}) (#697): a queued launch \
         composes only across shelves its admitting process places, so the entry would compose \
         with no origin for that shelf's layers and past the refusal of a name on both shelves; \
         admit it under the XDG_CONFIG_HOME and HOME that queued it, or start it with `brokkr \
         run`",
        .shelf.display(),
        .own.display(),
        placed(.personal)
    )]
    QueuedShelfUnplaced {
        name: String,
        shelf: PathBuf,
        own: PathBuf,
        personal: Option<PathBuf>,
    },
    #[error(transparent)]
    Dispatch(#[from] DispatchError),
    #[error("loading source run '{run}'")]
    SourceRun {
        run: String,
        #[source]
        source: StoreError,
    },
    #[error("source run '{run}' has no run/started feature to re-run")]
    NoFeature { run: String },
    #[error(transparent)]
    World(#[from] WorldError),
    #[error(transparent)]
    Places(#[from] crate::places::PlacesError),
    #[error(transparent)]
    Container(#[from] crate::container::ContainerLoadError),
    #[error(transparent)]
    Compile(#[from] CompileError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    SecretsStore(#[from] crate::places::SecretsStoreError),
    #[error(transparent)]
    SecretsPin(#[from] SecretsPinError),
    /// A continued or resumed run would now resolve a different secrets store
    /// than the one it started with (decision 0012 addendum, #1461).
    #[error(
        "run '{run_id}' started with secrets store '{}', which differs from the store '{}' \
         resolved now (decision 0012); continue it with `brokkr resume --run {run_id} \
         --secrets-file {}` to keep the store the run started with",
        .started.display(),
        .now.display(),
        secrets::shell_quote(.started)
    )]
    SecretsStoreChanged {
        run_id: String,
        started: PathBuf,
        now: PathBuf,
    },
    #[error(transparent)]
    Engine(#[from] EngineError),
}

/// The personal shelf this process places, as a refusal names it.
fn placed(personal: &Option<PathBuf>) -> String {
    personal.as_ref().map_or_else(
        || "it places none".to_string(),
        |shelf| shelf.display().to_string(),
    )
}

impl LaunchError {
    /// The contention this error carries, if that is what it is. The
    /// store and engine variants are `transparent`, so the error they
    /// hold is not a link of its own in a `source()` chain; this is the
    /// door through, asking the store's own predicate.
    pub fn contention(&self) -> Option<&StoreError> {
        match self {
            LaunchError::Store(error) => Some(error).filter(|error| error.is_contention()),
            LaunchError::Engine(error) => error.contention(),
            _ => None,
        }
    }
}

impl EntryRequest {
    // Decision 0094: both entry checks precede opening the journal.
    fn admit(&self, bundle: &Bundle) -> Result<(), LaunchError> {
        crate::bundle::entry::admit(bundle, &self.phase)?;
        brokkr_core::entry::check_record(&self.phase, self.continues.iter().map(String::as_str))?;
        Ok(())
    }
}

/// Start a new run. A dispatch's `note` about an ambient map it does not
/// pin is said through `notice`, because the runtime writes to no stream
/// of its own.
pub fn start(
    request: LaunchRequest,
    run: NewRun,
    notice: &mut dyn FnMut(&str),
) -> Result<Engine, LaunchError> {
    start_with_host(request, run, notice, crate::places::host_secrets_here())
}

/// [`start`], with the host secrets store place passed explicitly instead of
/// reading `XDG_CONFIG_HOME` / `HOME` from the process environment (#1461 M7).
pub fn start_with_host(
    request: LaunchRequest,
    run: NewRun,
    notice: &mut dyn FnMut(&str),
    host_secrets: Result<PathBuf, HostError>,
) -> Result<Engine, LaunchError> {
    start_with_backend(
        request,
        run,
        notice,
        host_secrets,
        StartTarget::Sqlite,
        |journal| Ok(EngineStore::sqlite(Store::open(journal)?)),
    )
}

/// Start a new run over any [`DynJournal`] storage backend (`fs:<dir>`,
/// `postgres://`, or test ports), running the exact same admission door as
/// [`start`] (`#1455` Slice 2B).
pub fn start_in_journal(
    request: LaunchRequest,
    run: NewRun,
    journal: DynJournal,
    local_path: Option<PathBuf>,
    notice: &mut dyn FnMut(&str),
) -> Result<Engine, LaunchError> {
    start_ports(request, run, (journal, local_path), None, notice)
}

/// Start a port-claimed queued run over any [`DynJournal`], stamping
/// `queue_entry` in its manifest and enforcing `(entry, worker, generation)`
/// before creating the run.
pub(crate) fn start_claimed_in_journal(
    request: LaunchRequest,
    run: NewRun,
    journal: DynJournal,
    local_path: Option<PathBuf>,
    port_claim: (brokkr_store::EntryId, &str, Generation),
    notice: &mut dyn FnMut(&str),
) -> Result<Engine, LaunchError> {
    start_ports(
        request,
        run,
        (journal, local_path),
        Some(port_claim),
        notice,
    )
}

fn start_ports(
    request: LaunchRequest,
    run: NewRun,
    (journal, local_path): (DynJournal, Option<PathBuf>),
    port_claim: Option<(brokkr_store::EntryId, &str, Generation)>,
    notice: &mut dyn FnMut(&str),
) -> Result<Engine, LaunchError> {
    let store = EngineStore::ports(journal, local_path.clone());
    start_with_backend(
        request,
        run,
        notice,
        crate::places::host_secrets_here(),
        StartTarget::Port {
            local_path: local_path.as_deref(),
            claim: port_claim,
        },
        move |_| Ok(store),
    )
}

fn start_with_backend(
    request: LaunchRequest,
    run: NewRun,
    notice: &mut dyn FnMut(&str),
    host_secrets: Result<PathBuf, HostError>,
    target: StartTarget<'_>,
    open_store: impl FnOnce(&Path) -> Result<EngineStore, LaunchError>,
) -> Result<Engine, LaunchError> {
    refuse_realms_with_dispatch(&run)?;
    let (state, preassigned_run_id) = target.state_for(&request, &run)?;
    let bundle = admit_new(&request, run.map.world(), target.sqlite_journal(&request))?;
    let envelope = admit::admit_entry_and_dispatch(&run, &bundle, notice)?;
    if let Some(run_dir) = state.as_deref().filter(|_| preassigned_run_id.is_some()) {
        drop(std::fs::create_dir_all(run_dir));
    }
    let resolved = secrets::resolve_kept_launch_store(&request, state.as_deref(), host_secrets)?;
    let store = open_store(&request.journal)?;
    let entry = run
        .entry
        .as_ref()
        .map(|request| continued_entry(&store, request))
        .transpose()?;
    let (feature, repo) = (&run.feature, request.repo);
    let begun = (run.map.into_world(), entry);
    let engine = match envelope {
        Some(envelope) => Engine::start_with_dispatch_in_store(
            store,
            bundle,
            feature,
            repo,
            envelope,
            Some(resolved.pin.as_str()),
        )?,
        None => {
            let claim = match (target.port_claim(), run.claim) {
                (Some((entry, worker, generation)), _) => {
                    Some(crate::engine::start::QueueStartClaim::Port {
                        entry,
                        worker,
                        generation,
                    })
                }
                (None, Some((c, g))) => Some(crate::engine::start::QueueStartClaim::Sqlite(c, g)),
                (None, None) => None,
            };
            Engine::start_in_store(
                store,
                bundle,
                feature,
                repo,
                begun,
                (claim, Some(resolved.pin.as_str()), preassigned_run_id),
            )?
        }
    };
    finish_launch(engine, state, resolved)
}

fn open_launch(request: &LaunchRequest) -> Result<(Option<PathBuf>, Store), LaunchError> {
    let state = state_of(&request.workspace)?;
    let store = Store::open(&request.journal)?;
    Ok((state, store))
}

fn finish_launch(
    mut engine: Engine,
    state: Option<PathBuf>,
    resolved: secrets::ResolvedLaunchStore,
) -> Result<Engine, LaunchError> {
    // Only attach the manifest-pinned container profile under `boundary: container`;
    // never read `.brokkr/container.json` from the mutable worktree or under
    // `namespace`/`harness`/`open` (#1570).
    if engine.boundary == Boundary::Container {
        let profile = engine.bundle.container_profile.clone().unwrap_or_default();
        engine.set_container_profile(profile);
    }
    engine.state = state;
    secrets::attach_kept_store(&mut engine, resolved);
    engine.cooldown.host = crate::engine::cooldown::host_file_here();
    Ok(engine)
}

/// Continue `run` under its exact pinned bundle, compiled in the world
/// and realm its own manifest pinned.
pub fn resume(request: LaunchRequest, run: &str) -> Result<Engine, LaunchError> {
    resume_with_host(request, run, crate::places::host_secrets_here())
}

/// Continue `run` over any [`DynJournal`] backend (`fs:<dir>`,
/// `postgres://`, or test ports) under its exact pinned bundle (`#1455`
/// Slice 2B).
pub fn resume_in_journal(
    request: LaunchRequest,
    run: &str,
    journal: DynJournal,
    local_path: Option<PathBuf>,
) -> Result<Engine, LaunchError> {
    let state = state_of(&request.workspace)?;
    resumed_with(
        EngineStore::ports(journal, local_path),
        state,
        request,
        run,
        crate::places::host_secrets_here(),
        Engine::resume_in_store,
    )
}

pub(crate) fn resume_with_host(
    request: LaunchRequest,
    run: &str,
    host_secrets: Result<PathBuf, HostError>,
) -> Result<Engine, LaunchError> {
    let (state, store) = open_launch(&request)?;
    resumed_with(
        EngineStore::sqlite(store),
        state,
        request,
        run,
        host_secrets,
        Engine::resume_in_store,
    )
}

/// [`resume_with_host`], with the constructor that decides whether this entry
/// drives: `retry --member` reads and commands a run a live driver may
/// hold and drives nothing, so it resumes without the run lock (decision
/// 0108 ruling 2).
fn resumed_with(
    store: EngineStore,
    state: Option<PathBuf>,
    request: LaunchRequest,
    run: &str,
    host_secrets: Result<PathBuf, HostError>,
    resume: fn(EngineStore, Bundle, &str, Option<PathBuf>) -> Result<Engine, EngineError>,
) -> Result<Engine, LaunchError> {
    let manifest = store.manifest(run)?;
    let events;
    let source = match store.as_sqlite() {
        Some(sqlite) => RunStateSource::Sqlite(sqlite),
        None => {
            events = store.load(run)?;
            RunStateSource::Port(&events)
        }
    };
    let state =
        match dispatched_run_state(source, run, request.repo.as_deref(), &request.workspace)? {
            Some(run_dir) => {
                drop(std::fs::create_dir_all(&run_dir));
                Some(run_dir)
            }
            None => state,
        };
    let dir = request.bundle.resolve()?;
    let repo = request.repo.as_deref().unwrap_or(&request.workspace);
    let leaf = (dir.as_path(), request.shelf.as_deref());
    let bundle = compile_from_manifest(
        &request.workspace,
        leaf,
        &manifest,
        repo,
        request.crew.as_ref(),
    )
    .map_err(|error| unreproducible(run, error))?;
    refuse_unboxable(&bundle, &request.host_path)?;
    let resolved = secrets::resolve_kept_launch_store(&request, state.as_deref(), host_secrets)?;
    let engine = resume(store, bundle, run, request.repo)?;
    fence_crossings(engine.world.as_ref(), &request.workspace)?;
    secrets::check_started_store(&engine, run, &resolved)?;
    finish_launch(engine, state, resolved)
}

/// Retry only the named panel members, admitting under the same pinned bundle as `resume`.
pub fn operator_retry_members(
    request: LaunchRequest,
    run: &str,
    names: &[String],
    operator: &str,
    reason: &str,
) -> Result<crate::MemberRetryOutcome, LaunchError> {
    operator_retry_members_with_host(
        request,
        run,
        names,
        operator,
        reason,
        crate::places::host_secrets_here(),
    )
}

/// Validate and record `retry --member <m>` over any [`DynJournal`] backend
/// (`fs:<dir>` or `postgres://`), preserving exact panel/member validation and
/// typed `RetryArgs` parity with SQLite (`#1455` Slice 2B).
pub fn operator_retry_members_in_journal(
    request: LaunchRequest,
    run: &str,
    names: &[String],
    operator: &str,
    reason: &str,
    journal: DynJournal,
    local_path: Option<PathBuf>,
) -> Result<crate::MemberRetryOutcome, LaunchError> {
    let state = state_of(&request.workspace)?;
    let read = match Engine::read_member_retry_in_journal(&journal, run)? {
        Ok(read) => read,
        Err(refused) => return Ok(refused),
    };
    // Refused on its own line: the exact-coverage gate reads a multi-line
    // call's `?` edge as its own region.
    let resumed = resumed_with(
        EngineStore::ports(journal, local_path),
        state,
        request,
        run,
        crate::places::host_secrets_here(),
        Engine::resumed,
    );
    let mut engine = resumed?;
    Ok(engine.retry_members(read, names, operator, reason)?)
}

pub(crate) fn operator_retry_members_with_host(
    request: LaunchRequest,
    run: &str,
    names: &[String],
    operator: &str,
    reason: &str,
    host_secrets: Result<PathBuf, HostError>,
) -> Result<crate::MemberRetryOutcome, LaunchError> {
    let (state, mut store) = open_launch(&request)?;
    let read = match Engine::read_member_retry(&mut store, run)? {
        Ok(read) => read,
        Err(outcome) => return Ok(outcome),
    };
    let mut engine = resumed_with(
        EngineStore::sqlite(store),
        state,
        request,
        run,
        host_secrets,
        Engine::resumed,
    )?;
    Ok(engine.retry_members(read, names, operator, reason)?)
}

/// A past run's feature as a NEW run, in `world` (decision 0046 ruling
/// 1; design DD6): the journal named is the one the rerun is written to
/// (#374), and the bundle compiles against the operated repository's
/// realm.
pub fn rerun(
    request: LaunchRequest,
    run: &str,
    world: Option<World>,
    host_secrets: Result<PathBuf, HostError>,
) -> Result<Engine, LaunchError> {
    let (state, store) = open_launch(&request)?;
    let store = EngineStore::sqlite(store);
    let feature = source_feature(&store, run)?;
    let bundle = admit_new(&request, world.as_ref(), store.as_sqlite().map(Store::path))?;
    let resolved = secrets::resolve_kept_launch_store(&request, state.as_deref(), host_secrets)?;
    let engine = Engine::start_in_store(
        store,
        bundle,
        &feature,
        request.repo,
        (world, None),
        (None, Some(resolved.pin.as_str()), None),
    )?;
    finish_launch(engine, state, resolved)
}

/// A named map, an entry or a queue claim beside a Looper dispatch:
/// refused by `start`, and by a queued launch before it is written, so no
/// entry holds one.
fn refuse_realms_with_dispatch(run: &NewRun) -> Result<(), LaunchError> {
    if run.entry.is_some() && run.dispatch.is_some() {
        return Err(LaunchError::EntryWithDispatch);
    }
    if run.claim.is_some() && run.dispatch.is_some() {
        return Err(LaunchError::ClaimWithDispatch);
    }
    match matches!(run.map, RunMap::Named(_)) && run.dispatch.is_some() {
        true => Err(LaunchError::RealmsWithDispatch),
        false => Ok(()),
    }
}

/// Attribution only: no predecessor verdict is imported (decision 0094).
fn continued_entry(
    store: &EngineStore,
    request: &EntryRequest,
) -> Result<brokkr_core::entry::RunEntry, LaunchError> {
    use brokkr_core::entry::{ContinuedRun, RunEntry};
    let mut continues = Vec::new();
    for id in &request.continues {
        let manifest = store.manifest(id).map_err(|error| match error {
            StoreError::RunNotFound(_) => LaunchError::ContinuedMissing { run_id: id.clone() },
            other => LaunchError::Store(other),
        })?;
        let dispatch = brokkr_core::dispatch::dispatch_from_run(&manifest).map_err(|source| {
            LaunchError::ContinuedUnreadable {
                run_id: id.clone(),
                source,
            }
        })?;
        if dispatch.is_some() {
            return Err(LaunchError::ContinuedLooperBound { run_id: id.clone() });
        }
        let state = brokkr_core::fold(&store.load(id)?).map_err(EngineError::from)?;
        if brokkr_core::fold::concluded(&state).is_none() {
            return Err(LaunchError::ContinuedNotConcluded {
                run_id: id.clone(),
                status: state.run.status(),
            });
        }
        continues.push(ContinuedRun {
            run_id: id.clone(),
            feature: source_feature(store, id)?,
        });
    }
    Ok(RunEntry {
        phase: request.phase.clone(),
        continues,
    })
}

/// What a new run is admitted on: the crossings its world stands on, its
/// bundle compiled in the operated repository's realm, and a host that
/// can build the boundary that realm declares.
fn admit_new(
    request: &LaunchRequest,
    world: Option<&World>,
    journal: Option<&Path>,
) -> Result<Bundle, LaunchError> {
    fence_crossings(world, &request.workspace)?;
    let dir = request.bundle.resolve()?;
    let leaf = (dir.as_path(), request.shelf.as_deref());
    let bundle = compile_on_with_crew_at(
        &request.workspace,
        leaf,
        world,
        (request.operated(), journal),
        request.crew.as_ref(),
    )?;
    refuse_unboxable(&bundle, &request.host_path)?;
    Ok(bundle)
}

/// The crossing fence (decision 0057): every crossing the world draws is
/// re-read off the disk as it stands now, against `workspace`.
fn fence_crossings(world: Option<&World>, workspace: &Path) -> Result<(), WorldError> {
    match world {
        Some(world) => world.verify_crossings(workspace),
        None => Ok(()),
    }
}

/// The feature a rerun re-runs: the source run's `run/started` word.
fn source_feature(store: &EngineStore, run: &str) -> Result<String, LaunchError> {
    let events = store.load(run).map_err(|source| LaunchError::SourceRun {
        run: run.to_string(),
        source,
    })?;
    events
        .first()
        .filter(|event| event.event_type == brokkr_core::EventType::RunStarted)
        .and_then(|event| event.payload.get("feature"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| LaunchError::NoFeature {
            run: run.to_string(),
        })
}

/// The one compile a run, `library compile` and `library recipes show` stand on: the
/// bundle at `dir`, in the realm `world` names for `repo` — its dialect
/// and its boundary, or `namespace` for a repository no map names
/// (decision 0046 ruling 1).
pub fn compile_for(
    workspace: &Path,
    dir: &Path,
    world: Option<&World>,
    repo: &Path,
) -> Result<Bundle, LaunchError> {
    compile_on(workspace, (dir, None), world, repo)
}

/// [`compile_for`] of the bundle at `leaf`'s directory, composed across
/// `leaf`'s project shelf, the one the operator selected, else the
/// workspace's own (#697 ruling 3): what a run and `library recipes show` compile,
/// so each composes across the shelf its `--recipe` was read from.
pub fn compile_on(
    workspace: &Path,
    leaf: (&Path, Option<&Path>),
    world: Option<&World>,
    repo: &Path,
) -> Result<Bundle, LaunchError> {
    compile_on_with_crew(workspace, leaf, world, repo, None)
}

/// [`compile_on`] with an optional launch crew request (decision 0136).
pub fn compile_on_with_crew(
    workspace: &Path,
    leaf: (&Path, Option<&Path>),
    world: Option<&World>,
    repo: &Path,
    crew: Option<&crate::bundle::CrewRequest>,
) -> Result<Bundle, LaunchError> {
    compile_on_with_crew_at(workspace, leaf, world, (repo, None), crew)
}

/// [`compile_on_with_crew`] consulting an optional active journal override
/// (`--db`) during realm lookup (decision 0138 ruling 4).
pub(crate) fn compile_on_with_crew_at(
    workspace: &Path,
    leaf: (&Path, Option<&Path>),
    world: Option<&World>,
    (repo, journal): (&Path, Option<&Path>),
    crew: Option<&crate::bundle::CrewRequest>,
) -> Result<Bundle, LaunchError> {
    let realm = world
        .map(|world| world.try_realm_for_at(repo, journal))
        .transpose()?
        .flatten();
    let name = realm.map_or(UNMAPPED, |realm| realm.name.as_str());
    compile_in_realm(workspace, leaf, world, realm, name, (repo, crew))
}

/// The capability context one compile authorises against (decision 0065;
/// design D2): the OPERATED realm's grants — never a neighbouring realm's,
/// never the recipe's home — and the directory the operator's abstract
/// definitions and tool dialects live in. With a map that is the map
/// file's own directory, by the rule every other map-relative name
/// follows; without one it is the operated repository — what `--repo`
/// names, else the workspace — and the context grants nothing. A
/// repository the map does not name grants nothing either.
pub fn capability_context(
    workspace: &Path,
    world: Option<&World>,
    realm: Option<&Realm>,
    repo: &Path,
) -> CapabilityContext {
    let root = world
        .and_then(|world| workspace.join(&world.source).parent().map(PathBuf::from))
        .unwrap_or_else(|| repo.to_path_buf());
    CapabilityContext {
        realm: realm.map_or(UNMAPPED.to_string(), |realm| realm.name.clone()),
        grants: realm.map(|realm| realm.grants.clone()).unwrap_or_default(),
        root,
    }
}

/// Resume's compile: against the world and realm embedded in the run,
/// never against whatever the workspace's map happens to hold today, and
/// across the project shelf `leaf` names, as a new run's ([`compile_on`]).
fn compile_from_manifest(
    workspace: &Path,
    leaf: (&Path, Option<&Path>),
    manifest: &Value,
    repo: &Path,
    crew: Option<&crate::bundle::CrewRequest>,
) -> Result<Bundle, LaunchError> {
    let anchored = crew.map(|c| c.anchor(workspace));
    let Some(world) = World::from_manifest(manifest)? else {
        // A run that pinned no world stood in no realm and held no grant.
        // Its definitions are re-read where they were read when it
        // started: under the operated repository, never the recipe's home
        // and never a map that has appeared in the workspace since.
        let (dir, shelf) = leaf;
        let (places, shelves) = shelved(workspace, shelf)?;
        return Ok(Bundle::compile_unmapped_on(
            (dir, &shelves),
            &places.agents,
            &places.adapters,
            Boundary::Namespace,
            repo,
            anchored.as_ref(),
        )?);
    };
    let name = manifest
        .pointer("/realms/realm")
        .and_then(Value::as_str)
        .unwrap_or(UNMAPPED);
    let realm = world.map.realms.iter().find(|realm| realm.name == name);
    // And the grants the run was started under, from the same pinned map
    // (decision 0065 ruling 8): a grant added to the workspace's map since
    // is not borrowed. The definitions and dialects are re-read from the
    // pinned source's directory and must reproduce the pinned digests, or
    // the manifest comparison refuses the resume with capabilities named.
    compile_in_realm(
        workspace,
        leaf,
        Some(&world),
        realm,
        name,
        (repo, anchored.as_ref()),
    )
}

/// A resume whose pinned capability authority cannot be REPRODUCED here —
/// a definition or a tool dialect that is gone, or no longer what the
/// grant needs — is the run pinning a different bundle, and is refused
/// through that door with capabilities named (decision 0065 ruling 8;
/// design D7), not as a compile failure that reads like a broken recipe.
/// Every other failure passes through untouched. The reason is the
/// compiler's raw words, so the whole line the engine renders — its `run
/// '{run}' pins a different bundle: ` and this detail — is made through the
/// protocol's one refusal sink: one line, at most 512 scalar values
/// (rebuild unit 12-fix-f; design D6). The run id is the engine's own.
fn unreproducible(run: &str, error: LaunchError) -> LaunchError {
    match error {
        LaunchError::Compile(CompileError::Capability(reason)) => {
            let head = format!("run '{run}' pins a different bundle: ");
            let line = brokkr_protocol::native_controls::bounded_line(&format!(
                "{head}capabilities differ: the capability authority the run was started under \
                 cannot be reproduced here — {reason}; a grant, an abstract definition or a \
                 tool dialect was removed or edited since the run started"
            ));
            LaunchError::Engine(EngineError::ManifestMismatch {
                run_id: run.to_string(),
                detail: line.chars().skip(head.chars().count()).collect(),
            })
        }
        other => other,
    }
}

/// The bundle compiled in the realm `name`: its dialect, its boundary,
/// or none and `namespace` when the world names no such realm, the
/// world's provisional offices (decision 0075 ruling 5), and the
/// capability grants of that realm for the operated `repo`, composed
/// across `leaf`'s project shelf ([`compile_on`]).
fn compile_in_realm(
    workspace: &Path,
    (dir, shelf): (&Path, Option<&Path>),
    world: Option<&World>,
    realm: Option<&Realm>,
    name: &str,
    (repo, crew): (&Path, Option<&crate::bundle::CrewRequest>),
) -> Result<Bundle, LaunchError> {
    let dialect = match world.zip(realm) {
        Some((world, realm)) => world.dialect_for_realm(realm)?,
        None => None,
    };
    let (places, shelves) = shelved(workspace, shelf)?;
    let anchored = crew.map(|c| c.anchor(workspace));
    let mut bundle = Bundle::compile_as_with_crew(
        &crate::argv::Executable::current(),
        (dir, &shelves),
        (&places.agents, &places.adapters),
        (Some(name), dialect, RealmLaw::of(world, realm)),
        &capability_context(workspace, world, realm, repo),
        (repo, anchored.as_ref()),
    )?;
    if bundle.boundary == Boundary::Container {
        let profile = crate::container::load_container_profile_from_env(workspace)?;
        bundle.pin_container_profile(profile);
    }
    Ok(bundle)
}

/// The places of `workspace` and the shelves a compile from it composes
/// across (#697 ruling 3): the project `shelf` the operator selected, else
/// its own, and the personal shelf this process's environment places, if
/// it places one.
fn shelved(workspace: &Path, shelf: Option<&Path>) -> Result<(Places, Shelves), PlacesError> {
    let layout = Layout::discover(workspace)?;
    let personal = crate::places::personal_shelf_here().ok();
    Ok((layout.places(), Shelves::of(&layout, shelf, personal)))
}

#[cfg(test)]
pub(crate) mod tests;
