//! The dispatcher's one pass (decision 0110 ruling 1), under the journal's
//! dispatch lock: reconcile what a dispatcher left mid-start, sweep the
//! trees a closed effect leaves, read the journal's bound, judge the queue
//! as the operator word `dispatch`, and start each admitted entry in the
//! queue's order. One entry's claim, start, link and `spawn` row complete
//! before the next entry is claimed (decision 0095 ruling 7).
//!
//! What ends the dispatcher is a typed [`Ending`], carried by the [`Ended`]
//! that also holds the [`Passed`] report of everything the pass did before
//! it ended, so 6c's loop never matches on text and never loses a spawn
//! failure. Everything the next pass may judge again is a [`Passed`] report.
//! Contention and admission's refusals are reported, an unreadable bound
//! claims nothing, a claim its re-check refuses writes nothing, and a sweep
//! record refusal keeps its report. Nothing here prints: the verb paints
//! the report in slice 6b.

use std::ffi::OsString;
use std::num::NonZeroU32;
use std::path::Path;

use brokkr_store::{Attribution, Claim, EntryId, Generation, StartRefusal, Store, StoreError};

use super::lock::Dispatcher;
use super::reconcile::{reconcile, Settled};
use super::start::{self, Spawn, SpawnFailed, Spawned};
use crate::admission::turns::TurnQueue;
use crate::admission::{self, AdmissionError, Host, Judged, Reason, Standing};
use crate::launch::LaunchError;
use crate::sweep::{self, SweepError, Swept};

/// The queue admission judged, the reasons no entry waits on, and the
/// live demand judge whose reservations commit only when a start succeeds.
type JudgedQueue = (Vec<Judged>, Vec<Reason>, crate::admission::demand::Judge);

/// The three seams a pass is handed in place of a process, a binary check
/// and a stop (decision 0110 rulings 1 and 5): `stands` is ruling 4's
/// check, called before each claim and before each `spawn` row; `spawn`
/// starts one run once its `spawn` row has landed; and `claims`, called
/// inside each claim's transaction alone, answers false once a stop asks
/// the pass to claim nothing more, which it then reports as a [`Passed`].
pub struct Seams<S, P, C> {
    pub stands: S,
    pub spawn: P,
    pub claims: C,
}

/// The seams as the pass's own steps take them, `claims` behind a
/// reference: only the claim reads it.
pub(crate) type PassSeams<'c, S, P> = Seams<S, P, &'c mut dyn FnMut() -> bool>;

/// A step of the pass, as a test's seam records its order and a report
/// names where a contention stood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Reconcile,
    Sweep,
    Bound,
    Judge,
    Start,
    Claim,
    Link,
    Spawn,
}

/// Why the dispatcher ended, typed apart from what its pass reported
/// (decision 0110 ruling 2). [`Ended`] pairs it with the report.
#[derive(Debug, thiserror::Error)]
pub enum Ending {
    /// The journal or the sweep refused the dispatcher itself: it took
    /// another journal, or a step was not its to take.
    #[error(transparent)]
    Dispatcher(super::DispatcherError),
    /// `stands` ended the dispatcher: a signal asked it to stop.
    #[error("dispatch: the dispatcher no longer stands")]
    Stood,
    /// The brokkr the dispatcher was started from is no longer the file at
    /// its path (decision 0110 ruling 4): nothing more was claimed.
    #[error(
        "dispatch: the brokkr at {} is not the one this dispatcher started from; it claimed \
         nothing after; start the dispatcher again",
        .0.display()
    )]
    Replaced(std::path::PathBuf),
    /// A newer dispatcher holds the journal: nothing after was written.
    /// The generation named is the stale one this dispatcher held.
    #[error(
        "dispatch: generation {} was fenced out; it is not the journal's latest holder",
        .0.0
    )]
    Fenced(Generation),
    /// A start refused outside decision 0095's counted and uncounted
    /// classes: nothing was written and the entry stays `launching`.
    #[error(transparent)]
    Start(LaunchError),
    /// The journal's queue storage is not one this binary writes.
    #[error(transparent)]
    QueueStorage(brokkr_store::QueueRefusal),
    /// Any other store error that is not `Contended`.
    #[error(transparent)]
    Store(StoreError),
    /// The standing loop's report seam could not write a tick's facts: it
    /// claimed nothing after, and its drivers run on.
    #[error(
        "dispatch: a tick's report could not be written ({0}); the dispatcher claimed nothing \
         after, and its drivers run on"
    )]
    Unreported(std::io::Error),
}

/// A pass that ended: the typed [`Ending`] and the [`Passed`] report of
/// everything it did before it ended. The report is never dropped, so a
/// spawn failure, a started pid, a hold or a reclaim the pass already saw
/// reaches 6b even where a later step ends the dispatcher.
#[derive(Debug, thiserror::Error)]
#[error("{ending}")]
pub struct Ended {
    pub ending: Ending,
    pub passed: Passed,
}

/// What a contention stood on: the pass itself, one entry's claim, or one
/// entry's linked claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    Pass,
    Entry(EntryId),
    Claim(EntryId, Claim),
}

/// How reading the journal's bound went: the bound read, or the store's
/// refusal that left it unreadable, which claims nothing this pass.
#[derive(Debug)]
pub enum BoundOutcome {
    Read(NonZeroU32),
    Unreadable(StoreError),
}

/// What one sweep did: its report, or its record refusal's report and
/// cause.
#[derive(Debug)]
pub enum SweepOutcome {
    Swept(Swept),
    Refused(SweepRefused),
}

/// One run reconciliation handed back to spawn: its claim, its run and the
/// seam's answer.
#[derive(Debug)]
pub struct Spawning {
    pub claim: Claim,
    pub run: String,
    pub spawned: Result<Spawned, SpawnFailed>,
}

/// One entry this pass started: its entry, claim and run, with the spawn
/// seam's answer.
#[derive(Debug)]
pub struct Started {
    pub entry: EntryId,
    pub claim: Claim,
    pub run: String,
    pub spawned: Result<Spawned, SpawnFailed>,
}

/// An entry a refused start returned to its place.
#[derive(Debug)]
pub struct Reclaimed {
    pub claim: Claim,
    /// The counted refusal this disposal carried, `None` for an uncounted
    /// one.
    pub refused: Option<StartRefusal>,
    /// The entry's count of counted refusals since its latest release.
    pub count: u32,
    /// The reason journaled: the class word and the start's own words.
    pub reason: String,
}

/// An entry a counted refusal held at the journal's bound, with the reason
/// journaled: the class word and the start's own words.
#[derive(Debug)]
pub struct Held {
    pub claim: Claim,
    pub refusal: StartRefusal,
    pub count: u32,
    pub reason: String,
}

/// A run this pass started and did not hand to its driver: its link or its
/// `spawn` row did not land, or the dispatcher ended between them. The
/// next pass's reconciliation links and spawns it (decision 0095 ruling 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    pub claim: Claim,
    pub run: String,
}

/// A step `Contended` past its patience: reported. A contention on an
/// entry's claim, link or `spawn` row leaves no further entry claimed; a
/// pass-level one (reconcile, sweep, bound or judge) is reported and the
/// pass goes on where it can.
#[derive(Debug)]
pub struct Contended {
    pub subject: Subject,
    pub stage: Stage,
    pub error: StoreError,
}

/// A sweep that removed trees but could not record them: its report is
/// kept beside the refusal's words.
#[derive(Debug)]
pub struct SweepRefused {
    pub report: Swept,
    pub cause: String,
}

/// An entry admission judged waiting, with that judgment's reasons.
#[derive(Debug, PartialEq, Eq)]
pub struct Waiting {
    /// The entry the pass left waiting.
    pub entry: EntryId,
    /// The reasons admission gave for the wait.
    pub reasons: Vec<Reason>,
}

/// What one pass did. Nothing here is printed: the verb paints it (slice
/// 6b), and the next pass judges everything the report names again.
#[derive(Debug, Default)]
pub struct Passed {
    pub reconciled: Vec<Settled>,
    pub sweep: Option<SweepOutcome>,
    pub bound: Option<BoundOutcome>,
    pub admission_refused: Option<AdmissionError>,
    pub unstarted: Vec<Reason>,
    pub started: Vec<Started>,
    pub left: Vec<Left>,
    pub spawned: Vec<Spawning>,
    pub reclaimed: Vec<Reclaimed>,
    pub held: Vec<Held>,
    pub claims_refused: Vec<start::ClaimRefused>,
    pub contended: Vec<Contended>,
    /// The entries left waiting and their reasons, in queue order.
    pub waits: Vec<Waiting>,
    /// Entries admission judged held when the pass read the queue.
    pub held_entries: usize,
}

impl Passed {
    /// The number of entries left waiting, the length of [`Self::waits`].
    pub fn waiting(&self) -> usize {
        self.waits.len()
    }
}

/// Run one pass under the dispatcher's lock, with the machine `host` names
/// and the boundary tool search path `host_path`: reconcile, sweep, read
/// the bound, judge the queue and start each admitted entry, reporting what
/// it did. A typed [`Ending`] carries the report [`Ended::passed`].
/// When provided, use the run state of the invoking workspace, wherever
/// the journal lives.
pub fn pass_in<S, P, C>(
    store: &mut Store,
    dispatcher: &Dispatcher,
    host: &Host<'_>,
    host_path: OsString,
    host_secrets: &Path,
    seams: Seams<S, P, C>,
    workspace: Option<sweep::Workspace<'_>>,
) -> Result<Passed, Box<Ended>>
where
    S: FnMut() -> Result<(), Ending>,
    P: FnMut(&Spawn) -> Result<Spawned, SpawnFailed>,
    C: FnMut() -> bool,
{
    let watch = Watch {
        observe: |_| {},
        launch: crate::launch::start_with_host,
    };
    let context = PassContext {
        host,
        host_path,
        host_secrets,
        workspace,
    };
    let Seams {
        stands,
        spawn,
        mut claims,
    } = seams;
    let claims: &mut dyn FnMut() -> bool = &mut claims;
    let seams = Seams {
        stands,
        spawn,
        claims,
    };
    pass_with(store, dispatcher, context, seams, watch)
}

/// Host observations, per-host environment paths and workspace identity for
/// this pass, threaded into [`pass_with`] and [`run`] as one parameter object
/// (decision 0071 ruling 10): the boundary tool's `PATH`, the machine-wide
/// host secrets store derived once by `places::host_secrets` (#1461 L3), and
/// the invoking workspace's run state.
struct PassContext<'a> {
    host: &'a Host<'a>,
    host_path: OsString,
    host_secrets: &'a Path,
    workspace: Option<sweep::Workspace<'a>>,
}

/// The three pass seams behind trait-object references, shared across the
/// pass's internal steps so they do not repeat the closure bounds.
type DynSeams<'a> = Seams<
    &'a mut dyn FnMut() -> Result<(), Ending>,
    &'a mut dyn FnMut(&Spawn) -> Result<Spawned, SpawnFailed>,
    &'a mut dyn FnMut() -> bool,
>;

/// The private seams a test hands [`pass_with`]: `observe` records each
/// step's order, and `launch` starts each run, a fault in its place where
/// a test stands a refused start at the pass's own step.
struct Watch<O> {
    observe: O,
    launch: start::Launch,
}

/// [`Watch`] with its stage observer behind a trait-object reference.
type PassWatch<'a> = Watch<&'a mut dyn FnMut(Stage)>;

/// [`pass_in`], with the private seams of [`Watch`]: the tests that bind
/// ruling 1's fixed order and ruling 2's disposals, private so no
/// production consumer carries an observer or a fault.
fn pass_with<S, P, O>(
    store: &mut Store,
    dispatcher: &Dispatcher,
    context: PassContext<'_>,
    mut seams: PassSeams<'_, S, P>,
    mut watch: Watch<O>,
) -> Result<Passed, Box<Ended>>
where
    S: FnMut() -> Result<(), Ending>,
    P: FnMut(&Spawn) -> Result<Spawned, SpawnFailed>,
    O: FnMut(Stage),
{
    let mut passed = Passed::default();
    let mut seams: DynSeams<'_> = Seams {
        stands: &mut seams.stands,
        spawn: &mut seams.spawn,
        claims: seams.claims,
    };
    let mut watch: PassWatch<'_> = Watch {
        observe: &mut watch.observe,
        launch: watch.launch,
    };
    match run(
        store,
        dispatcher,
        context,
        &mut seams,
        &mut passed,
        &mut watch,
    ) {
        Ok(()) => Ok(passed),
        Err(ending) => Err(Box::new(Ended { ending, passed })),
    }
}

/// The pass's steps, keeping everything they did in `passed` so an ending
/// can carry it.
fn run(
    store: &mut Store,
    dispatcher: &Dispatcher,
    PassContext {
        host,
        host_path,
        host_secrets,
        workspace,
    }: PassContext<'_>,
    seams: &mut DynSeams<'_>,
    passed: &mut Passed,
    watch: &mut PassWatch<'_>,
) -> Result<(), Ending> {
    let observe = &mut *watch.observe;
    observe(Stage::Reconcile);
    if !reconcile_once(store, dispatcher, passed)? {
        return Ok(());
    }
    if !spawned_after_reconcile(store, dispatcher, passed, seams)? {
        return Ok(());
    }
    // 0106d spends an entry's retry budget here.
    observe(Stage::Sweep);
    sweep_once(store, dispatcher, passed, workspace)?;
    observe(Stage::Bound);
    let Some(bound) = read_bound(store, passed)? else {
        return Ok(());
    };
    observe(Stage::Judge);
    let Some((mut judged, unstarted, mut demand)) = judge_queue(store, dispatcher, host, passed)?
    else {
        return Ok(());
    };
    passed.unstarted = unstarted;
    let waits = record_waits(passed, &mut judged);
    let shared = start::Shared {
        bound,
        host_path: &host_path,
        host_secrets,
        launch: watch.launch,
    };
    let mut turns = TurnContext {
        demand: &mut demand,
        shared: &shared,
        passed,
        waits,
        observe,
    };
    start_turns(store, dispatcher, judged, seams, &mut turns)
}

/// The state a pass's turn-ordered start loop updates across candidates.
struct TurnContext<'a> {
    demand: &'a mut crate::admission::demand::Judge,
    shared: &'a start::Shared<'a>,
    passed: &'a mut Passed,
    waits: Vec<Option<Waiting>>,
    observe: &'a mut dyn FnMut(Stage),
}

fn start_turns(
    store: &mut Store,
    dispatcher: &Dispatcher,
    judged: Vec<Judged>,
    seams: &mut DynSeams<'_>,
    ctx: &mut TurnContext<'_>,
) -> Result<(), Ending> {
    let mut turns = TurnQueue::new(judged.into_iter().enumerate().map(|(index, judged)| {
        let Judged {
            entry,
            launch,
            room,
            ..
        } = judged;
        let realm = entry.realm.clone();
        let admitted = room.map(|room| {
            (
                index,
                start::Admitted {
                    entry,
                    launch,
                    room,
                },
            )
        });
        (realm, admitted)
    }));
    let mut stopped = false;
    let mut ending = None;
    while let Some((index, admitted)) =
        turns.next(|(_, admitted)| (admitted.entry.priority, admitted.entry.id))
    {
        let reservation = match ctx.demand.check(admitted.entry.id, admitted.room.recipe()) {
            Ok(reservation) => reservation,
            Err(unfit) => {
                ctx.waits[index] = Some(Waiting {
                    entry: admitted.entry.id,
                    reasons: vec![Reason::Demand(unfit)],
                });
                continue;
            }
        };
        if stopped {
            continue;
        }
        (ctx.observe)(Stage::Start);
        let left = &mut ctx.passed.left;
        match start::start(store, dispatcher, admitted, ctx.shared, seams, left) {
            Ok(outcome) => {
                let started = matches!(outcome, start::Outcome::Started(_));
                match record_start(ctx.passed, outcome) {
                    NextTurn::Advance => {
                        if started {
                            ctx.demand.commit(reservation);
                        }
                        turns.finish_turn();
                    }
                    NextTurn::Retain => {}
                    NextTurn::Stop => stopped = true,
                }
            }
            Err(err) => {
                ending = Some(err);
                stopped = true;
            }
        }
    }
    ctx.passed.waits.extend(ctx.waits.drain(..).flatten());
    if let Some(ending) = ending {
        return Err(ending);
    }
    Ok(())
}

/// Keep the queue's waits (by listing position) and held count from the
/// verdicts it already read, leaving slots for demand waits found during
/// the turn-ordered start loop.
fn record_waits(passed: &mut Passed, judged: &mut [Judged]) -> Vec<Option<Waiting>> {
    judged
        .iter_mut()
        .map(|judged| {
            let verdict = judged.verdict.take()?;
            match verdict.standing() {
                Standing::Waiting => Some(Waiting {
                    entry: judged.entry.id,
                    reasons: verdict.reasons,
                }),
                Standing::Held => {
                    passed.held_entries += 1;
                    None
                }
                Standing::Admissible => None,
            }
        })
        .collect()
}

/// Reconcile what a dispatcher left mid-start. A contention is reported and
/// claims nothing more this pass; a dispatcher or store refusal ends it.
fn reconcile_once(
    store: &mut Store,
    dispatcher: &Dispatcher,
    passed: &mut Passed,
) -> Result<bool, Ending> {
    match reconcile(store, dispatcher) {
        Ok(Ok(settled)) => {
            passed.reconciled = settled;
            Ok(true)
        }
        Ok(Err(error)) => Err(Ending::Dispatcher(error)),
        Err(error) => {
            store_refused(passed, error, Stage::Reconcile, Subject::Pass)?;
            Ok(false)
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum NextTurn {
    Advance,
    Retain,
    Stop,
}

/// Record a start and decide whether the realm still has its turn.
fn record_start(passed: &mut Passed, outcome: start::Outcome) -> NextTurn {
    match outcome {
        start::Outcome::Started(started) => passed.started.push(started),
        start::Outcome::Reclaimed(reclaimed) => passed.reclaimed.push(reclaimed),
        start::Outcome::Held(held) => passed.held.push(held),
        start::Outcome::ClaimRefused(refused) => {
            passed.claims_refused.push(refused);
            return NextTurn::Retain;
        }
        start::Outcome::Contended(contended) => {
            passed.contended.push(contended);
            return NextTurn::Stop;
        }
        start::Outcome::Admission(error) => {
            passed.admission_refused = Some(error);
            return NextTurn::Stop;
        }
        start::Outcome::Stopped => return NextTurn::Stop,
    }
    NextTurn::Advance
}

/// The runs reconciliation handed back to spawn: write each `spawn` row and
/// hand the run to the seam once, never twice (decision 0095 ruling 3). A
/// store refusal is reported or ends the pass, and every settled item is
/// kept in the report for the next pass.
fn spawned_after_reconcile<S, P>(
    store: &mut Store,
    dispatcher: &Dispatcher,
    passed: &mut Passed,
    seams: &mut PassSeams<'_, S, P>,
) -> Result<bool, Ending>
where
    S: FnMut() -> Result<(), Ending>,
    P: FnMut(&Spawn) -> Result<Spawned, SpawnFailed>,
{
    let generation = dispatcher.generation;
    let settled = std::mem::take(&mut passed.reconciled);
    let mut pending = settled.into_iter();
    while let Some(settled) = pending.next() {
        match settled {
            Settled::Reclaimed(claim) => passed.reconciled.push(Settled::Reclaimed(claim)),
            Settled::ToSpawn(claim, run) => {
                // A stand that ends keeps this item and every later one,
                // as a store refusal below does: `Ended` never drops them.
                if let Err(ending) = (seams.stands)() {
                    passed.reconciled.push(Settled::ToSpawn(claim, run));
                    passed.reconciled.extend(pending);
                    return Err(ending);
                }
                if let Err(error) =
                    store.queue_spawn(claim, generation, &start::spawn_reason(claim, &run))
                {
                    passed.reconciled.push(Settled::ToSpawn(claim, run));
                    passed.reconciled.extend(pending);
                    store_refused(
                        passed,
                        error,
                        Stage::Spawn,
                        Subject::Claim(claim.parts().0, claim),
                    )?;
                    return Ok(false);
                }
                let spawned = (seams.spawn)(&Spawn {
                    entry: claim.parts().0,
                    claim,
                    generation,
                    run: run.clone(),
                });
                passed.spawned.push(Spawning {
                    claim,
                    run: run.clone(),
                    spawned,
                });
                passed.reconciled.push(Settled::ToSpawn(claim, run));
            }
        }
    }
    Ok(true)
}

/// Run the sweep. Its record refusal keeps the report and the pass goes on;
/// a contended store refusal is reported and the pass goes on; any other
/// store or dispatcher refusal ends it.
fn sweep_once(
    store: &mut Store,
    dispatcher: &Dispatcher,
    passed: &mut Passed,
    workspace: Option<sweep::Workspace<'_>>,
) -> Result<(), Ending> {
    record_sweep(passed, sweep::pass_in(store, dispatcher, workspace))
}

/// Keep a sweep's report or its record refusal, and split a store refusal:
/// contention is reported and the pass goes on, and every other store error
/// ends the dispatcher.
fn record_sweep(passed: &mut Passed, swept: Result<Swept, SweepError>) -> Result<(), Ending> {
    match swept {
        Ok(swept) => passed.sweep = Some(SweepOutcome::Swept(swept)),
        Err(SweepError::Record { report, cause }) => {
            passed.sweep = Some(SweepOutcome::Refused(SweepRefused {
                report: *report,
                cause,
            }));
        }
        Err(SweepError::Dispatcher(error)) => return Err(Ending::Dispatcher(error)),
        Err(SweepError::Store(error)) => {
            store_refused(passed, error, Stage::Sweep, Subject::Pass)?;
        }
    }
    Ok(())
}

/// Read the journal's bound once. An unreadable bound is reported and
/// claims nothing this pass, and a contention is reported and does the
/// same; a newer holder or unknown queue storage ends the dispatcher.
fn read_bound(store: &mut Store, passed: &mut Passed) -> Result<Option<NonZeroU32>, Ending> {
    match store.dispatch_bound() {
        Ok(bound) => {
            passed.bound = Some(BoundOutcome::Read(bound));
            Ok(Some(bound))
        }
        Err(error) => bound_refused(passed, error),
    }
}

/// Split the store's refusal of a bound read: contention is reported and
/// claims nothing, a newer holder or unknown queue storage ends the
/// dispatcher, and a bound that does not read is reported as unreadable,
/// claiming nothing.
fn bound_refused(passed: &mut Passed, error: StoreError) -> Result<Option<NonZeroU32>, Ending> {
    match start::refused(error) {
        start::Refused::Contended(error) => {
            passed.contended.push(Contended {
                subject: Subject::Pass,
                stage: Stage::Bound,
                error,
            });
            Ok(None)
        }
        start::Refused::Fenced(generation) => Err(Ending::Fenced(generation)),
        start::Refused::QueueStorage(refusal) => Err(Ending::QueueStorage(refusal)),
        start::Refused::Store(error) => {
            passed.bound = Some(BoundOutcome::Unreadable(error));
            Ok(None)
        }
    }
}

/// Judge the queue as the operator word `dispatch`. A store refusal is
/// reported or ends the dispatcher; every other admission refusal is
/// reported and claims nothing this pass.
fn judge_queue(
    store: &mut Store,
    dispatcher: &Dispatcher,
    host: &Host<'_>,
    passed: &mut Passed,
) -> Result<Option<JudgedQueue>, Ending> {
    let reason = format!(
        "dispatch generation {} judges the queue",
        dispatcher.generation.0
    );
    let by = Attribution {
        operator: "dispatch",
        reason: &reason,
    };
    match admission::judge_for_dispatch(store, host, by) {
        Ok(judged) => Ok(Some(judged)),
        Err(error) => match start::admission_refused(error) {
            start::AdmissionRefused::Store(error) => {
                store_refused(passed, error, Stage::Judge, Subject::Pass)?;
                Ok(None)
            }
            start::AdmissionRefused::Other(error) => {
                passed.admission_refused = Some(error);
                Ok(None)
            }
        },
    }
}

/// Report a store refusal, or end the dispatcher: contention is reported
/// and claims nothing more; a newer holder, unknown queue storage and every
/// other store error end it.
fn store_refused(
    passed: &mut Passed,
    error: StoreError,
    stage: Stage,
    subject: Subject,
) -> Result<(), Ending> {
    match start::refused(error) {
        start::Refused::Contended(error) => {
            passed.contended.push(Contended {
                subject,
                stage,
                error,
            });
            Ok(())
        }
        start::Refused::Fenced(generation) => Err(Ending::Fenced(generation)),
        start::Refused::QueueStorage(refusal) => Err(Ending::QueueStorage(refusal)),
        start::Refused::Store(error) => Err(Ending::Store(error)),
    }
}

#[cfg(test)]
pub(crate) mod tests;
