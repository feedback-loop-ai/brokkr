//! The attempt's seat-tree record and the tree it makes (decision 0104
//! rulings 6 and 7, slice 5b): the row is appended before the tree, and the
//! tree's two private directories are made only after it. A refused record
//! returns the spawn's refusal and makes no tree. The unboxed environment
//! is composed here too, so `engine.rs` keeps only the call site.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use brokkr_hands::hands::{private_dir, Anchor, Existing, HandsSpec, Keyed};
use brokkr_hands::protected::Unprotected;
use brokkr_protocol::process::SpawnEnv;
use brokkr_store::StoreError;
use thiserror::Error;

use super::{is_exec_dispatch, network_prefix_if, Engine, SiteSpawn, Unboxed, SEAT_SCRATCH};

/// The two ids one attempt carries: the effect it serves and the attempt id
/// the engine minted. A parameter object, so [`super::Engine::compose_at`]
/// keeps its seven parameters and gains no suppression.
#[derive(Debug, Clone, Copy)]
pub(in crate::engine) struct AttemptIds<'a> {
    pub(in crate::engine) effect: &'a str,
    pub(in crate::engine) attempt: &'a str,
}

impl<'a> AttemptIds<'a> {
    pub(in crate::engine) const fn new(effect: &'a str, attempt: &'a str) -> Self {
        AttemptIds { effect, attempt }
    }
}

/// Why an unboxed spawn has no environment: its seat-tree row was refused,
/// or the tree the row names could not be made. Its `Display` is the spawn's
/// refusal, word for word.
#[derive(Debug, Error)]
pub(super) enum Unready {
    /// The append was refused; the store's own words are the cause.
    #[error("the seat tree record for attempt '{attempt}' was not written: {cause}")]
    Unrecorded {
        attempt: String,
        #[source]
        cause: StoreError,
    },
    /// The row stands but a private directory of the tree cannot be made.
    #[error(
        "the seat tree for attempt '{attempt}' could not be made at '{}': {cause}",
        path.display()
    )]
    Unmade {
        attempt: String,
        path: PathBuf,
        #[source]
        cause: std::io::Error,
    },
    /// A private directory was made but is not owner-only: the attempt is
    /// refused, and the directory is not repaired (0001, #1091).
    #[error(
        "the seat tree for attempt '{attempt}' is not owner-only at '{}': its mode is {mode:o}, \
         not 700",
        path.display()
    )]
    Unnarrowed {
        attempt: String,
        path: PathBuf,
        mode: u32,
    },
    /// The run state's root under the engine's protected per-user root
    /// cannot be reached by the protected walk (#1091 ar14, W2): a link,
    /// or a component another user owns or someone else may write.
    /// Nothing is made below it.
    #[error("the seat tree for attempt '{attempt}' is not placed: {cause}")]
    Unprotected {
        attempt: String,
        #[source]
        cause: Unprotected,
    },
    /// The engine has no HOME under which to record and place this tree.
    #[error("the seat tree for attempt '{attempt}' is not placed: the engine has no HOME")]
    Homeless { attempt: String },
    /// What stands at a private directory's path just before the spawn is
    /// not the directory made and checked there: the seat would be handed
    /// another, so the attempt is refused and nothing is changed (#1091).
    #[error(
        "the seat tree for attempt '{attempt}' changed at '{}' after it was made and checked: \
         {cause}",
        path.display()
    )]
    Changed {
        attempt: String,
        path: PathBuf,
        #[source]
        cause: std::io::Error,
    },
    /// The seat's CPU budget could not be resolved (for example, an invalid
    /// `BROKKR_MAX_CPUS` environment override).
    #[error("the CPU budget for attempt '{attempt}' is invalid: {cause}")]
    CpuBudget {
        attempt: String,
        #[source]
        cause: brokkr_hands::hands::cpu::CpuBudgetError,
    },
}

/// Result of resolving a seat's [`CpuBudget`](brokkr_hands::hands::cpu::CpuBudget).
type BudgetResult =
    Result<brokkr_hands::hands::cpu::CpuBudget, brokkr_hands::hands::cpu::CpuBudgetError>;

#[cfg(test)]
type BudgetDetector = Box<dyn FnOnce(Option<usize>) -> BudgetResult>;

#[cfg(test)]
thread_local! {
    /// A test's step once both private directories are made and checked
    /// and before they are observed again for the spawn: the window where
    /// an entry replaced would hand the seat another directory.
    pub(super) static CHECKED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };

    /// One-shot test override for CPU budget detection inside [`made`], so
    /// `Engine::compose_at` can exercise the real refusal path hermetically
    /// without mutating process-global environment variables.
    pub(super) static DETECT_BUDGET: std::cell::RefCell<Option<BudgetDetector>> =
        const { std::cell::RefCell::new(None) };
}

/// The unboxed tree's maker: [`private_dir`], keeping a leaf that already
/// stands as it stands. Every member of a panel and every step of a
/// sequence shares one attempt's tree, so each after the first re-enters
/// the 0700 leaf the first made; a wider leaf is observed and refused,
/// not narrowed: this path repairs nothing it did not make (0001, #1091).
fn kept(anchor: &Anchor, below: &Path) -> std::io::Result<OwnedFd> {
    private_dir(anchor, below, Existing::Keep)
}

/// The run state's root under the engine's protected per-user root,
/// `HOME/.local/state/brokkr/run-states/<key>/`, opened as the walk's
/// anchor (#1091 ar14, W2: [`Keyed::anchor`]): reached by the protected
/// walk from `/`, every component judged and none followed through a link,
/// and made the engine's alone at 0700 where absent. Nothing of the
/// worktree is opened, so a link a boxed seat plants on the run state's
/// chain there moves nothing; a refusal is typed
/// ([`Unready::Unprotected`]) before anything is made below the root.
fn anchored(attempt: &str, keyed: &Keyed) -> Result<Anchor, Unready> {
    keyed.anchor().map_err(|cause| Unready::Unprotected {
        attempt: attempt.to_string(),
        cause,
    })
}

/// Make one private directory of the tree, `below` the run's state
/// `anchor`, with `make`, then observe the directory it opened: one that
/// is not exactly 0700 refuses. Production passes [`kept`], the
/// box's own rule for its private HOME and `/tmp`, so the umask cannot
/// widen either kind's (0071 ruling 5), and no link below the anchor is
/// followed; a test passes a maker that leaves the umask's mode. The mode
/// is read from the descriptor, never by the path, which a link could
/// redirect (#1091), and that descriptor is returned, for the spawn to be
/// held to ([`unchanged`]).
fn private_with(
    make: fn(&Anchor, &Path) -> std::io::Result<OwnedFd>,
    attempt: &str,
    anchor: &Anchor,
    below: &Path,
) -> Result<OwnedFd, Unready> {
    let path = anchor.path().join(below);
    let unmade = |cause| Unready::Unmade {
        attempt: attempt.to_string(),
        path: path.clone(),
        cause,
    };
    let made = std::fs::File::from(make(anchor, below).map_err(unmade)?);
    let mode = made.metadata().map_err(unmade)?.mode() & 0o7777;
    if mode != 0o700 {
        return Err(Unready::Unnarrowed {
            attempt: attempt.to_string(),
            path,
            mode,
        });
    }
    Ok(made.into())
}

/// Hold each private directory's path to the directory made and checked
/// there, `held` (#1091 ar3): the last thing this module does before the
/// environment naming them goes to the spawn. A path that no longer
/// reaches it, walked from the anchor following no link, refuses.
fn unchanged(attempt: &str, anchor: &Anchor, held: [(&Path, OwnedFd); 2]) -> Result<(), Unready> {
    for (below, fd) in held {
        brokkr_hands::hands::unchanged(anchor, below, fd.as_fd()).map_err(|cause| {
            Unready::Changed {
                attempt: attempt.to_string(),
                path: anchor.path().join(below),
                cause,
            }
        })?;
    }
    Ok(())
}

/// What an unboxed seat's preparation step yielded: the four states
/// `compose_at` reads, so neither a ready environment, an inherited overlay,
/// nor a refusal is a bare option.
pub(super) enum Made {
    /// A boxed dispatch, a site with no hands, or an uncapped non-exec seat:
    /// no row, no tree, and no environment overlay.
    NotUnboxed,
    /// The row is recorded and the tree made: the exact environment an unboxed
    /// exec dispatch starts in, plus a lossless `OsString` table when any
    /// path-valued entry is non-UTF-8.
    Ready(Unboxed, Option<BTreeMap<OsString, OsString>>),
    /// An unboxed non-exec (model) seat carrying an inherited environment
    /// overlay (per-seat `BROKKR_MAX_CPUS` and bounded concurrency hints).
    InheritedOverlay(BTreeMap<String, String>),
    /// The row, the tree, or the CPU budget was refused: the spawn carries
    /// these words.
    Refused(Unready),
}

impl Made {
    /// The environment, when the row and the tree stand.
    pub(super) fn unboxed(&self) -> Option<&Unboxed> {
        match self {
            Made::Ready(unboxed, _) => Some(unboxed),
            Made::NotUnboxed | Made::InheritedOverlay(_) | Made::Refused(_) => None,
        }
    }

    /// Apply this step's environment overlay (a lossless non-UTF-8 exact table
    /// or an inherited CPU-cap overlay) and refusal (outranking later
    /// preparation and composition refusals) to `spawn`.
    pub(super) fn apply(self, unrooted: Option<super::boxed::Unprepared>, spawn: &mut SiteSpawn) {
        let refusal = match self {
            Made::Ready(_, Some(os_env)) => {
                spawn.env = SpawnEnv::ExactlyOs(os_env);
                None
            }
            Made::InheritedOverlay(overlay) => {
                spawn.env = SpawnEnv::InheritWith(overlay);
                None
            }
            Made::Refused(refusal) => Some(refusal.to_string()),
            Made::NotUnboxed | Made::Ready(_, None) => None,
        };
        spawn.refusal = refusal
            .or_else(|| unrooted.map(|unrooted| unrooted.to_string()))
            .or_else(|| spawn.refusal.take());
    }
}

impl Engine {
    /// The root this run state's hands and scratch stand in, under the
    /// engine's protected per-user root (#1091 ar14, W2): its key under
    /// the engine's HOME, when the engine resolves one ([`home`]).
    pub fn keyed(&self) -> Option<Keyed> {
        keyed(&self.run_local())
    }
}

/// The run state's keyed root, when the engine has a HOME.
pub(crate) fn keyed(state: &Path) -> Option<Keyed> {
    home().map(|home| Keyed::of(&home, state))
}

#[cfg(test)]
thread_local! {
    /// The HOME a unit test hands its engine: the seam that keeps every
    /// test's run-state root under a HOME of its own.
    pub(crate) static HOME: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// The engine's HOME, which its run states' roots stand under: the one the
/// broker resolves ([`brokkr_hands::hands::engine_home`]), read from the
/// engine's environment. A unit test has none unless it hands one of its
/// own ([`HOME`]), so no test reaches the real HOME; none refuses every
/// unboxed seat, typed, as a HOME that names nothing does.
pub(crate) fn home() -> Option<PathBuf> {
    #[cfg(test)]
    return HOME.with_borrow(Clone::clone);
    #[cfg(not(test))]
    {
        home_from_os(std::env::var_os("HOME"))
    }
}

/// Resolve the engine's canonical absolute `HOME` losslessly from raw OS bytes
/// so valid non-UTF-8 Unix `HOME` paths are accepted verbatim rather than
/// dropped as `Homeless` or corrupted via `to_string_lossy` (#1571).
fn home_from_os(value: Option<OsString>) -> Option<PathBuf> {
    let home = PathBuf::from(value?);
    home.is_absolute()
        .then(|| std::fs::canonicalize(home).ok())
        .flatten()
}

/// Collect UTF-8 environment entries from raw OS environment pairs without
/// panicking on unrelated non-UTF-8 Unix entries (#1571).
fn utf8_env_from(vars: impl IntoIterator<Item = (OsString, OsString)>) -> BTreeMap<String, String> {
    vars.into_iter()
        .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

fn raw_env_var<'a>(vars: &'a [(OsString, OsString)], name: &str) -> Option<&'a OsStr> {
    vars.iter()
        .find_map(|(k, v)| (k.as_os_str() == OsStr::new(name)).then_some(v.as_os_str()))
}

/// Build the unboxed seat environment from raw OS pairs, returning both the
/// UTF-8 map for `Unboxed::env` and a lossless `OsString` table whenever any
/// path-valued entry (`HOME`, `TMPDIR`/`TMP`/`TEMP`, `PATH`, `VOLTA_HOME`, or
/// a declared toolchain home) contains non-UTF-8 Unix bytes (#1571).
fn build_unboxed_env(
    vars: &[(OsString, OsString)],
    spec: &HandsSpec,
    identity: &[(String, String)],
    private_home: &Path,
    private_tmp: &Path,
    budget: &brokkr_hands::hands::cpu::CpuBudget,
) -> (
    BTreeMap<String, String>,
    Option<BTreeMap<OsString, OsString>>,
) {
    let engine_env = utf8_env_from(vars.iter().cloned());
    let engine_home = raw_env_var(vars, "HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let mut env = brokkr_hands::hands::unboxed_environment(
        &engine_env,
        &engine_home,
        spec,
        identity,
        private_home,
        private_tmp,
    );
    budget.apply_to_env_map(&mut env);
    let mut os_overrides: Vec<(&'static str, OsString)> = vec![
        ("HOME", private_home.as_os_str().to_os_string()),
        ("TMPDIR", private_tmp.as_os_str().to_os_string()),
        ("TMP", private_tmp.as_os_str().to_os_string()),
        ("TEMP", private_tmp.as_os_str().to_os_string()),
    ];
    if let Some(path) = raw_env_var(vars, "PATH") {
        os_overrides.push(("PATH", path.to_os_string()));
    }
    if let Some((key, val)) = brokkr_hands::hands::environment::volta_home(
        raw_env_var(vars, "VOLTA_HOME"),
        raw_env_var(vars, "PATH"),
        &engine_home,
    ) {
        os_overrides.push((key, val.into_os_string()));
    }
    for (key, dir) in [
        ("CARGO_HOME", ".cargo"),
        ("RUSTUP_HOME", ".rustup"),
        ("NPM_CONFIG_CACHE", ".npm"),
    ] {
        if env.contains_key(key) {
            os_overrides.push((key, engine_home.join(dir).into_os_string()));
        }
    }
    let needs_os = os_overrides.iter().any(|(_, val)| val.to_str().is_none());
    let env_os = needs_os.then(|| {
        let mut table: BTreeMap<OsString, OsString> = env
            .iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v)))
            .collect();
        for (k, v) in os_overrides {
            table.insert(OsString::from(k), v);
        }
        table
    });
    (env, env_os)
}

/// Probe whether Linux `unshare` network narrowing succeeds using raw OS `PATH`
/// entries so a non-UTF-8 component beside `/usr/bin` never drops `PATH` or
/// silently disables network narrowing (#1571).
#[cfg(target_os = "linux")]
pub(super) fn probe_network_prefix_os(
    env: &BTreeMap<OsString, OsString>,
    uid: u32,
    gid: u32,
) -> bool {
    let Some(unshare) = env
        .get(OsStr::new("PATH"))
        .and_then(|path| find_executable_in_path(path, "unshare"))
    else {
        return false;
    };
    let mut argv = brokkr_hands::hands::network_prefix(uid, gid);
    argv.push("true".to_string());
    let mut command = std::process::Command::new(unshare);
    brokkr_protocol::process::spawned::succeeds(command.args(&argv[1..]).env_clear().envs(env))
}

#[cfg(target_os = "linux")]
fn find_executable_in_path(path: &OsStr, binary: &str) -> Option<PathBuf> {
    std::env::split_paths(path)
        .map(|dir| dir.join(binary))
        .find(|candidate| candidate.is_file())
}

/// Record the rooted attempt before opening or making its scratch tree.
fn recorded_anchor(engine: &mut Engine, ids: AttemptIds<'_>) -> Result<Anchor, Unready> {
    let keyed = engine.keyed().ok_or_else(|| Unready::Homeless {
        attempt: ids.attempt.to_string(),
    })?;
    let root = keyed.path().join(SEAT_SCRATCH);
    engine
        .store
        .record_seat_tree(&engine.run_id, ids.effect, ids.attempt, &root)
        .map_err(|cause| Unready::Unrecorded {
            attempt: ids.attempt.to_string(),
            cause,
        })?;
    // The protected walk holds the root even when the worktree's anchor
    // moves. Every scratch component below it is reached from its handle.
    anchored(ids.attempt, &keyed)
}

/// A kept OpenCode store belongs to the attempt tree that first wrote it.
/// Record the tree before the driver can make it, so sweep uses the same
/// row and eligibility rules as for other seat scratch.
pub(super) fn attach_opencode_attempt(
    engine: &mut Engine,
    ids: AttemptIds<'_>,
    input: &mut serde_json::Value,
) -> Result<(), Unready> {
    let Some(scratch) = input.get_mut("durable_scratch_dir") else {
        return Ok(());
    };
    recorded_anchor(engine, ids)?;
    // seat_input already checked the spelling, and the minted id is ASCII.
    let root = scratch
        .as_str()
        .expect("seat input spells the scratch root");
    *scratch = serde_json::json!(Path::new(root).join(ids.attempt));
    Ok(())
}

/// Detect the CPU budget for `attempt` from `spec.max_cpus` through the
/// injected detector, mapping any budget error to [`Unready::CpuBudget`].
fn detect_seat_budget(
    attempt: &str,
    spec: &HandsSpec,
    detect_budget: impl FnOnce(Option<usize>) -> BudgetResult,
) -> Result<brokkr_hands::hands::cpu::CpuBudget, Unready> {
    detect_budget(spec.max_cpus).map_err(|cause| Unready::CpuBudget {
        attempt: attempt.to_string(),
        cause,
    })
}

/// The unboxed spawn's environment, its tree made only once its row is
/// recorded. A refused record, invalid CPU budget, or unmade tree is the
/// spawn's refusal, so no tree is made after a refused budget or append.
fn unboxed_with_os(
    engine: &mut Engine,
    ids: AttemptIds<'_>,
    spec: &HandsSpec,
    detect_budget: impl FnOnce(Option<usize>) -> BudgetResult,
) -> Result<(Unboxed, Option<BTreeMap<OsString, OsString>>), Unready> {
    let budget = detect_seat_budget(ids.attempt, spec, detect_budget)?;
    let anchor = recorded_anchor(engine, ids)?;
    let below = Path::new(SEAT_SCRATCH).join(ids.attempt);
    let (home, tmp) = (below.join("home"), below.join("tmp"));
    let home_fd = private_with(kept, ids.attempt, &anchor, &home)?;
    let tmp_fd = private_with(kept, ids.attempt, &anchor, &tmp)?;
    let (private_home, private_tmp) = (anchor.path().join(&home), anchor.path().join(&tmp));
    let raw_vars: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let identity = brokkr_hands::hands::git_facts(&engine.workdir()).identity;
    let (env, env_os) = build_unboxed_env(
        &raw_vars,
        spec,
        &identity,
        &private_home,
        &private_tmp,
        &budget,
    );
    let (uid, gid) = brokkr_hands::hands::ids();
    let passes = engine.network_narrowing(&env, env_os.as_ref(), uid, gid);
    #[cfg(test)]
    if let Some(step) = CHECKED.with_borrow_mut(Option::take) {
        step();
    }
    // The last point this module owns before the spawn: what follows is
    // `compose_at` (engine.rs) composing the site's spawn and the dispatch
    // (engine/dispatch.rs) starting the seat with this environment.
    unchanged(ids.attempt, &anchor, [(&home, home_fd), (&tmp, tmp_fd)])?;
    Ok((
        Unboxed {
            env,
            prefix: network_prefix_if(passes, uid, gid),
        },
        env_os,
    ))
}

/// Test wrapper calling [`unboxed_with_os`] with the host CPU budget detector.
#[cfg(test)]
pub(super) fn unboxed(
    engine: &mut Engine,
    ids: AttemptIds<'_>,
    spec: &HandsSpec,
) -> Result<Unboxed, Unready> {
    unboxed_with_os(
        engine,
        ids,
        spec,
        brokkr_hands::hands::cpu::CpuBudget::detect,
    )
    .map(|(unboxed, _)| unboxed)
}

/// An unboxed seat's preparation facts: an exact environment and seat tree for
/// an unboxed exec dispatch, an inherited CPU-cap environment overlay for a
/// non-exec model seat with `hands.max_cpus`, or the typed refusal that stops
/// the spawn.
pub(super) fn made(
    engine: &mut Engine,
    ids: AttemptIds<'_>,
    hands: Option<&HandsSpec>,
    command: &[String],
) -> Made {
    #[cfg(test)]
    if let Some(detect) = DETECT_BUDGET.with_borrow_mut(Option::take) {
        return made_with(engine, ids, hands, command, detect);
    }
    made_with(
        engine,
        ids,
        hands,
        command,
        brokkr_hands::hands::cpu::CpuBudget::detect,
    )
}

/// Closure seam for [`made`] accepting a CPU budget detector.
pub(super) fn made_with(
    engine: &mut Engine,
    ids: AttemptIds<'_>,
    hands: Option<&HandsSpec>,
    command: &[String],
    detect_budget: impl FnOnce(Option<usize>) -> BudgetResult,
) -> Made {
    match hands {
        Some(spec) if !engine.boundary.is_boxed() && is_exec_dispatch(command) => {
            match unboxed_with_os(engine, ids, spec, detect_budget) {
                Ok((unboxed, env_os)) => Made::Ready(unboxed, env_os),
                Err(refusal) => Made::Refused(refusal),
            }
        }
        Some(spec) if !engine.boundary.is_boxed() && spec.max_cpus.is_some() => {
            match detect_seat_budget(ids.attempt, spec, detect_budget) {
                Ok(budget) => Made::InheritedOverlay(budget.inherited_env_overlay()),
                Err(refusal) => Made::Refused(refusal),
            }
        }
        _ => Made::NotUnboxed,
    }
}

#[cfg(test)]
mod tests;
