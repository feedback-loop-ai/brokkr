use std::time::Duration;

use brokkr_protocol::AttemptReport;

use super::super::dispatch::deadline::Deadline;
use super::*;

pub(in crate::engine) fn settle_unproven_work_step(
    engine: &mut Engine,
    step: &SequenceStep,
    input: &Value,
    report: &AttemptReport,
) {
    let events = engine.store.load(&engine.run_id).unwrap();
    let deadline = Deadline::seat(10);
    let run = SequenceRun {
        events: &events,
        effect_id: "effect",
        attempt_id: "attempt",
        seat_name: "work",
        steps: std::slice::from_ref(step),
        input,
        bound: AttemptBound::new(&deadline, Duration::from_secs(10)),
        selection: &Selection::default(),
        declares_change: false,
    };
    let mut carried = Carried {
        prior_results: Map::new(),
        nearest_change: None,
        deterministic_failure: None,
        executed_sites: Vec::new(),
        all_settled: true,
        work_ran: true,
        work_head: None,
    };
    let ran = StepRun {
        record: None,
        outcome: report.settled_outcome(),
        site_failures: Default::default(),
        refused: Vec::new(),
        unproven: Unproven::seat(report),
        stderr: None,
        executed_sites: Vec::new(),
        transport_limit_exceeded: false,
    };
    let at = run.step_at(0, step, &carried);
    assert!(matches!(
        engine
            .settle_step_with_head(&run, &at, ran, &mut carried)
            .unwrap(),
        StepVerdict::Ended
    ));
}
