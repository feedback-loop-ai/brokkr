//! The route-fenced append fixture and its rollback and landed-event faults.

use super::*;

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
pub(super) struct RouteFencedCase {
    _dir: tempfile::TempDir,
    pub(super) root: std::path::PathBuf,
    pub(super) run_id: String,
    pub(super) engine: brokkr_runtime::Engine,
    pub(super) attempts: Arc<AtomicUsize>,
    pub(super) landed_hits: Arc<AtomicUsize>,
}

pub(super) fn setup_route_fenced_case(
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
