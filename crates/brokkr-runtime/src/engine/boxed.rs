//! A site's command put in its box (decision 0043), moved out of
//! `engine.rs` by decision 0065 slice two, U8a (operator ruling of
//! 2026-10-09), beside the artifact root the engine makes before launch and
//! hands the box as a typed fact (CR2; operator ruling of 2026-10-17).

use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use brokkr_hands::broker::Refusal;
use brokkr_hands::hands::{
    sealed_store, store_place, HandsSpec, Sealed, UNHIDDEN_STORE, UNPROTECTED_EVIDENCE,
};
use brokkr_protocol::native_controls::{Segment, Transport};
use thiserror::Error;

use crate::argv::Executable;

/// The artifact root's name in the run-local directory (decision 0083):
/// retained responses are published at `artifacts/sha256/<hex>` there.
const ARTIFACTS: &str = "artifacts";

/// The artifact root of the run-local directory `run_local`, absolute so
/// the box and the final check read the path the engine made.
pub(crate) fn artifact_root(run_local: &Path) -> PathBuf {
    let root = run_local.join(ARTIFACTS);
    std::path::absolute(&root).unwrap_or(root)
}

/// Canonicalize `path`, or its deepest existing ancestor plus the remaining
/// uncreated tail, so symlinked roots (e.g. `/tmp` -> `/private/tmp`) compare
/// consistently against a canonical workdir even before `results/` is created.
fn canonicalize_with_tail(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    let mut base = path;
    let mut tail = Vec::new();
    while !base.exists() {
        let Some(name) = base.file_name() else {
            break;
        };
        tail.push(name.to_os_string());
        let Some(parent) = base.parent() else {
            break;
        };
        base = parent;
    }
    let mut resolved = std::fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
    for part in tail.into_iter().rev() {
        resolved.push(part);
    }
    resolved
}

impl super::Engine {
    /// The hands a single seat's box is built from, and every seat's reach
    /// is reserved by: its site's own, the external results directory
    /// read-write when the run's results lie outside the worktree (e.g.
    /// dispatched runs with external per-run state), and under `ship` the
    /// journal's directory read-only where the journal lies outside the
    /// worktree. Moved here from `engine.rs`, frozen at its baseline, by U8a2c.
    pub(super) fn runtime_hands(&self, seat_name: &str) -> Option<HandsSpec> {
        let mut spec = self.hands_for(seat_name)?;
        let workdir_raw = self.workdir();
        let workdir = std::fs::canonicalize(&workdir_raw).unwrap_or_else(|_| workdir_raw.clone());
        let result_paths = self.result_paths(&workdir_raw);
        let results = result_paths.dir();
        let results_canon = canonicalize_with_tail(results);
        if !results_canon.starts_with(&workdir) {
            let target = results.to_string_lossy().into_owned();
            if !spec
                .binds
                .iter()
                .any(|bind| bind.path == target && bind.mode == brokkr_hands::hands::BindMode::Rw)
            {
                spec.binds.push(brokkr_hands::hands::Bind {
                    path: target,
                    mode: brokkr_hands::hands::BindMode::Rw,
                    mask: Vec::new(),
                });
            }
        }
        let phase = seat_name
            .split_once(':')
            .map_or(seat_name, |(phase, _)| phase);
        if let Some(journal) = self.ship_journal_path(phase) {
            if !journal.starts_with(&workdir) {
                let parent = journal.parent().unwrap_or(&journal);
                spec.binds.push(brokkr_hands::hands::Bind {
                    path: parent.to_string_lossy().into_owned(),
                    mode: brokkr_hands::hands::BindMode::Ro,
                    mask: Vec::new(),
                });
            }
        }
        Some(spec)
    }

    /// Canonical local journal path for a `ship` office phase, if any.
    pub(super) fn ship_journal_path(&self, phase: &str) -> Option<PathBuf> {
        self.bundle
            .chain_state
            .index
            .is_office(phase, crate::phase_name::SHIP)
            .then(|| self.store.local_path())
            .flatten()
            .map(|path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()))
    }

    /// The secrets store as the operator configured it, the CLI override or
    /// `secrets.env` in the run-local directory, as spelled: the spelling
    /// a reach seals beside the place it leads to (U8h, ruling 17).
    pub(super) fn secrets_store_spelling(&self) -> PathBuf {
        self.secrets_file
            .clone()
            .unwrap_or_else(|| self.run_local().join(crate::places::SECRETS))
    }

    /// The secrets store recorded on this run's `run/started` event
    /// (decision 0012 addendum, #1461 M2): absent for legacy runs, pinned when
    /// a string, or malformed when present with a non-string JSON type.
    pub(crate) fn started_secrets_store(&self) -> StartedSecretsStore<'_> {
        started_secrets_store(&self.replay.events)
    }

    /// The secrets store as this run keeps it (U8h, ruling 18): launch always
    /// resolves the configured store once and pins it here via
    /// [`Self::pin_kept_store`] (#1461 H1/S1), so making the store, the path a
    /// seat's input names and the place a box's reach seals are one. Only an
    /// engine constructed directly without launch resolves its spelling lazily
    /// on first use, making the run-local directory first while any other
    /// missing folder refuses (run 6's L1).
    pub(super) fn kept_store(&self) -> &KeptStore {
        self.store_place.get_or_init(|| {
            drop(std::fs::create_dir_all(self.run_local()));
            KeptStore::resolved(self.secrets_store_spelling())
        })
    }

    /// Hand the engine the store's kept canonical `place` resolved once at
    /// launch (#1461 H1) alongside its absolute configured `spelling` (S1):
    /// every seat input, driver argument and box reach binds only `place`,
    /// while `spelling` is kept solely for ruling 17's `led` checks in the
    /// engine and the box.
    pub(crate) fn pin_kept_store(
        &mut self,
        spelling: PathBuf,
        place: PathBuf,
        create_run_local: bool,
    ) {
        if create_run_local {
            drop(std::fs::create_dir_all(self.run_local()));
        }
        let kept = KeptStore::pinned(spelling, place);
        self.secrets_file = Some(kept.spelling.clone());
        self.store_place = std::sync::OnceLock::from(kept);
    }

    /// The operator-side store path threaded to drivers and sealed in a
    /// box's reach: the place this run keeps ([`Self::kept_store`]). Where
    /// the spelling could not be resolved, the spelling stands in a seat's
    /// input, and every spawn handed that input refuses as [`Self::prepared`]
    /// finds the kept place unresolved, before any driver or box reads it.
    pub(super) fn secrets_store_path(&self) -> PathBuf {
        let kept = self.kept_store();
        (kept.place.clone()).unwrap_or_else(|_| kept.spelling.clone())
    }

    /// The kept place, where the configured spelling still leads to it now
    /// (ruling 18): refused where it was never resolved, where the spelling
    /// no longer resolves, or where it leads elsewhere.
    fn led<'k>(&self, kept: &'k KeptStore) -> Result<&'k Path, Unprepared> {
        let unresolved =
            |spelling: &Path, kind| Unprepared::Unresolved(spelling.to_path_buf(), kind);
        let place = (kept.place.as_ref()).map_err(|kind| unresolved(&kept.spelling, *kind))?;
        let spelling = &kept.spelling;
        match store_place(spelling) {
            Ok(now) if now == *place => Ok(place),
            Ok(_) => Err(Unprepared::Strayed(spelling.clone(), place.clone())),
            Err(error) => Err(unresolved(spelling, error.kind())),
        }
    }

    /// U8a, U8h: what a box of `hands` is handed made before its launch,
    /// the run's artifact root `artifacts` ([`make_root`]) and then the
    /// namespace's secrets-store mask source at the place this run keeps,
    /// where its configured spelling still leads ([`Self::led`]; [`make_store`]).
    /// Container needs no source file (0162 ruling 3) and checks the store's
    /// reach in its place. A refusal here prevents the spawn. Where admission sealed no
    /// reach for these hands, or one that names no store, the spawn refuses
    /// before anything is made (U8m), and where it sealed the store at
    /// another place, before anything is made there (ruling 17). Doctor's
    /// and the probe's own seals, which name no store, are not boxed writers
    /// and never pass through here. An unboxed spawn, `hands` none, makes
    /// nothing, and because launch always pins `store_place`, [`Self::led`]
    /// always judges unboxed spawns of launched runs too, refusing as a box
    /// would if the spelling no longer leads to the kept place (ruling 17/18).
    /// Only an engine constructed directly without launch that never resolved
    /// its store has no kept place to judge.
    pub(super) fn prepared(
        &self,
        artifacts: &Path,
        hands: Option<&HandsSpec>,
        command: &[String],
    ) -> Option<Unprepared> {
        let made = || -> Result<(), Unprepared> {
            let Some(spec) = hands else {
                return self
                    .store_place
                    .get()
                    .map_or(Ok(()), |kept| self.prepare_unboxed(kept, command));
            };
            let (reach, place) = self
                .reach
                .sealed(spec)
                .and_then(|reach| sealed_store(reach).map(|place| (reach, place)))
                .ok_or(Unprepared::Storeless)?;
            make_root(artifacts)?;
            let kept = self.kept_store();
            let store = self.led(kept)?;
            if place != store {
                return Err(Unprepared::Strayed(
                    kept.spelling.clone(),
                    place.to_path_buf(),
                ));
            }
            if self.boundary == brokkr_core::realms::Boundary::Container {
                brokkr_hands::hands::validate_container_hands(
                    spec,
                    reach,
                    self.container.hands_policy(),
                )?;
            } else {
                make_store(store)?;
            }
            Ok(())
        };
        made().err()
    }

    fn prepare_unboxed(&self, kept: &KeptStore, command: &[String]) -> Result<(), Unprepared> {
        let store = self.led(kept)?;
        if self.hands_boundary() == brokkr_hands::hands::HandsBoundary::Container
            && super::input::dispatches_codex(command)
        {
            brokkr_hands::hands::validate_container_store(
                store,
                self.container.profile.allow_shared_store_reach(),
            )?;
        }
        Ok(())
    }
}

/// Closed set of non-string JSON value kinds found in a malformed
/// `secrets_store` pin (#1461 M2, L7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonKind {
    Null,
    Bool,
    Number,
    Array,
    Object,
}

impl JsonKind {
    /// Decode a `secrets_store` JSON value as its string or its non-string kind.
    fn classify(value: &serde_json::Value) -> Result<&str, Self> {
        match value {
            serde_json::Value::String(store) => Ok(store.as_str()),
            serde_json::Value::Null => Err(Self::Null),
            serde_json::Value::Bool(_) => Err(Self::Bool),
            serde_json::Value::Number(_) => Err(Self::Number),
            serde_json::Value::Array(_) => Err(Self::Array),
            serde_json::Value::Object(_) => Err(Self::Object),
        }
    }
}

impl std::fmt::Display for JsonKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Null => "null",
            Self::Bool => "boolean",
            Self::Number => "number",
            Self::Array => "array",
            Self::Object => "object",
        })
    }
}

/// Decode the `secrets_store` pin from a run's `run/started` event
/// (decision 0012 addendum, #1461 M2): absent for legacy runs, pinned when a
/// string, or malformed when present with a non-string JSON type.
pub fn started_secrets_store(events: &[brokkr_core::EventEnvelope]) -> StartedSecretsStore<'_> {
    const FIELD: &str = "secrets_store";
    let Some(event) = events
        .first()
        .filter(|event| event.event_type == brokkr_core::EventType::RunStarted)
    else {
        return StartedSecretsStore::Absent;
    };
    let Some(value) = event.payload.get(FIELD) else {
        return StartedSecretsStore::Absent;
    };
    match JsonKind::classify(value) {
        Ok(store) => StartedSecretsStore::Pinned(store),
        Err(found) => StartedSecretsStore::Malformed {
            field: FIELD,
            found,
        },
    }
}

/// The `secrets_store` pin decoded from a run's `run/started` event (#1461 M2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartedSecretsStore<'a> {
    /// No `secrets_store` field was written (run started before #1461).
    Absent,
    /// Valid string pin.
    Pinned(&'a str),
    /// Field is present but its JSON value is not a string.
    Malformed {
        field: &'static str,
        found: JsonKind,
    },
}

/// The secrets store one run keeps (U8h, ruling 18): the spelling it was
/// configured at, absolute, and the canonical place that spelling resolved
/// to ([`store_place`]), or why it could not be resolved, which refuses
/// every spawn that would use it, never a place standing in for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct KeptStore {
    pub(super) spelling: PathBuf,
    pub(super) place: Result<PathBuf, std::io::ErrorKind>,
}

impl KeptStore {
    /// Make the configured spelling absolute in one home (decision 0071 ruling 5).
    fn absolute_spelling(spelling: PathBuf) -> PathBuf {
        std::path::absolute(&spelling).unwrap_or(spelling)
    }

    /// The store configured at `spelling`, resolved now.
    fn resolved(spelling: PathBuf) -> KeptStore {
        let spelling = Self::absolute_spelling(spelling);
        let place = store_place(&spelling).map_err(|error| error.kind());
        KeptStore { spelling, place }
    }

    /// A store resolved once at launch to its canonical kept `place` (#1461
    /// H1), keeping the absolute configured `spelling` only for ruling 17's
    /// engine and box checks (S1).
    pub(crate) fn pinned(spelling: PathBuf, place: PathBuf) -> KeptStore {
        KeptStore {
            spelling: Self::absolute_spelling(spelling),
            place: Ok(place),
        }
    }

    /// The store as a box's reach seals it, `(place, spelling)`. Unresolved,
    /// the spelling is sealed as both; no box is built from that reach, for
    /// every boxed spawn refuses first ([`super::Engine::prepared`]), and a
    /// box handed it refuses it unless the spelling now resolves to itself.
    pub(super) fn sealed(&self) -> (&Path, &Path) {
        let place = (self.place.as_ref()).map_or(self.spelling.as_path(), PathBuf::as_path);
        (place, &self.spelling)
    }
}

/// Why a box is not launched: what it is handed cannot be made.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(super) enum Unprepared {
    #[error(transparent)]
    Root(#[from] Unrooted),
    #[error(transparent)]
    Store(#[from] Unstored),
    /// The configured store no longer leads to the place admission sealed
    /// in the box's reach (ruling 17): the configured spelling, the place.
    #[error(
        "dispatch refused: {UNHIDDEN_STORE}: the configured store '{}' no longer leads to '{}', \
         where the box's reach sealed it", .0.display(), .1.display()
    )]
    Strayed(PathBuf, PathBuf),
    /// The configured store's way cannot be walked to a canonical place
    /// (ruling 18): the configured spelling, and why.
    #[error(
        "dispatch refused: {UNHIDDEN_STORE}: the configured store '{}' cannot be resolved to its \
         place: {}", .0.display(), .1
    )]
    Unresolved(PathBuf, std::io::ErrorKind),
    /// A boxed writer whose hands were sealed no reach at admission, or a
    /// reach that names no store (U8m): its box would hide none, so none is
    /// built from it.
    #[error(
        "dispatch refused: {UNHIDDEN_STORE}: the box's reach sealed no store for these hands at \
         admission, so no box of them is built (U8m)"
    )]
    Storeless,
    /// `boundary: container` refused the seat's hands spec or exposed secrets
    /// store reach (decision 0142 rulings 2 and 3).
    #[error("dispatch refused: {0}")]
    Container(#[from] brokkr_hands::hands::ContainerHandsError),
}

/// Why the engine cannot hand a box its artifact root, in the operator's
/// words its spawn refuses with: CR2's cause, never a box without it.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Unrooted {
    #[error(
        "dispatch refused: {UNPROTECTED_EVIDENCE}: the artifact root '{}' cannot be made or \
         observed: {}", .0.display(), .1
    )]
    Unmade(PathBuf, std::io::ErrorKind),
    #[error(
        "dispatch refused: {UNPROTECTED_EVIDENCE}: the artifact root '{}' is not a directory \
         of its own", .0.display()
    )]
    Foreign(PathBuf),
}

/// Make the artifact root `root` where it is missing, owner-only with each
/// directory above it this makes, and observe it: a link or another kind
/// of file there refuses, and an existing directory is kept as it is.
pub(crate) fn make_root(root: &Path) -> Result<(), Unrooted> {
    let unmade = |error: std::io::Error| Unrooted::Unmade(root.to_path_buf(), error.kind());
    let made = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root);
    made.map_err(unmade)?;
    let found = std::fs::symlink_metadata(root).map_err(unmade)?;
    if !found.file_type().is_dir() {
        return Err(Unrooted::Foreign(root.to_path_buf()));
    }
    Ok(())
}

/// Why the engine cannot hand a box its secrets store to hide (U8h): the
/// cause every box's own refusal carries, never a box without it.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("dispatch refused: {UNHIDDEN_STORE}: the store '{}' cannot be made: {}", .0.display(), .1)]
pub(super) struct Unstored(pub(super) PathBuf, pub(super) std::io::ErrorKind);

/// Make the secrets store at its kept place `store` where it is missing,
/// one empty file only its owner may read or write (operator ruling 2 of
/// 2026-10-23), in the folder that holds it: a folder that is missing is
/// never made, and refuses (ruling 18). An existing store is kept as it is,
/// for the box judges it. Nothing it holds is read.
pub(super) fn make_store(store: &Path) -> Result<(), Unstored> {
    let unmade = |error: std::io::Error| Unstored(store.to_path_buf(), error.kind());
    let mut new = std::fs::OpenOptions::new();
    let created = new.write(true).create_new(true).mode(0o600).open(store);
    match created {
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        created => created.map(drop).map_err(unmade),
    }
}

/// The tail every [`Unnamed`] refusal ends with: why a path a box is
/// handed must be named exactly.
const LOSSY: &str = "is not UTF-8, so no argument names it exactly and a lossy path would \
                     name another (rebuild unit 13-fix-c, R2; rebuild unit 14a2; U8a, H1)";

/// A path a box would be handed that no argument names exactly, refused
/// before any argv is built, exec and model alike (U8a, H1): a lossy
/// spelling names another directory, which the box would bind or protect
/// in its place. The artifact root's refusal carries CR2's cause.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum Unnamed {
    #[error("dispatch refused: the engine's executable '{}' {LOSSY}", .0.display())]
    Executable(PathBuf),
    #[error("dispatch refused: the site's workdir '{}' {LOSSY}", .0.display())]
    Workdir(PathBuf),
    #[error(
        "dispatch refused: {UNPROTECTED_EVIDENCE}: the artifact root '{}' {LOSSY}",
        .0.display()
    )]
    Artifacts(PathBuf),
    #[error("dispatch refused: the bundle root '{}' {LOSSY}", .0.display())]
    Bundle(PathBuf),
    /// No reach was sealed for the box's hands at admission, or one that no
    /// argument names exactly: MB3's identity cause, never a box built from
    /// a reach derived again (U8a2c).
    #[error(
        "dispatch refused: {}: the box's reach was not sealed at admission, or is not UTF-8, so \
         no box of these hands is built from it (U8a2c)",
        Refusal::Identity
    )]
    Unsealed,
    /// `Transport::expand` names no other refusal for the box's hands
    /// alone; kept so one it adds later refuses rather than spawns.
    #[error("dispatch refused: the box's hands cannot be expanded into the seat's command")]
    Unexpanded,
}

/// `path` as the UTF-8 it must be, or `unnamed`'s refusal of it.
fn named(path: &Path, unnamed: fn(PathBuf) -> Unnamed) -> Result<&str, Unnamed> {
    path.to_str().ok_or_else(|| unnamed(path.to_path_buf()))
}

/// Decision 0043: put a site's hands in the box. A model seat's argv has
/// the adapter's fragment already; its two tokens are expanded here,
/// where the workdir and `engine`, this binary's path, are known — the MCP
/// server a harness spawns is `brokkr hands serve` on that executable. An
/// `exec` dispatch is boxed whole instead: `brokkr hands exec` builds the
/// namespace at run time and passes the driver's stdio straight through.
/// Either is handed `artifacts`, the run's artifact root (U8a), and
/// `sealed`, the reach admission sealed for these hands, which every box
/// of them is built from (U8a2c); a box with none refuses. A site without
/// hands gets its command back untouched.
///
/// Rebuild unit 14a2: a model seat's tokens are expanded by
/// [`Transport::expand`], the one TOML-safe encoder the final check
/// expects them from, so the spawn and the check cannot disagree on an
/// escape. Before either argv is built, the executable, the workdir, the
/// artifact root, the sealed reach and an exec dispatch's bundle root must
/// each be UTF-8, or the spawn refuses by the path that is not
/// ([`Unnamed`]).
pub(crate) fn hands_command(
    command: Vec<String>,
    hands: Option<&HandsSpec>,
    workdir: &Path,
    (engine, artifacts, sealed): (&Executable, &Path, Option<&Sealed>),
    roots: &[PathBuf],
) -> Result<Vec<String>, Unnamed> {
    let Some(spec) = hands else {
        return Ok(command);
    };
    let brokkr = engine.or_empty();
    let exe = named(brokkr, Unnamed::Executable)?;
    let work = named(workdir, Unnamed::Workdir)?;
    let evidence = named(artifacts, Unnamed::Artifacts)?;
    let sealed = sealed.ok_or(Unnamed::Unsealed)?;
    let reach = serde_json::to_string(sealed).or(Err(Unnamed::Unsealed))?;
    if super::is_exec_dispatch(&command) {
        let bundle_root = roots
            .iter()
            .find(|root| {
                command
                    .iter()
                    .any(|part| Path::new(part).strip_prefix(root).is_ok())
            })
            .or_else(|| roots.first());
        let bundle = bundle_root.map(|bundle| named(bundle, Unnamed::Bundle));
        let bundle = bundle.transpose()?;
        let command = command
            .into_iter()
            .map(|part| {
                bundle_root
                    .and_then(|root| Path::new(&part).strip_prefix(root).ok())
                    .map(|relative| {
                        brokkr_hands::hands::namespace_join(
                            brokkr_hands::hands::SANDBOX_BUNDLE,
                            relative,
                        )
                    })
                    .unwrap_or(part)
            })
            .collect::<Vec<_>>();
        let spec = spec.to_value().to_string();
        let mut boxed = hands_exec_prefix(exe, work, evidence, &reach, &spec);
        boxed.extend(
            bundle
                .into_iter()
                .flat_map(|bundle| ["--bundle-root", bundle])
                .map(String::from),
        );
        boxed.push("--".to_string());
        boxed.extend(command);
        return Ok(boxed);
    }
    Transport {
        brokkr,
        workdir,
        artifacts,
        sealed,
        spec,
    }
    .expand(&command)
    .ok_or(Unnamed::Unexpanded)
}

/// Parameter object for [`compose_site_with`] (decision 0071 ruling 10).
pub(super) struct ComposeSiteInput<'a> {
    pub(super) facts: Option<&'a crate::bundle::SiteFacts>,
    pub(super) boundary: super::BuiltBoundary,
    pub(super) class: crate::bundle::SeatClass,
    pub(super) command: Vec<String>,
    pub(super) hands: Option<&'a HandsSpec>,
    pub(super) candidate: Option<&'a crate::agents::Candidate>,
    pub(super) workdir: &'a Path,
    pub(super) boxed: (&'a Executable, &'a Path, Option<&'a Sealed>),
    pub(super) roots: &'a [PathBuf],
    pub(super) result_path: &'a str,
    pub(super) unboxed: Option<&'a super::Unboxed>,
    pub(super) container: &'a crate::container::ContainerState,
}

/// [`super::compose_site_at`] carrying the engine's container state (#1570).
pub(super) fn compose_site_with(input: ComposeSiteInput<'_>) -> super::SiteSpawn {
    let ComposeSiteInput {
        facts,
        boundary,
        class,
        command,
        hands,
        candidate,
        workdir,
        boxed: (engine, artifacts, sealed),
        roots,
        result_path,
        unboxed,
        container,
    } = input;
    let lowered = facts.and_then(|facts| facts.inline_local.as_ref());
    let sandboxed = facts.and_then(|facts| facts.inline_sandbox.as_ref());
    let handed = facts.and_then(|facts| facts.inline_hands.as_ref());
    let fill = |token: &String| token.replace("{result_path}", result_path);
    let filled = sandboxed.map(|sandboxed| Segment {
        origin: sandboxed.segment.origin,
        argv: sandboxed.segment.argv.iter().map(fill).collect(),
    });
    // Every arm carries these segments through its own composition, so the
    // spawn says who supplied each token it will launch (design D5.7). A
    // command that is not the selected candidate's composition keeps its
    // argv, all of it authored, and is refused at the door.
    let recorded = [lowered.is_some(), filled.is_some(), handed.is_some()];
    let (segments, refusal) = match super::supplied(&command, candidate) {
        Ok(_) if candidate.is_none() && recorded.contains(&true) => (
            std::iter::once(Segment::new(
                brokkr_protocol::native_controls::Origin::Authored,
                &command,
            ))
            .chain(facts.and_then(|facts| facts.inline_template.clone()))
            .chain(lowered.map(|lowered| lowered.segment.clone()))
            .chain(filled)
            .chain(handed.cloned())
            .collect(),
            None,
        ),
        Ok(segments) => (segments, None),
        Err(reason) => (
            vec![Segment::new(
                brokkr_protocol::native_controls::Origin::Authored,
                &command,
            )],
            Some(reason.to_string()),
        ),
    };
    let site = super::Composing {
        boundary,
        class,
        hands,
        candidate,
        workdir,
        boxed: (engine, artifacts, sealed),
        roots,
        result_path,
        unboxed,
        container,
    };
    let mut spawn = super::compose_segments(&site, segments);
    spawn.refusal = spawn.refusal.or(refusal);
    spawn.class = Some(class);
    spawn
}

/// Build the shared `brokkr hands exec` argument prefix for both `namespace`
/// and `container` boundaries (decision 0071 ruling 5).
fn hands_exec_prefix(
    exe: &str,
    work: &str,
    evidence: &str,
    reach: &str,
    spec: &str,
) -> Vec<String> {
    [
        exe,
        "hands",
        "exec",
        "--workdir",
        work,
        "--artifacts",
        evidence,
        "--reach",
        reach,
        "--spec",
        spec,
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

/// [`hands_command`] under a specific built boundary and container profile
/// (#1570): `Container` derives its [`ServeOptions`] through the one shared
/// helper (decision 0071 ruling 5) and leaves `bundle_root` paths as host
/// container paths instead of rewriting them to `/runtime/bundle`.
fn hands_command_under(
    command: Vec<String>,
    spec: &HandsSpec,
    site: &super::Composing<'_>,
) -> Result<Vec<String>, Unnamed> {
    if site.boundary == super::BuiltBoundary::Namespace {
        return hands_command(command, Some(spec), site.workdir, site.boxed, site.roots);
    }
    let (engine, artifacts, sealed) = site.boxed;
    let brokkr = engine.or_empty();
    let exe = named(brokkr, Unnamed::Executable)?;
    let work = named(site.workdir, Unnamed::Workdir)?;
    let evidence = named(artifacts, Unnamed::Artifacts)?;
    let sealed = sealed.ok_or(Unnamed::Unsealed)?;
    let reach = serde_json::to_string(sealed).or(Err(Unnamed::Unsealed))?;
    let sealed_ct = site
        .container
        .sealed_container(brokkr_core::realms::Boundary::Container, site.workdir);
    let options = crate::container::ContainerState::serve_options(
        brokkr_core::realms::Boundary::Container,
        sealed_ct.as_ref(),
    );
    if super::is_exec_dispatch(&command) {
        let spec_json = spec.to_value().to_string();
        let mut boxed = hands_exec_prefix(exe, work, evidence, &reach, &spec_json);
        boxed.extend(options.cli_args());
        boxed.push("--".to_string());
        boxed.extend(command);
        return Ok(boxed);
    }
    Transport {
        brokkr,
        workdir: site.workdir,
        artifacts,
        sealed,
        spec,
    }
    .expand_beside_with(&command, &[], options)
    .ok_or(Unnamed::Unexpanded)
}

/// A site's spawn under `namespace` or `container`, moved here from
/// `compose_segments`, at its line baseline, by #832: `command` put in the
/// box by [`hands_command_under`], each of `segments` mapped onto its own
/// tokens, or left unmapped and refused by the path that is not named. An
/// exec dispatch is re-walked at spawn as an unboxed one is (decision 0048;
/// operator ruling "accept all", 2026-10-22): the walk compares the host's
/// files with the compiled map, so the directory is read from the host
/// argv, before the box maps it.
pub(super) fn boxed_spawn(
    site: &super::Composing<'_>,
    spec: &HandsSpec,
    command: Vec<String>,
    segments: Vec<Segment>,
) -> super::SiteSpawn {
    let roots = site.roots;
    let before = crate::argv::DispatchKind::of(&command);
    let exec = super::is_exec_dispatch(&command);
    let rewalk = super::script_directory(&command, roots);
    let (parts, refusal) = match hands_command_under(command, spec, site) {
        Ok(mapped) if !exec => {
            match crate::argv::check_dispatch_kind(before, crate::argv::DispatchKind::of(&mapped)) {
                Ok(()) => (super::behind(mapped, &segments), None),
                Err(mismatch) => (
                    segments,
                    Some(format!(
                        "dispatch refused: hands transport expansion changed the command's \
                     driver reading from {} to {}",
                        mismatch.expected, mismatch.actual
                    )),
                ),
            }
        }
        Ok(mapped) => (super::behind(mapped, &segments), None),
        Err(reason) => (segments, Some(reason.to_string())),
    };
    super::SiteSpawn {
        rewalk,
        refusal,
        ..super::SiteSpawn::of(parts)
    }
}

/// Why a candidate composition's dispatch check refuses spawn (#1481).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(super) enum ComposedDispatchError {
    #[error(
        "dispatch refused: composed candidate carries no driver template segment \
         to verify its dispatch kind"
    )]
    Empty,
    #[error(
        "dispatch refused: composed command reads as {composed} while \
         adapter driver template reads as {declared}"
    )]
    Drift {
        declared: crate::argv::DispatchKind,
        composed: crate::argv::DispatchKind,
    },
}

/// Refuse a candidate composition that carries no opening driver template
/// segment or whose flattened command reads as a different driver dispatch
/// than that opening segment (#1481).
pub(super) fn admit_composed_dispatch(
    segments: &[Segment],
    command: &[String],
) -> Result<Vec<Segment>, ComposedDispatchError> {
    let Some(driver) = segments.first() else {
        return Err(ComposedDispatchError::Empty);
    };
    crate::argv::check_argv_dispatch(&driver.argv, command).map_err(|mismatch| {
        ComposedDispatchError::Drift {
            declared: mismatch.expected,
            composed: mismatch.actual,
        }
    })?;
    Ok(segments.to_vec())
}
