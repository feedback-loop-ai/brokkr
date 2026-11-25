//! The sweep (decision 0104 rulings 7 to 9, as R3 to R6 and the operator's
//! succeeded-only and gone-close rulings amend them): one pass removes each
//! run-local seat scratch tree whose attempt ended `effect/succeeded`,
//! closes with no walk each row whose tree is gone once its attempt has a
//! terminal event and its run has ended, runs the hands reaper, and records
//! every complete removal and close in `tree_sweeps`. A tree is kept, and
//! reported by name, whenever its attempt ended failed or indeterminate,
//! was closed under an accepted stop, has no terminal event, or the journal
//! cannot prove the driver ended it. A dry run reads the same verdicts and
//! counts what a pass would free, writing nothing. Nothing here prints: a
//! [`Swept`] names every tree it removed, kept or could not remove, and the
//! CLI paints it.

use std::path::{Path, PathBuf};

use brokkr_protocol::hands::{self, Keyed};
use brokkr_protocol::tree::{self, TreeError};
use brokkr_store::{SeatTree, Store, StoreError, Swept as Closed, TreeSweepRecord};
use thiserror::Error;

use crate::dispatch::Dispatcher;

mod eligibility;

use eligibility::Verdict;

/// The component every run-local scratch root ends in, as the engine
/// spells it.
const SCRATCH: &str = "scratch";

/// The words a queue that does not record sweeps is refused with.
const UNRECORDED: &str = "the journal's queue is not one this binary writes tree sweeps in";

/// Why a tree was kept, in the closed vocabulary the report prints. The
/// words never claim more than the journal shows: no reason says a process
/// may still hold the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum KeptReason {
    /// The attempt's terminal event is `effect/indeterminate`.
    Indeterminate,
    /// The attempt's terminal event is `effect/failed`.
    Failed,
    /// The terminal event is caused by the `operator/accepted` of a stop
    /// command: `close_riding_attempt` writes one, and so does a resumed
    /// engine's `ended_restarted` terminal while that acceptance is the
    /// tip.
    Concluded,
    EffectOpen,
    NoEventNamesAttempt,
    NoTerminalEvent,
    RunCannotBeRead,
    RunDoesNotFold,
    TmpdirRelative,
    TmpdirNotUtf8,
    /// The row's path is not the engine's shape (R5).
    Shape(ShapeReason),
    /// A reason the pass's own reading gives, grouped so neither `Display`
    /// reaches ruling 4's ceiling.
    Held(HeldReason),
    /// The hands reaper kept the tree with this cause.
    Hands(hands::ReapCause),
    /// The tree stands at an old layout position in a worktree, which the
    /// engine never counts or removes (#1091 ar15, H1).
    Legacy(LegacyReason),
}

/// What the sweep saw at an old layout position (#1091 ar15, H1), its own
/// closed set: a seat_trees row naming a root there, a tree standing
/// there, a link on its chain, or a component it could not observe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacyReason {
    Row,
    Standing,
    Linked,
    Unread(rustix::io::Errno),
}

impl LegacyReason {
    /// The kept line of one tree the listing found.
    fn kept(found: hands::Legacy) -> Kept {
        let (path, reason) = match found {
            hands::Legacy::Standing(path) => (path, LegacyReason::Standing),
            hands::Legacy::Linked(path) => (path, LegacyReason::Linked),
            hands::Legacy::Unread(path, errno) => (path, LegacyReason::Unread(errno)),
        };
        Kept {
            path,
            reason: KeptReason::Legacy(reason),
        }
    }
}

impl std::fmt::Display for LegacyReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let words = match self {
            LegacyReason::Row => {
                "its root is at an old layout position in the worktree, which the engine never \
                 counts or removes: remove it by hand"
            }
            LegacyReason::Standing => {
                "a tree at an old layout position in the worktree, which the engine never counts \
                 or removes: remove it by hand"
            }
            LegacyReason::Linked => {
                "a link on the chain of an old layout position, so nothing through it is read"
            }
            LegacyReason::Unread(errno) => {
                let cause = std::io::Error::from_raw_os_error(errno.raw_os_error());
                return write!(
                    f,
                    "an old layout position that could not be observed: {cause}"
                );
            }
        };
        f.write_str(words)
    }
}

/// The reasons the pass's own reading holds a row for, its own closed set:
/// a late event, a run that has not ended, a tree that went before the
/// walk, or a record refusal that stopped the pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeldReason {
    RunNotEnded,
    LateEvent,
    Vanished,
    NotReached,
}

/// The path-shape reasons, their own closed set: `KeptReason::fmt` groups
/// them so neither reading reaches ruling 4's ceiling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShapeReason {
    AnotherRoot,
    RootNotAbsolute,
    AttemptNotEngineUuid,
    RootNotCanonical,
    RootGone,
    RootUnreadable,
    TreeIsLink,
    TreeNotDirectory,
    TreeUnreadable,
    ForeignFilesystem,
}

impl std::fmt::Display for KeptReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let words = match self {
            KeptReason::Indeterminate => "its attempt ended indeterminate",
            KeptReason::Failed => "its attempt ended failed",
            KeptReason::Concluded => "its attempt was closed under an accepted stop",
            KeptReason::EffectOpen => "its effect is still open",
            KeptReason::NoEventNamesAttempt => "no event names its attempt",
            KeptReason::NoTerminalEvent => "no terminal event names its attempt",
            KeptReason::RunCannotBeRead => "its run cannot be read",
            KeptReason::RunDoesNotFold => "its run does not fold",
            KeptReason::TmpdirRelative => "its TMPDIR is not an absolute path",
            KeptReason::TmpdirNotUtf8 => "its TMPDIR is not UTF-8",
            KeptReason::Shape(reason) => return reason.fmt(f),
            KeptReason::Held(reason) => return reason.fmt(f),
            KeptReason::Legacy(reason) => return reason.fmt(f),
            KeptReason::Hands(reason) => return reason.fmt(f),
        };
        f.write_str(words)
    }
}

impl std::fmt::Display for HeldReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let words = match self {
            HeldReason::RunNotEnded => "its run has not ended",
            HeldReason::LateEvent => "a late event names its attempt",
            HeldReason::Vanished => "its tree went before the walk",
            HeldReason::NotReached => "not reached: a record was refused",
        };
        f.write_str(words)
    }
}

impl std::fmt::Display for ShapeReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let words = match self {
            ShapeReason::AnotherRoot => "another row of its run names a different root",
            ShapeReason::RootNotAbsolute => "its root is not an absolute path ending in 'scratch'",
            ShapeReason::AttemptNotEngineUuid => "its attempt id is not the one the engine mints",
            ShapeReason::RootNotCanonical => "its root is not its own canonical path",
            ShapeReason::RootGone => "its root is gone",
            ShapeReason::RootUnreadable => "its root cannot be read",
            ShapeReason::TreeIsLink => "its tree is a link, not a directory",
            ShapeReason::TreeNotDirectory => "its tree is not a directory",
            ShapeReason::TreeUnreadable => "its tree cannot be read",
            ShapeReason::ForeignFilesystem => "its tree is on another filesystem than its root",
        };
        f.write_str(words)
    }
}

/// Why one tree a pass could not remove stayed: the walk refused it, or
/// the removal completed and its sweep row did not. The record refusal
/// sits beside the removal it belongs to, so a report never hides a tree
/// whose bytes were freed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FailedCause {
    Walk(String),
    Record(String),
}

impl std::fmt::Display for FailedCause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FailedCause::Walk(cause) | FailedCause::Record(cause) => f.write_str(cause),
        }
    }
}

impl FailedCause {
    /// The line's verb: a walk refusal removed nothing, a record refusal
    /// follows a removal that completed.
    fn verb(&self) -> &'static str {
        match self {
            FailedCause::Walk(_) => "could not remove",
            FailedCause::Record(_) => "could not record",
        }
    }
}

/// One tree a pass removed, or a dry run would remove. `bytes` is `None`
/// when the tree was gone before the pass; `lower_bound` says a dry run
/// could not read every directory, so `bytes` is the least it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Removed {
    pub(crate) path: PathBuf,
    pub(crate) bytes: Option<u64>,
    pub(crate) lower_bound: bool,
}

/// One tree kept, with the reason the journal gave. The reason names no
/// path: the line names the tree once, through the renderer's `safe`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub(crate) path: PathBuf,
    pub(crate) reason: KeptReason,
}

impl Kept {
    /// The tree the journal kept.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Why the journal kept it, in the report's words. They claim no more
    /// than the journal shows.
    pub fn reason(&self) -> String {
        self.reason.to_string()
    }

    /// The kept line of one tree the listing of a run state's old layout
    /// positions found (#1091 ar15, H1), as the sweep says it.
    pub fn legacy(found: hands::Legacy) -> Kept {
        LegacyReason::kept(found)
    }

    /// Whether it stands at an old layout position, so no count is taken
    /// of it (#1091 ar15, H1).
    pub fn is_legacy(&self) -> bool {
        matches!(self.reason, KeptReason::Legacy(_))
    }
}

/// One tree a pass could not remove, with the walk's or the record's
/// cause. The cause names no path, for the same reason [`Kept`] does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failed {
    pub(crate) path: PathBuf,
    pub(crate) cause: FailedCause,
}

/// What one pass did, or what a dry run would do.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Swept {
    removed: Vec<Removed>,
    kept: Vec<Kept>,
    failed: Vec<Failed>,
    /// Why the hands half removed nothing, where its `TMPDIR` is not an
    /// absolute, UTF-8 path.
    hands: Option<KeptReason>,
}

/// A sweep refused before it could report: the journal could not be read,
/// or a removed tree could not be recorded. A record refusal carries the
/// report of every removal the pass made, so the CLI paints them and
/// still exits non-zero.
#[derive(Debug, Error)]
pub enum SweepError {
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The dispatcher handed to [`pass`] took another journal, so nothing
    /// was read or written.
    #[error(transparent)]
    Dispatcher(#[from] crate::dispatch::DispatcherError),
    /// The removal completed but its sweep row could not be written.
    #[error("a tree was removed but its sweep could not be recorded: {cause}")]
    Record { report: Box<Swept>, cause: String },
}

impl Swept {
    /// The trees the pass removed, or the dry run would remove.
    #[cfg(test)]
    pub(crate) fn removed(&self) -> &[Removed] {
        &self.removed
    }

    /// The trees the journal kept, and why.
    #[cfg(test)]
    pub(crate) fn kept(&self) -> &[Kept] {
        &self.kept
    }

    /// The trees the walk could not remove, or whose sweep row it could
    /// not write.
    #[cfg(test)]
    pub(crate) fn failed(&self) -> &[Failed] {
        &self.failed
    }

    /// The bytes the pass freed, or the dry run would free.
    pub(crate) fn freed(&self) -> u64 {
        self.removed
            .iter()
            .filter_map(|removed| removed.bytes)
            .sum()
    }

    /// One line per tree, each path through `safe`, then the total. A dry
    /// run says what it would do and writes nothing. A total is a lower
    /// bound whenever any of its trees is.
    pub fn lines_with(&self, safe: fn(&str) -> String, dry_run: bool) -> String {
        let mut said = String::new();
        let (verb, gone) = match dry_run {
            true => ("would remove", "it is already gone"),
            false => ("removed", "it was already gone"),
        };
        for removed in &self.removed {
            let path = safe(&removed.path.display().to_string());
            let outcome = match (removed.bytes, removed.lower_bound) {
                (Some(bytes), true) => format!("at least {bytes} bytes"),
                (Some(bytes), false) => format!("{bytes} bytes"),
                (None, _) => gone.to_string(),
            };
            said.push_str(&format!("sweep: {verb} {path}: {outcome}\n"));
        }
        for kept in &self.kept {
            let path = safe(&kept.path.display().to_string());
            let reason = safe(&kept.reason.to_string());
            said.push_str(&format!("sweep: kept {path}: {reason}\n"));
        }
        for failed in &self.failed {
            let path = safe(&failed.path.display().to_string());
            let cause = safe(&failed.cause.to_string());
            let verb = failed.cause.verb();
            said.push_str(&format!("sweep: {verb} {path}: {cause}\n"));
        }
        if let Some(ref reason) = self.hands {
            said.push_str(&format!("sweep: hands trees kept: {reason}\n"));
        }
        let verb = match dry_run {
            true => "would free",
            false => "freed",
        };
        let least = match self.removed.iter().any(|removed| removed.lower_bound) {
            true => "at least ",
            false => "",
        };
        said.push_str(&format!("sweep: {verb} {least}{} bytes\n", self.freed()));
        said
    }
}

/// Run one pass under `store`'s dispatch lock. `held` is the proof of the
/// lock: slice 6's dispatcher hands its own, and each removal records its
/// generation. Use [`pass_in`] where the invoking workspace is known,
/// so the pass also reaches that workspace's session root.
pub fn pass(store: &mut Store, held: &Dispatcher) -> Result<Swept, SweepError> {
    pass_in(store, held, None)
}

/// The run state of the workspace a sweep runs in, as `places::run_state`
/// resolves it, wherever its journal lives (#1091 ar12, M1): its anchor in
/// the worktree, whose old layout positions are listed and never touched
/// (#1091 ar15, H1), and its root under
/// the engine's protected per-user root, where its hands and scratch stand
/// (#1091 ar14, W2).
pub type Workspace<'a> = (&'a Path, &'a Keyed);

/// [`pass`], reaping beside the temporary directory the session roots of
/// `state`, the run state of the workspace the sweep runs in ([`Workspace`]).
pub fn pass_in(
    store: &mut Store,
    held: &Dispatcher,
    state: Option<Workspace<'_>>,
) -> Result<Swept, SweepError> {
    // #1091 ar14, L1: a seat tree is removed only from its admitted root's
    // held descriptor, its chain reached following no link.
    pass_with(store, held, same_device, hands::remove_seat_tree, state)
}

/// [`pass`], with the walk and the device check a test drives: the seams
/// 5c1's removal walk has, so a foreign device and a partial removal are
/// provable on one host.
fn pass_with(
    store: &mut Store,
    held: &Dispatcher,
    device_of: impl Fn(&Path, u64) -> u64,
    remove: impl Fn(&Path) -> Result<Option<u64>, TreeError>,
    state: Option<Workspace<'_>>,
) -> Result<Swept, SweepError> {
    held.took(store.journal()?)?;
    let verdicts = eligibility::decide(store, &device_of, state)?;
    let mut swept = Swept::default();
    let mut refusal = None;
    for verdict in verdicts {
        let Some(act) = keeps(&mut swept, verdict) else {
            continue;
        };
        act_one(
            store,
            held.generation.0,
            act,
            &device_of,
            &remove,
            &mut swept,
            &mut refusal,
        );
    }
    // The reaper removes every tree it finds before the pass can record
    // one, so a pass that has already refused a record does not start it.
    if refusal.is_none() {
        pass_hands(store, held, state, (&mut swept, &mut refusal));
    }
    match refusal {
        Some(cause) => Err(SweepError::Record {
            report: Box::new(swept),
            cause,
        }),
        None => Ok(swept),
    }
}

/// What the pass or the dry run must do with one verdict once the kept
/// lines are folded into the report.
enum Act {
    /// A present tree: re-check its shape, then walk it.
    Walk {
        row: SeatTree,
        path: PathBuf,
        same_root: bool,
    },
    /// A gone tree: close its row with no bytes and no walk.
    Gone { row: SeatTree, path: PathBuf },
}

impl Act {
    fn path(&self) -> &Path {
        match self {
            Act::Walk { path, .. } | Act::Gone { path, .. } => path,
        }
    }
}

/// Act on one verdict: a gone row closes, a present tree is re-checked and
/// walked, and a pass that refused a record reports the rest as not
/// reached. One refused record stops every removal and close still ahead.
fn act_one(
    store: &mut Store,
    generation: i64,
    act: Act,
    device_of: &impl Fn(&Path, u64) -> u64,
    remove: &impl Fn(&Path) -> Result<Option<u64>, TreeError>,
    swept: &mut Swept,
    refusal: &mut Option<String>,
) {
    if refusal.is_some() {
        swept.kept.push(Kept {
            path: act.path().to_path_buf(),
            reason: KeptReason::Held(HeldReason::NotReached),
        });
        return;
    }
    match act {
        Act::Gone { row, path } => {
            record_removal(
                store,
                generation,
                Closed::Scratch(row.seq),
                path,
                None,
                swept,
                refusal,
            );
        }
        Act::Walk {
            row,
            path,
            same_root,
        } => match eligibility::still_present(&row, same_root, device_of) {
            Ok(true) => remove_present(store, generation, row, path, remove, swept, refusal),
            Ok(false) => swept.kept.push(Kept {
                path,
                reason: KeptReason::Held(HeldReason::Vanished),
            }),
            Err(reason) => swept.kept.push(Kept { path, reason }),
        },
    }
}

/// Walk one re-checked present tree, then record the removal it completed.
fn remove_present(
    store: &mut Store,
    generation: i64,
    row: SeatTree,
    path: PathBuf,
    remove: &impl Fn(&Path) -> Result<Option<u64>, TreeError>,
    swept: &mut Swept,
    refusal: &mut Option<String>,
) {
    let bytes = match remove(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            swept.failed.push(Failed {
                path,
                cause: FailedCause::Walk(cause(&error)),
            });
            return;
        }
    };
    record_removal(
        store,
        generation,
        Closed::Scratch(row.seq),
        path,
        bytes,
        swept,
        refusal,
    );
}

/// Record one completed removal and keep its report beside a refusal, so a
/// record failure never drops the removal it belongs to or a later one.
fn record_removal(
    store: &mut Store,
    generation: i64,
    closed: Closed,
    path: PathBuf,
    bytes: Option<u64>,
    swept: &mut Swept,
    refusal: &mut Option<String>,
) {
    if let Err(cause) = record(store, closed, &path, bytes, generation) {
        swept.failed.push(Failed {
            path: path.clone(),
            cause: FailedCause::Record(cause.clone()),
        });
        refusal.get_or_insert(cause);
    }
    swept.removed.push(Removed {
        path,
        bytes,
        lower_bound: false,
    });
}

/// Run the hands reaper and record each dead owner's free tree it removes,
/// keeping every removal and refusal in the report it is handed. A `TMPDIR`
/// that is not absolute or not UTF-8 refuses the temporary directory's
/// half before the reaper reads it, so a relative tree is never removed of
/// the host's. The workspace's run state `state` has the session root of
/// its root under the protected per-user root reaped beside it, where
/// every box's session stands (#1091 ar14, W2), wherever the journal lives
/// (ar12, M1); the trees at its old layout positions in the worktree are
/// listed as kept, never counted or removed (#1091 ar15, H1: [`legacy`]).
fn pass_hands(
    store: &mut Store,
    held: &Dispatcher,
    state: Option<Workspace<'_>>,
    (swept, refusal): (&mut Swept, &mut Option<String>),
) {
    // #1091 ar12, H3: the temporary directory is admitted by the reaper;
    // ar15, H1: one at an old layout position is never reaped.
    let tmp = match hands_tmp() {
        Ok(_) => Some(hands::reap_dead_sessions()),
        Err(reason) => {
            swept.hands = Some(reason);
            None
        }
    };
    let keyed = state.map(|(_, keyed)| hands::reap_keyed(keyed));
    for reaped in tmp.into_iter().chain(keyed) {
        record_reaped(store, held, reaped, (swept, refusal));
    }
    legacy(state, swept);
}

/// The trees at the old layout positions of the workspace's run state,
/// each kept and said with what stands there, read following no link and
/// never counted or removed (#1091 ar15, H1: [`hands::legacy_trees`]).
fn legacy(state: Option<Workspace<'_>>, swept: &mut Swept) {
    let found = state.map_or_else(Vec::new, |(state, _)| hands::legacy_trees(state));
    swept.kept.extend(found.into_iter().map(LegacyReason::kept));
}

/// Record each tree one reaping removed, and keep each it kept with the
/// reaper's reason.
fn record_reaped(
    store: &mut Store,
    held: &Dispatcher,
    reaped: hands::Reaped,
    (swept, refusal): (&mut Swept, &mut Option<String>),
) {
    for (path, bytes) in reaped.removed() {
        record_removal(
            store,
            held.generation.0,
            Closed::Hands,
            path.to_path_buf(),
            Some(bytes),
            swept,
            refusal,
        );
    }
    for (path, reason) in reaped.into_kept() {
        swept.kept.push(Kept {
            path,
            reason: KeptReason::Hands(reason),
        });
    }
}

/// What a pass would remove, with the bytes it would free and every seat
/// tree it would keep with its reason, writing nothing (R3): no row, no
/// holder and no migration. The hands half lists only the trees it would
/// remove; a lockless hands tree it would keep is not on this listing.
/// The run state `state` is listed as [`pass_in`] reaps it (#1091 ar12,
/// M1).
pub fn plan(store: &Store, state: Option<Workspace<'_>>) -> Result<Swept, SweepError> {
    plan_with(
        store,
        hands_tmp(),
        same_device,
        hands::count_seat_tree,
        state,
    )
}

/// Every tree the journal keeps, with the reason it gives, derived by the
/// same eligibility the pass and the dry run read. Doctor paints each one;
/// it removes nothing and reads no hands tree.
pub fn kept(store: &Store) -> Result<Vec<Kept>, SweepError> {
    kept_in(store, None)
}

/// Kept trees with the invoking workspace available for the upgrade
/// transition, as the sweep and its dry run judge it.
pub fn kept_in(store: &Store, state: Option<Workspace<'_>>) -> Result<Vec<Kept>, SweepError> {
    let verdicts = eligibility::decide(store, &same_device, state)?;
    Ok(verdicts
        .into_iter()
        .filter_map(|verdict| match verdict {
            Verdict::Kept { path, reason } => Some(Kept { path, reason }),
            Verdict::Ready { .. } | Verdict::Gone { .. } => None,
        })
        .collect())
}

/// [`plan`], with the same seams the pass has.
fn plan_with(
    store: &Store,
    tmp: Result<PathBuf, KeptReason>,
    device_of: impl Fn(&Path, u64) -> u64,
    count: impl Fn(&Path) -> Result<Option<tree::Counted>, TreeError>,
    state: Option<Workspace<'_>>,
) -> Result<Swept, SweepError> {
    let verdicts = eligibility::decide(store, &device_of, state)?;
    let mut swept = Swept::default();
    for verdict in verdicts {
        match keeps(&mut swept, verdict) {
            None => {}
            Some(Act::Gone { path, .. }) => swept.removed.push(removed(path, None)),
            Some(Act::Walk { path, .. }) => match count(&path) {
                Ok(counted) => swept.removed.push(removed(path, counted)),
                Err(error) => swept.failed.push(Failed {
                    path,
                    cause: FailedCause::Walk(cause(&error)),
                }),
            },
        }
    }
    match tmp {
        Ok(tmp) => plan_hands(&tmp, &mut swept),
        Err(reason) => swept.hands = Some(reason),
    }
    // The workspace's run state's session root under the protected
    // per-user root, as the pass reaps it (#1091 ar11, R3; ar12, M1; ar14,
    // W2), and its old layout positions listed as the pass lists them
    // (#1091 ar15, H1).
    let listed = state
        .into_iter()
        .flat_map(|(_, keyed)| hands::list_reapable_keyed(keyed));
    plan_hands_with(listed, &mut swept);
    legacy(state, &mut swept);
    Ok(swept)
}

/// One planned removal, saying whether its count is a lower bound.
fn removed(path: PathBuf, counted: Option<tree::Counted>) -> Removed {
    match counted {
        Some(counted) => Removed {
            path,
            bytes: Some(counted.bytes),
            lower_bound: counted.unreadable.is_some(),
        },
        None => Removed {
            path,
            bytes: None,
            lower_bound: false,
        },
    }
}

/// The trees the hands reaper would remove under `tmp`, with their sizes,
/// as the pass reaps it (#1091 ar12, H3).
fn plan_hands(tmp: &Path, swept: &mut Swept) {
    plan_hands_with(hands::list_reapable_under(tmp).into_iter(), swept);
}

/// [`plan_hands`] over one listing, so a count that refuses is provable
/// without a hands tree whose read fails.
fn plan_hands_with(listed: impl Iterator<Item = hands::Listed>, swept: &mut Swept) {
    for listed in listed {
        match listed.count {
            Ok(counted) => swept.removed.push(removed(listed.tree, counted)),
            Err(error) => swept.failed.push(Failed {
                path: listed.tree,
                cause: FailedCause::Walk(cause(&error)),
            }),
        }
    }
}

/// The `TMPDIR` the hands reaper reads, refused when it is not absolute or
/// not UTF-8: a relative value would make the reaper remove a tree of the
/// process's own directory, and a non-UTF-8 one cannot be a seat tree the
/// journal names. Unset or empty is the platform's `/tmp`.
fn hands_tmp() -> Result<PathBuf, KeptReason> {
    let value = match std::env::var_os("TMPDIR").filter(|value| !value.is_empty()) {
        Some(value) => value,
        None => return Ok(PathBuf::from("/tmp")),
    };
    let path = PathBuf::from(&value);
    if !path.is_absolute() {
        return Err(KeptReason::TmpdirRelative);
    }
    if path.to_str().is_none() {
        return Err(KeptReason::TmpdirNotUtf8);
    }
    Ok(path)
}

/// Fold a kept verdict into the report, or hand back what a pass or a dry
/// run must do with the row: walk a present tree, or close a gone one. One
/// home for the kept line, so the pass and the dry run cannot disagree
/// about why a tree stayed.
fn keeps(swept: &mut Swept, verdict: Verdict) -> Option<Act> {
    match verdict {
        Verdict::Kept { path, reason } => {
            swept.kept.push(Kept { path, reason });
            None
        }
        Verdict::Ready {
            row,
            path,
            same_root,
        } => Some(Act::Walk {
            row,
            path,
            same_root,
        }),
        Verdict::Gone { row, path } => Some(Act::Gone { row, path }),
    }
}

/// Record one complete removal, refusing a queue this binary does not
/// write its sweep rows in and a store that could not write. The cause is
/// text the report and the refusal both carry.
fn record(
    store: &mut Store,
    swept: Closed,
    path: &Path,
    bytes: Option<u64>,
    generation: i64,
) -> Result<(), String> {
    let bytes = bytes.map(|bytes| bytes as i64);
    match store.record_tree_sweep(swept, path, bytes, generation) {
        Ok(TreeSweepRecord::Written) => Ok(()),
        Ok(TreeSweepRecord::Unrecorded) => Err(UNRECORDED.to_string()),
        Err(error) => Err(error.to_string()),
    }
}

/// The real device a stat reports: the pass checks a tree's own device
/// against its root's.
fn same_device(_: &Path, device: u64) -> u64 {
    device
}

/// The cause a walk refusal gives, without the path its `Display` names:
/// 5c1's `TreeError::cause`, the walk's one home for those words, which
/// brokkr-protocol exposes now that the walk refuses a replaced entry too
/// (#1091 ar10, P3).
fn cause(error: &TreeError) -> String {
    error.cause()
}

#[cfg(test)]
pub(crate) mod tests;
