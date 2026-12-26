//! Backend-agnostic queue dispatch pass over [`DynJournal`] (`#1455` Slice 2B,
//! decision 0131 R1–R6, decision 0095 R2–R3, decision 0148).
//!
//! Under a real per-store dispatch lock ([`PortDispatcher`]), reconciles any
//! stranded `launching` entries (adopting runs that carry both the entry and
//! its claim generation, or reclaiming dead claims) and any linked `claimed`
//! entries whose `Running` run has no live driver lock, durably latches realm
//! drift on waiting entries, syncs pending peer cooldowns, screens pending
//! entries through the full fail-closed admission judge (waits,
//! `candidate.cooling`, `--dispatch` hold, realm drift/latches, and host
//! run/provider/route/boxed ceilings + disk floors), starts each admitted
//! launch with a manifest `queue_entry` stamp and claim lease fence, adopts
//! runs that committed before a trailing error (`ProjectionLag`), links or
//! counts/holds failed starts without wedging later entries, and hands each
//! started run to `on_started`.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use brokkr_store::ports::{
    lease_text, ClaimCandidate, ClaimOutcome, ClaimRequest, Claimed, DynJournal, Judgement,
};
use brokkr_store::{
    Attribution, Disposal, EntryId, EntryState, Generation, QueueEntry, StoreError,
};

use super::lock::{take_port_dispatch, PortDispatcher};
use crate::admission::capacity::{admit_port_entry, live_run_of, port_live_runs, Live};
use crate::admission::Host;
use crate::engine::journal::now_rfc3339;
use crate::engine::EngineError;
use crate::launch::{self, LaunchError, QueuedLaunch};
use crate::run_lock::{self, RunLockError};
use crate::Engine;

/// Default counted start-refusal bound before a failing port queue entry is
/// placed `held`, matching monolithic SQLite's default bound (decision 0095).
pub const DEFAULT_PORT_BOUND: NonZeroU32 = NonZeroU32::new(3).expect("3 is non-zero");

/// One entry started (or adopted during reconciliation) and linked during a
/// port dispatch pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortStarted {
    pub entry: EntryId,
    pub run_id: String,
    pub generation: Generation,
}

/// One claimed entry whose start failed and was reclaimed to pending or held
/// once counted refusals reached the bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortReclaimed {
    pub entry: EntryId,
    pub reason: String,
    pub held: bool,
}

/// Summary of one backend-agnostic dispatch pass over [`DynJournal`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortPassReport {
    pub generation: Generation,
    pub started: Vec<PortStarted>,
    pub adopted: Vec<PortStarted>,
    pub reconciled_reclaimed: Vec<EntryId>,
    pub reclaimed: Vec<PortReclaimed>,
    pub deferred: usize,
}

/// Parameters for [`port_pass`] and [`port_pass_held`] (decision 0071 R10).
pub struct PortPassRequest<'a> {
    pub local_path: Option<PathBuf>,
    pub host_path: OsString,
    pub host: Option<&'a Host<'a>>,
    pub bound: NonZeroU32,
}

impl<'a> PortPassRequest<'a> {
    /// Construct a request with the default failure hold bound.
    pub fn new(
        local_path: Option<PathBuf>,
        host_path: OsString,
        host: Option<&'a Host<'a>>,
    ) -> Self {
        Self {
            local_path,
            host_path,
            host,
            bound: DEFAULT_PORT_BOUND,
        }
    }
}

/// Find the run in `journal` whose manifest carries both `queue_entry.entry ==
/// entry.0` and `queue_entry.claim == expected_claim.0` AND whose local
/// [`EventLog::run_claim_lease`] provenance matches `expected_lease` (preventing
/// runs imported from unrelated queues from hijacking local stranded entries;
/// decision 0148).
fn find_run_carrying_entry(
    journal: &DynJournal,
    entry: EntryId,
    expected_lease: &str,
    expected_claim: Generation,
) -> Result<Option<String>, StoreError> {
    for run_id in journal.event_log().list_run_ids()? {
        if journal.event_log().run_claim_lease(&run_id)?.as_deref() != Some(expected_lease) {
            continue;
        }
        let manifest = journal.manifest(&run_id)?;
        let carried_entry = manifest
            .pointer("/queue_entry/entry")
            .and_then(serde_json::Value::as_i64);
        let carried_claim = manifest
            .pointer("/queue_entry/claim")
            .and_then(serde_json::Value::as_i64);
        if (carried_entry, carried_claim) == (Some(entry.0), Some(expected_claim.0)) {
            return Ok(Some(run_id));
        }
    }
    Ok(None)
}

/// Whether linked `run_id` is still `Running` and currently has no live driver
/// holding its run lock (meaning the previous dispatcher crashed or failed
/// before spawning a driver; decision 0095 ruling 3).
fn needs_driver_recovery(
    journal: &DynJournal,
    local_path: Option<&Path>,
    run_id: &str,
) -> Result<bool, EngineError> {
    let events = match journal.load_verified(run_id) {
        Ok(events) => events,
        Err(StoreError::RunNotFound(_)) => return Ok(false),
        Err(err) => return Err(err.into()),
    };
    let state = brokkr_core::fold::fold(&events)?;
    if !matches!(state.run, brokkr_core::fold::Run::Running(_)) {
        return Ok(false);
    }
    match run_lock::take_for_journal(journal, local_path, run_id) {
        Ok(lock) => {
            drop(lock);
            Ok(true)
        }
        Err(EngineError::RunLock(RunLockError::Driven { .. })) => Ok(false),
        Err(err) => Err(err),
    }
}

/// Reconcile any stranded `launching` entries and any linked `claimed` entries
/// whose `Running` run has no live driver (decision 0095 ruling 3).
fn reconcile_port(
    journal: &DynJournal,
    dispatcher: &PortDispatcher,
    local_path: Option<&Path>,
    entries: &[QueueEntry],
) -> Result<(Vec<PortStarted>, Vec<EntryId>), LaunchError> {
    let mut adopted = Vec::new();
    let mut reclaimed = Vec::new();
    let (worker, generation) = (dispatcher.worker.as_str(), dispatcher.generation);
    for entry in entries {
        match entry.state {
            EntryState::Launching => reconcile_launching_entry(
                journal,
                entry.id,
                worker,
                generation,
                &mut adopted,
                &mut reclaimed,
            )?,
            EntryState::Claimed { ref run, .. } => {
                if let Some(started) =
                    reconcile_claimed_entry(journal, local_path, entry.id, run, worker, generation)?
                {
                    adopted.push(started);
                }
            }
            EntryState::Queued | EntryState::Held | EntryState::Dropped => {}
        }
    }
    Ok((adopted, reclaimed))
}

fn reconcile_launching_entry(
    journal: &DynJournal,
    entry_id: EntryId,
    worker: &str,
    generation: Generation,
    adopted: &mut Vec<PortStarted>,
    reclaimed: &mut Vec<EntryId>,
) -> Result<(), LaunchError> {
    let coord = journal.coordination();
    let found = match coord.queue_entry_claim_lease(entry_id)? {
        Some((lease, g)) => {
            find_run_carrying_entry(journal, entry_id, &lease, g)?.map(|run_id| (run_id, g))
        }
        None => None,
    };
    if let Some((run_id, _matched_gen)) = found {
        let reason = format!(
            "reconciled: run '{run_id}' carries entry {}; adopted without relaunch",
            entry_id.0
        );
        coord.queue_reconcile_link(entry_id, worker, generation, &run_id, &reason)?;
        adopted.push(PortStarted {
            entry: entry_id,
            run_id,
            generation,
        });
    } else {
        let reason = format!(
            "reconciled: no run carries stranded launching entry {}; reclaimed",
            entry_id.0
        );
        coord.queue_reconcile_reclaim(entry_id, worker, generation, &reason)?;
        reclaimed.push(entry_id);
    }
    Ok(())
}

fn reconcile_claimed_entry(
    journal: &DynJournal,
    local_path: Option<&Path>,
    entry_id: EntryId,
    run: &str,
    worker: &str,
    generation: Generation,
) -> Result<Option<PortStarted>, LaunchError> {
    let coord = journal.coordination();
    if coord.queue_entry_spawned(entry_id)? || !needs_driver_recovery(journal, local_path, run)? {
        return Ok(None);
    }
    let adopting_lease = lease_text(worker, generation);
    let active_gen = match coord.queue_entry_claim_lease(entry_id)? {
        Some((lease, rec_gen)) if lease != adopting_lease => {
            let reason = format!(
                "reconciled: adopting unspawned run '{run}' of entry {} from claim {}",
                entry_id.0, rec_gen.0
            );
            coord.queue_adopt_port(entry_id, worker, generation, &lease, &reason)?;
            generation
        }
        Some((_, rec_gen)) => rec_gen,
        None => generation,
    };
    Ok(Some(PortStarted {
        entry: entry_id,
        run_id: run.to_string(),
        generation: active_gen,
    }))
}

/// Durably latch any unlatched (or moved) realm-map drift on waiting entries
/// before claiming (decision 0068; `#430`).
fn latch_port_realm_drift(
    journal: &DynJournal,
    worker: &str,
    entries: &[QueueEntry],
) -> Result<(), StoreError> {
    let by = Attribution {
        operator: worker,
        reason: "realm drift latched during port dispatch",
    };
    for entry in entries {
        if !matches!(entry.state, EntryState::Queued | EntryState::Held) {
            continue;
        }
        let Ok(launch) = QueuedLaunch::decode(&entry.payload) else {
            continue;
        };
        if let Some(finding) = crate::admission::port_realm_latch(entry, &launch) {
            let latched = journal
                .coordination()
                .queue_latch(entry.id, &finding, entry.seen(), by);
            latched_or_lost(latched)?;
        }
    }
    Ok(())
}

/// A latch the pass lost because its entry left the queue, was claimed or
/// moved its pin since the pass listed it is no error: the next pass reads
/// the entry afresh. Any other refusal fails the pass closed.
pub(super) fn latched_or_lost(latched: Result<(), StoreError>) -> Result<(), StoreError> {
    match latched {
        Err(err) if !err.is_benign_latch_refusal() => Err(err),
        _ => Ok(()),
    }
}

/// Full backend-agnostic admission judge (decision 0131 R2): enforces waits,
/// `--dispatch` hold, realm-drift latches, `candidate.cooling`, and host
/// capacity (run/provider/route/boxed ceilings and disk floors), failing closed
/// on `Capacity::Unmeasured`.
fn judge_candidate(
    journal: &DynJournal,
    live: &mut Option<Vec<Live>>,
    census_err: &mut Option<EngineError>,
    candidate: &ClaimCandidate<'_>,
    req: &PortPassRequest<'_>,
    tried: &BTreeSet<EntryId>,
) -> Judgement {
    if census_err.is_some() || tried.contains(&candidate.id) {
        return Judgement::Defer;
    }
    for awaited in candidate.waits {
        let events = match awaited.state.run() {
            Some(run) => match journal.load_verified(run) {
                Ok(events) => events,
                Err(_) => return Judgement::Defer,
            },
            None => Vec::new(),
        };
        if !crate::admission::wait_holds(awaited.wait, awaited.state.clone(), &events) {
            return Judgement::Defer;
        }
    }
    let Ok(queued) = QueuedLaunch::decode(candidate.payload) else {
        // Admit undecodable payloads so `start_claimed_entry` fails and
        // `queue_fail_port` counts/holds them instead of spinning forever.
        return Judgement::Admit;
    };
    if queued.dispatch.is_some() {
        return Judgement::Defer;
    }
    match crate::admission::check_realm(&queued) {
        crate::admission::RealmCheck::Stands => {}
        crate::admission::RealmCheck::Drifted(finding) => {
            return Judgement::Latch(finding);
        }
        crate::admission::RealmCheck::Unreadable => return Judgement::Defer,
    }
    let live_slice: &[Live] = if req.host.is_some() {
        if live.is_none() {
            match port_live_runs(journal) {
                Ok(runs) => *live = Some(runs),
                Err(err) => {
                    *census_err = Some(err);
                    return Judgement::Defer;
                }
            }
        }
        live.as_deref().unwrap_or(&[])
    } else {
        &[]
    };
    if admit_port_entry(
        live_slice,
        &queued,
        candidate.cooling,
        req.host,
        req.local_path.as_deref(),
    )
    .is_err()
    {
        return Judgement::Defer;
    }
    Judgement::Admit
}

fn start_claimed_entry(
    claimed: &Claimed,
    dispatcher: &PortDispatcher,
    req: &PortPassRequest<'_>,
    open_run_journal: &mut dyn FnMut() -> Result<DynJournal, StoreError>,
    notice: &mut dyn FnMut(&str),
) -> Result<Engine, LaunchError> {
    let queued = QueuedLaunch::decode(&claimed.payload)?;
    let placeholder_journal = req
        .local_path
        .clone()
        .unwrap_or_else(|| PathBuf::from("port-journal"));
    let (launch_req, new_run) = queued.rebuild(placeholder_journal, req.host_path.clone())?;
    let run_journal = open_run_journal()?;
    launch::start_claimed_in_journal(
        launch_req,
        new_run,
        run_journal,
        req.local_path.clone(),
        (claimed.id, &dispatcher.worker, dispatcher.generation),
        notice,
    )
}

type PortHooks<'a> = (
    &'a mut dyn FnMut() -> Result<DynJournal, StoreError>,
    &'a mut dyn FnMut(&PortStarted, Engine) -> Result<(), LaunchError>,
    &'a mut dyn FnMut(&str),
);

struct PassAcc {
    live: Option<Vec<Live>>,
    started: Vec<PortStarted>,
    adopted: Vec<PortStarted>,
    reclaimed: Vec<PortReclaimed>,
    tried: BTreeSet<EntryId>,
}

fn settle_claimed(
    journal: &DynJournal,
    dispatcher: &PortDispatcher,
    req: &PortPassRequest<'_>,
    claimed: &Claimed,
    acc: &mut PassAcc,
    (open_run_journal, on_started, notice): PortHooks<'_>,
) -> Result<(), LaunchError> {
    let (worker, gen) = (dispatcher.worker.as_str(), dispatcher.generation);
    match start_claimed_entry(claimed, dispatcher, req, open_run_journal, notice) {
        Ok(mut engine) => {
            let run_id = engine.run_id.clone();
            // Release the run lock before handing off or linking so
            // a detached driver process can acquire it.
            engine.release_run_lock_for_handoff();
            let linked = journal.coordination().queue_link_port(
                claimed.id,
                worker,
                gen,
                &run_id,
                "linked by port dispatcher",
            );
            linked?;
            if let Some(live) = &mut acc.live {
                live.push(live_run_of(journal, run_id.clone())?);
            }
            let info = PortStarted {
                entry: claimed.id,
                run_id,
                generation: gen,
            };
            on_started(&info, engine)?;
            acc.started.push(info);
        }
        Err(err) => {
            // If `run/started` already committed before a trailing error
            // (such as `ProjectionLag`), adopt and link the committed run
            // rather than reclaiming the entry for a duplicate launch
            // (decision 0068 ruling 7).
            let expected_lease = lease_text(worker, gen);
            if let Some(run_id) =
                find_run_carrying_entry(journal, claimed.id, &expected_lease, gen)?
            {
                let linked = journal.coordination().queue_link_port(
                    claimed.id,
                    worker,
                    gen,
                    &run_id,
                    "adopted after post-commit start error",
                );
                linked?;
                if let Some(live) = &mut acc.live {
                    live.push(live_run_of(journal, run_id.clone())?);
                }
                acc.adopted.push(PortStarted {
                    entry: claimed.id,
                    run_id,
                    generation: gen,
                });
                return Ok(());
            }
            let reason = err.to_string();
            let refused = super::start::counted_refusal(err);
            let disposal = journal
                .coordination()
                .queue_fail_port(claimed.id, worker, gen, refused, req.bound, &reason)?;
            let held = matches!(disposal, Disposal::Held(_, _));
            acc.reclaimed.push(PortReclaimed {
                entry: claimed.id,
                reason,
                held,
            });
            acc.tried.insert(claimed.id);
        }
    }
    Ok(())
}

/// Run one dispatch pass over `journal` while holding `dispatcher`'s per-store
/// dispatch lock, generation, and unique worker token.
pub fn port_pass_held(
    journal: &DynJournal,
    dispatcher: &PortDispatcher,
    req: &PortPassRequest<'_>,
    mut open_run_journal: impl FnMut() -> Result<DynJournal, StoreError>,
    mut on_started: impl FnMut(&PortStarted, Engine) -> Result<(), LaunchError>,
    notice: &mut dyn FnMut(&str),
) -> Result<PortPassReport, LaunchError> {
    port_pass_held_dyn(
        journal,
        dispatcher,
        req,
        (&mut open_run_journal, &mut on_started, notice),
    )
}

fn port_pass_held_dyn(
    journal: &DynJournal,
    dispatcher: &PortDispatcher,
    req: &PortPassRequest<'_>,
    (open_run_journal, on_started, notice): PortHooks<'_>,
) -> Result<PortPassReport, LaunchError> {
    dispatcher.guarded(|| {
        run_port_pass_held(
            journal,
            dispatcher,
            req,
            (open_run_journal, on_started, notice),
        )
    })
}

fn run_port_pass_held(
    journal: &DynJournal,
    dispatcher: &PortDispatcher,
    req: &PortPassRequest<'_>,
    (open_run_journal, on_started, notice): PortHooks<'_>,
) -> Result<PortPassReport, LaunchError> {
    let entries = journal.coordination().list_queue()?;
    let (adopted, reconciled_reclaimed) =
        reconcile_port(journal, dispatcher, req.local_path.as_deref(), &entries)?;
    latch_port_realm_drift(journal, &dispatcher.worker, &entries)?;
    let _ = journal.sync_pending_cooldowns()?;
    let mut acc = PassAcc {
        live: None,
        started: Vec::new(),
        adopted,
        reclaimed: Vec::new(),
        tried: BTreeSet::new(),
    };
    let mut deferred = 0usize;
    loop {
        let now = now_rfc3339();
        let ask = ClaimRequest {
            worker: &dispatcher.worker,
            generation: dispatcher.generation,
            now: &now,
        };
        let mut census_err = None;
        let outcome = {
            let mut judge = |candidate: &ClaimCandidate<'_>| {
                judge_candidate(
                    journal,
                    &mut acc.live,
                    &mut census_err,
                    candidate,
                    req,
                    &acc.tried,
                )
            };
            journal.coordination().claim_next(&ask, &mut judge)?
        };
        if let Some(err) = census_err {
            return Err(err.into());
        }
        match outcome {
            ClaimOutcome::Empty => break,
            ClaimOutcome::Deferred { judged } => {
                deferred = judged as usize;
                break;
            }
            ClaimOutcome::Claimed(claimed) => {
                settle_claimed(
                    journal,
                    dispatcher,
                    req,
                    &claimed,
                    &mut acc,
                    (open_run_journal, on_started, notice),
                )?;
            }
        }
    }
    Ok(PortPassReport {
        generation: dispatcher.generation,
        started: acc.started,
        adopted: acc.adopted,
        reconciled_reclaimed,
        reclaimed: acc.reclaimed,
        deferred,
    })
}

/// Acquire a per-store dispatch lock and run one dispatch pass over `journal`.
pub fn port_pass(
    journal: &DynJournal,
    req: &PortPassRequest<'_>,
    open_run_journal: impl FnMut() -> Result<DynJournal, StoreError>,
    on_started: impl FnMut(&PortStarted, Engine) -> Result<(), LaunchError>,
    notice: &mut dyn FnMut(&str),
) -> Result<PortPassReport, LaunchError> {
    let dispatcher = match take_port_dispatch(journal, req.local_path.as_deref())? {
        Ok(dispatcher) => dispatcher,
        Err(refused) => {
            return Err(LaunchError::Store(StoreError::Io(std::io::Error::other(
                refused.to_string(),
            ))));
        }
    };
    port_pass_held(
        journal,
        &dispatcher,
        req,
        open_run_journal,
        on_started,
        notice,
    )
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use brokkr_core::envelope::EventEnvelope;
    use brokkr_store::ports::{
        EventLog, FsEventLog, SqliteCoordinationStore, SqliteProjectionStore,
    };
    use brokkr_store::NewEntry;
    use serde_json::{json, Value};

    use super::*;
    use crate::admission::capacity::tests::Fixture;

    struct CensusSpyLog {
        inner: FsEventLog,
        list_calls: Arc<AtomicUsize>,
        read_calls: Arc<AtomicUsize>,
    }

    impl EventLog for CensusSpyLog {
        fn create_run(&self, run_id: &str, manifest: &Value) -> Result<(), StoreError> {
            self.inner.create_run(run_id, manifest)
        }
        fn create_run_with_events(
            &self,
            run_id: &str,
            manifest: &Value,
            envelopes: &[EventEnvelope],
        ) -> Result<(), StoreError> {
            self.inner
                .create_run_with_events(run_id, manifest, envelopes)
        }
        fn append_envelopes(
            &self,
            run_id: &str,
            expected_head: (u64, &str),
            envelopes: &[EventEnvelope],
        ) -> Result<(), StoreError> {
            self.inner
                .append_envelopes(run_id, expected_head, envelopes)
        }
        fn import_run_stream(
            &self,
            run_id: &str,
            manifest: &Value,
            envelopes: &[EventEnvelope],
        ) -> Result<(), StoreError> {
            self.inner.import_run_stream(run_id, manifest, envelopes)
        }
        fn head(&self, run_id: &str) -> Result<(u64, String), StoreError> {
            self.inner.head(run_id)
        }
        fn read_stream(
            &self,
            run_id: &str,
            from_seq: u64,
        ) -> Result<Vec<EventEnvelope>, StoreError> {
            self.read_calls.fetch_add(1, Ordering::SeqCst);
            self.inner.read_stream(run_id, from_seq)
        }
        fn manifest(&self, run_id: &str) -> Result<Value, StoreError> {
            self.inner.manifest(run_id)
        }
        fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
            self.list_calls.fetch_add(1, Ordering::SeqCst);
            self.inner.list_run_ids()
        }
    }

    fn open_journal(root: &Path, log: Box<dyn EventLog + Send>) -> DynJournal {
        DynJournal::new(
            log,
            Box::new(SqliteProjectionStore::open(root.join("index.db")).unwrap()),
            Box::new(SqliteCoordinationStore::open(root.join("queue.db")).unwrap()),
        )
        .unwrap()
    }

    fn spy_harness(root: &Path) -> (PathBuf, DynJournal, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let store_root = root.join("port-store");
        let list_calls = Arc::new(AtomicUsize::new(0));
        let read_calls = Arc::new(AtomicUsize::new(0));
        let log = CensusSpyLog {
            inner: FsEventLog::open(store_root.join("runs")).unwrap(),
            list_calls: Arc::clone(&list_calls),
            read_calls: Arc::clone(&read_calls),
        };
        let journal = open_journal(&store_root, Box::new(log));
        (store_root, journal, list_calls, read_calls)
    }

    fn run_census_pass(
        dir: &Path,
        store_root: &Path,
        journal: &DynJournal,
        runs_ceiling: u32,
    ) -> PortPassReport {
        let dispatcher = take_port_dispatch(journal, Some(store_root))
            .unwrap()
            .unwrap();
        let host_file = dir.join("host.json");
        let body = json!({
            "schema": "forge.host/v4",
            "providers": { "alpha": { "ceiling": 4 } },
            "floors": [{ "place": "temp", "floor_bytes": 1 }],
            "boxed_builds": { "ceiling": 2 },
            "runs": { "ceiling": runs_ceiling },
        });
        std::fs::write(&host_file, serde_json::to_vec(&body).unwrap()).unwrap();
        let free_ok = |_: &Path| Ok(1024 * 1024);
        let host = Host {
            file: &host_file,
            temp: dir,
            free: &free_ok,
            machine: None,
        };
        let req =
            PortPassRequest::new(Some(store_root.to_path_buf()), OsString::new(), Some(&host));
        let mut noop = |_: &str| {};
        port_pass_held(
            journal,
            &dispatcher,
            &req,
            || {
                let log = Box::new(FsEventLog::open(store_root.join("runs")).unwrap());
                Ok(open_journal(store_root, log))
            },
            |_, _| Ok(()),
            &mut noop,
        )
        .unwrap()
    }

    #[test]
    fn empty_queue_skips_live_run_census() {
        let dir = tempfile::tempdir().unwrap();
        let (store_root, journal, list_calls, read_calls) = spy_harness(dir.path());

        // Seed an existing run in the log so an eager census would list and load it.
        journal
            .event_log()
            .create_run("existing-run", &json!({ "schema": "run-manifest/v14" }))
            .unwrap();

        let report = run_census_pass(dir.path(), &store_root, &journal, 1);
        assert!(report.started.is_empty());
        assert_eq!(report.deferred, 0);
        assert_eq!(list_calls.load(Ordering::SeqCst), 0);
        assert_eq!(read_calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn queued_candidate_runs_census_once_and_enforces_capacity() {
        let fixture = Fixture::new();
        let (store_root, journal, list_calls, _read_calls) = spy_harness(&fixture.root);

        let payload = fixture.launch_in("bundle").encode().unwrap();
        let e1 = journal
            .coordination()
            .enqueue(
                &NewEntry {
                    payload: &payload,
                    priority: 20,
                    waits: &[],
                },
                "2026-12-26T00:00:01Z",
            )
            .unwrap();
        let e2 = journal
            .coordination()
            .enqueue(
                &NewEntry {
                    payload: &payload,
                    priority: 10,
                    waits: &[],
                },
                "2026-12-26T00:00:02Z",
            )
            .unwrap();

        let report = run_census_pass(&fixture.root, &store_root, &journal, 1);
        assert_eq!(report.started.len(), 1);
        assert_eq!(report.started[0].entry, e1);
        assert_eq!(report.deferred, 1);
        assert_eq!(list_calls.load(Ordering::SeqCst), 1);
        assert!(matches!(
            journal.coordination().queue_entry(e1).unwrap().state,
            EntryState::Claimed { .. }
        ));
        assert_eq!(
            journal.coordination().queue_entry(e2).unwrap().state,
            EntryState::Queued
        );
    }
}
