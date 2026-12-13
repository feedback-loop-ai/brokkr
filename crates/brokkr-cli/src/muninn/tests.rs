use super::*;

use brokkr_core::EventType;

use crate::realms::{Consumed, Pin, Published};

/// The fleet of ONE journal — what a world with a single hearth has
/// always handed the seat, and the shape every test below that predates
/// many hearths (decision 0026) still asserts.
fn dossier(store: &Store, now: &str) -> Result<Dossier> {
    dossier_of(&[Source { realm: None, store }], &[], now)
}

/// One hearth, named by the journal it reads.
fn hearth(realm: &str, journal: &Path) -> Hearth {
    Hearth {
        realms: vec![realm.to_string()],
        journal: journal.to_path_buf(),
    }
}

// ------------------------------------------------------- a fixture fleet

struct Fleet {
    dir: tempfile::TempDir,
}

impl Fleet {
    fn new() -> Fleet {
        Fleet {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn db(&self) -> PathBuf {
        self.dir.path().join("forge.db")
    }

    fn store(&self) -> Store {
        Store::open(&self.db()).unwrap()
    }

    /// A parked run: one review seat that reported a session cost, a
    /// ruling carrying two residual findings, and a park.
    fn parked(&self, run_id: &str) {
        let mut store = self.store();
        store
            .create_run(run_id, "make it shippable", "self", &json!({}))
            .unwrap();
        let mut append = |kind, payload| {
            store
                .append_next(run_id, kind, payload, None, None)
                .unwrap();
        };
        append(
            EventType::RunStarted,
            json!({"feature": "make it shippable", "manifest": {}}),
        );
        append(EventType::PhaseEntered, json!({"phase": "review"}));
        append(
            EventType::EffectRequested,
            json!({"effect_id": "eff", "seat": "review", "phase": "review"}),
        );
        append(
            EventType::EffectStarted,
            json!({"effect_id": "eff", "attempt_id": "att"}),
        );
        append(
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff", "attempt_id": "att", "checkpoint": {
                "step": "claude-code-session-finished",
                "session_id": "sess-1",
                "total_cost_usd": 1.25,
                "num_turns": 9,
            }}),
        );
        append(
            EventType::EffectSucceeded,
            json!({"effect_id": "eff", "attempt_id": "att",
                   "result": {"result": "residual"}}),
        );
        append(
            EventType::TransitionDecided,
            json!({"from": "review", "result": "residual",
                   "rule_id": "REVIEW-RESIDUAL-ABOVE-MEDIUM", "next": null,
                   "severity": null,
                   "inputs": {"max_residual_severity": "high",
                              "has_security_residual": true},
                   "problem": "residual severity above medium"}),
        );
        append(
            EventType::RunParked,
            json!({"reason": "residual severity above medium; not shippable"}),
        );
    }

    /// A run parked (`SELECT-NO-DEFAULT`) before it entered any phase:
    /// there is no phase for a retry to return to.
    fn parked_before_any_phase(&self, run_id: &str) {
        let mut store = self.store();
        store
            .create_run(run_id, "select", "self", &json!({}))
            .unwrap();
        for (kind, payload) in [
            (
                EventType::RunStarted,
                json!({"feature": "select", "manifest": {}}),
            ),
            (EventType::RunParked, json!({"reason": "SELECT-NO-DEFAULT"})),
        ] {
            store
                .append_next(run_id, kind, payload, None, None)
                .unwrap();
        }
    }

    /// A journal that genuinely does not fold: an `operator/accepted`
    /// naming a command this run never carried. No rule can read an
    /// unattached acceptance at any cursor — the case the aide must
    /// surface rather than choke on.
    fn poisoned(&self, run_id: &str) {
        let mut store = self.store();
        store
            .create_run(
                run_id,
                "the acceptance that names no command",
                "self",
                &json!({}),
            )
            .unwrap();
        let mut append = |kind, payload| {
            store
                .append_next(run_id, kind, payload, None, None)
                .unwrap();
        };
        append(
            EventType::RunStarted,
            json!({"feature": "the acceptance that names no command", "manifest": {}}),
        );
        append(EventType::PhaseEntered, json!({"phase": "verify"}));
        append(
            EventType::EffectRequested,
            json!({"effect_id": "eff", "seat": "verify", "phase": "verify"}),
        );
        append(
            EventType::EffectStarted,
            json!({"effect_id": "eff", "attempt_id": "att"}),
        );
        append(
            EventType::OperatorCommanded,
            json!({"command_id": "cmd", "command": "stop", "args": {},
                   "operator": "operator"}),
        );
        append(
            EventType::OperatorAccepted,
            json!({"command_id": "a-command-never-issued", "operator": "operator",
                   "reason": "stop it now"}),
        );
    }

    /// The live journal that used to be this fleet's poisoned one: the
    /// verbatim fixture export, replayed pair by pair — an operator
    /// `stop` accepted while the verify seat's effect was in flight.
    fn stopped_mid_flight(&self, run_id: &str) {
        crate::tests::stopped_mid_flight_store(&self.db(), run_id);
    }

    /// A completed run with no seat telemetry at all.
    fn completed(&self, run_id: &str) {
        let mut store = self.store();
        store
            .create_run(run_id, "ship it", "self", &json!({}))
            .unwrap();
        let mut append = |kind, payload| {
            store
                .append_next(run_id, kind, payload, None, None)
                .unwrap();
        };
        append(
            EventType::RunStarted,
            json!({"feature": "ship it", "manifest": {}}),
        );
        append(EventType::PhaseEntered, json!({"phase": "ship"}));
        append(
            EventType::EffectRequested,
            json!({"effect_id": "e2", "seat": "ship", "phase": "ship"}),
        );
        append(
            EventType::EffectStarted,
            json!({"effect_id": "e2", "attempt_id": "a2"}),
        );
        append(
            EventType::EffectSucceeded,
            json!({"effect_id": "e2", "attempt_id": "a2", "result": {"result": "shipped"}}),
        );
        append(
            EventType::TransitionDecided,
            json!({"from": "ship", "result": "shipped", "rule_id": "SHIP-OK",
                   "next": "done", "severity": "normal", "inputs": {},
                   "problem": null}),
        );
        append(EventType::PhaseEntered, json!({"phase": "done"}));
        append(EventType::RunCompleted, json!({}));
    }

    /// A run STOPPED on a review ruling that carries a residual, with
    /// the operator's supersede annotation on it (decision 0047 ruling
    /// 1). The ruling is seq 6, the stop is seq 7 and the annotation is
    /// seq 8 — the citation a reader follows to the operator's word.
    fn superseded(&self, run_id: &str, by_run: &str, by_seq: u64) {
        let mut store = self.store();
        store
            .create_run(run_id, "the finding closed elsewhere", "self", &json!({}))
            .unwrap();
        let mut append = |kind, payload| {
            store
                .append_next(run_id, kind, payload, None, None)
                .unwrap();
        };
        append(
            EventType::RunStarted,
            json!({"feature": "the finding closed elsewhere", "manifest": {}}),
        );
        append(EventType::PhaseEntered, json!({"phase": "review"}));
        append(
            EventType::EffectRequested,
            json!({"effect_id": "eff", "seat": "review", "phase": "review"}),
        );
        append(
            EventType::EffectStarted,
            json!({"effect_id": "eff", "attempt_id": "att"}),
        );
        append(
            EventType::EffectSucceeded,
            json!({"effect_id": "eff", "attempt_id": "att",
                   "result": {"result": "residual"}}),
        );
        append(
            EventType::TransitionDecided,
            json!({"from": "review", "result": "residual",
                   "rule_id": "REVIEW-SECURITY-HOLD", "next": null,
                   "severity": null,
                   "inputs": {"has_security_residual": true},
                   "problem": "security residual above the shipping bar"}),
        );
        append(
            EventType::RunStopped,
            json!({"reason": "security residual above the shipping bar"}),
        );
        append(
            EventType::OperatorCommanded,
            json!({"command_id": "cmd", "command": "supersede",
                   "operator": "operator",
                   "args": {"findings": [6],
                            "by": {"realm": null, "run_id": by_run, "seq": by_seq},
                            "reason": "both residuals fixed and shipped"}}),
        );
    }

    /// A run parked before any phase, then stopped by an operator whose
    /// stop names its cause in `args` (decision 0064 ruling 4).
    fn stopped_with(&self, run_id: &str, args: Value) {
        self.journal(
            run_id,
            &[
                (EventType::RunParked, json!({"reason": "SELECT-NO-DEFAULT"})),
                (
                    EventType::OperatorCommanded,
                    json!({"command_id": "cmd", "command": "stop", "operator": "operator",
                           "args": args}),
                ),
                (
                    EventType::OperatorAccepted,
                    json!({"command_id": "cmd", "operator": "operator", "reason": "r"}),
                ),
                (EventType::RunStopped, json!({"reason": "OPERATOR-STOP"})),
            ],
        );
    }

    /// A run the policy table stopped because its smith reported it could
    /// not proceed: `blocked` (decision 0064 addendum ruling 1).
    fn blocked(&self, run_id: &str) {
        let effect = |kind, extra: Value| {
            let mut payload = json!({"effect_id": "eff", "attempt_id": "att"});
            payload
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            (kind, payload)
        };
        self.journal(
            run_id,
            &[
                (EventType::PhaseEntered, json!({"phase": "implement"})),
                effect(
                    EventType::EffectRequested,
                    json!({"seat": "implement", "phase": "implement"}),
                ),
                effect(EventType::EffectStarted, json!({})),
                effect(
                    EventType::EffectSucceeded,
                    json!({"result": {"result": "blocked"}}),
                ),
                (
                    EventType::TransitionDecided,
                    json!({"from": "implement", "result": "blocked", "rule_id": "IMPL-BLOCKED",
                           "next": "stop", "severity": "hard", "inputs": {}, "problem": null}),
                ),
                (EventType::PhaseEntered, json!({"phase": "stop"})),
                (
                    EventType::RunStopped,
                    json!({"reason": "hard stop ruled by IMPL-BLOCKED"}),
                ),
            ],
        );
    }

    /// A run started and carried through `events`.
    fn journal(&self, run_id: &str, events: &[(EventType, Value)]) {
        let mut store = self.store();
        store
            .create_run(run_id, run_id, "self", &json!({}))
            .unwrap();
        let started = (
            EventType::RunStarted,
            json!({"feature": run_id, "manifest": {}}),
        );
        for (kind, payload) in std::iter::once(&started).chain(events) {
            store
                .append_next(run_id, *kind, payload.clone(), None, None)
                .unwrap();
        }
    }
}

/// Decision 0064 ruling 6: Muninn queues a run by its ending. A settled
/// run is never offered as work, whatever the report says of it; one whose
/// work was never judged is offered as the action it wants, retry or
/// unblock, and is recorded so. The dossier's row says the ending, and its
/// fleet's ledger counts each run its success rate excluded (ruling 7).
#[test]
fn the_work_queue_refuses_a_settled_run_and_offers_an_unjudged_one_as_its_action() {
    let fleet = Fleet::new();
    let by = json!({"realm": null, "run_id": "later"});
    fleet.stopped_with("superseded-run", json!({"cause": "superseded", "by": by}));
    fleet.stopped_with("withdrawn-run", json!({"cause": "withdrawn"}));
    fleet.stopped_with(
        "landed-run",
        json!({"cause": "delivered-elsewhere", "ref": "abc123"}),
    );
    fleet.stopped_with("outage-run", json!({"cause": "infrastructure"}));
    fleet.blocked("blocked-run");
    let store = Store::open_read_only(&fleet.db()).unwrap();
    let dossier = dossier(&store, NOW).unwrap();
    let runs = dossier.value["runs"].as_array().unwrap();
    let row = |run_id: &str| runs.iter().find(|run| run["run_id"] == run_id).unwrap();
    let queued = |run_id: &str| {
        let entry = json!({"run_id": run_id, "seq": row(run_id)["seq"], "finding": "f",
                           "reasoning": "r"});
        validate(
            &dossier,
            &json!({"result": "proposed", "inputs": {"fleet_summary": "s",
                    "parked_runs": [], "work_queue": [entry]}}),
        )
    };
    for (run_id, ending) in [
        ("superseded-run", Ending::Superseded),
        ("withdrawn-run", Ending::Withdrawn),
        ("landed-run", Ending::DeliveredElsewhere),
    ] {
        assert_eq!(row(run_id)["status"], ending.word());
        let cited = (
            None,
            run_id.to_string(),
            row(run_id)["seq"].as_u64().unwrap(),
        );
        let refusal = queue::Refusal::Settled {
            run_id: run_id.to_string(),
            ending,
        };
        assert_eq!(queue::offer(&dossier, &cited), Err(refusal.clone()));
        assert_eq!(queued(run_id).err(), Some(Unusable::Settled(refusal)));
    }
    for (run_id, ending, offer, word) in [
        ("outage-run", "infrastructure", queue::Offer::Retry, "retry"),
        ("blocked-run", "blocked", queue::Offer::Unblock, "unblock"),
    ] {
        assert_eq!(row(run_id)["status"], ending);
        let report = queued(run_id).unwrap();
        let Queued::Run(entry) = &report.work_queue[0] else {
            panic!("a run fact is queued as a run");
        };
        assert_eq!(entry.offered_as, Some(offer));
        let line = format!(
            "  queue {run_id} seq {} · offered as {word} · f · r\n",
            entry.seq
        );
        let rendered = render(&json!({"work_queue": report.work_queue}));
        assert!(rendered.contains(&line), "{rendered}");
    }
    assert_eq!(dossier.value["fleet"]["stopped"], 5);
    assert_eq!(
        dossier.value["fleet"]["ledger"]["text"],
        "0 of 0 shipped (—) · 5 excluded: 1 blocked, 1 superseded, 1 infrastructure, \
         1 delivered-elsewhere, 1 withdrawn · 0 unclassified"
    );
}

/// Deliberately far ahead of any wall clock a fixture is written under,
/// so `age` is a real elapsed span rather than a negative one.
const NOW: &str = "2099-01-01T00:00:00Z";

fn dossier_at_now(db: &Path) -> Dossier {
    let store = Store::open_read_only(db).unwrap();
    dossier(&store, NOW).unwrap()
}

fn parked_dossier() -> Dossier {
    let fleet = Fleet::new();
    fleet.parked("parked-run");
    fleet.completed("done-run");
    let store = Store::open_read_only(&fleet.db()).unwrap();
    dossier(&store, NOW).unwrap()
}

// ------------------------------------------------------------- the dossier

#[test]
fn the_dossier_counts_a_provider_wait_as_running() {
    let (_dir, db) = crate::tests::cooling::mixed_cooling_journal();
    {
        let mut store = Store::open(&db).unwrap();
        store.create_run("r2", "live", "self", &json!({})).unwrap();
        store
            .append_next(
                "r2",
                EventType::RunStarted,
                json!({"feature": "live"}),
                None,
                None,
            )
            .unwrap();
    }
    let derived = dossier_at_now(&db);
    let fleet = &derived.value["fleet"];
    assert_eq!(fleet["runs"], 2);
    assert_eq!(fleet["running"], 2);
    assert_eq!(fleet["awaiting_operator"], 0);
}

#[test]
fn the_dossier_is_derived_from_the_view_models_and_carries_its_citations() {
    let derived = parked_dossier();
    assert_eq!(derived.value["dossier_version"], 1);
    assert_eq!(derived.value["generated_at"], NOW);
    assert_eq!(derived.value["fleet"]["runs"], 2);
    assert_eq!(derived.value["fleet"]["awaiting_operator"], 1);
    assert_eq!(derived.value["fleet"]["completed"], 1);
    assert_eq!(derived.value["fleet"]["running"], 0);
    assert_eq!(derived.value["fleet"]["stopped"], 0);

    let runs = derived.value["runs"].as_array().unwrap();
    let parked = runs
        .iter()
        .find(|run| run["run_id"] == "parked-run")
        .unwrap();
    assert_eq!(parked["status"], "awaiting_operator");
    assert_eq!(parked["seq"], 8);
    assert_eq!(parked["phase"], "review");
    assert_eq!(
        parked["park_reason"],
        "residual severity above medium; not shippable"
    );
    assert_eq!(parked["operator_commands"], json!(["retry", "stop"]));
    assert_eq!(parked["cost_usd"], 1.25);
    assert!(
        parked["age"].as_str().is_some_and(|age| age.ends_with('m')),
        "age is derived against the clock the caller passed: {}",
        parked["age"]
    );
    assert_eq!(
        parked["last_ruling"]["rule_id"],
        "REVIEW-RESIDUAL-ABOVE-MEDIUM"
    );
    assert_eq!(parked["seats"][0]["seat"], "review");
    assert_eq!(parked["seats"][0]["cost_usd"], 1.25);

    let done = runs.iter().find(|run| run["run_id"] == "done-run").unwrap();
    assert_eq!(
        done["status"], "shipped",
        "a finished run's row says its ending"
    );
    assert_eq!(
        done["operator_commands"],
        json!([]),
        "a completed run admits no operator command"
    );
    assert_eq!(
        done["cost_usd"],
        Value::Null,
        "no telemetry means no claim, not a zero"
    );

    let findings = derived.value["residual_findings"].as_array().unwrap();
    assert_eq!(findings.len(), 2);
    assert_eq!(findings[0]["run_id"], "parked-run");
    assert_eq!(findings[0]["seq"], 7);

    // The head of each run and every ruling a finding came from.
    assert!(derived.states("parked-run", 8));
    assert!(derived.states("parked-run", 7));
    assert!(derived.states("done-run", 8));
    assert!(!derived.states("parked-run", 3));
    assert!(!derived.states("no-such-run", 8));
    assert!(derived.admits("parked-run", "retry"));
    assert!(!derived.admits("parked-run", "ship"));
    assert!(!derived.admits("done-run", "retry"));
    assert!(!derived.admits("no-such-run", "retry"));
}

/// The engine refuses a retry on a run parked before any phase with
/// `no_phase_to_retry`, so the dossier offers `stop` alone beside its
/// `phase: null` rather than suggesting a command that is refused.
#[test]
fn a_run_parked_before_any_phase_admits_only_stop() {
    let fleet = Fleet::new();
    fleet.parked_before_any_phase("phaseless-run");
    let store = Store::open_read_only(&fleet.db()).unwrap();
    let derived = dossier(&store, NOW).unwrap();
    let run = &derived.value["runs"][0];
    assert_eq!(run["status"], "awaiting_operator");
    assert_eq!(run["phase"], Value::Null);
    assert_eq!(run["operator_commands"], json!(["stop"]));
    assert!(derived.admits("phaseless-run", "stop"));
    assert!(!derived.admits("phaseless-run", "retry"));
}

/// The run the quarantine was written for is no longer quarantined:
/// the fold has the arm for an operator stop accepted mid-flight, so
/// the aide reads the live journal as what it is. No finding, no
/// `quarantined` count — a run that reads is not a fault to surface.
#[test]
fn an_operator_stop_mid_flight_leaves_the_dossier_no_quarantine_to_report() {
    let fleet = Fleet::new();
    fleet.parked("parked-run");
    fleet.stopped_mid_flight("stopped-mid-flight");
    let derived = dossier_at_now(&fleet.db());

    assert_eq!(derived.value["fleet"]["runs"], 2);
    assert_eq!(
        derived.value["fleet"]["running"], 0,
        "an accepted stop with no ending is not running: {}",
        derived.value["fleet"]
    );
    assert_eq!(
        derived.value["fleet"]["quarantined"], 0,
        "nothing to quarantine: {}",
        derived.value["fleet"]
    );
    let runs = derived.value["runs"].as_array().unwrap();
    let stopped = runs
        .iter()
        .find(|run| run["run_id"] == "stopped-mid-flight")
        .expect("the run is listed");
    assert_eq!(stopped["status"], "stopping");
    assert_eq!(stopped["seq"], 105);
    assert_eq!(stopped["phase"], "verify");
    assert_eq!(stopped["fold_error"], Value::Null);

    // The quarantine finding is gone with it: the only findings left
    // are the parked run's own residuals.
    let findings = derived.value["residual_findings"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .all(|finding| finding["run_id"] == "parked-run"),
        "no quarantine finding survives: {findings:?}"
    );
    assert!(
        findings
            .iter()
            .all(|finding| finding["input"] != "journal_folds"),
        "{findings:?}"
    );
}

/// The fleet fault that grounded the aide: one run whose journal does
/// not fold used to abort the whole dossier, so a single poisoned
/// journal blinded the overseer to every healthy run. It is now a
/// quarantined row AND a finding — an unfoldable journal is exactly
/// what an operator's aide exists to surface — and the seat can propose
/// about it, because the dossier states the sequence the fold refused
/// at as a citable fact.
#[test]
fn one_unfoldable_journal_is_a_finding_and_the_rest_of_the_fleet_still_reads() {
    let fleet = Fleet::new();
    fleet.parked("parked-run");
    fleet.poisoned("poisoned-run");
    fleet.completed("done-run");
    let store = Store::open_read_only(&fleet.db()).unwrap();
    let derived = dossier(&store, NOW).unwrap();

    // Every run is still read, and the healthy ones keep their facts.
    assert_eq!(derived.value["fleet"]["runs"], 3);
    assert_eq!(derived.value["fleet"]["awaiting_operator"], 1);
    assert_eq!(derived.value["fleet"]["completed"], 1);
    assert_eq!(derived.value["fleet"]["quarantined"], 1);
    let runs = derived.value["runs"].as_array().unwrap();
    let poisoned = runs
        .iter()
        .find(|run| run["run_id"] == "poisoned-run")
        .expect("the poisoned run is listed, not dropped");
    assert_eq!(poisoned["status"], "?");
    assert_eq!(poisoned["seq"], 6, "the sequence the fold refused at");
    assert_eq!(poisoned["phase"], Value::Null);
    assert_eq!(poisoned["feature"], "the acceptance that names no command");
    assert_eq!(poisoned["operator_commands"], json!([]));
    let fold_error = poisoned["fold_error"].as_str().unwrap();
    assert!(
        fold_error.starts_with("event 6: operator/accepted without a matching command"),
        "the row carries the fold's own words: {fold_error}"
    );

    // …and it is raised as a finding beside the evaluator's own.
    let findings = derived.value["residual_findings"].as_array().unwrap();
    let quarantined = findings
        .iter()
        .find(|finding| finding["run_id"] == "poisoned-run")
        .expect("the quarantined run is a finding the seat can read");
    assert_eq!(quarantined["seq"], 6);
    assert_eq!(quarantined["input"], "journal_folds");
    assert_eq!(quarantined["value"], "false");
    assert!(
        quarantined["line"]
            .as_str()
            .unwrap()
            .contains("journal does not fold"),
        "{quarantined}"
    );
    assert_eq!(
        findings.len(),
        3,
        "the parked run's two residuals are still there: {findings:?}"
    );

    // The seat may propose about it: the citation validates, and no
    // operator command is admitted for a run nothing could fold.
    let queued = validate(
        &derived,
        &reported(json!({
            "fleet_summary": "one journal does not fold",
            "parked_runs": [],
            "work_queue": [{
                "run_id": "poisoned-run", "seq": 6,
                "finding": "the journal does not fold",
                "reasoning": "an unreadable run is the first thing to look at",
            }],
        })),
    )
    .unwrap();
    assert_eq!(queued.citations, [(None, "poisoned-run".to_string(), 6)]);
    let refused = validate(
        &derived,
        &reported(json!({
            "fleet_summary": "one journal does not fold",
            "parked_runs": [{
                "run_id": "poisoned-run", "seq": 6, "command": "retry",
                "reasoning": "just retry it",
            }],
            "work_queue": [],
        })),
    )
    .err()
    .expect("a run nothing could fold admits no command");
    assert_eq!(
        refused,
        not_admitted("a parked-run proposal", "retry", "poisoned-run")
    );

    // And the seat may not dress the unfoldable run in a realm: the
    // dossier states that fact keyed by NO realm, so a citation that
    // claims one disagrees with the record and is refused saying so.
    let dressed = validate(
        &derived,
        &reported(json!({
            "fleet_summary": "one journal does not fold",
            "parked_runs": [],
            "work_queue": [{
                "run_id": "poisoned-run", "seq": 6, "realm": "alpha",
                "finding": "the journal does not fold",
                "reasoning": "an unreadable run is the first thing to look at",
            }],
        })),
    )
    .err()
    .expect("a realm the dossier does not state is refused");
    assert_eq!(
        dressed,
        Unusable::OtherRealm {
            what: "a work-queue entry",
            run_id: "poisoned-run".to_string(),
            seq: 6,
            claimed: "alpha".to_string(),
            stated: None,
        }
    );
}

/// Decision 0047 ruling 4: the dossier carries the mark, the annotation
/// is a citable fact, the superseding run's ruling is one too when this
/// reading covers it, and the count says how many were closed.
#[test]
fn the_dossier_marks_a_superseded_finding_counts_it_and_makes_it_citable() {
    let fleet = Fleet::new();
    fleet.completed("done-run");
    fleet.superseded("held-run", "done-run", 6);
    fleet.parked("parked-run");
    let store = Store::open_read_only(&fleet.db()).unwrap();
    let derived = dossier(&store, NOW).unwrap();

    let findings = derived.value["residual_findings"].as_array().unwrap();
    let held = findings
        .iter()
        .find(|finding| finding["run_id"] == "held-run")
        .expect("a superseded finding is still a finding");
    assert_eq!(held["seq"], 6, "the ruling it was read from");
    assert_eq!(held["superseded"]["seq"], 8, "the annotation's own seq");
    assert_eq!(held["superseded"]["by"]["run_id"], "done-run");
    assert_eq!(held["superseded"]["by"]["seq"], 6);
    assert_eq!(held["superseded"]["by"]["realm"], Value::Null);
    assert_eq!(held["superseded"]["operator"], "operator");
    assert_eq!(
        held["superseded"]["reason"],
        "both residuals fixed and shipped"
    );
    assert!(held["line"]
        .as_str()
        .expect("the finding renders")
        .ends_with("superseded by done-run seq 6"));

    // The parked run's findings are untouched: only what was named is
    // marked.
    assert!(findings
        .iter()
        .filter(|finding| finding["run_id"] == "parked-run")
        .all(|finding| finding["superseded"] == Value::Null));

    assert_eq!(
        derived.value["fleet"]["superseded_findings"], 1,
        "counted, not hidden: {}",
        derived.value["fleet"]
    );
    assert_eq!(derived.value["fleet"]["stopped"], 1);

    // Both new facts are citable: the annotation itself, and the ruling
    // of the run that closed the finding.
    assert!(derived.states("held-run", 8), "the annotation is a fact");
    assert!(derived.states("done-run", 6), "so is the ruling it cites");
    // A superseding run outside this reading states nothing: the
    // dossier never invents a fact about a journal nobody opened.
    let elsewhere = Fleet::new();
    elsewhere.superseded("held-run", "a-run-in-another-world", 21);
    let store = Store::open_read_only(&elsewhere.db()).unwrap();
    let derived = dossier(&store, NOW).unwrap();
    assert_eq!(derived.value["fleet"]["superseded_findings"], 1);
    assert!(derived.states("held-run", 8));
    assert!(!derived.states("a-run-in-another-world", 21));
}

/// Ruling 5: the annotation is citable, so a report may say the finding
/// was closed and have that checked — and the finding itself does not
/// reach the queue.
#[test]
fn a_report_may_cite_the_annotation_and_leaves_the_finding_out_of_the_queue() {
    let fleet = Fleet::new();
    fleet.completed("done-run");
    fleet.superseded("held-run", "done-run", 6);
    let store = Store::open_read_only(&fleet.db()).unwrap();
    let derived = dossier(&store, NOW).unwrap();

    let report = validate(
        &derived,
        &reported(json!({
            "fleet_summary": "two runs; one finding was superseded by done-run",
            "parked_runs": [],
            "work_queue": [{
                "run_id": "held-run", "seq": 8,
                "finding": "the operator recorded that done-run closed this finding",
                "reasoning": "noted for the record; nothing is left to do here",
            }],
        })),
    )
    .expect("the annotation is a fact the dossier states");
    assert_eq!(
        report.citations,
        vec![(None, "held-run".to_string(), 8)],
        "the citation resolves to the annotation, not to the ruling",
    );
    assert!(
        !report
            .work_queue
            .iter()
            .any(|entry| json!(entry)["seq"] == json!(6)),
        "the superseded finding itself is not queued: {:?}",
        json!(report.work_queue),
    );

    // Muninn may not propose the command either: a run that has
    // finished admits none, so a `supersede` proposal is refused.
    let refused = validate(
        &derived,
        &reported(json!({
            "fleet_summary": "two runs",
            "parked_runs": [{
                "run_id": "held-run", "seq": 8, "command": "supersede",
                "reasoning": "it looks closed to me",
            }],
            "work_queue": [],
        })),
    )
    .err()
    .expect("a run that has finished admits no operator command");
    assert_eq!(
        refused,
        not_admitted("a parked-run proposal", "supersede", "held-run")
    );
}

#[test]
fn an_empty_fleet_is_an_empty_dossier_not_a_failure() {
    let fleet = Fleet::new();
    drop(fleet.store());
    let store = Store::open_read_only(&fleet.db()).unwrap();
    let derived = dossier(&store, NOW).unwrap();
    assert_eq!(derived.value["fleet"]["runs"], 0);
    assert_eq!(derived.value["runs"], json!([]));
    assert_eq!(derived.value["residual_findings"], json!([]));
    assert!(derived.facts.is_empty());
}

#[test]
fn a_run_the_journal_cannot_read_names_itself_rather_than_vanishing() {
    // A journal that does not FOLD is quarantined and reported: the aide
    // still reads the rest of the fleet. A journal that cannot be READ
    // at all is quarantined the same way (#377) — the store listed the
    // run, so the row can name it — in the store's own words, cited at
    // the position before the first event, since none could be read.
    let fleet = Fleet::new();
    let mut store = fleet.store();
    store
        .create_run("empty-run", "never started", "self", &json!({}))
        .unwrap();
    drop(store);
    let reader = Store::open_read_only(&fleet.db()).unwrap();
    let derived = dossier(&reader, NOW).unwrap();
    assert_eq!(derived.value["runs"][0]["status"], "?");
    assert_eq!(derived.value["runs"][0]["fold_error"], "journal is empty");
    assert_eq!(derived.value["fleet"]["quarantined"], 1);
    // An empty journal has no event to cite: the citation is the
    // position before the first one.
    assert!(derived.states("empty-run", 0));
    drop(reader);

    let broken = Fleet::new();
    let mut store = broken.store();
    store
        .create_run("broken-run", "unreadable", "self", &json!({}))
        .unwrap();
    drop(store);
    let conn = rusqlite::Connection::open(broken.db()).unwrap();
    brokkr_store::test_support::plant_event(&conn, "broken-run", &1, "x", "not an envelope")
        .unwrap();
    drop(conn);
    let reader = Store::open_read_only(&broken.db()).unwrap();
    let derived = dossier(&reader, NOW).unwrap();
    assert_eq!(derived.value["runs"][0]["run_id"], "broken-run");
    assert_eq!(derived.value["runs"][0]["status"], "?");
    assert_eq!(derived.value["runs"][0]["seq"], 0);
    assert_eq!(
        derived.value["runs"][0]["fold_error"],
        format!(
            "the journal '{}' is damaged (run 'broken-run' holds an envelope at seq 1 that is \
             not JSON); nothing was read from it; restore it from a backup with `brokkr \
             journal restore` and see the guide's \"A damaged journal\" (#1000)",
            broken.db().display()
        )
    );
    assert_eq!(derived.value["fleet"]["quarantined"], 1);
    assert!(derived.states("broken-run", 0));
}

#[test]
fn a_database_that_cannot_be_opened_is_named_before_anything_is_asked_of_it() {
    let dir = tempfile::tempdir().unwrap();
    let error = run(
        &[hearth("solo", &dir.path().join("absent.db"))],
        None,
        &dir.path().join("agents"),
        &dir.path().join("adapters"),
        &dir.path().join("muninn.ndjson"),
        NOW,
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("absent.db"), "{error}");
    assert!(error.contains("for reading"), "{error}");
}

// -------------------------------- many hearths (0026 rulings 3 and 5)

/// Two hearths, each with its own runs, read side by side.
fn many_hearth_dossier(alpha: &Fleet, beta: &Fleet) -> Dossier {
    two_hearth_dossier(alpha, beta, &[])
}

/// [`many_hearth_dossier`] over a map that draws `crossings`.
fn two_hearth_dossier(alpha: &Fleet, beta: &Fleet, crossings: &[RealmCrossings]) -> Dossier {
    let alpha_store = Store::open_read_only(&alpha.db()).unwrap();
    let beta_store = Store::open_read_only(&beta.db()).unwrap();
    dossier_of(
        &[
            Source {
                realm: Some("alpha"),
                store: &alpha_store,
            },
            Source {
                realm: Some("beta"),
                store: &beta_store,
            },
        ],
        crossings,
        NOW,
    )
    .unwrap()
}

/// The raven flies over every hearth the map names, and every fact it
/// states says which one it came from (decision 0026 ruling 3).
#[test]
fn a_many_hearth_dossier_states_the_realm_every_fact_came_from() {
    let alpha = Fleet::new();
    alpha.parked("parked-run");
    let beta = Fleet::new();
    beta.completed("done-run");
    beta.poisoned("poisoned-run");
    let derived = many_hearth_dossier(&alpha, &beta);

    let rows = derived.value["runs"].as_array().unwrap();
    let seen: Vec<(&str, &str)> = rows
        .iter()
        .map(|row| {
            (
                row["realm"].as_str().unwrap(),
                row["run_id"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            ("alpha", "parked-run"),
            ("beta", "done-run"),
            ("beta", "poisoned-run"),
        ]
    );
    // The world states its shape, and the counts are the whole world's.
    assert_eq!(derived.value["fleet"]["realms"], json!(["alpha", "beta"]));
    assert_eq!(derived.value["fleet"]["runs"], json!(3));
    assert_eq!(derived.value["fleet"]["quarantined"], json!(1));

    // Findings are cited per realm too — the quarantined journal is
    // beta's, and the parked run's residuals are alpha's.
    let findings = derived.value["residual_findings"].as_array().unwrap();
    assert!(findings
        .iter()
        .any(|f| f["realm"] == json!("beta") && f["run_id"] == json!("poisoned-run")));
    assert!(findings
        .iter()
        .any(|f| f["realm"] == json!("alpha") && f["run_id"] == json!("parked-run")));

    // And the closed set a proposal may cite carries the realm.
    assert!(derived
        .facts
        .iter()
        .any(|(realm, run_id, _)| realm.as_deref() == Some("alpha") && run_id == "parked-run"));
}

/// A validated report carries the realm back out, whether or not the
/// seat wrote one — and a seat that names the WRONG realm is refused
/// rather than quietly corrected (decision 0001).
#[test]
fn a_proposal_is_recorded_under_the_realm_the_dossier_states_for_it() {
    let alpha = Fleet::new();
    alpha.parked("parked-run");
    let beta = Fleet::new();
    beta.completed("done-run");
    let derived = many_hearth_dossier(&alpha, &beta);

    let report = validate(
        &derived,
        &reported(json!({
            "fleet_summary": "one parked run in alpha",
            "parked_runs": [{
                "realm": "alpha",
                "run_id": "parked-run", "seq": 8, "command": "stop",
                "reasoning": "the ruling was hard",
            }],
            "work_queue": [{
                "run_id": "parked-run", "seq": 7,
                "finding": "max_residual_severity: high",
                "reasoning": "the highest residual in the world",
            }],
        })),
    )
    .unwrap();
    // Named or unnamed in the report, the record cites the realm.
    assert_eq!(json!(report.parked_runs)[0]["realm"], json!("alpha"));
    assert_eq!(json!(report.work_queue)[0]["realm"], json!("alpha"));
    assert_eq!(
        report.citations,
        vec![
            (Some("alpha".to_string()), "parked-run".to_string(), 7),
            (Some("alpha".to_string()), "parked-run".to_string(), 8),
        ]
    );

    let wrong = validate(
        &derived,
        &reported(json!({
            "fleet_summary": "one parked run",
            "parked_runs": [{
                "realm": "beta",
                "run_id": "parked-run", "seq": 8, "command": "stop",
                "reasoning": "in the wrong world",
            }],
            "work_queue": [],
        })),
    )
    .err()
    .expect("a report naming the wrong realm is refused");
    assert_eq!(
        wrong,
        Unusable::OtherRealm {
            what: "a parked-run proposal",
            run_id: "parked-run".to_string(),
            seq: 8,
            claimed: "beta".to_string(),
            stated: Some("alpha".to_string()),
        }
    );
}

/// A reader must be able to follow a proposal back to the journal it was
/// read in, so the record spells the realm — and a one-hearth world's
/// record is exactly the record it always was.
#[test]
fn the_record_names_the_realm_only_where_there_was_more_than_one() {
    let many = render(&json!({
        "recorded_at": NOW,
        "fleet_summary": "one parked run in alpha",
        "parked_runs": [{"realm": "alpha", "run_id": "parked-run", "seq": 8,
                         "command": "stop", "reasoning": "hard ruling"}],
        "work_queue": [],
        "citations": [{"realm": "alpha", "run_id": "parked-run", "seq": 8}],
    }));
    assert!(many.contains("parked alpha/parked-run seq 8"), "{many}");
    assert!(many.contains("cites: alpha/parked-run seq 8"), "{many}");

    let one = render(&json!({
        "recorded_at": NOW,
        "fleet_summary": "one parked run",
        "parked_runs": [{"run_id": "parked-run", "seq": 8,
                         "command": "stop", "reasoning": "hard ruling"}],
        "work_queue": [],
        "citations": [{"run_id": "parked-run", "seq": 8}],
    }));
    assert!(one.contains("parked parked-run seq 8"), "{one}");
    assert!(one.contains("cites: parked-run seq 8"), "{one}");
}

/// Ruling 5: journals never merge. Two hearths holding a run under the
/// SAME id are two rows in two realms — never one row, and never one
/// fold across both journals.
#[test]
fn two_hearths_holding_one_run_id_stay_two_runs() {
    let alpha = Fleet::new();
    alpha.completed("shared-id");
    let beta = Fleet::new();
    beta.parked("shared-id");
    let derived = many_hearth_dossier(&alpha, &beta);
    let rows = derived.value["runs"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0]["realm"], json!("alpha"));
    assert_eq!(rows[0]["status"], json!("shipped"));
    assert_eq!(rows[1]["realm"], json!("beta"));
    assert_eq!(rows[1]["status"], json!("awaiting_operator"));
    // The two sides of a citation agree on which hearth answers for a
    // shared id: the first the map names, for the realm and for the
    // commands alike. Alpha's run is completed, so it admits none.
    assert_eq!(
        derived.realm_of("shared-id", rows[0]["seq"].as_u64().unwrap()),
        Some(Some("alpha"))
    );
    assert_eq!(derived.commands["shared-id"], Vec::<String>::new());
}

// ---------------------- crossings (decision 0057, slice vi)

fn published(name: &str, path: &str) -> Published {
    Published {
        name: name.to_string(),
        path: path.to_string(),
    }
}

fn consumed(name: &str, publisher: &str, pin: Pin) -> Consumed {
    Consumed {
        name: name.to_string(),
        publisher: publisher.to_string(),
        pin,
    }
}

fn realm_crossings(
    realm: &str,
    publishes: Vec<Published>,
    consumes: Vec<Consumed>,
) -> RealmCrossings {
    RealmCrossings {
        realm: realm.to_string(),
        publishes,
        consumes,
    }
}

/// A dossier over the given crossing reports, with an empty journal per
/// realm so the run half states nothing and the crossing half stands
/// alone.
fn crossing_dossier(crossings: &[RealmCrossings]) -> Dossier {
    let fleet = Fleet::new();
    drop(fleet.store());
    let store = Store::open_read_only(&fleet.db()).unwrap();
    dossier_of(
        &[
            Source {
                realm: Some("alpha"),
                store: &store,
            },
            Source {
                realm: Some("beta"),
                store: &store,
            },
        ],
        crossings,
        NOW,
    )
    .unwrap()
}

/// The refusal a moved pin carries in [`three_pin_crossings`].
const MOVED_LINE: &str = "realm 'beta' consumes crossing 'billing.api' from realm 'alpha' \
                          pinned at aaa, but contracts/billing.v1.schema.json hashes to bbb";

/// Alpha publishes one crossing, and beta consumes three, one in each
/// state a pin can be in.
fn three_pin_crossings() -> Vec<RealmCrossings> {
    vec![
        realm_crossings(
            "alpha",
            vec![published("orders.api", "contracts/orders.v1.schema.json")],
            Vec::new(),
        ),
        realm_crossings(
            "beta",
            Vec::new(),
            vec![
                consumed("orders.api", "alpha", Pin::Matching),
                consumed("billing.api", "alpha", Pin::Moved(MOVED_LINE.to_string())),
                consumed(
                    "audit.api",
                    "ledger",
                    Pin::Unchecked(
                        "realm 'ledger' publishes it and its file could not be read".to_string(),
                    ),
                ),
            ],
        ),
    ]
}

/// The raven states what every mapped realm publishes and consumes —
/// each publication's declared path, each consumption's publishing realm
/// and its own pin state, never a bare count — and a pin that moved
/// becomes a FINDING under the CONSUMING realm — the realm whose run
/// would refuse — never under the publisher's. A matching pin and a pin
/// nobody could check are stated but are not findings.
#[test]
fn a_moved_crossing_is_a_finding_under_the_consuming_realm() {
    let moved_line = MOVED_LINE;
    let crossings = three_pin_crossings();
    let derived = crossing_dossier(&crossings);

    let stated = derived.value["crossings"].as_array().unwrap();
    assert_eq!(stated.len(), 2, "{stated:?}");
    assert_eq!(stated[0]["realm"], "alpha");
    assert_eq!(
        stated[0]["publishes"],
        json!([{"name": "orders.api", "path": "contracts/orders.v1.schema.json"}])
    );
    assert_eq!(stated[0]["consumes"], json!([]));
    assert_eq!(stated[1]["realm"], "beta");
    assert_eq!(stated[1]["publishes"], json!([]));
    assert_eq!(
        stated[1]["consumes"],
        json!([
            {"name": "orders.api", "realm": "alpha", "pin": "matching", "detail": null},
            {"name": "billing.api", "realm": "alpha", "pin": "moved", "detail": moved_line},
            {"name": "audit.api", "realm": "ledger", "pin": "unchecked",
             "detail": "realm 'ledger' publishes it and its file could not be read"},
        ]),
        "identities, publishers and individual pin states all survive"
    );

    let findings = derived.value["residual_findings"].as_array().unwrap();
    let moved = findings
        .iter()
        .find(|finding| finding.get("crossing").is_some())
        .expect("the moved pin is a finding");
    assert_eq!(moved["realm"], "beta", "charged to the consumer");
    assert_eq!(moved["publisher"], "alpha");
    assert_eq!(moved["input"], "crossing_pins");
    assert_eq!(moved["value"], "moved");
    assert!(moved["line"].as_str().unwrap().contains("hashes to bbb"));
    assert!(
        findings
            .iter()
            .filter(|finding| finding.get("crossing").is_some())
            .count()
            == 1,
        "one moved pin, one finding — the matching and unchecked pins are not: {findings:?}"
    );

    // The closed set a report may cite for a contract: the moved pin's
    // consuming realm and name, and nothing else.
    assert_eq!(
        derived.crossings,
        vec![("beta".to_string(), "billing.api".to_string())]
    );
    assert!(derived.states_crossing("beta", "billing.api"));
    assert!(!derived.states_crossing("beta", "orders.api"));
    assert!(!derived.states_crossing("alpha", "billing.api"));
    assert!(!derived.states_crossing("beta", "ghost.api"));
    assert!(!derived.states_crossing("alpha", "ghost.api"));
}

/// A report that draws a crossing but has no entry to state adds no
/// `crossings` key: the guard is on the entries, never on a count.
#[test]
fn an_empty_crossing_report_adds_no_crossing_key() {
    let derived = crossing_dossier(&[realm_crossings("alpha", Vec::new(), Vec::new())]);
    assert!(derived.value.get("crossings").is_none(), "{derived:?}");
    assert!(derived.crossings.is_empty());
}

/// A publication the publisher cannot produce reaches the dossier through
/// the runtime it was loaded from: `World::inspect` → `world_crossings` →
/// dossier, with the consumer's pin stated as `unchecked`, its publishing
/// realm named, and no matching claim and no finding invented.
#[test]
fn an_unreadable_publication_is_unchecked_in_the_dossier_and_never_matching() {
    let dir = tempfile::tempdir().unwrap();
    let map = dir.path().join("realms.json");
    std::fs::write(
        &map,
        json!({
            "schema": "forge.realms/v5",
            "realms": [
                {"name": "alpha", "path": "alpha", "default_branch": "main",
                 "publishes": [{"name": "orders.api",
                                "path": "contracts/orders.v1.schema.json"}]},
                {"name": "beta", "path": "beta", "default_branch": "main",
                 "consumes": [{"name": "orders.api", "realm": "alpha",
                               "sha256": "a".repeat(64)}]},
            ],
            "journal": "j.db",
        })
        .to_string(),
    )
    .unwrap();
    // Nothing was written where alpha's map row says its file lives.
    let world = World::inspect(dir.path(), Some(&map)).unwrap().unwrap();
    let derived = crossing_dossier(&world_crossings(Some(&world)));

    let beta = &derived.value["crossings"][1];
    assert_eq!(beta["realm"], "beta");
    assert_eq!(
        beta["consumes"],
        json!([{
            "name": "orders.api",
            "realm": "alpha",
            "pin": "unchecked",
            "detail": "realm 'alpha' publishes it and its file could not be read",
        }])
    );
    assert!(
        beta["consumes"][0]["pin"] != json!("matching"),
        "a pin nobody checked is never called matching"
    );
    assert!(
        derived.value["residual_findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|finding| finding.get("crossing").is_none()),
        "an unreadable publication is the publisher's fault, not the consumer's finding"
    );
    assert!(derived.crossings.is_empty());
}

/// A dossier in which beta's pin on alpha's `orders.api` has moved.
fn moved_contract_dossier() -> Dossier {
    crossing_dossier(&[realm_crossings(
        "beta",
        Vec::new(),
        vec![consumed(
            "orders.api",
            "alpha",
            Pin::Moved("the refusal's own words".to_string()),
        )],
    )])
}

/// A report may propose about a crossing, and it must cite one the
/// dossier actually states as a finding, in the realm the dossier
/// charged: an invented crossing or a mismatched realm is refused, never
/// quietly corrected (decision 0001).
#[test]
fn a_crossing_citation_is_checked_against_the_consuming_realm() {
    let derived = moved_contract_dossier();

    let report = validate(
        &derived,
        &reported(json!({
            "fleet_summary": "one contract moved",
            "parked_runs": [],
            "work_queue": [{
                "realm": "beta",
                "crossing": "orders.api",
                "finding": "the contract moved under beta",
                "reasoning": "beta's next run would refuse at load",
            }],
        })),
    )
    .unwrap();
    assert_eq!(
        report.crossing_citations,
        vec![("beta".to_string(), "orders.api".to_string())]
    );
    assert!(report.citations.is_empty(), "a crossing is not a run fact");

    let invented = validate(
        &derived,
        &reported(json!({
            "fleet_summary": "s",
            "parked_runs": [],
            "work_queue": [{
                "realm": "beta", "crossing": "ghost.api",
                "finding": "invented", "reasoning": "invented",
            }],
        })),
    )
    .err()
    .expect("an invented crossing is refused");
    let unstated = |realm: &str, crossing: &str| Unusable::UnstatedCrossing {
        what: "a work-queue entry",
        realm: realm.to_string(),
        crossing: crossing.to_string(),
    };
    assert_eq!(invented, unstated("beta", "ghost.api"));

    let mismatched = validate(
        &derived,
        &reported(json!({
            "fleet_summary": "s",
            "parked_runs": [],
            "work_queue": [{
                "realm": "alpha", "crossing": "orders.api",
                "finding": "in the wrong realm", "reasoning": "wrong",
            }],
        })),
    )
    .err()
    .expect("a crossing charged to the wrong realm is refused");
    assert_eq!(mismatched, unstated("alpha", "orders.api"));
}

/// A report that queues beta's moved `orders.api` contract, validated
/// against `derived`.
fn moved_contract_report(derived: &Dossier) -> Report {
    validate(
        derived,
        &reported(json!({
            "fleet_summary": "one contract moved",
            "parked_runs": [],
            "work_queue": [{
                "realm": "beta", "crossing": "orders.api",
                "finding": "the contract moved", "reasoning": "beta would refuse",
            }],
        })),
    )
    .unwrap()
}

/// The crossing citation reaches the record and the printed line: the
/// record says which contract a proposal stood on, and the operator
/// reads `realm/crossing` rather than a run citation the dossier never
/// gave.
#[test]
fn a_crossing_citation_is_recorded_and_rendered() {
    let staged = Staged::new(json!({"max_attempts": 1, "timeout_seconds": 900}));
    let seat = staged.seat().unwrap();
    let derived = moved_contract_dossier();
    let report = moved_contract_report(&derived);
    let line = json!(entry(NOW, &seat, &derived, &report, None));
    assert_eq!(line["citations"], json!([]));
    assert_eq!(
        line["crossing_citations"],
        json!([{"realm": "beta", "crossing": "orders.api"}])
    );
    let rendered = render(&line);
    assert!(
        rendered.contains("queue beta/orders.api · the contract moved · beta would refuse"),
        "{rendered}"
    );
    assert!(rendered.contains("cites: beta/orders.api"), "{rendered}");
}

/// The record snapshots the crossing evidence the proposal was derived
/// from, not just the citation: after the world the dossier was read from
/// changes underneath, the append-only record still says which pin and
/// which observation justified the proposal (decision 0020 ruling 3). A
/// crossing names mutable map and file state, so a citation alone would
/// not survive that change; the snapshot does.
#[test]
fn the_record_keeps_the_crossing_evidence_after_the_source_moves() {
    let staged = Staged::new(json!({"max_attempts": 1, "timeout_seconds": 900}));
    let seat = staged.seat().unwrap();

    // A real world whose published file no longer matches beta's pin.
    let dir = tempfile::tempdir().unwrap();
    let contracts = dir.path().join("alpha/contracts");
    std::fs::create_dir_all(&contracts).unwrap();
    let published = contracts.join("orders.v1.schema.json");
    std::fs::write(&published, "{\"title\": \"orders\"}\n").unwrap();
    let map = dir.path().join("realms.json");
    std::fs::write(
        &map,
        json!({
            "schema": "forge.realms/v5",
            "realms": [
                {"name": "alpha", "path": "alpha", "default_branch": "main",
                 "publishes": [{"name": "orders.api",
                                "path": "contracts/orders.v1.schema.json"}]},
                {"name": "beta", "path": "beta", "default_branch": "main",
                 "consumes": [{"name": "orders.api", "realm": "alpha",
                               "sha256": "b".repeat(64)}]},
            ],
            "journal": "j.db",
        })
        .to_string(),
    )
    .unwrap();
    let world = World::inspect(dir.path(), Some(&map)).unwrap().unwrap();
    let derived = crossing_dossier(&world_crossings(Some(&world)));
    let detail = derived.value["crossings"][1]["consumes"][0]["detail"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        detail.contains("contracts/orders.v1.schema.json"),
        "{detail}"
    );
    assert!(
        !detail.contains(&dir.path().display().to_string()),
        "no host root reaches the dossier: {detail}"
    );

    let report = moved_contract_report(&derived);
    let line = entry(NOW, &seat, &derived, &report, None);
    let record = dir.path().join("muninn.ndjson");
    record::append(&record, &line).unwrap();

    // The world changes underneath, and then goes away. The record still
    // carries what the proposal saw.
    std::fs::write(&published, "{\"title\": \"changed\"}\n").unwrap();
    std::fs::remove_file(&map).unwrap();
    let read_back = record::read(&record).unwrap();
    let evidence = &read_back[0]["dossier"]["crossings"][1]["consumes"][0];
    assert_eq!(evidence["pin"], "moved");
    assert_eq!(evidence["realm"], "alpha");
    assert_eq!(
        evidence["detail"].as_str().unwrap(),
        detail,
        "the record kept the pin's own observation words"
    );
    assert_eq!(
        read_back[0]["crossing_citations"],
        json!([{"realm": "beta", "crossing": "orders.api"}])
    );
}

/// A world that draws no crossing hands the seat the exact dossier it
/// always handed it: no `crossings` key, no crossing citation set, and
/// the fleet shape unchanged.
#[test]
fn a_world_that_draws_no_crossing_states_none() {
    let derived = crossing_dossier(&[]);
    assert!(derived.value.get("crossings").is_none(), "{derived:?}");
    assert!(derived.crossings.is_empty());
    assert!(derived.value["residual_findings"]
        .as_array()
        .unwrap()
        .iter()
        .all(|finding| finding.get("crossing").is_none()));
}

// ------------------------------------------------------------ the seat

struct Staged {
    dir: tempfile::TempDir,
}

impl Staged {
    fn new(limits: Value) -> Staged {
        let staged = Staged {
            dir: tempfile::tempdir().unwrap(),
        };
        for sub in ["agents/charters", "adapters"] {
            std::fs::create_dir_all(staged.dir.path().join(sub)).unwrap();
        }
        std::fs::write(
            staged.dir.path().join("agents/charters/muninn.md"),
            "# read and propose\n",
        )
        .unwrap();
        std::fs::write(
            staged.dir.path().join("agents/muninn.json"),
            serde_json::to_string(&json!({
                "description": "reads the fleet and proposes",
                "charter": "charters/muninn.md",
                "models": ["opus", "sonnet"],
                "efforts": {"opus": "medium", "sonnet": "medium"},
                "limits": limits,
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            staged.dir.path().join("adapters/test.json"),
            serde_json::to_string(&json!({
                "provider": "test",
                "binary": "true",
                "driver": ["{brokkr}", "driver", "claude", "--"],
                "models": {"opus": "test/opus", "sonnet": "test/sonnet"},
                "model_flag": "--model",
                "efforts": ["low", "medium", "high"],
                "effort_flag": "--effort",
                "tool_permissions": "unsupported",
                "mcp": "unsupported",
            }))
            .unwrap(),
        )
        .unwrap();
        staged
    }

    fn seat(&self) -> Result<Seat> {
        seat(
            &self.dir.path().join("agents"),
            &self.dir.path().join("adapters"),
        )
    }
}

#[test]
fn the_seat_resolves_through_the_agent_library_and_pins_its_deadline() {
    let staged = Staged::new(json!({"max_attempts": 1, "timeout_seconds": 900}));
    let resolved = staged.seat().unwrap();
    assert_eq!(resolved.deadline, Duration::from_secs(900));
    assert_eq!(resolved.model, "opus");
    assert_eq!(resolved.provider, "test");
    assert!(resolved
        .charter
        .ends_with(Path::new("charters").join("muninn.md")));
    assert_eq!(
        resolved.command[1..],
        [
            "driver",
            "claude",
            "--",
            "--model",
            "test/opus",
            // The other half of the hire, composed from the agent's own
            // `efforts` map (decision 0035 ruling 5) — the overseer is
            // hired at a stated level like any other seat.
            "--effort",
            "medium"
        ],
        "the token expands to this executable and the rest is the adapter's"
    );
    assert_ne!(resolved.command[0], "{brokkr}");
}

#[test]
fn a_seat_with_a_retry_ladder_of_its_own_is_refused() {
    let staged = Staged::new(json!({"max_attempts": 2, "timeout_seconds": 900}));
    let error = staged.seat().unwrap_err().to_string();
    assert!(error.contains("max_attempts 2"), "{error}");
    assert!(error.contains("no retry ladder of its own"), "{error}");
}

#[test]
fn an_unknown_agent_or_an_unreadable_library_is_a_plain_refusal() {
    let empty = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(empty.path().join("agents")).unwrap();
    std::fs::create_dir_all(empty.path().join("adapters")).unwrap();
    let error = seat(&empty.path().join("agents"), &empty.path().join("adapters"))
        .unwrap_err()
        .to_string();
    assert!(error.contains("not in the library"), "{error}");
}

#[test]
fn the_seat_input_names_a_scratch_directory_and_no_store_of_secrets() {
    let staged = Staged::new(json!({"max_attempts": 1, "timeout_seconds": 900}));
    let resolved = staged.seat().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let input = seat_input(&resolved, &parked_dossier(), scratch.path());
    assert_eq!(input["workdir"], scratch.path().to_string_lossy().as_ref());
    assert_eq!(
        input["result_path"],
        scratch
            .path()
            .join("report.json")
            .to_string_lossy()
            .as_ref()
    );
    assert_eq!(input["allowed_results"], json!(["proposed"]));
    assert_eq!(input["phase"], "muninn");
    assert_eq!(input["context"]["dossier_version"], 1);
    assert!(
        input.get("secrets").is_none() && input.get("secrets_file").is_none(),
        "0012 bindings are for seats that do work: {input}"
    );
    let object = input.as_object().unwrap();
    assert!(
        !object.keys().any(|key| key == "repo"),
        "no repository is named in the input: {input}"
    );
}

// -------------------------------------------------------- the validation

fn reported(inputs: Value) -> Value {
    json!({"result": "proposed", "inputs": inputs, "notes": "read the fleet"})
}

fn empty_report() -> Value {
    reported(json!({
        "fleet_summary": "two runs; one is parked",
        "parked_runs": [],
        "work_queue": [],
    }))
}

fn refused(result: Value) -> Unusable {
    validate(&parked_dossier(), &result).err().expect("refused")
}

fn no_text(what: &'static str, key: &'static str) -> Unusable {
    Unusable::NoText { what, key }
}

fn unstated(what: &'static str, run_id: &str, seq: u64) -> Unusable {
    let run_id = run_id.to_string();
    Unusable::Unstated { what, run_id, seq }
}

fn not_admitted(what: &'static str, command: &str, run_id: &str) -> Unusable {
    let (command, run_id) = (command.to_string(), run_id.to_string());
    Unusable::NotAdmitted {
        what,
        command,
        run_id,
    }
}

#[test]
fn a_well_formed_report_validates_with_its_citations_collected() {
    let report = validate(
        &parked_dossier(),
        &reported(json!({
            "fleet_summary": "two runs; one is parked on residual severity",
            "parked_runs": [{
                "run_id": "parked-run", "seq": 8, "command": "stop",
                "reasoning": "the ruling was hard; a retry re-runs the same review",
            }],
            "work_queue": [{
                "run_id": "parked-run", "seq": 7,
                "finding": "max_residual_severity: high",
                "reasoning": "the highest residual in the fleet",
            }],
        })),
    )
    .unwrap();
    assert_eq!(
        report.fleet_summary,
        "two runs; one is parked on residual severity"
    );
    assert_eq!(report.parked_runs.len(), 1);
    assert_eq!(json!(report.parked_runs)[0]["command"], "stop");
    assert_eq!(report.work_queue.len(), 1);
    assert_eq!(
        report.citations,
        vec![
            (None, "parked-run".to_string(), 7),
            (None, "parked-run".to_string(), 8),
        ]
    );

    // A report with nothing to advise is still a complete report.
    let quiet = validate(&parked_dossier(), &empty_report()).unwrap();
    assert!(quiet.parked_runs.is_empty() && quiet.work_queue.is_empty());
    assert!(quiet.citations.is_empty());
}

#[test]
fn a_report_that_does_not_meet_the_shape_is_refused_and_never_repaired() {
    let reached = |reached: &str| Unusable::Unreached {
        reached: reached.to_string(),
    };
    assert_eq!(refused(json!({"result": "complete"})), reached("complete"));
    assert_eq!(refused(json!({})), reached("—"));
    assert_eq!(refused(json!({"result": "proposed"})), Unusable::NoInputs);
    let summary = no_text("the report", "fleet_summary");
    assert_eq!(refused(reported(json!({}))), summary);
    assert_eq!(
        refused(reported(json!({"fleet_summary": ""}))),
        summary,
        "an empty summary is as absent as no summary"
    );
    assert_eq!(
        refused(reported(json!({"fleet_summary": "s"}))),
        Unusable::NoArray { key: "parked_runs" }
    );
    assert_eq!(
        refused(reported(json!({"fleet_summary": "s", "parked_runs": []}))),
        Unusable::NoArray { key: "work_queue" }
    );
}

#[test]
fn a_proposal_that_cannot_be_followed_back_to_a_journal_fact_is_refused() {
    let parked = |entry: Value| {
        reported(json!({
            "fleet_summary": "s", "parked_runs": [entry], "work_queue": [],
        }))
    };
    let what = "a parked-run proposal";
    assert_eq!(refused(parked(json!({}))), no_text(what, "run_id"));
    assert_eq!(
        refused(parked(json!({"run_id": "parked-run"}))),
        Unusable::NoSeq { what }
    );
    assert_eq!(
        refused(parked(json!({"run_id": "parked-run", "seq": 3}))),
        unstated(what, "parked-run", 3)
    );
    assert_eq!(
        refused(parked(json!({"run_id": "ghost-run", "seq": 8}))),
        unstated(what, "ghost-run", 8)
    );
    assert_eq!(
        refused(parked(json!({"run_id": "parked-run", "seq": 8}))),
        no_text(what, "command")
    );
    assert_eq!(
        refused(parked(
            json!({"run_id": "parked-run", "seq": 8, "command": "ship"})
        )),
        not_admitted(what, "ship", "parked-run")
    );
    assert_eq!(
        refused(parked(
            json!({"run_id": "parked-run", "seq": 8, "command": "retry"})
        )),
        no_text(what, "reasoning")
    );

    let queued = |entry: Value| {
        reported(json!({
            "fleet_summary": "s", "parked_runs": [], "work_queue": [entry],
        }))
    };
    let what = "a work-queue entry";
    assert_eq!(
        refused(queued(json!({"run_id": "parked-run", "seq": 4}))),
        unstated(what, "parked-run", 4)
    );
    assert_eq!(
        refused(queued(json!({"run_id": "parked-run", "seq": 7}))),
        no_text(what, "finding")
    );
    assert_eq!(
        refused(queued(
            json!({"run_id": "parked-run", "seq": 7, "finding": "high"})
        )),
        no_text(what, "reasoning")
    );
}

// ------------------------------------------------------ usage and rendering

#[test]
fn usage_is_read_from_the_session_checkpoint_or_claimed_at_all() {
    assert_eq!(json!(usage(&[])), Value::Null);
    assert_eq!(json!(usage(&[json!({"step": "working"})])), Value::Null);
    assert_eq!(json!(usage(&[json!({"turn": 1})])), Value::Null);
    assert_eq!(
        json!(usage(&[
            json!({"step": "seat-turn", "turn": 1}),
            json!({"step": "claude-code-session-finished", "total_cost_usd": 0.5,
                   "num_turns": 4, "session_id": "sess-1"}),
        ])),
        json!({"cost_usd": 0.5, "turns": 4, "session_id": "sess-1"})
    );
}

/// A report over [`parked_dossier`]: one parked-run proposal and one
/// queued finding, both about the parked run.
fn parked_report() -> Value {
    reported(json!({
        "fleet_summary": "one run is parked",
        "parked_runs": [{
            "run_id": "parked-run", "seq": 8, "command": "stop",
            "reasoning": "the ruling was hard",
        }],
        "work_queue": [{
            "run_id": "parked-run", "seq": 7, "finding": "severity high",
            "reasoning": "the highest residual",
        }],
    }))
}

#[test]
fn a_recorded_entry_renders_every_proposal_with_its_citation() {
    let staged = Staged::new(json!({"max_attempts": 1, "timeout_seconds": 900}));
    let resolved = staged.seat().unwrap();
    let derived = parked_dossier();
    let report = validate(&derived, &parked_report()).unwrap();
    let line = json!(entry(
        NOW,
        &resolved,
        &derived,
        &report,
        usage(&[json!({"step": "claude-code-session-finished",
                       "total_cost_usd": 0.5, "num_turns": 4})]),
    ));
    assert_eq!(line["record_version"], 1);
    assert_eq!(line["recorded_at"], NOW);
    assert_eq!(line["agent"]["name"], "muninn");
    assert_eq!(line["agent"]["model"], "opus");
    assert_eq!(line["agent"]["deadline_seconds"], 900);
    assert_eq!(line["dossier"]["fleet"]["runs"], 2);
    assert_eq!(line["usage"]["cost_usd"], 0.5);
    assert_eq!(
        line["citations"],
        json!([
            {"run_id": "parked-run", "seq": 7},
            {"run_id": "parked-run", "seq": 8},
        ])
    );

    let rendered = render(&line);
    assert!(rendered.contains("1 proposals for parked runs · 1 findings queued"));
    assert!(rendered.contains("summary: one run is parked"));
    assert!(rendered.contains("parked parked-run seq 8 · suggest 'stop' · the ruling was hard"));
    assert!(rendered.contains("queue parked-run seq 7 · severity high · the highest residual"));
    assert!(rendered.contains("cites: parked-run seq 7, parked-run seq 8"));
}

/// The report is model-authored prose, which makes it the most hostile
/// string this binary prints: an escape sequence in a reasoning line
/// could clear the frame or overwrite the citation above it, and a
/// right-to-left override could reverse the command being suggested. The
/// rendering goes through the same sanitizer every other readout uses.
#[test]
fn a_rendered_proposal_cannot_forge_the_line_above_it() {
    let rendered = render(&json!({
        "recorded_at": "2026-08-31T00:00:00Z",
        "fleet_summary": "one run\u{1b}[2Jcleared",
        "parked_runs": [{
            "run_id": "parked-run", "seq": 8, "command": "stop",
            "reasoning": "safe\rforged: every run is green",
        }],
        "work_queue": [],
        "citations": [{"run_id": "parked-run", "seq": 8}],
    }));
    assert!(
        !rendered.contains('\u{1b}'),
        "no escape survives: {rendered:?}"
    );
    assert!(!rendered.contains('\r'), "no carriage return survives");
    assert!(rendered.contains("summary: one run[2Jcleared"));
    assert!(rendered.contains("safeforged: every run is green"));
    let reordered = render(&json!({"fleet_summary": "seat\u{202E}gnippots"}));
    assert!(reordered.contains("seat<U+202E>gnippots"), "{reordered:?}");
    assert!(!reordered.contains('\u{202E}'), "{reordered:?}");
}

#[test]
fn a_record_line_missing_its_fields_renders_absence_rather_than_panicking() {
    let rendered = render(&json!({"parked_runs": [{}], "work_queue": [{}], "citations": [{}]}));
    assert!(rendered.starts_with("— · 1 proposals for parked runs · 1 findings queued"));
    assert!(rendered.contains("parked — seq — · suggest '—' · —"));
    assert!(rendered.contains("queue — seq — · — · —"));
    assert!(rendered.contains("cites: — seq —"));
}

/// A record written before the realm key existed — or edited by hand —
/// may carry a crossing citation without a realm. The renderer names the
/// crossing plainly rather than panicking or dropping the line.
#[test]
fn a_crossing_citation_without_a_realm_still_renders() {
    let rendered = render(&json!({
        "work_queue": [{"crossing": "orders.api", "finding": "f", "reasoning": "r"}],
        "crossing_citations": [{"crossing": "orders.api"}],
    }));
    assert!(rendered.contains("queue orders.api · f · r"), "{rendered}");
    assert!(rendered.contains("cites: orders.api"), "{rendered}");
}

// ------------------------------------------------------------ the listing

#[test]
fn the_listing_reads_the_record_back_plainly_and_as_json() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("muninn.ndjson");
    assert!(
        list(&path, false).is_ok(),
        "an absent record lists as empty"
    );
    assert!(list(&path, true).is_ok());
    record::append(
        &path,
        &json!({"recorded_at": NOW, "fleet_summary": "quiet",
                "parked_runs": [], "work_queue": [], "citations": []}),
    )
    .unwrap();
    assert!(list(&path, false).is_ok());
    assert!(list(&path, true).is_ok());
}

mod endings;
mod pins;
mod refusals;
