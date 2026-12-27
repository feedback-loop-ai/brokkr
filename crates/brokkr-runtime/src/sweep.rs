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

use brokkr_hands::hands::{self, Keyed};
use brokkr_hands::tree::{self, TreeError};
use brokkr_store::{SeatTree, Store, StoreError, Swept as Closed, TreeSweepRecord};
use thiserror::Error;

use crate::dispatch::Dispatcher;

mod eligibility;
mod reason;

use eligibility::Verdict;
use reason::{HeldReason, KeptReason, LegacyReason, ShapeReason, TmpdirReason};

/// The component every run-local scratch root ends in, as the engine
/// spells it.
const SCRATCH: &str = "scratch";

/// The words a queue that does not record sweeps is refused with.
const UNRECORDED: &str = "the journal's queue is not one this binary writes tree sweeps in";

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

    fn line_with(&self, safe: fn(&str) -> String) -> String {
        let path = safe(&self.path.display().to_string());
        let reason = safe(&self.reason.to_string());
        format!("sweep: kept {path}: {reason}\n")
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
    /// The dispatcher handed to [`pass_in`] took another journal, so nothing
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
            said.push_str(&kept.line_with(safe));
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

/// The run state of the workspace a sweep runs in, as `places::run_state`
/// resolves it, wherever its journal lives (#1091 ar12, M1): its anchor in
/// the worktree, whose old layout positions are listed and never touched
/// (#1091 ar15, H1), and its root under
/// the engine's protected per-user root, where its hands and scratch stand
/// (#1091 ar14, W2).
pub type Workspace<'a> = (&'a Path, &'a Keyed);

/// Run one pass under the dispatch lock `held`. Each removal records its
/// generation. Reap ambient sessions and, when available, the invoking
/// workspace's keyed sessions ([`Workspace`]).
pub fn pass_in(
    store: &mut Store,
    held: &Dispatcher,
    state: Option<Workspace<'_>>,
) -> Result<Swept, SweepError> {
    // #1091 ar14, L1: a seat tree is removed only from its admitted root's
    // held descriptor, its chain reached following no link.
    pass_with(
        store,
        held,
        hands_tmp(),
        same_device,
        hands::remove_seat_tree,
        state,
    )
}

/// [`pass_in`], with the temporary directory, the walk and the device check
/// a test drives: the seams 5c1's removal walk and the hands reaper have, so
/// a foreign device, a partial removal and any `TMPDIR` are provable on one
/// host without mutating the process environment.
fn pass_with(
    store: &mut Store,
    held: &Dispatcher,
    tmp: Result<PathBuf, KeptReason>,
    device_of: impl Fn(&Path, u64) -> u64,
    remove: impl Fn(&Path) -> Result<Option<u64>, TreeError>,
    state: Option<Workspace<'_>>,
) -> Result<Swept, SweepError> {
    held.took(store.journal()?)?;
    let verdicts = eligibility::decide(store, &device_of)?;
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
        pass_hands(store, held, tmp, state, (&mut swept, &mut refusal));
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
                cause: FailedCause::Walk(error.cause()),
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
    tmp: Result<PathBuf, KeptReason>,
    state: Option<Workspace<'_>>,
    (swept, refusal): (&mut Swept, &mut Option<String>),
) {
    // #1091 ar12, H3: the temporary directory is admitted by the reaper;
    // ar15, H1: one at an old layout position is never reaped.
    let tmp = match tmp {
        Ok(tmp) => Some(hands::reap_dead_sessions_under(&tmp)),
        Err(reason) => {
            swept.hands = Some(reason);
            None
        }
    };
    let keyed = state.map(|(_, keyed)| hands::reap_keyed(keyed));
    let dispatched: Vec<_> = dispatched_keyed_roots(store, state)
        .into_iter()
        .map(|keyed| hands::reap_keyed(&keyed))
        .collect();
    for reaped in tmp.into_iter().chain(keyed).chain(dispatched) {
        record_reaped(store, held, reaped, (swept, refusal));
    }
    legacy(state, swept);
}

/// Discover keyed boxed-session roots for dispatched runs whose external
/// per-run state directories stand beside `store`'s journal or under the
/// external `XDG_STATE_HOME` / `HOME` state root (decision 0138 ruling 4).
fn dispatched_keyed_roots(store: &Store, state: Option<Workspace<'_>>) -> Vec<Keyed> {
    let home = state
        .map(|(_, keyed)| keyed.home().to_path_buf())
        .or_else(crate::engine::seat_tree::home);
    let xdg_state = std::env::var_os("XDG_STATE_HOME");
    home.map(|home| dispatched_keyed_roots_in(store.path(), &home, xdg_state))
        .unwrap_or_default()
}

fn dispatched_keyed_roots_in(
    journal: &Path,
    home: &Path,
    xdg_state: Option<std::ffi::OsString>,
) -> Vec<Keyed> {
    let mut runs_dirs = std::collections::BTreeSet::new();
    if let Ok(dir) = crate::places::journal_runs_dir(journal) {
        runs_dirs.insert(dir);
    }
    if let Some(state_root) =
        crate::places::xdg_brokkr_state(xdg_state, Some(home.as_os_str().to_os_string()))
    {
        if let Ok(resolved) = crate::places::comparable_path(&state_root) {
            runs_dirs.insert(resolved.join(crate::places::DISPATCHED_RUNS));
        }
    }
    let mut keyed = Vec::new();
    for dir in runs_dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                keyed.push(Keyed::of(home, &path));
            }
        }
    }
    keyed.sort_by(|a, b| a.key().as_str().cmp(b.key().as_str()));
    keyed
}

/// The trees at the old layout positions of the workspace's run state,
/// each kept and said with what stands there, read following no link and
/// never counted or removed (#1091 ar15, H1: [`hands::legacy_trees`]).
fn legacy(state: Option<Workspace<'_>>, swept: &mut Swept) {
    let found = state
        .into_iter()
        .flat_map(|(state, _)| legacy_entries(state));
    swept.kept.extend(found);
}

fn legacy_entries(state: &Path) -> impl Iterator<Item = Kept> {
    hands::legacy_trees(state)
        .into_iter()
        .map(LegacyReason::kept)
}

/// The read-only lines for legacy positions when a layout refusal stops
/// the sweep before it opens a journal.
pub fn legacy_lines_with(state: &Path, safe: fn(&str) -> String) -> String {
    legacy_entries(state)
        .map(|entry| entry.line_with(safe))
        .collect()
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
    keep_hands(reaped.into_kept(), swept);
}

/// Fold the hands trees the reaper kept, or would keep, into the report:
/// one home for the kept hands line over typed causes, so a pass and a
/// dry run name a kept hands tree in the same words.
fn keep_hands(kept: impl Iterator<Item = (PathBuf, hands::ReapCause)>, swept: &mut Swept) {
    for (path, reason) in kept {
        swept.kept.push(Kept {
            path,
            reason: KeptReason::Hands(reason),
        });
    }
}

/// What a pass would remove, with the bytes it would free and every tree
/// it would keep with its reason, writing nothing (R3): no row, no holder
/// and no migration. The hands half reads the reaper's own listing, so a
/// hands tree the reaper would keep is named as a pass names it. The run
/// state `state` is listed as [`pass_in`] reaps it (#1091 ar12, M1).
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
pub fn kept_in(store: &Store) -> Result<Vec<Kept>, SweepError> {
    let verdicts = eligibility::decide(store, &same_device)?;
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
    let verdicts = eligibility::decide(store, &device_of)?;
    let mut swept = Swept::default();
    for verdict in verdicts {
        match keeps(&mut swept, verdict) {
            None => {}
            Some(Act::Gone { path, .. }) => swept.removed.push(removed(path, None)),
            Some(Act::Walk { path, .. }) => match count(&path) {
                Ok(counted) => swept.removed.push(removed(path, counted)),
                Err(error) => swept.failed.push(Failed {
                    path,
                    cause: FailedCause::Walk(error.cause()),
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
    if let Some((_, keyed)) = state {
        plan_hands_listing(hands::list_reapable_keyed(keyed), &mut swept);
    }
    for keyed in dispatched_keyed_roots(store, state) {
        plan_hands_listing(hands::list_reapable_keyed(&keyed), &mut swept);
    }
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
/// and the trees it would keep, with its reasons, as the pass reaps it
/// (#1091 ar12, H3; #1142).
fn plan_hands(tmp: &Path, swept: &mut Swept) {
    plan_hands_listing(hands::list_reapable_under(tmp), swept);
}

/// Fold one hands [`hands::Listing`] into `swept`: its kept trees through
/// [`keep_hands`] and its reapable trees through [`plan_hands_with`].
fn plan_hands_listing(mut listing: hands::Listing, swept: &mut Swept) {
    let reapable = std::mem::take(&mut listing.reapable);
    keep_hands(listing.into_kept(), swept);
    plan_hands_with(reapable.into_iter(), swept);
}

/// [`plan_hands`] over one listing, so a count that refuses is provable
/// without a hands tree whose read fails.
fn plan_hands_with(listed: impl Iterator<Item = hands::Listed>, swept: &mut Swept) {
    for listed in listed {
        match listed.count {
            Ok(counted) => swept.removed.push(removed(listed.tree, counted)),
            Err(error) => swept.failed.push(Failed {
                path: listed.tree,
                cause: FailedCause::Walk(error.cause()),
            }),
        }
    }
}

/// The `TMPDIR` the hands reaper reads, refused when it is not absolute or
/// not UTF-8: a relative value would make the reaper remove a tree of the
/// process's own directory, and a non-UTF-8 one cannot be a seat tree the
/// journal names. Unset or empty is the platform's `/tmp`.
fn hands_tmp() -> Result<PathBuf, KeptReason> {
    hands_tmp_from(std::env::var_os("TMPDIR"))
}

/// [`hands_tmp`] over a supplied `TMPDIR` value, so tests exercise every
/// refusal and default without mutating the process environment.
fn hands_tmp_from(value: Option<std::ffi::OsString>) -> Result<PathBuf, KeptReason> {
    let value = match value.filter(|value| !value.is_empty()) {
        Some(value) => value,
        None => return Ok(PathBuf::from("/tmp")),
    };
    let path = PathBuf::from(&value);
    if !path.is_absolute() {
        return Err(KeptReason::Tmpdir(TmpdirReason::Relative));
    }
    if path.to_str().is_none() {
        return Err(KeptReason::Tmpdir(TmpdirReason::NotUtf8));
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

#[cfg(test)]
pub(crate) mod tests;
