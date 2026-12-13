//! The dispatcher's admission pass (decision 0068 ruling 3; #430's second
//! slice): for each entry still waiting, in the queue's order, whether it
//! may start now, and every reason it may not. [`pass`] reads the journal
//! and the realms maps and decides; it starts nothing and writes nothing,
//! so `brokkr queue list` shows its verdicts from a journal opened only to
//! read. [`judge`] is the same pass, and it latches what it finds.
//!
//! A reason either WAITS, and clears by itself (an awaited entry whose run
//! has not ended), or HOLDS, and only the operator clears it: the
//! operator's own hold; a wait that can never be met, because the awaited
//! entry was dropped or its run stopped where `completed` was asked; a
//! realm whose governing facts changed since the entry was queued; and a
//! map that cannot be read to tell. The pin holds the entry's original facts, including
//! its selected realm. A start uses only grants both the pin and current map give.
//! The operator resolves a hold by re-pinning the entry to disk, re-queuing or dropping it.
//!
//! A realm that changed is a fact about the past, so its hold LATCHES (the
//! operator's ruling of 2026-10-04): [`judge`] records what it found in the
//! queue's own append-only storage, journaled, and from then on the entry
//! is held by that record, whatever the map on disk comes to, a map put
//! back as it was queued included. A finding is latched only over the pin
//! and the latch it was measured against: one a peer re-pinned or latched
//! in between is refused, and judged again, so a latch always records the
//! differences from the pin that stands. Only [`release`]
//! (`brokkr queue repin`) clears it, and only under the map the latch found: a map edited since
//! is refused, and judged again before it is taken; and the re-pin is
//! written over the latch it compared, so one a peer latched since is
//! refused too, never cleared unseen. Dropping the entry,
//! and queuing its launch afresh as a new one, ends it too. An entry queued
//! under no map is
//! compared like any other: a map that names its repository now is a
//! change. One queued under the map its workspace adopted is compared with
//! the map its workspace adopts now, so that map moving or going is a
//! change too. A map that cannot be read is no finding, so its hold does not
//! latch; it holds for as long as it cannot be read.
//!
//! The machine's room for an entry nothing else stops is judged after
//! these ([`pass_within`], [`judge_within`]; #430's third slice), from the
//! machine's own host configuration (the operator's ruling of
//! 2026-10-10): provider and route concurrency, the free-space floors
//! and the boxed-build ceiling, in the order `admission/capacity.rs`
//! documents. A provider's cool-down holds its lane before any ceiling and
//! clears by itself, never latching ([`Capacity::CoolingDown`]).

use std::fmt;
use std::path::Path;

use brokkr_core::fold::FoldError;
use brokkr_core::realms::Boundary;
use brokkr_store::{
    Attribution, EntryId, EntryState, Latch, QueueEntry, QueueRefusal, Seen, Store, StoreError,
    Wait,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use thiserror::Error;

use crate::launch::{HeldAndNow, LaunchError, QueuedLaunch};
use crate::realms::WorldError;

mod awaited;
pub(crate) use awaited::wait_holds;
pub(crate) mod capacity;
mod cooling;
pub(crate) mod demand;
mod governing;
mod host;
mod standing;
pub(crate) mod turns;

pub use standing::{AdmissionStanding, Standing};

use awaited::{awaiting, came_to, observe, otherwise, unmerged, unstarted};
// A cool-down end's one spelling, the reason's and a held wait's refusal's
// (decision 0106 ruling 2).
pub(crate) use cooling::spelled;
pub use demand::{
    measurable, Available, Machine, Need, Reserved, Sized, Source, Unfit, Unmeasured,
};

pub(crate) use capacity::Unclaimed;
pub use capacity::{Capacity, Host, Measured, Room, Shared, Unmeasurable};
pub(crate) use host::config_dir;
pub use host::{
    declared_routes, declared_worktree_roots, free_bytes, host_file, host_upgrade, runs_undeclared,
    HostError, HostRoutes, HostWorktreeRoots, Place, RouteClass, RouteDecl, Undeclared,
    CURRENT_HOST_SCHEMA,
};
// The engine's cool-down read (decision 0103 slice 4c1) and the shared
// non-blocking regular-file reader (`read_regular_file`, also used by `bundle::crew`).
pub(crate) use host::{read as read_host, regular as read_regular_file, Bounds, Hosting};

/// Why an entry may not start now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// The operator holds the entry.
    OperatorHold,
    /// An entry it waits for has not started a run.
    NotStarted(Wait),
    /// An entry it waits for started a run that has not ended.
    Unended { wait: Wait, run: String },
    /// An entry it waits for was dropped, so no run will meet the wait.
    Dropped(Wait),
    /// It waits for a run to complete, and that run stopped.
    Stopped { wait: Wait, run: String },
    /// It waits for a named ending, and its run is over and ended another.
    EndedOtherwise {
        wait: Wait,
        run: String,
        ending: brokkr_core::ending::Ending,
    },
    /// It waits on a merge, and its run is over with no merge recorded.
    Unmerged { wait: Wait, run: String },
    /// The governing facts of its realm in the map it was queued with
    /// differ from the map on disk, and no latch records it yet.
    RealmChanged {
        realm: String,
        differences: Vec<Difference>,
    },
    /// A realm-drift hold latched on it: the differences the latch found,
    /// and whether the map on disk has changed since it was found.
    RealmLatched {
        realm: String,
        differences: Vec<Difference>,
        moved: bool,
    },
    /// The map on disk cannot be read, so the realm cannot be compared.
    MapUnreadable(String),
    /// A run an older brokkr left with no `run/started`, which spawned
    /// nothing (decision 0095 ruling 4): `wait` the entry's that waits on
    /// it, or `None` where the census names it beside the queue.
    UnstartedRun { wait: Option<Wait>, run: String },
    /// It was queued with `--dispatch`: its run would be a run-manifest/v2,
    /// which carries no queue entry (decision 0095 ruling 4).
    DispatchEnvelope,
    /// The machine has no room for it now.
    Capacity(Capacity),
    /// Decision 0125's rule: its demand does not fit the machine now, or a
    /// journal the rule reads is unreadable. Each waits and clears by itself.
    Demand(Unfit),
}

impl Reason {
    /// Does only the operator clear it?
    pub(crate) fn holds(&self) -> bool {
        match self {
            Reason::Capacity(capacity) => capacity.holds(),
            Reason::NotStarted(_) | Reason::Unended { .. } | Reason::Demand(_) => false,
            Reason::OperatorHold
            | Reason::Dropped(_)
            | Reason::Stopped { .. }
            | Reason::EndedOtherwise { .. }
            | Reason::Unmerged { .. }
            | Reason::RealmChanged { .. }
            | Reason::RealmLatched { .. }
            | Reason::MapUnreadable(_)
            | Reason::UnstartedRun { .. }
            | Reason::DispatchEnvelope => true,
        }
    }

    /// The reason's kind, as scripts read it.
    pub fn kind(&self) -> &'static str {
        match self {
            Reason::OperatorHold => "operator_hold",
            Reason::NotStarted(_) => "not_started",
            Reason::Unended { .. } => "unended",
            Reason::Dropped(_) => "dropped",
            Reason::Stopped { .. } => "stopped",
            Reason::EndedOtherwise { .. } => "ended_otherwise",
            Reason::Unmerged { .. } => "unmerged",
            Reason::RealmChanged { .. } => "realm_changed",
            Reason::RealmLatched { .. } => "realm_latched",
            Reason::MapUnreadable(_) => "map_unreadable",
            Reason::UnstartedRun { .. } => "unstarted_run",
            Reason::DispatchEnvelope => "dispatch_envelope",
            Reason::Capacity(capacity) => capacity.kind(),
            Reason::Demand(unfit) => unfit.kind(),
        }
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let never = "which can never hold";
        match self {
            Reason::OperatorHold => write!(f, "held by the operator"),
            Reason::NotStarted(wait) => {
                write!(
                    f,
                    "waits on {wait}: entry {} has not started a run",
                    wait.entry
                )
            }
            Reason::Unended { wait, run } => {
                write!(f, "waits on {wait}: its run '{run}' has not ended")
            }
            Reason::Dropped(wait) => {
                write!(
                    f,
                    "waits on {wait}, {never}: entry {} was dropped",
                    wait.entry
                )
            }
            Reason::Stopped { wait, run } => {
                write!(f, "waits on {wait}, {never}: its run '{run}' stopped")
            }
            Reason::EndedOtherwise { wait, run, ending } => otherwise(f, never, wait, run, ending),
            Reason::Unmerged { wait, run } => unmerged(f, wait, run),
            Reason::RealmChanged { realm, differences } => {
                write!(
                    f,
                    "realm {realm} changed since queued: {}",
                    each(differences)
                )
            }
            Reason::RealmLatched {
                realm,
                differences,
                moved,
            } => latched(f, realm, differences, *moved),
            Reason::MapUnreadable(detail) => write!(
                f,
                "the realms map it was queued under cannot be read now: {detail}"
            ),
            Reason::UnstartedRun { wait, run } => unstarted(f, wait.as_ref(), run),
            Reason::DispatchEnvelope => write!(
                f,
                "queued with --dispatch: its run would be a run-manifest/v2, which carries no \
                 queue entry, so the dispatcher never starts it"
            ),
            Reason::Capacity(capacity) => write!(f, "{capacity}"),
            Reason::Demand(unfit) => write!(f, "{unfit}"),
        }
    }
}

fn latched(
    f: &mut fmt::Formatter<'_>,
    realm: &str,
    differences: &[Difference],
    moved: bool,
) -> fmt::Result {
    let since = match moved {
        true => {
            "; the map on disk has changed since, and `brokkr queue judge` latches \
             what it finds now"
        }
        false => "",
    };
    write!(
        f,
        "realm {realm} changed since queued, latched until the operator re-pins, \
         re-queues or drops it: {}{since}",
        found(differences)
    )
}

/// Each difference, as an operator reads them in a line.
fn each(differences: &[Difference]) -> String {
    let each: Vec<String> = differences.iter().map(ToString::to_string).collect();
    each.join("; ")
}

/// The differences a latch found, as an operator reads them in a line.
fn found(differences: &[Difference]) -> String {
    match differences.is_empty() {
        true => "no difference now".to_string(),
        false => each(differences),
    }
}

/// One governing fact of a realm that differs between the map an entry
/// was queued with and the map on disk. Each is compared whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Difference {
    /// The map that governs the entry now is not the file it was queued
    /// with, as the paths name them: the workspace's default map moved,
    /// or none stands now (the operator's ruling of 2026-10-04).
    Map {
        was: String,
        now: Option<String>,
    },
    /// The map names the operated repository as another realm, or none.
    Realm {
        was: Option<String>,
        now: Option<String>,
    },
    GrantAdded(String),
    GrantRemoved(String),
    /// A grant under the same name that is not the same grant, by any
    /// key it holds.
    GrantChanged(String),
    Boundary {
        was: Boundary,
        now: Boundary,
    },
    /// The house rules' text.
    House,
    /// The dialect, or the instructions it renders.
    Dialect,
}

impl fmt::Display for Difference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let named = |realm: &Option<String>| realm.clone().unwrap_or_else(|| "none".into());
        match self {
            Difference::Map { was, now } => {
                write!(f, "the realms map {was} → {}", named(now))
            }
            Difference::Realm { was, now } => {
                write!(f, "the repository's realm {} → {}", named(was), named(now))
            }
            Difference::GrantAdded(name) => write!(f, "grant {name} added"),
            Difference::GrantRemoved(name) => write!(f, "grant {name} removed"),
            Difference::GrantChanged(name) => write!(f, "grant {name} changed"),
            Difference::Boundary { was, now } => write!(f, "boundary {was} → {now}"),
            Difference::House => write!(f, "house rules changed"),
            Difference::Dialect => write!(f, "dialect changed"),
        }
    }
}

/// What a latch records (#430): the realm, the differences admission
/// found against the map the entry was queued with, and the digest of the
/// pin a re-pin to the map it read would write, `None` where no map was
/// there. Encoded with its version first, as a queued launch is, and a
/// latch in any other is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Finding {
    encoding: FindingEncoding,
    realm: String,
    differences: Vec<Difference>,
    on_disk: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum FindingEncoding {
    #[serde(rename = "realm-drift/v1")]
    V1,
}

impl Finding {
    /// The hold this latched finding puts on its entry.
    fn latched(self, moved: bool) -> Reason {
        Reason::RealmLatched {
            realm: self.realm,
            differences: self.differences,
            moved,
        }
    }

    /// The finding `entry`'s latch records.
    fn read(entry: EntryId, latch: &str) -> Result<Finding, AdmissionError> {
        serde_json::from_str(latch).map_err(|source| AdmissionError::Latch { entry, source })
    }
}

/// The differences an operator's re-pin accepted, as it says them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Released(pub(crate) Vec<Difference>);

impl fmt::Display for Released {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.is_empty() {
            true => write!(f, "no difference: the realm is as it was queued"),
            false => write!(f, "{}", each(&self.0)),
        }
    }
}

/// Admission's word on one waiting entry: every reason it may not start
/// now, the operator's hold first, then its waits in order, then its
/// realm, then a `--dispatch` it was queued with, and only when none of
/// those stops it, the first capacity check
/// the machine does not meet. None, and it may.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub reasons: Vec<Reason>,
}

impl Verdict {
    pub fn standing(&self) -> Standing {
        match (
            self.reasons.is_empty(),
            self.reasons.iter().any(Reason::holds),
        ) {
            (true, _) => Standing::Admissible,
            (false, false) => Standing::Waiting,
            (false, true) => Standing::Held,
        }
    }
}

/// One entry of the queue as the pass read it: the entry, its launch,
/// and admission's verdict while it waits; `None` once the dispatcher is
/// launching it or it started a run. `room` is what a pass that judged
/// the machine measured for an entry it admitted, which its claim
/// re-checks; `None` for every other.
#[derive(Debug)]
pub struct Judged {
    pub entry: QueueEntry,
    pub launch: QueuedLaunch,
    pub verdict: Option<Verdict>,
    pub room: Option<Room>,
    /// What a measured pass sized it by, where it reached the demand rule
    /// (decision 0125).
    pub demand: Option<Sized>,
}

/// Why the pass could not judge the queue at all. Nothing is admitted.
#[derive(Debug, Error)]
pub enum AdmissionError {
    #[error(transparent)]
    Store(#[from] StoreError),
    /// An entry whose launch cannot be read, or whose held world does not
    /// answer for itself.
    #[error("queue entry {entry}")]
    Entry {
        entry: EntryId,
        #[source]
        source: LaunchError,
    },
    /// An awaited run whose journal does not fold.
    #[error("folding run '{run}'")]
    Fold {
        run: String,
        #[source]
        source: FoldError,
    },
    /// A latch this brokkr cannot read.
    #[error("queue entry {entry}'s latched hold cannot be read")]
    Latch {
        entry: EntryId,
        #[source]
        source: serde_json::Error,
    },
    /// A re-pin of an entry no realm-drift hold is latched on.
    #[error(
        "queue entry {0} holds no latched realm drift to release; `brokkr queue judge` latches \
         what it finds"
    )]
    NothingLatched(EntryId),
    /// A re-pin under a map that is not the one the latch found.
    #[error(
        "the realms map on disk is not the one queue entry {0}'s latched hold found; \
         `brokkr queue judge` shows and latches what differs now"
    )]
    MapMoved(EntryId),
    /// A re-pin whose latch a peer replaced after it was compared: the
    /// differences the latch standing now records, which nobody accepted.
    #[error(
        "queue entry {entry}'s latched hold changed before the re-pin was written, and nothing \
         was re-pinned: it now records {}; `brokkr queue repin` compares it afresh",
        found(differences)
    )]
    LatchMoved {
        entry: EntryId,
        differences: Vec<Difference>,
    },
    /// A finding measured against a pin or a latch a peer replaced before
    /// it was latched: it is not latched, and the pass stops.
    #[error(
        "queue entry {0} was re-pinned or latched while `brokkr queue judge` measured it, and \
         what it found was not latched; `brokkr queue judge` measures it afresh"
    )]
    Unmeasured(EntryId),
    /// A room's claim taken through a store that is not shown to be the
    /// journal its pass measured: the path that store opened. Nothing is
    /// claimed in either.
    #[error(
        "the journal at {} is not shown to be the one the pass that found this room measured, \
         and nothing was claimed",
        .0.display()
    )]
    OtherJournal(std::path::PathBuf),
    /// A host configuration that cannot be found, or is read and invalid.
    #[error(transparent)]
    Host(#[from] HostError),
}

/// Judge the queue: every entry `brokkr queue list` lists, in its order,
/// with a verdict for each one that still waits. Nothing is written.
pub fn pass(store: &Store) -> Result<Vec<Judged>, AdmissionError> {
    Ok(read(store)?.into_iter().map(|(judged, _)| judged).collect())
}

/// [`pass`], and then, for each entry nothing in it stops, whether
/// `host` has room for it now: the first capacity check it does not meet
/// is its reason. Beside the queue, each run an older brokkr left with no
/// events, which the census counts against no ceiling, named as an
/// [`Reason::UnstartedRun`] that no entry waits on (decision 0095 ruling
/// 4). Nothing is written.
pub fn pass_within(
    store: &Store,
    host: &Host<'_>,
) -> Result<(Vec<Judged>, Vec<Reason>), AdmissionError> {
    pass_within_at(store, host, time::OffsetDateTime::now_utc())
}

/// [`pass_within`] at `now`, as the tests hold a cool-down's end.
pub(crate) fn pass_within_at(
    store: &Store,
    host: &Host<'_>,
    now: time::OffsetDateTime,
) -> Result<(Vec<Judged>, Vec<Reason>), AdmissionError> {
    capacity::sized(store, host, now, pass(store)?)
}

/// [`judge`], and then the machine's room as [`pass_within`] judges it,
/// with the unstarted runs it names.
pub fn judge_within(
    store: &mut Store,
    host: &Host<'_>,
    by: Attribution<'_>,
) -> Result<(Vec<Judged>, Vec<Reason>), AdmissionError> {
    let judged = judge(store, by)?;
    capacity::sized(store, host, time::OffsetDateTime::now_utc(), judged)
}

/// [`judge`] plus static machine room and a live demand judge for the
/// dispatcher's turn loop, so demand reservations commit only after a claim
/// succeeds.
pub(crate) fn judge_for_dispatch(
    store: &mut Store,
    host: &Host<'_>,
    by: Attribution<'_>,
) -> Result<(Vec<Judged>, Vec<Reason>, demand::Judge), AdmissionError> {
    let judged = judge(store, by)?;
    capacity::prepare_dispatch(store, host, time::OffsetDateTime::now_utc(), judged)
}

/// Judge the whole queue, reporting each entry immediately after its drift is latched.
pub fn judge_within_reporting(
    store: &mut Store,
    host: &Host<'_>,
    by: Attribution<'_>,
    on_latch: impl FnMut(&QueueEntry),
) -> Result<(Vec<Judged>, Vec<Reason>), AdmissionError> {
    latch(store, read(store)?, by, on_latch)?;
    pass_within(store, host)
}

/// Judge the queue as [`pass`] does, and first latch on each waiting
/// entry the realm drift it finds that no latch records yet, or that the
/// map on disk has moved past since its latch, journaling each `latch` as
/// `by` asks it. The verdicts are the queue's after the latches.
/// A finding is latched only over the pin and the latch it was measured
/// against, so one a peer re-pinned or latched since refuses the pass.
pub fn judge(store: &mut Store, by: Attribution<'_>) -> Result<Vec<Judged>, AdmissionError> {
    latch(store, read(store)?, by, |_| {})?;
    pass(store)
}

/// Latch each finding `measured`, over the pin and the latch its entry
/// was read with; refused, naming the entry, when either moved since.
fn latch(
    store: &mut Store,
    measured: Vec<(Judged, Option<Finding>)>,
    by: Attribution<'_>,
    mut on_latch: impl FnMut(&QueueEntry),
) -> Result<(), AdmissionError> {
    measured
        .into_iter()
        .filter_map(|(judged, finding)| Some((judged.entry, finding?)))
        .try_for_each(|(entry, finding)| {
            let finding = json!(finding).to_string();
            store
                .queue_latch(entry.id, &finding, entry.seen(), by)
                .map_err(unmeasured)?;
            on_latch(&entry);
            Ok(())
        })
}

/// A latch's refusal as judge says it: a finding measured against a pin
/// or a latch a peer replaced is judged again.
fn unmeasured(refused: StoreError) -> AdmissionError {
    match refused {
        StoreError::Queue(QueueRefusal::Unmeasured { entry }) => AdmissionError::Unmeasured(entry),
        other => AdmissionError::Store(other),
    }
}

/// Release a waiting entry from its latched realm-drift hold: re-pin it
/// to the map that would govern it now, journaling the `repin` as `by`
/// asks it, and say the differences accepted. Refused with no latch on
/// the entry, and when the map that would be pinned is not the one the
/// latch found, so a map edited since it was judged is never taken unseen;
/// and refused when a peer latched again or re-pinned after it was read,
/// so the re-pin clears only the latch it compared.
pub fn release(
    store: &mut Store,
    entry: EntryId,
    by: Attribution<'_>,
) -> Result<Released, AdmissionError> {
    let shown = shown(store, entry)?;
    repin(store, entry, shown, by)
}

fn shown(store: &Store, entry: EntryId) -> Result<Shown, AdmissionError> {
    shown_of(entry, store.queue_entry(entry)?, Some(store.path()))
}

/// Release a latched realm-drift hold over any [`brokkr_store::ports::CoordinationStore`]
/// (`fs:<dir>`, `postgres://`, or SQLite ports; decision 0131 R2; decision 0148).
pub fn release_in_coordination(
    coord: &dyn brokkr_store::ports::CoordinationStore,
    entry: EntryId,
    by: Attribution<'_>,
) -> Result<Released, AdmissionError> {
    let queued = coord.queue_entry(entry)?;
    let shown = shown_of(entry, queued, None)?;
    let written = coord.queue_repin(entry, &shown.payload, shown.seen, by);
    finish_repin(entry, shown, written)
}

/// What a release compared before it writes: the pin the entry stands
/// for and the latch standing on it, the pin to the map on disk that
/// latch found, and the differences that pin accepts. The latch was
/// measured against that pin, since a latch is written only over the pin
/// it was measured against and a later pin stands it down.
#[derive(Debug)]
struct Shown {
    seen: Seen,
    payload: String,
    differences: Vec<Difference>,
}

/// Read `entry`'s standing latch and the map on disk, and refuse unless
/// the pin to that map is the one the latch found.
fn shown_of(
    entry: EntryId,
    queued: QueueEntry,
    journal: Option<&Path>,
) -> Result<Shown, AdmissionError> {
    let seen = queued.seen();
    let latch = queued.latch.ok_or(AdmissionError::NothingLatched(entry))?;
    let finding = Finding::read(entry, &latch.finding)?;
    let (payload, digest) = QueuedLaunch::decode(&queued.payload)
        .and_then(|launch| launch.repinned_at(journal))
        .and_then(|launch| {
            launch
                .encode()
                .map(|payload| (payload, launch.map.digest()))
        })
        .map_err(|source| AdmissionError::Entry { entry, source })?;
    if digest != finding.on_disk {
        return Err(AdmissionError::MapMoved(entry));
    }
    Ok(Shown {
        seen,
        payload,
        differences: finding.differences,
    })
}

/// Write the re-pin `shown` compared, over its pin and latch only: the
/// store refuses it in the writing transaction when another latch
/// stands, or none, naming what stands now, or another pin.
fn repin(
    store: &mut Store,
    entry: EntryId,
    shown: Shown,
    by: Attribution<'_>,
) -> Result<Released, AdmissionError> {
    let written = store.queue_repin(entry, &shown.payload, shown.seen, by);
    finish_repin(entry, shown, written)
}

fn finish_repin(
    entry: EntryId,
    shown: Shown,
    written: Result<(), StoreError>,
) -> Result<Released, AdmissionError> {
    match written {
        Err(StoreError::Queue(QueueRefusal::LatchMoved { standing, .. })) => {
            Err(latch_moved(entry, standing))
        }
        other => other
            .map(|()| Released(shown.differences))
            .map_err(AdmissionError::from),
    }
}

/// The refusal of a re-pin whose latch a peer replaced, naming the
/// differences the latch standing now records, or cleared.
fn latch_moved(entry: EntryId, standing: Option<Latch>) -> AdmissionError {
    let Some(latch) = standing else {
        return AdmissionError::NothingLatched(entry);
    };
    match Finding::read(entry, &latch.finding) {
        Ok(finding) => AdmissionError::LatchMoved {
            entry,
            differences: finding.differences,
        },
        Err(unread) => unread,
    }
}

/// Every entry the queue lists, judged, each waiting one with the
/// finding a writing pass would latch on it.
fn read(store: &Store) -> Result<Vec<(Judged, Option<Finding>)>, AdmissionError> {
    store
        .queue_list()?
        .into_iter()
        .map(|entry| {
            let launch =
                QueuedLaunch::decode(&entry.payload).map_err(|source| AdmissionError::Entry {
                    entry: entry.id,
                    source,
                })?;
            let (verdict, finding) = match entry.state {
                EntryState::Queued | EntryState::Held => {
                    let (verdict, finding) = weigh(store, &entry, &launch)?;
                    (Some(verdict), finding)
                }
                EntryState::Launching | EntryState::Claimed { .. } | EntryState::Dropped => {
                    (None, None)
                }
            };
            let judged = Judged {
                entry,
                launch,
                verdict,
                room: None,
                demand: None,
            };
            Ok((judged, finding))
        })
        .collect()
}

fn weigh(
    store: &Store,
    entry: &QueueEntry,
    launch: &QueuedLaunch,
) -> Result<(Verdict, Option<Finding>), AdmissionError> {
    let mut reasons = Vec::new();
    if entry.state == EntryState::Held {
        reasons.push(Reason::OperatorHold);
    }
    for wait in &entry.waits {
        reasons.extend(awaiting(*wait, observe(store, wait.entry)?));
    }
    let worlds = launch
        .held_and_now_in(store)
        .map_err(|source| AdmissionError::Entry {
            entry: entry.id,
            source,
        })?;
    let latched = entry
        .latch
        .as_ref()
        .map(|latch| Finding::read(entry.id, &latch.finding))
        .transpose()?;
    let (realm, finding) = realm(latched, sight(worlds));
    reasons.extend(realm);
    if launch.dispatch.is_some() {
        reasons.push(Reason::DispatchEnvelope);
    }
    Ok((Verdict { reasons }, finding))
}

/// What admission sees of an entry's realm now.
enum Sight {
    /// What differs from the world it was queued with.
    Seen(Finding),
    /// Why the map now cannot be read to tell, as the operator reads it.
    Unreadable(String),
}

/// Result of inspecting an unlatched queued entry's realms map during port
/// admission (decision 0068; `#430`).
pub(crate) enum RealmCheck {
    /// On-disk realms map matches the entry's pinned map.
    Stands,
    /// Material drift observed; holds the serialized finding to durably latch.
    Drifted(String),
    /// On-disk map could not be read; defer fail-closed without latching.
    Unreadable,
}

/// Inspect `launch`'s realms map against its pin, returning any observed drift
/// finding so the port dispatcher can durably latch it before deferring.
pub(crate) fn check_realm(launch: &QueuedLaunch) -> RealmCheck {
    match launch
        .held_and_now_with(|world, repo| world.try_realm_for(repo))
        .ok()
        .and_then(|worlds| seen(worlds).ok())
    {
        Some(finding) if finding.differences.is_empty() => RealmCheck::Stands,
        Some(finding) => RealmCheck::Drifted(json!(finding).to_string()),
        None => RealmCheck::Unreadable,
    }
}

/// Measure whether waiting `entry` has realm drift not yet recorded by its
/// standing latch, returning the serialized JSON finding to latch (decision
/// 0071 ruling 5; `#430`).
pub(crate) fn port_realm_latch(entry: &QueueEntry, launch: &QueuedLaunch) -> Option<String> {
    let worlds = launch
        .held_and_now_with(|world, repo| world.try_realm_for(repo))
        .ok()?;
    let latched = match entry.latch.as_ref() {
        Some(latch) => Some(Finding::read(entry.id, &latch.finding).ok()?),
        None => None,
    };
    let (_, finding) = realm(latched, sight(worlds));
    finding.map(|f| json!(f).to_string())
}

/// The held side is the realm the entry's pin selected, as recorded; only
/// the side now resolves the repository's path on disk, so a path that
/// resolves elsewhere since is a difference too (#430's H4), and it is
/// resolved once, for the digest and the differences alike (H6).
fn sight(worlds: HeldAndNow) -> Sight {
    match seen(worlds) {
        Ok(finding) => Sight::Seen(finding),
        Err(detail) => Sight::Unreadable(detail.to_string()),
    }
}

/// What differs between an entry's two worlds, or why either cannot be
/// read, every refusal on the one path an unreadable map on disk takes.
/// Reading the governing facts refuses only a house or dialect its world
/// could not read, which neither world here holds: the held world is
/// replayed from its pin, which holds only texts it read, and the world
/// now is held only after the same realm of it was pinned
/// (`QueuedLaunch::held_and_now`). Both are refused all the same.
fn seen(worlds: HeldAndNow) -> Result<Finding, WorldError> {
    use governing::governing;
    let held = governing(worlds.held.as_ref().map(|held| held.selection()))?;
    let disk = worlds.now?;
    let now = governing(disk.world.as_ref().map(|now| now.selection()))?;
    let moved = governing::moved(
        worlds.held.as_ref().map(|held| &held.world),
        disk.world.as_ref().map(|now| &now.world),
    );
    Ok(Finding {
        encoding: FindingEncoding::V1,
        realm: held.realm.clone().or(now.realm.clone()).unwrap_or_default(),
        differences: moved
            .into_iter()
            .chain(governing::differences(&held, &now))
            .collect(),
        on_disk: disk.digest.clone(),
    })
}

/// The holds an entry's realm puts on it, from the latch that stands on
/// it and what admission sees now, and the finding a writing pass
/// latches: a drift no latch records yet, or the map on disk as it is now
/// when it has moved since the latch was found. A latch holds whatever
/// is seen, and nothing seen clears it.
fn realm(latched: Option<Finding>, sight: Sight) -> (Vec<Reason>, Option<Finding>) {
    match (latched, sight) {
        (None, Sight::Unreadable(detail)) => (vec![Reason::MapUnreadable(detail)], None),
        (Some(latched), Sight::Unreadable(detail)) => (
            vec![latched.latched(false), Reason::MapUnreadable(detail)],
            None,
        ),
        (None, Sight::Seen(seen)) if seen.differences.is_empty() => (vec![], None),
        (None, Sight::Seen(seen)) => {
            let changed = Reason::RealmChanged {
                realm: seen.realm.clone(),
                differences: seen.differences.clone(),
            };
            (vec![changed], Some(seen))
        }
        (Some(latched), Sight::Seen(seen)) if latched.on_disk == seen.on_disk => {
            (vec![latched.latched(false)], None)
        }
        (Some(latched), Sight::Seen(seen)) => (vec![latched.latched(true)], Some(seen)),
    }
}

#[cfg(test)]
mod tests;
