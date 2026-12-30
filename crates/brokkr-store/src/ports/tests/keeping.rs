//! The page rows a journal's writer keeps: at the head after every append
//! but a bare checkpoint's, from the reading it carries, and from the
//! run's events only where it carries none.

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::fold::Status;
use brokkr_core::page::Kept;

use super::*;
use crate::ports::keeping::Keeping;
use crate::ports::{catch_up_runs, folded_run, KeptAsk, KeptRow, ListedRun};

/// A projection that keeps rows, or refuses to.
#[derive(Default)]
struct Rows {
    projected: RefCell<BTreeSet<String>>,
    kept: RefCell<BTreeMap<String, Kept>>,
    refuses: Cell<bool>,
}

impl ProjectionStore for Rows {
    fn apply_envelopes(
        &self,
        run_id: &str,
        _: Option<&Value>,
        _: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        self.projected.borrow_mut().insert(run_id.to_string());
        Ok(())
    }

    fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
        unreachable!("the kept rows list the runs")
    }

    fn rebuild_from(&self, log: &dyn EventLog) -> Result<u64, StoreError> {
        Ok(log.list_run_ids()?.len() as u64)
    }

    /// Every run projected, with whatever is kept of it: these tests hold
    /// the row against the head themselves.
    fn kept_runs(&self, _ask: &KeptAsk) -> Result<Option<Vec<ListedRun>>, StoreError> {
        let kept = self.kept.borrow();
        let projected = self.projected.borrow();
        let listed = projected.iter().map(|run_id| {
            let row = kept.get(run_id).cloned();
            ListedRun {
                run_id: run_id.clone(),
                kept: row.map(|kept| KeptRow::Whole(Box::new(kept))),
            }
        });
        Ok(Some(listed.collect()))
    }

    fn keeps_runs(&self) -> bool {
        true
    }

    fn keep_run(&self, kept: &Kept) -> Result<(), StoreError> {
        if self.refuses.get() {
            return Err(StoreError::RunNotFound("no row".into()));
        }
        let run_id = kept.row.run_id.clone();
        self.kept.borrow_mut().insert(run_id, kept.clone());
        Ok(())
    }
}

type Writer<'a> = Journal<&'a MemEventLog, &'a Rows, MemCoordinationStore>;

fn writer<'a>(log: &'a MemEventLog, rows: &'a Rows) -> Writer<'a> {
    Journal::new(log, rows, MemCoordinationStore::default()).unwrap()
}

fn event(event_type: EventType, payload: Value) -> NewEvent<'static> {
    NewEvent {
        event_type,
        payload,
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-25T10:00:00Z",
    }
}

fn start(journal: &Writer<'_>, run_id: &str) {
    let manifest = json!({ "feature": run_id, "engine": "0.20.0", "bundle_name": "fast" });
    let payload = json!({ "feature": run_id, "initial_phase": "implement", "manifest": manifest });
    let started = event(EventType::RunStarted, payload);
    journal.start_run(run_id, &manifest, started).unwrap();
}

fn append(journal: &Writer<'_>, run_id: &str, event_type: EventType, payload: Value) {
    let (seq, hash) = journal.head(run_id).unwrap();
    journal
        .append_if_head(run_id, (seq, &hash), event(event_type, payload))
        .unwrap();
}

fn enter(journal: &Writer<'_>, run_id: &str) {
    append(
        journal,
        run_id,
        EventType::PhaseEntered,
        json!({ "phase": "implement" }),
    );
}

fn checkpoint(journal: &Writer<'_>, run_id: &str) {
    let payload =
        json!({ "effect_id": "fx-1", "attempt_id": "at-1", "checkpoint": { "step": "note" } });
    append(journal, run_id, EventType::EffectCheckpointed, payload);
}

/// Whether the row kept of `run_id` is its log's own, folded at its head.
fn stands(log: &MemEventLog, rows: &Rows, run_id: &str) -> bool {
    let whole = folded_run(log, run_id).unwrap();
    let kept = rows.kept.borrow();
    let Some(kept) = kept.get(run_id) else {
        return false;
    };
    (&kept.row, &kept.whole) == (&whole.row, &whole.whole)
        && kept.head.as_ref().map(|head| head.seq) == whole.head.as_ref().map(|head| head.seq)
}

#[test]
fn a_writer_keeps_the_row_its_runs_events_fold_to() {
    let (log, rows) = (MemEventLog::default(), Rows::default());
    let journal = writer(&log, &rows);
    start(&journal, "run-1");
    assert!(stands(&log, &rows, "run-1"));
    enter(&journal, "run-1");
    assert!(stands(&log, &rows, "run-1"));
    let completed = json!({ "final_phase": "done" });
    append(&journal, "run-1", EventType::RunCompleted, completed);
    assert!(stands(&log, &rows, "run-1"));
    let status = rows.kept.borrow()["run-1"].row.status;
    assert_eq!(status, Some(Status::Completed));
}

#[test]
fn a_carried_reading_spares_the_runs_events() {
    let (log, rows) = (MemEventLog::default(), Rows::default());
    let journal = writer(&log, &rows);
    start(&journal, "run-1");
    enter(&journal, "run-1");
    enter(&journal, "run-1");
    // Read again, the run would refuse at its first event, not at its third.
    log.tamper_payload("run-1", 0, json!({}));
    enter(&journal, "run-1");
    let kept = rows.kept.borrow()["run-1"].clone();
    let refused = kept.row.refused.map(|refused| refused.seq);
    assert_eq!((kept.row.folded.0, refused), (4, Some(3)));
}

#[test]
fn a_bare_checkpoint_is_carried_and_kept_with_the_next_event() {
    let (log, rows) = (MemEventLog::default(), Rows::default());
    let journal = writer(&log, &rows);
    start(&journal, "run-1");
    checkpoint(&journal, "run-1");
    checkpoint(&journal, "run-1");
    assert_eq!(rows.kept.borrow()["run-1"].row.folded.0, 1);
    enter(&journal, "run-1");
    assert!(stands(&log, &rows, "run-1"));
}

#[test]
fn a_writer_that_carries_no_reading_of_the_run_reads_it_once() {
    let (log, rows) = (MemEventLog::default(), Rows::default());
    start(&writer(&log, &rows), "run-1");
    // A resume, a second run between, and an append by another writer.
    let resumed = writer(&log, &rows);
    checkpoint(&resumed, "run-1");
    enter(&resumed, "run-1");
    assert!(stands(&log, &rows, "run-1"));
    start(&resumed, "run-2");
    enter(&resumed, "run-1");
    enter(&writer(&log, &rows), "run-1");
    enter(&resumed, "run-1");
    for run_id in ["run-1", "run-2"] {
        assert!(stands(&log, &rows, run_id), "{run_id}");
    }
}

#[test]
fn a_repair_that_reaches_below_the_reading_reads_the_run_whole() {
    let (log, rows) = (MemEventLog::default(), Rows::default());
    let journal = writer(&log, &rows);
    start(&journal, "run-1");
    // A second start refuses the fold, and only a whole one judges a repair.
    append(&journal, "run-1", EventType::EffectSucceeded, json!({}));
    assert!(rows.kept.borrow()["run-1"].row.refused.is_some());
    let repair = json!({ "command": "repair", "args": { "first_seq": 2, "last_seq": 2 } });
    append(&journal, "run-1", EventType::OperatorCommanded, repair);
    assert!(stands(&log, &rows, "run-1"));
}

#[test]
fn no_row_is_kept_before_a_fence_commits() {
    let (log, rows) = (MemEventLog::default(), Rows::default());
    let journal = writer(&log, &rows);
    start(&journal, "run-1");
    log.fenced.set(true);
    enter(&journal, "run-1");
    assert_eq!(rows.kept.borrow()["run-1"].row.folded.0, 1);
    log.fenced.set(false);
    enter(&journal, "run-1");
    assert!(stands(&log, &rows, "run-1"));
}

#[test]
fn a_row_that_cannot_be_kept_fails_no_append() {
    let (log, rows) = (MemEventLog::default(), Rows::default());
    let journal = writer(&log, &rows);
    rows.refuses.set(true);
    start(&journal, "run-1");
    assert!(rows.kept.borrow().is_empty());
    rows.refuses.set(false);
    enter(&journal, "run-1");
    assert!(stands(&log, &rows, "run-1"));

    // Nor does a run whose events cannot be read again.
    let entered = log.read_stream("run-1", 2).unwrap();
    rows.kept.borrow_mut().clear();
    Keeping::default().follow(&MemEventLog::default(), &rows, "run-1", &entered);
    assert!(rows.kept.borrow().is_empty());
}

#[test]
fn an_import_and_a_reindex_keep_every_runs_row() {
    let (log, rows) = (MemEventLog::default(), Rows::default());
    let journal = writer(&log, &rows);
    start(&journal, "run-1");
    let exported = journal.export_ndjson("run-1").unwrap();
    let manifest = journal.manifest("run-1").unwrap();

    let (copy, copied) = (MemEventLog::default(), Rows::default());
    let importer = writer(&copy, &copied);
    importer
        .import_ndjson("run-1", &manifest, &exported)
        .unwrap();
    assert!(stands(&copy, &copied, "run-1"));

    copied.kept.borrow_mut().clear();
    assert_eq!(importer.reindex().unwrap(), 1);
    assert!(stands(&copy, &copied, "run-1"));
    assert_eq!(catch_up_runs(&&copy, &&copied, &|| false).unwrap(), 0);
}

#[test]
fn a_store_that_keeps_no_rows_is_handed_none() {
    let (log, projections) = (MemEventLog::default(), MemProjectionStore::default());
    assert!(!projections.keeps_runs());
    let journal = Journal::new(&log, &projections, MemCoordinationStore::default()).unwrap();
    let manifest = json!({ "feature": "f", "engine": "0.20.0", "bundle_name": "fast" });
    let started = event(EventType::RunStarted, json!({ "manifest": manifest }));
    journal.start_run("run-1", &manifest, started).unwrap();
    let kept = folded_run(&log, "run-1").unwrap();
    assert_ne!(kept.row.folded.1, ZERO_HASH);
    projections.keep_run(&kept).unwrap();
    assert!(projections.kept_runs(&KeptAsk::Rows).unwrap().is_none());
    assert!(projections.catch_up_run("run-1").unwrap().is_none());
    assert!(through(&&projections).is_none(), "nor through a borrow");
}

fn through(projections: &impl ProjectionStore) -> Option<Kept> {
    projections.catch_up_run("run-1").unwrap()
}

#[test]
fn folded_run_verifies_the_requested_stream_before_listing() {
    let (log, rows) = (MemEventLog::default(), Rows::default());
    start(&writer(&log, &rows), "a");
    let foreign = log.read_stream("a", 1).unwrap();
    log.plant_raw_stream("b", sample_manifest("b"), foreign);
    assert!(matches!(
        folded_run(&log, "b"),
        Err(StoreError::Chain(ChainError::ForeignRun { seq: 1 }))
    ));
    log.tamper_payload("a", 0, json!({}));
    assert!(matches!(
        folded_run(&log, "a"),
        Err(StoreError::Chain(ChainError::BadHash { seq: 1 }))
    ));
}
