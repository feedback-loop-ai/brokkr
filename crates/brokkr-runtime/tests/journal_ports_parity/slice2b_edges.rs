//! Slice 2B edge-case and fail-closed coverage tests for `brokkr-runtime` ports.

use std::collections::BTreeMap;
use std::fs;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use brokkr_core::ending::Ending;
use brokkr_core::envelope::EventType;
use brokkr_core::fold::OperatorCommand;
use brokkr_core::EventEnvelope;
use brokkr_runtime::admission::Host;
use brokkr_runtime::dispatch::{
    port_pass, port_pass_held, take_port_dispatch, DispatcherError, PortPassRequest,
};
use brokkr_runtime::launch::{self, QueuedLaunch};
use brokkr_runtime::{
    conclude_in_journal, operator_classify_in_journal, operator_command_in_journal,
    operator_repair_in_journal, operator_supersede_in_journal, Cause, CitedStore, ConcludeRefusal,
    EngineError, Named, Repair, Supersede,
};
use brokkr_store::ports::{
    ClaimOutcome, ClaimRequest, CoordinationStore, DynJournal, EventLog, FsEventLog, Judge,
    NewEvent, OffsetDateTime, PortLock, PortLockOutcome, ProjectionStore, SqliteCoordinationStore,
    SqliteProjectionStore,
};
use brokkr_store::{
    Cooldown, CooldownRound, Disposal, EffectLifts, EntryId, Generation, HeldProbe, LiftGrant,
    NewEntry, ProbeHold, QueueEntry, RoundAppend, StartRefusal, Store, StoreError,
};
use serde_json::{json, Value};

use crate::in_own_home::own_home;

use super::{launch_req, new_run, open_fs_journal, write_parity_bundle};

#[derive(Clone, Copy)]
pub(super) enum LockBehavior {
    Acquire,
    Contended,
    LocalFilesystem,
    Error,
}

type OneShotHook = std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>;

pub(super) struct RemoteLockCoord {
    pub(super) inner: SqliteCoordinationStore,
    pub(super) run_lock: LockBehavior,
    pub(super) dispatch_lock: LockBehavior,
    pub(super) fail_lease_stands: bool,
    pub(super) disable_lifts: bool,
    pub(super) hide_claim_gen: bool,
    pub(super) apply_calls: Option<Arc<AtomicUsize>>,
    pub(super) before_claim: OneShotHook,
    pub(super) before_clear_fence: OneShotHook,
    pub(super) after_claim: OneShotHook,
    pub(super) after_cooldown_rounds: OneShotHook,
    pub(super) cooldown_apply: CooldownApplyMode,
}

#[derive(Clone, Copy)]
pub(super) enum CooldownApplyMode {
    Normal,
    PreMaterialize,
}

impl RemoteLockCoord {
    pub(super) fn local(inner: SqliteCoordinationStore) -> Self {
        Self {
            inner,
            run_lock: LockBehavior::LocalFilesystem,
            dispatch_lock: LockBehavior::LocalFilesystem,
            fail_lease_stands: false,
            disable_lifts: false,
            hide_claim_gen: false,
            apply_calls: None,
            before_claim: std::sync::Mutex::new(None),
            before_clear_fence: std::sync::Mutex::new(None),
            after_claim: std::sync::Mutex::new(None),
            after_cooldown_rounds: std::sync::Mutex::new(None),
            cooldown_apply: CooldownApplyMode::Normal,
        }
    }

    pub(super) fn with_run_lock(mut self, behavior: LockBehavior) -> Self {
        self.run_lock = behavior;
        self
    }

    pub(super) fn with_disable_lifts(mut self) -> Self {
        self.disable_lifts = true;
        self
    }

    pub(super) fn with_hide_claim_gen(mut self) -> Self {
        self.hide_claim_gen = true;
        self
    }

    pub(super) fn with_apply_calls(mut self, counter: Arc<AtomicUsize>) -> Self {
        self.apply_calls = Some(counter);
        self
    }

    pub(super) fn with_before_claim(self, f: impl FnOnce() + Send + 'static) -> Self {
        *self.before_claim.lock().unwrap() = Some(Box::new(f));
        self
    }

    pub(super) fn with_before_clear_fence(self, f: impl FnOnce() + Send + 'static) -> Self {
        *self.before_clear_fence.lock().unwrap() = Some(Box::new(f));
        self
    }

    pub(super) fn with_after_claim(self, f: impl FnOnce() + Send + 'static) -> Self {
        *self.after_claim.lock().unwrap() = Some(Box::new(f));
        self
    }

    pub(super) fn with_after_cooldown_rounds(self, f: impl FnOnce() + Send + 'static) -> Self {
        *self.after_cooldown_rounds.lock().unwrap() = Some(Box::new(f));
        self
    }

    pub(super) fn with_pre_materialize_cooldowns(mut self) -> Self {
        self.cooldown_apply = CooldownApplyMode::PreMaterialize;
        self
    }
    fn lock_outcome(behavior: LockBehavior) -> Result<PortLockOutcome, StoreError> {
        match behavior {
            LockBehavior::Acquire => Ok(PortLockOutcome::Acquired(PortLock::new(|| {}))),
            LockBehavior::Contended => Ok(PortLockOutcome::Contended),
            LockBehavior::LocalFilesystem => Ok(PortLockOutcome::LocalFilesystem),
            LockBehavior::Error => {
                Err(StoreError::Io(std::io::Error::other("injected lock error")))
            }
        }
    }
}

impl CoordinationStore for RemoteLockCoord {
    fn enqueue(&self, entry: &NewEntry<'_>, now: &str) -> Result<EntryId, StoreError> {
        self.inner.enqueue(entry, now)
    }
    fn list_queue(&self) -> Result<Vec<QueueEntry>, StoreError> {
        self.inner.list_queue()
    }
    fn active_cooldowns(&self, now: &str) -> Result<Vec<Cooldown>, StoreError> {
        self.inner.active_cooldowns(now)
    }
    fn apply_cooldowns(
        &self,
        run_id: &str,
        envelopes: &[EventEnvelope],
    ) -> Result<u64, StoreError> {
        if let Some(c) = &self.apply_calls {
            c.fetch_add(1, Ordering::SeqCst);
        }
        self.inner.apply_cooldowns(run_id, envelopes)
    }
    fn claim_next(
        &self,
        ask: &ClaimRequest<'_>,
        judge: Judge<'_>,
    ) -> Result<ClaimOutcome, StoreError> {
        if let Some(hook) = self.before_claim.lock().unwrap().take() {
            hook();
        }
        let res = self.inner.claim_next(ask, judge);
        let hook = self.after_claim.lock().unwrap().take();
        if let Some(f) = hook {
            f();
        }
        res
    }
    fn dispatch_hold(&self, pid: u32) -> Result<Generation, StoreError> {
        self.inner.dispatch_hold(pid)
    }
    fn dispatch_holder(&self) -> Result<Option<(Generation, u32, String)>, StoreError> {
        self.inner.dispatch_holder()
    }
    fn queue_entry(&self, id: EntryId) -> Result<QueueEntry, StoreError> {
        self.inner.queue_entry(id)
    }
    fn queue_link_port(
        &self,
        e: EntryId,
        w: &str,
        g: Generation,
        r: &str,
        why: &str,
    ) -> Result<(), StoreError> {
        self.inner.queue_link_port(e, w, g, r, why)
    }
    fn queue_reclaim_port(
        &self,
        e: EntryId,
        w: &str,
        g: Generation,
        why: &str,
    ) -> Result<(), StoreError> {
        self.inner.queue_reclaim_port(e, w, g, why)
    }
    fn claim_lease_stands(&self, e: EntryId, w: &str, g: Generation) -> Result<bool, StoreError> {
        if self.fail_lease_stands {
            return Ok(false);
        }
        self.inner.claim_lease_stands(e, w, g)
    }
    fn queue_reconcile_link(
        &self,
        e: EntryId,
        w: &str,
        g: Generation,
        r: &str,
        why: &str,
    ) -> Result<(), StoreError> {
        self.inner.queue_reconcile_link(e, w, g, r, why)
    }
    fn queue_reconcile_reclaim(
        &self,
        e: EntryId,
        w: &str,
        g: Generation,
        why: &str,
    ) -> Result<(), StoreError> {
        self.inner.queue_reconcile_reclaim(e, w, g, why)
    }
    fn queue_fail_port(
        &self,
        e: EntryId,
        w: &str,
        g: Generation,
        r: Option<StartRefusal>,
        b: NonZeroU32,
        why: &str,
    ) -> Result<Disposal, StoreError> {
        self.inner.queue_fail_port(e, w, g, r, b, why)
    }
    fn try_lock_run(&self, _run_id: &str) -> Result<PortLockOutcome, StoreError> {
        Self::lock_outcome(self.run_lock)
    }
    fn try_lock_dispatch(&self) -> Result<PortLockOutcome, StoreError> {
        Self::lock_outcome(self.dispatch_lock)
    }
    fn cooldown_rounds(&self, r: &str, s: u64, site: &str) -> Result<Vec<Cooldown>, StoreError> {
        let rows = self.inner.cooldown_rounds(r, s, site)?;
        if let Some(hook) = self.after_cooldown_rounds.lock().unwrap().take() {
            hook();
        }
        Ok(rows)
    }
    fn cooldown_held_rounds(
        &self,
        r: &str,
        s: u64,
        site: &str,
    ) -> Result<BTreeMap<u64, brokkr_core::Held>, StoreError> {
        self.inner.cooldown_held_rounds(r, s, site)
    }
    fn effect_lifts(&self, r: &str, e: &str) -> Result<EffectLifts, StoreError> {
        self.inner.effect_lifts(r, e)
    }
    fn lift_high_water(&self) -> Result<Option<i64>, StoreError> {
        if self.disable_lifts {
            return Ok(None);
        }
        self.inner.lift_high_water()
    }
    fn append_round(
        &self,
        row: CooldownRound<'_>,
        held: Option<brokkr_core::Held>,
    ) -> Result<RoundAppend, StoreError> {
        self.inner.append_round(row, held)
    }
    fn hold_probe(
        &self,
        h: &ProbeHold<'_>,
        g: Option<&LiftGrant>,
        now: OffsetDateTime,
    ) -> Result<HeldProbe, StoreError> {
        self.inner.hold_probe(h, g, now)
    }
    fn end_probe(
        &self,
        h: Option<HeldProbe>,
        a: bool,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        self.inner.end_probe(h, a, now)
    }
    fn settle_probe_holds(
        &self,
        r: &str,
        s: &[String],
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        self.inner.settle_probe_holds(r, s, now)
    }
    fn append_clear_fenced(
        &self,
        r: &str,
        routes: &[(&str, &str)],
        now: OffsetDateTime,
        load_pending: brokkr_store::ports::PendingEvents<'_>,
        append: brokkr_store::ports::ClearAppend<'_>,
    ) -> Result<EventEnvelope, StoreError> {
        if let Some(hook) = self.before_clear_fence.lock().unwrap().take() {
            hook();
        }
        self.inner
            .append_clear_fenced(r, routes, now, load_pending, append)
    }
    fn queue_latch(
        &self,
        entry: EntryId,
        finding: &str,
        seen: brokkr_store::Seen,
        by: brokkr_store::Attribution<'_>,
    ) -> Result<(), StoreError> {
        self.inner.queue_latch(entry, finding, seen, by)
    }
    fn queue_repin(
        &self,
        entry: EntryId,
        payload: &str,
        seen: brokkr_store::Seen,
        by: brokkr_store::Attribution<'_>,
    ) -> Result<(), StoreError> {
        self.inner.queue_repin(entry, payload, seen, by)
    }
    fn queue_entry_claim_generation(
        &self,
        entry: EntryId,
    ) -> Result<Option<Generation>, StoreError> {
        if self.hide_claim_gen {
            return Ok(None);
        }
        self.inner.queue_entry_claim_generation(entry)
    }
    fn queue_entry_claim_lease(
        &self,
        entry: EntryId,
    ) -> Result<Option<(String, Generation)>, StoreError> {
        if self.hide_claim_gen {
            return Ok(None);
        }
        self.inner.queue_entry_claim_lease(entry)
    }
    fn queue_adopt_port_pinned(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        expected_lease: &str,
        reason: &str,
        pin: Option<&brokkr_store::ports::EntryPin>,
    ) -> Result<(), StoreError> {
        self.inner
            .queue_adopt_port_pinned(entry, worker, generation, expected_lease, reason, pin)
    }
    fn queue_spawn_port_pinned(
        &self,
        entry: EntryId,
        worker: &str,
        generation: Generation,
        reason: &str,
        pin: Option<&brokkr_store::ports::EntryPin>,
    ) -> Result<(), StoreError> {
        self.inner
            .queue_spawn_port_pinned(entry, worker, generation, reason, pin)
    }
    fn queue_entry_spawned(&self, entry: EntryId) -> Result<bool, StoreError> {
        self.inner.queue_entry_spawned(entry)
    }
    fn apply_cooldowns_counted(
        &self,
        run_id: &str,
        envelopes: &[EventEnvelope],
    ) -> Result<brokkr_store::ports::CooldownApply, StoreError> {
        if let Some(c) = &self.apply_calls {
            c.fetch_add(1, Ordering::SeqCst);
        }
        if matches!(self.cooldown_apply, CooldownApplyMode::PreMaterialize) {
            let _ = self.inner.apply_cooldowns_counted(run_id, envelopes)?;
        }
        self.inner.apply_cooldowns_counted(run_id, envelopes)
    }
    fn mark_cooldown_pending(&self, run_id: &str, target_seq: u64) -> Result<(), StoreError> {
        self.inner.mark_cooldown_pending(run_id, target_seq)
    }
    fn mark_cooldown_pending_writer(
        &self,
        run_id: &str,
        target_seq: u64,
        writer_id: &str,
    ) -> Result<(), StoreError> {
        self.inner
            .mark_cooldown_pending_writer(run_id, target_seq, writer_id)
    }
    fn clear_cooldown_pending_writer(
        &self,
        run_id: &str,
        writer_id: &str,
    ) -> Result<(), StoreError> {
        self.inner.clear_cooldown_pending_writer(run_id, writer_id)
    }
    fn lock_cooldown_append(&self) -> Result<Option<brokkr_store::ports::PortLock>, StoreError> {
        self.inner.lock_cooldown_append()
    }
    fn sync_pending_cooldowns(
        &self,
        load_pending: brokkr_store::ports::PendingEvents<'_>,
    ) -> Result<u64, StoreError> {
        self.inner.sync_pending_cooldowns(load_pending)
    }
    fn clear_cooldown_pending(&self, run_id: &str, through_seq: u64) -> Result<(), StoreError> {
        self.inner.clear_cooldown_pending(run_id, through_seq)
    }
    fn pending_cooldown_runs(&self) -> Result<Vec<(String, u64)>, StoreError> {
        self.inner.pending_cooldown_runs()
    }
    fn grant_lifts(
        &self,
        grants: &[brokkr_store::NewLiftGrant<'_>],
        now: OffsetDateTime,
    ) -> Result<Vec<brokkr_store::LiftId>, StoreError> {
        if self.disable_lifts {
            return Err(StoreError::Queue(
                brokkr_store::QueueRefusal::LiftUnstorable,
            ));
        }
        self.inner.grant_lifts(grants, now)
    }
    fn mark_lift_handled(&self, run_id: &str, command_id: &str) -> Result<(), StoreError> {
        if self.disable_lifts {
            return Err(StoreError::Queue(
                brokkr_store::QueueRefusal::LiftUnstorable,
            ));
        }
        self.inner.mark_lift_handled(run_id, command_id)
    }
    fn is_lift_handled(&self, run_id: &str, command_id: &str) -> Result<bool, StoreError> {
        if self.disable_lifts {
            return Ok(false);
        }
        self.inner.is_lift_handled(run_id, command_id)
    }
}

fn open_remote_journal(
    root: &Path,
    run_lock: LockBehavior,
    dispatch_lock: LockBehavior,
    fail_lease_stands: bool,
) -> DynJournal {
    fs::create_dir_all(root).unwrap();
    let log = FsEventLog::open(root.join("runs")).unwrap();
    let proj = SqliteProjectionStore::open(root.join("index.db")).unwrap();
    let mut coord =
        RemoteLockCoord::local(SqliteCoordinationStore::open(root.join("queue.db")).unwrap());
    coord.run_lock = run_lock;
    coord.dispatch_lock = dispatch_lock;
    coord.fail_lease_stands = fail_lease_stands;
    DynJournal::new(Box::new(log), Box::new(proj), Box::new(coord)).unwrap()
}

#[test]
fn port_dispatch_locks_host_admission_and_deferral_edges() {
    let dir = tempfile::tempdir().unwrap();
    let fs_root = dir.path().join("fs-store");
    let ws = dir.path().join("ws");
    fs::create_dir_all(&ws).unwrap();

    let j_acq = open_remote_journal(
        &fs_root,
        LockBehavior::Acquire,
        LockBehavior::Acquire,
        false,
    );
    let d_acq = take_port_dispatch(&j_acq, None).unwrap().unwrap();
    assert!(d_acq.generation.0 >= 1);
    let mut remote_lock = d_acq.into_lock();
    assert!(remote_lock.is_held());
    drop(remote_lock);

    let j_cont = open_remote_journal(
        &fs_root,
        LockBehavior::Acquire,
        LockBehavior::Contended,
        false,
    );
    let contended_err = take_port_dispatch(&j_cont, None).unwrap().unwrap_err();
    assert!(
        matches!(&contended_err, DispatcherError::Dispatched(at, _) if at == Path::new("remote store")),
        "unexpected remote contention error: {contended_err}"
    );
    assert!(!contended_err.to_string().contains("postgres"));
    let j_loc = open_remote_journal(
        &fs_root,
        LockBehavior::Acquire,
        LockBehavior::LocalFilesystem,
        false,
    );
    assert!(matches!(
        take_port_dispatch(&j_loc, None).unwrap(),
        Err(DispatcherError::Lock(_))
    ));
    let missing_lock_root = dir.path().join("no-such-dir/nested");
    assert!(matches!(
        take_port_dispatch(&j_acq, Some(&missing_lock_root)).unwrap(),
        Err(DispatcherError::Lock(_))
    ));

    let journal = open_fs_journal(&fs_root);
    let _held = take_port_dispatch(&journal, Some(&fs_root))
        .unwrap()
        .unwrap();
    let req = PortPassRequest::new(
        Some(fs_root.clone()),
        std::env::var_os("PATH").unwrap_or_default(),
        None,
    );
    let mut noop = |_: &str| {};
    assert!(port_pass(
        &journal,
        &req,
        || Ok(open_fs_journal(&fs_root)),
        |_, _| Ok(()),
        &mut noop
    )
    .is_err());
}

#[test]
fn port_dispatch_deferral_and_realm_drift_edges() {
    let (dir, ws, bundle) = setup_adm_ws();
    let fs_root = dir.path().join("fs-store");
    let journal = open_fs_journal(&fs_root);
    let held = take_port_dispatch(&journal, Some(&fs_root))
        .unwrap()
        .unwrap();
    let mut noop = |_: &str| {};
    let mk_payload = |j_path: &Path| {
        QueuedLaunch::of(
            &launch_req(&ws, &bundle, j_path.to_path_buf()),
            &new_run("adm"),
        )
        .unwrap()
        .encode()
        .unwrap()
    };

    let mut q_val: Value = serde_json::from_str(&mk_payload(&fs_root)).unwrap();
    q_val["dispatch"] = json!("/tmp/dispatch-envelope.json");
    let disp_payload = serde_json::to_string(&q_val).unwrap();
    journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &disp_payload,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();

    // Also enqueue an entry whose realms map drifts on disk so `realm_stands == false` defers it.
    let realms_file = dir.path().join("realms.json");
    fs::write(
        &realms_file,
        serde_json::to_vec(&json!({
            "schema": "forge.realms/v9",
            "realms": [{ "name": "app", "path": ws, "default_branch": "main" }],
            "journal": ".forge/forge.db"
        }))
        .unwrap(),
    )
    .unwrap();
    let world = brokkr_runtime::realms::World::load(&realms_file).unwrap();
    let mut drift_run = new_run("drift");
    drift_run.map = brokkr_runtime::launch::RunMap::Named(world);
    let drift_payload = QueuedLaunch::of(
        &launch_req(&ws, &bundle, fs_root.join("unused.db")),
        &drift_run,
    )
    .unwrap()
    .encode()
    .unwrap();
    // Remove realms.json on disk so the realm pin no longer stands (`realm_stands == false`).
    fs::remove_file(&realms_file).unwrap();
    journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &drift_payload,
                priority: 5,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();

    let req = PortPassRequest::new(
        Some(fs_root.clone()),
        std::env::var_os("PATH").unwrap_or_default(),
        None,
    );
    let r_disp = port_pass_held(
        &journal,
        &held,
        &req,
        || Ok(open_fs_journal(&fs_root)),
        |_, _| Ok(()),
        &mut noop,
    )
    .unwrap();
    assert!(r_disp.started.is_empty());
    assert_eq!(r_disp.deferred, 2);
}

pub(super) fn setup_adm_ws() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    fs::create_dir_all(&ws).unwrap();
    let bundle = write_parity_bundle(&ws, &dir.path().join("b-adm"), "s2b-adm", None);
    (dir, ws, bundle)
}

fn setup_ops_journal() -> (tempfile::TempDir, std::path::PathBuf, DynJournal, Value) {
    let dir = tempfile::tempdir().unwrap();
    let fs_root = dir.path().join("fs-ops");
    let journal = open_fs_journal(&fs_root);
    let m = json!({"schema_version": "run-manifest/v14", "feature": "ops"});
    (dir, fs_root, journal, m)
}

pub(super) fn open_host_dir(
    dir: &Path,
) -> (
    std::path::PathBuf,
    DynJournal,
    brokkr_runtime::dispatch::PortDispatcher,
) {
    let fs_host = dir.join("fs-host");
    let j_host = open_fs_journal(&fs_host);
    let d_host = take_port_dispatch(&j_host, Some(&fs_host))
        .unwrap()
        .unwrap();
    (fs_host, j_host, d_host)
}

pub(super) fn free_ok_bytes(_: &Path) -> std::io::Result<u64> {
    Ok(10_000_000_000)
}

pub(super) fn run_pass_with_ok_host(
    dir: &Path,
    ws: &Path,
    fs_host: &Path,
    j_host: &DynJournal,
    d_host: &brokkr_runtime::dispatch::PortDispatcher,
) -> brokkr_runtime::dispatch::PortPassReport {
    let ok_host_file = write_ok_host_file(dir);
    let host_ok = Host {
        file: &ok_host_file,
        temp: ws,
        free: &free_ok_bytes,
        machine: None,
    };
    let req_ok = PortPassRequest::new(
        Some(fs_host.to_path_buf()),
        std::env::var_os("PATH").unwrap_or_default(),
        Some(&host_ok),
    );
    let mut noop = |_: &str| {};
    port_pass_held(
        j_host,
        d_host,
        &req_ok,
        || Ok(open_fs_journal(fs_host)),
        |_, _| Ok(()),
        &mut noop,
    )
    .unwrap()
}

pub(super) fn write_ok_host_file(dir: &Path) -> std::path::PathBuf {
    let f = dir.join("ok-host.json");
    fs::write(&f, serde_json::to_vec(&json!({
        "schema": "forge.host/v4",
        "providers": { "s2b-adm": { "ceiling": 2, "routes": { "s2b-adm": { "ceiling": 2, "class": "cloud" } } } },
        "floors": [{"floor_bytes": 1, "place": "temp"}],
        "boxed_builds": {"ceiling": 2},
        "runs": {"ceiling": 1}
    })).unwrap()).unwrap();
    f
}

pub(super) fn mk_adm_payload(ws: &Path, bundle: &Path, j_path: &Path) -> String {
    QueuedLaunch::of(
        &launch_req(ws, bundle, j_path.to_path_buf()),
        &new_run("adm"),
    )
    .unwrap()
    .encode()
    .unwrap()
}

#[test]
fn port_dispatch_host_config_refusals_defer_entry() {
    let (dir, ws, bundle) = setup_adm_ws();
    let mut noop = |_: &str| {};
    let mk_payload = |j_path: &Path| mk_adm_payload(&ws, &bundle, j_path);
    let (fs_host, j_host, d_host) = open_host_dir(dir.path());
    let queued = mk_payload(&fs_host);
    j_host
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &queued,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:02Z",
        )
        .unwrap();

    for host_file in [
        dir.path().join("missing-host.json"),
        {
            let d = dir.path().join("dir-host");
            fs::create_dir_all(&d).unwrap();
            d
        },
        {
            let f = dir.path().join("bad-host.json");
            fs::write(&f, b"{broken").unwrap();
            f
        },
    ] {
        let free_fn = |_: &Path| Ok(10_000_000_000u64);
        let host = Host {
            file: &host_file,
            temp: &ws,
            free: &free_fn,
            machine: None,
        };
        let req_h = PortPassRequest::new(
            Some(fs_host.clone()),
            std::env::var_os("PATH").unwrap_or_default(),
            Some(&host),
        );
        let rep = port_pass_held(
            &j_host,
            &d_host,
            &req_h,
            || Ok(open_fs_journal(&fs_host)),
            |_, _| Ok(()),
            &mut noop,
        )
        .unwrap();
        assert_eq!(rep.deferred, 1);
    }
}

#[test]
fn port_dispatch_host_ceiling_reconcile_and_lease_fence() {
    let (dir, ws, bundle) = setup_adm_ws();
    let (fs_host, j_host, d_host) = open_host_dir(dir.path());
    let queued = mk_adm_payload(&ws, &bundle, &fs_host);
    j_host
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &queued,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();
    let m_live = json!({"schema_version": "run-manifest/v14", "feature": "live-1", "seats": {}});
    let live_e1 = start_ev(
        &j_host,
        "run-live-1",
        &m_live,
        "live-1",
        "2026-12-06T00:00:00Z",
    );
    let done_e1 = start_ev(
        &j_host,
        "run-done-1",
        &m_live,
        "done-1",
        "2026-12-06T00:00:00Z",
    );
    append_ev(
        &j_host,
        "run-done-1",
        EventType::RunCompleted,
        json!({"summary": "ok"}),
        Some(&done_e1.event_id),
        None,
        "2026-12-06T00:00:01Z",
    );

    let r_cap = run_pass_with_ok_host(dir.path(), &ws, &fs_host, &j_host, &d_host);
    assert!(r_cap.started.is_empty());
    assert_eq!(r_cap.deferred, 1);

    j_host
        .append_event(
            "run-live-1",
            NewEvent {
                event_type: EventType::RunCompleted,
                payload: json!({"summary": "done"}),
                causation_id: Some(&live_e1.event_id),
                attempt_id: None,
                ts: "2026-12-06T00:00:02Z",
            },
        )
        .unwrap();
    let r_go = run_pass_with_ok_host(dir.path(), &ws, &fs_host, &j_host, &d_host);
    assert_eq!(r_go.started.len(), 1);

    // Reconcile a stranded `launching` entry while unrelated runs exist in `j_host`
}

#[test]
fn port_dispatch_reconcile_stranded_and_claim_lease_fence() {
    let (dir, ws, bundle) = setup_adm_ws();
    let (fs_host, j_host, d_host) = open_host_dir(dir.path());
    let queued = mk_adm_payload(&ws, &bundle, &fs_host);
    let m_live = json!({"schema_version": "run-manifest/v14", "feature": "live-1", "seats": {}});
    start_ev(
        &j_host,
        "run-live-1",
        &m_live,
        "live-1",
        "2026-12-06T00:00:01Z",
    );

    // Reconcile a stranded `launching` entry while unrelated runs exist in `j_host`
    // (covers `find_run_carrying_entry` non-matching run loop).
    let e_strand = j_host
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &queued,
                priority: 1,
                waits: &[],
            },
            "2026-12-06T00:00:05Z",
        )
        .unwrap();
    let ask_s = ClaimRequest {
        worker: "dead-w",
        generation: d_host.generation,
        now: "2026-12-06T00:00:06Z",
    };
    assert!(matches!(
        j_host.coordination().claim_next(&ask_s, &mut |_| brokkr_store::ports::Judgement::Admit).unwrap(),
        ClaimOutcome::Claimed(c) if c.id == e_strand
    ));
    drop(d_host);
    let d_host2 = take_port_dispatch(&j_host, Some(&fs_host))
        .unwrap()
        .unwrap();
    let r_rec = run_pass_with_ok_host(dir.path(), &ws, &fs_host, &j_host, &d_host2);
    assert_eq!(r_rec.reconciled_reclaimed, vec![e_strand]);
}

#[test]
fn port_dispatch_claim_lease_fence_blocks_stale_worker() {
    let (dir, ws, bundle) = setup_adm_ws();
    let mut noop = |_: &str| {};
    let queued = mk_adm_payload(&ws, &bundle, &dir.path().join("fs-host"));
    let fs_fence = dir.path().join("fs-fence");
    let j_fence = open_remote_journal(
        &fs_fence,
        LockBehavior::Acquire,
        LockBehavior::Acquire,
        true,
    );
    let d_fence = take_port_dispatch(&j_fence, None).unwrap().unwrap();
    j_fence
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &queued,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:03Z",
        )
        .unwrap();
    let req_fence = PortPassRequest::new(None, std::env::var_os("PATH").unwrap_or_default(), None);
    let r_f = port_pass_held(
        &j_fence,
        &d_fence,
        &req_fence,
        || {
            Ok(open_remote_journal(
                &fs_fence,
                LockBehavior::Acquire,
                LockBehavior::Acquire,
                true,
            ))
        },
        |_, _| Ok(()),
        &mut noop,
    )
    .unwrap();
    assert!(r_f.started.is_empty());
    assert_eq!(r_f.reclaimed.len(), 1);
}

pub(super) fn start_ev(
    journal: &DynJournal,
    run_id: &str,
    m: &Value,
    feature: &str,
    ts: &str,
) -> EventEnvelope {
    journal
        .start_run(
            run_id,
            m,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": feature, "manifest": m}),
                causation_id: None,
                attempt_id: None,
                ts,
            },
        )
        .unwrap()
}

pub(super) fn append_ev(
    journal: &DynJournal,
    run_id: &str,
    et: EventType,
    payload: Value,
    cause: Option<&str>,
    att: Option<&str>,
    ts: &str,
) -> EventEnvelope {
    journal
        .append_event(
            run_id,
            NewEvent {
                event_type: et,
                payload,
                causation_id: cause,
                attempt_id: att,
                ts,
            },
        )
        .unwrap()
}

fn seed_stopped_run(journal: &DynJournal, m: &Value) {
    let s1 = journal
        .start_run(
            "run-stopped",
            m,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": "stop", "manifest": m}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .unwrap();
    journal
        .append_if_head(
            "run-stopped",
            (s1.seq, &s1.event_hash),
            NewEvent {
                event_type: EventType::RunStopped,
                payload: json!({"reason": "manual stop", "operator": "op", "cause": {"ending": "abandoned"}}),
                causation_id: Some(&s1.event_id),
                attempt_id: None,
                ts: "2026-12-06T00:00:02Z",
            },
        )
        .unwrap();
}

#[test]
fn port_remote_locks_annotations_conclude_refusals_and_release() {
    let dir = tempfile::tempdir().unwrap();
    let fs_root = dir.path().join("fs-ops");
    let journal = open_fs_journal(&fs_root);

    let m = json!({"schema_version": "run-manifest/v14", "feature": "ops-test"});
    let s1 = start_ev(
        &journal,
        "run-stopped",
        &m,
        "ops-test",
        "2026-12-06T00:00:01Z",
    );
    journal
        .append_event(
            "run-stopped",
            NewEvent {
                event_type: EventType::RunStopped,
                payload: json!({"reason": "stopped for test"}),
                causation_id: Some(&s1.event_id),
                attempt_id: None,
                ts: "2026-12-06T00:00:02Z",
            },
        )
        .unwrap();

    let sqlite_db = dir.path().join("cited.db");
    let mut sqlite_store = Store::open(&sqlite_db).unwrap();
    sqlite_store.create_run("cited-run", "f", "b", &m).unwrap();
    sqlite_store
        .append_next(
            "cited-run",
            EventType::RunStarted,
            json!({"feature": "f", "manifest": m}),
            None,
            None,
        )
        .unwrap();
    let cited_sqlite = CitedStore::Sqlite(&sqlite_store);
    let named_cls = Named {
        cause: Cause {
            ending: Ending::Superseded,
            by_run: Some("cited-run"),
            by_realm: Some("other"),
            by_ref: None,
        },
        reason: "classified via sqlite citation",
        operator: "op",
    };
    let cls_ev =
        operator_classify_in_journal(&journal, &cited_sqlite, "run-stopped", &named_cls).unwrap();
    assert_eq!(cls_ev.event_type, EventType::OperatorCommanded);
}

#[test]
fn port_operator_classify_and_repair_on_late_tail_run() {
    let (_dir, fs_root, journal, m) = setup_ops_journal();
    let broken_e1 = start_ev(&journal, "run-late", &m, "late", "2026-12-06T00:00:01Z");
    let broken_e2 = append_ev(
        &journal,
        "run-late",
        EventType::RunCompleted,
        json!({"summary": "done"}),
        Some(&broken_e1.event_id),
        None,
        "2026-12-06T00:00:02Z",
    );
    let late_ev = NewEvent {
        event_type: EventType::PhaseEntered,
        payload: json!({"phase": "late"}),
        causation_id: Some(&broken_e2.event_id),
        attempt_id: None,
        ts: "2026-12-06T00:00:03Z",
    }
    .seal("run-late", 3, "late-3".into(), &broken_e2.event_hash);
    let late_dir = fs_root.join("runs/run-late");
    let mut nd = fs::read_to_string(late_dir.join("events.ndjson")).unwrap();
    nd.push_str(&serde_json::to_string(&late_ev).unwrap());
    nd.push('\n');
    fs::write(late_dir.join("events.ndjson"), nd).unwrap();
    let _ = fs::remove_file(late_dir.join("tip.json"));

    let err_cls = operator_classify_in_journal(
        &journal,
        &CitedStore::Journal(&journal),
        "run-late",
        &Named {
            cause: Cause {
                ending: Ending::Withdrawn,
                by_run: None,
                by_realm: None,
                by_ref: None,
            },
            reason: "x",
            operator: "op",
        },
    )
    .unwrap_err();
    assert!(matches!(err_cls, EngineError::ClassifyRefused(_)));
    let running_m = json!({"schema_version": "run-manifest/v14", "feature": "running-cls"});
    start_ev(
        &journal,
        "run-still-live",
        &running_m,
        "running-cls",
        "2026-12-06T00:00:01Z",
    );
    assert!(matches!(
        operator_classify_in_journal(
            &journal,
            &CitedStore::Journal(&journal),
            "run-still-live",
            &Named {
                cause: Cause {
                    ending: Ending::Withdrawn,
                    by_run: None,
                    by_realm: None,
                    by_ref: None
                },
                reason: "live",
                operator: "op"
            },
        ),
        Err(EngineError::ClassifyRefused(_))
    ));

    let rep_ev = operator_repair_in_journal(
        &journal,
        "run-late",
        &Repair {
            reason: "keep late tail",
            operator: "op",
        },
    )
    .unwrap();
    assert_eq!(rep_ev.event_type, EventType::OperatorCommanded);
    assert_eq!(rep_ev.seq, 4);
}

#[test]
fn port_operator_supersede_refusals_and_acceptance() {
    let (_dir, _fs_root, journal, m) = setup_ops_journal();
    let sup1 = start_ev(&journal, "run-with-res", &m, "res", "2026-12-06T00:00:01Z");
    let sup_p = append_ev(
        &journal,
        "run-with-res",
        EventType::PhaseEntered,
        json!({"phase": "review"}),
        Some(&sup1.event_id),
        None,
        "2026-12-06T00:00:02Z",
    );
    let sup_r = append_ev(
        &journal,
        "run-with-res",
        EventType::EffectRequested,
        json!({"effect_id": "fx-1", "phase": "review", "seat": "review"}),
        Some(&sup_p.event_id),
        None,
        "2026-12-06T00:00:03Z",
    );
    let sup_s = append_ev(
        &journal,
        "run-with-res",
        EventType::EffectStarted,
        json!({"effect_id": "fx-1", "attempt_id": "att-1"}),
        Some(&sup_r.event_id),
        Some("att-1"),
        "2026-12-06T00:00:04Z",
    );
    let sup_ok = append_ev(
        &journal,
        "run-with-res",
        EventType::EffectSucceeded,
        json!({
            "effect_id": "fx-1", "attempt_id": "att-1",
            "result": {
                "result": "clean",
                "notes": "ok"
            }
        }),
        Some(&sup_s.event_id),
        Some("att-1"),
        "2026-12-06T00:00:05Z",
    );
    let sup2 = append_ev(
        &journal,
        "run-with-res",
        EventType::TransitionDecided,
        json!({
            "from": "review", "next": "done", "result": "clean", "rule_id": "r1",
            "inputs": {"high_risk_uncovered": true}
        }),
        Some(&sup_ok.event_id),
        None,
        "2026-12-06T00:00:06Z",
    );
    append_ev(
        &journal,
        "run-with-res",
        EventType::RunCompleted,
        json!({"summary": "done"}),
        Some(&sup2.event_id),
        None,
        "2026-12-06T00:00:07Z",
    );
    let closer1 = start_ev(&journal, "run-closer", &m, "closer", "2026-12-06T00:00:01Z");
    let closer2 = append_ev(
        &journal,
        "run-closer",
        EventType::TransitionDecided,
        json!({"from": "review", "to": "done", "rule_id": "r2"}),
        Some(&closer1.event_id),
        None,
        "2026-12-06T00:00:02Z",
    );
    let sup_ev = operator_supersede_in_journal(
        &journal,
        &CitedStore::Journal(&journal),
        "run-with-res",
        &Supersede {
            findings: &[sup2.seq],
            by_realm: None,
            by_run: "run-closer",
            by_seq: closer2.seq,
            reason: "closed in run-closer",
            operator: "op",
        },
    )
    .unwrap();
    assert_eq!(sup_ev.event_type, EventType::OperatorCommanded);
}

#[test]
fn port_remote_locks_conclude_refusals_and_release() {
    let (dir, fs_root, journal, m) = setup_ops_journal();
    seed_stopped_run(&journal, &m);
    let named_ab = Named {
        cause: Cause {
            ending: Ending::Withdrawn,
            by_run: None,
            by_realm: None,
            by_ref: None,
        },
        reason: "closing",
        operator: "op",
    };
    let j_cont = open_remote_journal(
        &fs_root,
        LockBehavior::Contended,
        LockBehavior::Acquire,
        false,
    );
    assert!(matches!(
        conclude_in_journal(
            &j_cont,
            &CitedStore::Journal(&j_cont),
            None,
            "run-stopped",
            &named_ab
        ),
        Err(EngineError::ConcludeRefused {
            why: ConcludeRefusal::Driven { holder: None },
            ..
        })
    ));
    let j_loc = open_remote_journal(
        &fs_root,
        LockBehavior::LocalFilesystem,
        LockBehavior::Acquire,
        false,
    );
    let r_loc = conclude_in_journal(
        &j_loc,
        &CitedStore::Journal(&j_loc),
        None,
        "run-stopped",
        &named_ab,
    );
    assert!(matches!(r_loc, Err(EngineError::RunLock(_))));
    let j_acq = open_remote_journal(
        &fs_root,
        LockBehavior::Acquire,
        LockBehavior::Acquire,
        false,
    );
    assert!(matches!(
        conclude_in_journal(
            &j_acq,
            &CitedStore::Journal(&j_acq),
            None,
            "../bad",
            &named_ab
        ),
        Err(EngineError::RunLock(_))
    ));
    assert!(matches!(
        conclude_in_journal(
            &j_acq,
            &CitedStore::Journal(&j_acq),
            None,
            "run-stopped",
            &named_ab
        ),
        Err(EngineError::ConcludeRefused {
            why: ConcludeRefusal::AlreadyConcluded { .. },
            ..
        })
    ));

    assert!(matches!(
        operator_command_in_journal(
            &j_acq,
            None,
            "run-stopped",
            OperatorCommand::Release,
            "op",
            "release"
        ),
        Err(EngineError::Unreleased(_))
    ));

    let missing_path = dir.path().join("does-not-exist/sub/");
    let r_miss = conclude_in_journal(
        &journal,
        &CitedStore::Journal(&journal),
        Some(&missing_path),
        "run-stopped",
        &named_ab,
    );
    assert!(matches!(r_miss, Err(EngineError::RunLock(_))));
}

pub(super) struct LaggingProjection {
    pub(super) inner: SqliteProjectionStore,
    pub(super) fail_on_seq: Arc<AtomicUsize>,
    pub(super) tripped: Arc<AtomicBool>,
}

impl ProjectionStore for LaggingProjection {
    fn apply_envelopes(
        &self,
        run_id: &str,
        manifest: Option<&Value>,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        let target = self.fail_on_seq.load(Ordering::SeqCst) as u64;
        if target > 0
            && envelopes.iter().any(|e| e.seq == target)
            && !self.tripped.swap(true, Ordering::SeqCst)
        {
            return Err(StoreError::ProjectionLag {
                run_id: run_id.to_string(),
                source: Box::new(StoreError::Io(std::io::Error::other("injected lag"))),
            });
        }
        self.inner.apply_envelopes(run_id, manifest, envelopes)
    }
    fn rebuild_from(&self, log: &dyn EventLog) -> Result<u64, StoreError> {
        self.inner.rebuild_from(log)
    }
    fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
        self.inner.list_runs()
    }
}

#[test]
fn port_projection_lag_disarms_fence_without_duplicating_committed_event() {
    own_home!();
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    fs::create_dir_all(&ws).unwrap();
    let bundle = write_parity_bundle(&ws, &dir.path().join("b-lag"), "s2b-lag", None);
    let fs_root = dir.path().join("fs-lag");
    fs::create_dir_all(&fs_root).unwrap();

    let fail_on_seq = Arc::new(AtomicUsize::new(2));
    let tripped = Arc::new(AtomicBool::new(false));
    let journal: DynJournal = DynJournal::new(
        Box::new(FsEventLog::open(fs_root.join("runs")).unwrap()),
        Box::new(LaggingProjection {
            inner: SqliteProjectionStore::open(fs_root.join("index.db")).unwrap(),
            fail_on_seq: Arc::clone(&fail_on_seq),
            tripped: Arc::clone(&tripped),
        }),
        Box::new(SqliteCoordinationStore::open(fs_root.join("queue.db")).unwrap()),
    )
    .unwrap();
    let req = launch_req(&ws, &bundle, fs_root.clone());
    let mut noop = |_: &str| {};
    let mut engine = launch::start_in_journal(
        req,
        new_run("lag-test"),
        journal,
        Some(fs_root.clone()),
        &mut noop,
    )
    .unwrap();
    let run_id = engine.run_id.clone();
    let err = engine.drive().unwrap_err();
    assert!(matches!(
        err,
        EngineError::Store(StoreError::ProjectionLag { .. })
    ));
    assert!(tripped.load(Ordering::SeqCst));
    let verify_j = open_fs_journal(&fs_root);
    assert_eq!(verify_j.load_verified(&run_id).unwrap().len(), 2);
}

enum ConcludeRace {
    AlreadyConcluded,
    AlwaysHeadMoved,
    AppendIoError,
}

struct RacingEventLog {
    root: std::path::PathBuf,
    inner: FsEventLog,
    mode: ConcludeRace,
    reads: AtomicUsize,
    injected: AtomicBool,
}

impl EventLog for RacingEventLog {
    super::forward_event_log_basics!(inner);

    fn append_envelopes(
        &self,
        run_id: &str,
        expected_head: (u64, &str),
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        if matches!(self.mode, ConcludeRace::AlwaysHeadMoved) {
            return Err(StoreError::HeadMoved {
                expected_seq: expected_head.0,
                found_seq: expected_head.0 + 1,
            });
        }
        if matches!(self.mode, ConcludeRace::AppendIoError) {
            return Err(StoreError::Io(std::io::Error::other(
                "injected stop append io",
            )));
        }
        self.inner
            .append_envelopes(run_id, expected_head, envelopes)
    }

    fn read_stream(&self, run_id: &str, after_seq: u64) -> Result<Vec<EventEnvelope>, StoreError> {
        let n = self.reads.fetch_add(1, Ordering::SeqCst) + 1;
        if n == 2 && after_seq == 1 && !self.injected.swap(true, Ordering::SeqCst) {
            let peer = open_fs_journal(&self.root);
            let tip = peer.load_verified(run_id)?;
            let last = tip.last().unwrap();
            match self.mode {
                ConcludeRace::AlreadyConcluded => {
                    peer.append_event(
                        run_id,
                        NewEvent {
                            event_type: EventType::RunCompleted,
                            payload: json!({"summary": "peer completed"}),
                            causation_id: Some(&last.event_id),
                            attempt_id: None,
                            ts: "2026-12-06T00:00:05Z",
                        },
                    )?;
                }
                ConcludeRace::AlwaysHeadMoved | ConcludeRace::AppendIoError => {}
            }
        }
        self.inner.read_stream(run_id, after_seq)
    }
}

#[test]
fn conclude_in_journal_maps_stop_dispatch_races() {
    let dir = tempfile::tempdir().unwrap();
    let named = Named {
        cause: Cause {
            ending: Ending::Withdrawn,
            by_run: None,
            by_realm: None,
            by_ref: None,
        },
        reason: "conclude race",
        operator: "op",
    };
    let make_racing = |sub: &str, mode: ConcludeRace| -> (std::path::PathBuf, DynJournal) {
        let root = dir.path().join(sub);
        fs::create_dir_all(&root).unwrap();
        let log = RacingEventLog {
            root: root.clone(),
            inner: FsEventLog::open(root.join("runs")).unwrap(),
            mode,
            reads: AtomicUsize::new(0),
            injected: AtomicBool::new(false),
        };
        let j: DynJournal = DynJournal::new(
            Box::new(log),
            Box::new(SqliteProjectionStore::open(root.join("index.db")).unwrap()),
            Box::new(SqliteCoordinationStore::open(root.join("queue.db")).unwrap()),
        )
        .unwrap();
        let m = json!({"schema_version": "run-manifest/v14", "feature": sub});
        j.start_run(
            "run-race",
            &m,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": sub, "manifest": m}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .unwrap();
        (root, j)
    };

    let (r1, j1) = make_racing("race-done", ConcludeRace::AlreadyConcluded);
    let res1 = conclude_in_journal(
        &j1,
        &CitedStore::Journal(&j1),
        Some(&r1),
        "run-race",
        &named,
    );
    assert!(
        matches!(
            res1,
            Err(EngineError::ConcludeRefused {
                why: ConcludeRefusal::AlreadyConcluded { .. },
                ..
            })
        ),
        "unexpected res1: {res1:?}"
    );

    let (r2, j2) = make_racing("race-moved", ConcludeRace::AlwaysHeadMoved);
    assert!(matches!(
        conclude_in_journal(
            &j2,
            &CitedStore::Journal(&j2),
            Some(&r2),
            "run-race",
            &named
        ),
        Err(EngineError::ConcludeRefused {
            why: ConcludeRefusal::JournalMoved,
            ..
        })
    ));

    let (r3, j3) = make_racing("race-io", ConcludeRace::AppendIoError);
    assert!(matches!(
        conclude_in_journal(
            &j3,
            &CitedStore::Journal(&j3),
            Some(&r3),
            "run-race",
            &named
        ),
        Err(EngineError::Store(StoreError::Io(_)))
    ));
}

pub(super) fn write_rate_limit_bundle(ws: &Path, rl_root: &Path) -> std::path::PathBuf {
    fs::create_dir_all(rl_root.join("bundle/roles")).unwrap();
    let rl_driver = rl_root.join("rl_driver.py");
    fs::write(
        &rl_driver,
        format!(
            "{}{}",
            super::PY_DRIVER_PREAMBLE,
            r#"
if not sys.stdin.readline():
    sys.exit(0)
send({"type": "capabilities", "driver": "rl-fake", "version": "1", "supports": []})
start_line = sys.stdin.readline()
if not start_line:
    sys.exit(0)
msg = json.loads(start_line)
eid, aid = msg["effect_id"], msg["attempt_id"]
send({
    "type": "result",
    "effect_id": eid,
    "attempt_id": aid,
    "status": "failed",
    "error": "provider refused",
    "refusal": {
        "class": "rate_limit",
        "provider": "s2b-rl",
        "route": "s2b-rl",
        "words": "rate_limit: slow down",
        "retry_after_seconds": 600
    }
})
sys.stdin.readline()
"#,
        ),
    )
    .unwrap();
    let bundle_dir = rl_root.join("bundle");
    fs::write(bundle_dir.join("policy.json"), super::parity_policy()).unwrap();
    fs::write(bundle_dir.join("roles/role.md"), "# rl role\n").unwrap();
    let cmd = ["python3", rl_driver.to_str().unwrap()];
    crate::office::hire(&ws.join(".brokkr"), "s2b-rl", &cmd, None);
    fs::write(
        bundle_dir.join("bundle.json"),
        json!({
            "name": "s2b-rl-bundle",
            "policy": "policy.json",
            "seats": {
                "intake": {"results": ["resolved"], "agent": "s2b-rl"},
                "review": {"results": ["clean"], "agent": "s2b-rl"},
            }
        })
        .to_string(),
    )
    .unwrap();

    let xdg = std::path::PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").unwrap());
    fs::create_dir_all(xdg.join("brokkr")).unwrap();
    fs::write(
        xdg.join("brokkr/host.json"),
        json!({
            "schema": "forge.host/v2",
            "providers": {
                "s2b-rl": {"ceiling": 4, "routes": {"s2b-rl": {"ceiling": 4, "class": "cloud"}}}
            },
            "floors": [{"floor_bytes": 1, "path": "/"}],
            "boxed_builds": {"ceiling": 2},
            "cooldowns": {"default_seconds": 5, "max_seconds": 60}
        })
        .to_string(),
    )
    .unwrap();
    bundle_dir
}

#[test]
fn port_held_cooldown_persists_and_recovers_on_terminal_lag() {
    if !crate::own_home::in_own_home(
        "journal_ports_parity::slice2b_edges::port_held_cooldown_persists_and_recovers_on_terminal_lag",
    ) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws-rl");
    fs::create_dir_all(&ws).unwrap();
    let bundle_dir = write_rate_limit_bundle(&ws, &dir.path().join("b-rl"));
    let rl_req = |jpath: std::path::PathBuf| launch_req(&ws, &bundle_dir, jpath);

    let fs_ok = dir.path().join("fs-rl-ok");
    fs::create_dir_all(&fs_ok).unwrap();
    let j_ok = open_fs_journal(&fs_ok);
    let mut noop = |_: &str| {};
    let mut eng_ok = launch::start_in_journal(
        rl_req(fs_ok.clone()),
        new_run("rl-ok"),
        j_ok,
        Some(fs_ok.clone()),
        &mut noop,
    )
    .unwrap();
    let drive_ok = eng_ok.drive();
    let verify_ok = open_fs_journal(&fs_ok);
    let evs_ok = verify_ok.load_verified(&eng_ok.run_id).unwrap();
    assert!(
        !verify_ok
            .coordination()
            .active_cooldowns("2026-01-01T00:00:00Z")
            .unwrap()
            .is_empty(),
        "expected held cooldown persisted; drive={drive_ok:?}, events={evs_ok:?}"
    );

    let fs_lag = dir.path().join("fs-rl-lag");
    fs::create_dir_all(&fs_lag).unwrap();
    let fail_on_seq = Arc::new(AtomicUsize::new(5));
    let tripped = Arc::new(AtomicBool::new(false));
    let j_lag: DynJournal = DynJournal::new(
        Box::new(FsEventLog::open(fs_lag.join("runs")).unwrap()),
        Box::new(LaggingProjection {
            inner: SqliteProjectionStore::open(fs_lag.join("index.db")).unwrap(),
            fail_on_seq: Arc::clone(&fail_on_seq),
            tripped: Arc::clone(&tripped),
        }),
        Box::new(SqliteCoordinationStore::open(fs_lag.join("queue.db")).unwrap()),
    )
    .unwrap();
    let mut eng_lag = launch::start_in_journal(
        rl_req(fs_lag.clone()),
        new_run("rl-lag"),
        j_lag,
        Some(fs_lag.clone()),
        &mut noop,
    )
    .unwrap();
    let err = eng_lag.drive().unwrap_err();
    assert!(matches!(
        err,
        EngineError::Store(StoreError::ProjectionLag { .. })
    ));
    assert!(tripped.load(Ordering::SeqCst));
    let verify_lag = open_fs_journal(&fs_lag);
    assert!(
        !verify_lag
            .coordination()
            .active_cooldowns("2026-01-01T00:00:00Z")
            .unwrap()
            .is_empty(),
        "expected recover_lagged_cooldowns to persist cooldown despite ProjectionLag"
    );
}

struct RolledBackProjection {
    inner: SqliteProjectionStore,
    in_route_fence: Arc<AtomicBool>,
    target_type: EventType,
    target_done: Arc<AtomicBool>,
    remaining_failures: Arc<AtomicUsize>,
    attempts: Arc<AtomicUsize>,
    fs_root: std::path::PathBuf,
}

impl ProjectionStore for RolledBackProjection {
    fn apply_envelopes(
        &self,
        run_id: &str,
        manifest: Option<&Value>,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        let matches_target = envelopes.iter().any(|e| e.event_type == self.target_type);
        if self.in_route_fence.load(Ordering::SeqCst) && matches_target {
            self.attempts.fetch_add(1, Ordering::SeqCst);
            let rem = self.remaining_failures.load(Ordering::SeqCst);
            if rem > 0 {
                self.remaining_failures.store(rem - 1, Ordering::SeqCst);
                let events_path = self.fs_root.join("runs").join(run_id).join("events.ndjson");
                let text = fs::read_to_string(&events_path).unwrap();
                let mut lines: Vec<&str> = text.lines().collect();
                lines.pop();
                let mut rebuilt = lines.join("\n");
                if !rebuilt.is_empty() {
                    rebuilt.push('\n');
                }
                fs::write(&events_path, rebuilt).unwrap();
                return Err(StoreError::Io(std::io::Error::other(
                    "injected route-fenced rollback",
                )));
            }
            self.in_route_fence.store(false, Ordering::SeqCst);
            self.target_done.store(true, Ordering::SeqCst);
        }
        self.inner.apply_envelopes(run_id, manifest, envelopes)
    }
    fn rebuild_from(&self, _log: &dyn EventLog) -> Result<u64, StoreError> {
        unreachable!("rebuild_from unused in RolledBackProjection")
    }
    fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
        unreachable!("list_runs unused in RolledBackProjection")
    }
}

struct SharedTxMarkerLog {
    log: FsEventLog,
    in_route_fence: Arc<AtomicBool>,
    target_type: EventType,
    target_done: Arc<AtomicBool>,
    return_landed: Arc<AtomicBool>,
    landed_hits: Arc<AtomicUsize>,
}

impl EventLog for SharedTxMarkerLog {
    fn create_run(&self, run_id: &str, manifest: &Value) -> Result<(), StoreError> {
        self.log.create_run(run_id, manifest)
    }
    fn create_run_with_events(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        self.log.create_run_with_events(run_id, manifest, envelopes)
    }
    fn create_run_with_events_fenced(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
        lease: brokkr_store::ports::ClaimLease<'_>,
    ) -> Result<(), StoreError> {
        self.log
            .create_run_with_events_fenced(run_id, manifest, envelopes, lease)
    }
    fn append_envelopes(
        &self,
        run_id: &str,
        expected_head: (u64, &str),
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        if envelopes.iter().any(|e| e.event_type == self.target_type)
            && self.target_type != EventType::EffectStarted
            && !self.target_done.load(Ordering::SeqCst)
        {
            self.in_route_fence.store(true, Ordering::SeqCst);
        }
        self.log
            .append_envelopes(run_id, expected_head, envelopes)?;
        if self.in_route_fence.load(Ordering::SeqCst)
            && envelopes.iter().any(|e| e.event_type == self.target_type)
            && self.return_landed.swap(false, Ordering::SeqCst)
        {
            self.landed_hits.fetch_add(1, Ordering::SeqCst);
            self.in_route_fence.store(false, Ordering::SeqCst);
            return Err(StoreError::FencedAppendLanded {
                envelope: Box::new(envelopes[0].clone()),
                source: Box::new(StoreError::Io(std::io::Error::other("coord commit lost"))),
            });
        }
        Ok(())
    }
    fn import_run_stream(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        self.log.import_run_stream(run_id, manifest, envelopes)
    }
    fn head(&self, run_id: &str) -> Result<(u64, String), StoreError> {
        self.log.head(run_id)
    }
    fn read_stream(&self, run_id: &str, from_seq: u64) -> Result<Vec<EventEnvelope>, StoreError> {
        self.log.read_stream(run_id, from_seq)
    }
    fn manifest(&self, run_id: &str) -> Result<Value, StoreError> {
        self.log.manifest(run_id)
    }
    fn run_metadata(
        &self,
        run_id: &str,
    ) -> Result<Option<brokkr_store::ports::RunMetadata>, StoreError> {
        self.log.run_metadata(run_id)
    }
    fn run_claim_lease(&self, run_id: &str) -> Result<Option<String>, StoreError> {
        self.log.run_claim_lease(run_id)
    }
    fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
        self.log.list_run_ids()
    }
    fn prepare_route_fence(
        &self,
        _run_id: &str,
        routes: &[(&str, &str)],
    ) -> Result<(), StoreError> {
        if self.target_type == EventType::EffectStarted {
            self.in_route_fence
                .store(!routes.is_empty(), Ordering::SeqCst);
        }
        Ok(())
    }
    fn in_shared_fence_tx(&self, _run_id: &str) -> bool {
        self.in_route_fence.load(Ordering::SeqCst)
    }
}

fn seed_expired_wait_for_route_fenced_retry(
    ws: &Path,
    bundle: &Path,
    fail_flag: &Path,
    root: &Path,
    tag: &str,
    route_name: &str,
) -> String {
    let mut bjson: Value =
        serde_json::from_str(&fs::read_to_string(bundle.join("bundle.json")).unwrap()).unwrap();
    bjson["seats"]["intake"]["limits"] = json!({"max_attempts": 2});
    fs::write(
        bundle.join("bundle.json"),
        serde_json::to_string(&bjson).unwrap(),
    )
    .unwrap();
    let driver = bundle.parent().unwrap().join("fake_driver.py");
    let drv_text = fs::read_to_string(&driver)
        .unwrap()
        .replace(r#""supports": []"#, r#""supports": [], "probe": True"#);
    fs::write(&driver, drv_text).unwrap();

    // Run once with `fail_flag` in a scratch journal to obtain the exact real
    // `RunStarted`..`EffectStarted` prefix (with matching run_id + input_digest).
    fs::write(fail_flag, "fail").unwrap();
    let seed_root = root.parent().unwrap().join(format!("{tag}-seed"));
    fs::create_dir_all(&seed_root).unwrap();
    let mut noop = |_: &str| {};
    let mut seed_eng = launch::start_in_journal(
        launch_req(ws, bundle, seed_root.clone()),
        new_run(tag),
        open_fs_journal(&seed_root),
        Some(seed_root.clone()),
        &mut noop,
    )
    .unwrap();
    let run_id = seed_eng.run_id.clone();
    seed_eng.drive().unwrap();
    let _ = fs::remove_file(fail_flag);

    let seed_j = open_fs_journal(&seed_root);
    let mf = seed_j.event_log().manifest(&run_id).unwrap();
    let evs = seed_j.load_verified(&run_id).unwrap();
    let prefix = &evs[0..4];
    let effect_id = prefix[2].payload["effect_id"].as_str().unwrap().to_string();
    let attempt_id = prefix[3].attempt_id.clone().unwrap();

    let j = open_fs_journal(root);
    j.event_log()
        .create_run_with_events(&run_id, &mf, prefix)
        .unwrap();
    j.reindex().unwrap();
    j.append_event(
        &run_id,
        NewEvent {
            event_type: EventType::EffectFailed,
            payload: json!({
                "effect_id": effect_id,
                "error": "rate limited",
                "waits": [{
                    "provider": route_name,
                    "route": route_name,
                    "until": "2020-01-01T00:01:00Z",
                    "words": "rate_limit: slow down",
                    "retry_after_seconds": 30,
                    "seconds": 30,
                    "rounds": 1
                }]
            }),
            causation_id: Some(&prefix[3].event_id),
            attempt_id: Some(&attempt_id),
            ts: "2020-01-01T00:00:04Z",
        },
    )
    .unwrap();
    run_id
}
struct RouteFencedCase {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    run_id: String,
    engine: brokkr_runtime::Engine,
    attempts: Arc<AtomicUsize>,
    landed_hits: Arc<AtomicUsize>,
}

fn setup_route_fenced_case(
    tag: &str,
    agent: &str,
    target_type: EventType,
    remaining_failures: usize,
    return_landed: bool,
) -> RouteFencedCase {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    fs::create_dir_all(&ws).unwrap();
    let flag = dir.path().join("fail-flag");
    let bundle = write_parity_bundle(&ws, &dir.path().join("bundle"), agent, Some(&flag));
    let root = dir.path().join("fs-root");
    fs::create_dir_all(&root).unwrap();
    let run_id = seed_expired_wait_for_route_fenced_retry(&ws, &bundle, &flag, &root, tag, agent);
    let attempts = Arc::new(AtomicUsize::new(0));
    let landed_hits = Arc::new(AtomicUsize::new(0));
    let in_fence = Arc::new(AtomicBool::new(false));
    let target_done = Arc::new(AtomicBool::new(false));
    let journal: DynJournal = DynJournal::new(
        Box::new(SharedTxMarkerLog {
            log: FsEventLog::open(root.join("runs")).unwrap(),
            in_route_fence: Arc::clone(&in_fence),
            target_type,
            target_done: Arc::clone(&target_done),
            return_landed: Arc::new(AtomicBool::new(return_landed)),
            landed_hits: Arc::clone(&landed_hits),
        }),
        Box::new(RolledBackProjection {
            inner: SqliteProjectionStore::open(root.join("index.db")).unwrap(),
            in_route_fence: Arc::clone(&in_fence),
            target_type,
            target_done,
            remaining_failures: Arc::new(AtomicUsize::new(remaining_failures)),
            attempts: Arc::clone(&attempts),
            fs_root: root.clone(),
        }),
        Box::new(SqliteCoordinationStore::open(root.join("queue.db")).unwrap()),
    )
    .unwrap();
    let engine = launch::resume_in_journal(
        launch_req(&ws, &bundle, root.clone()),
        &run_id,
        journal,
        Some(root.clone()),
    )
    .unwrap();
    RouteFencedCase {
        _dir: dir,
        root,
        run_id,
        engine,
        attempts,
        landed_hits,
    }
}

#[test]
fn port_fenced_append_rolled_back_retries_without_treating_as_landed() {
    // Subcase A: transient FencedAppendRolledBack on a route-fenced retry append
    // (non-empty routes -> Journal::append_clear_fenced) retries once and completes.
    let mut ok_case =
        setup_route_fenced_case("rb-ok", "s2b-rb-ok", EventType::EffectStarted, 1, false);
    ok_case.engine.drive().unwrap();
    assert_eq!(
        ok_case.attempts.load(Ordering::SeqCst),
        2,
        "must retry once on route-fenced FencedAppendRolledBack"
    );
    assert!(
        open_fs_journal(&ok_case.root)
            .load_verified(&ok_case.run_id)
            .unwrap()
            .len()
            > 5
    );

    // Subcase B: persistent FencedAppendRolledBack on the route-fenced retry append
    // retries once and surfaces FencedAppendRolledBack without recording seq 6.
    let mut err_case =
        setup_route_fenced_case("rb-err", "s2b-rb-err", EventType::EffectStarted, 5, false);
    let err = err_case.engine.drive().unwrap_err();
    assert!(
        matches!(
            &err,
            EngineError::Store(StoreError::FencedAppendRolledBack { run_id, .. })
                if run_id == &err_case.run_id
        ),
        "expected FencedAppendRolledBack on route-fenced append, got: {err:?}"
    );
    assert_eq!(err_case.attempts.load(Ordering::SeqCst), 2);
    assert_eq!(
        open_fs_journal(&err_case.root)
            .load_verified(&err_case.run_id)
            .unwrap()
            .len(),
        5,
        "rolled-back route-fenced event must not be recorded in the event log"
    );

    // Subcase C: FencedAppendLanded on a route-fenced append is accepted as
    // landed by Engine::append_clear_of without retrying and completes cleanly.
    let mut landed_case =
        setup_route_fenced_case("rb-l", "s2b-rb-l", EventType::EffectStarted, 0, true);
    landed_case.engine.drive().unwrap();
    assert_eq!(landed_case.landed_hits.load(Ordering::SeqCst), 1);
    assert!(
        open_fs_journal(&landed_case.root)
            .load_verified(&landed_case.run_id)
            .unwrap()
            .len()
            > 5
    );

    // Subcase D: transient and persistent FencedAppendRolledBack on a plain
    // terminal EffectSucceeded append retry once (Engine::drive sends terminals
    // via append_raw; nonempty-route append_clear_fenced terminal retry is
    // proved by engine::journal::tests::route_fenced_terminal_append_retries_once_through_append_clear_fenced).
    let mut term_ok =
        setup_route_fenced_case("rb-tok", "s2b-rb-tok", EventType::EffectSucceeded, 1, false);
    term_ok.engine.drive().unwrap();
    assert_eq!(
        term_ok.attempts.load(Ordering::SeqCst),
        2,
        "must retry once on terminal EffectSucceeded FencedAppendRolledBack"
    );
    assert!(open_fs_journal(&term_ok.root)
        .load_verified(&term_ok.run_id)
        .unwrap()
        .iter()
        .any(|e| e.event_type == EventType::EffectSucceeded));

    let mut term_err = setup_route_fenced_case(
        "rb-terr",
        "s2b-rb-terr",
        EventType::EffectSucceeded,
        5,
        false,
    );
    let err_t = term_err.engine.drive().unwrap_err();
    assert!(
        matches!(
            &err_t,
            EngineError::Store(StoreError::FencedAppendRolledBack { run_id, .. })
                if run_id == &term_err.run_id
        ),
        "expected FencedAppendRolledBack on terminal append, got: {err_t:?}"
    );
    assert_eq!(term_err.attempts.load(Ordering::SeqCst), 2);
    assert!(!open_fs_journal(&term_err.root)
        .load_verified(&term_err.run_id)
        .unwrap()
        .iter()
        .any(|e| e.event_type == EventType::EffectSucceeded));
}
