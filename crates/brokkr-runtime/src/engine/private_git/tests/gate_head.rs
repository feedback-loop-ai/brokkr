//! A gate's private `HEAD` check where it cannot judge, where it judges a
//! move, and where the journal will not take what it found; an admission
//! refusal the journal will not take; a span armed before admission staged
//! the private store; and an indeterminate panel whose promotion was also
//! refused.

use brokkr_core::EventType::{EffectIndeterminate, EffectStarted, EffectSucceeded};
use brokkr_store::StoreError as JournalError;

use super::*;
use crate::engine::tests::fail_event;
use crate::engine::EngineError;

/// A gate dispatch of the fixture's work seat.
fn gate_at<'a>(
    body: &'a crate::bundle::SeatBody,
    label: &'a str,
) -> crate::engine::dispatch::Dispatch<'a> {
    let (exec, _) = body.selected(None).unwrap();
    crate::engine::dispatch::Dispatch {
        effect_id: label,
        attempt_id: label,
        seat_name: "work",
        case: None,
        site_name: "work",
        body: exec,
        gate: true,
        events: &[],
    }
}

/// A staged gate engine, its effect span armed or not, whose seat then
/// committed in its private store.
fn moved_gate(fx: &LinkedFixture, label: &str, armed: bool) -> Engine {
    let (mut eng, path) =
        fx.stage_engine(label, &format!("run-{label}"), BranchPolicy::AllowDetached);
    if armed {
        let _ = eng.begin_effect_span(true, true, false);
    }
    commit_in_wt_store(&fx.wt_a, &path.join("worktrees/wt-a"), "base.txt", label);
    eng
}

fn journal_refused(result: Result<impl std::fmt::Debug, EngineError>) {
    let refused = result.unwrap_err();
    assert!(
        matches!(refused, EngineError::Store(JournalError::Sqlite(_))),
        "{refused:?}"
    );
}

/// Each engine's seat moved its private `HEAD`; the check judges neither
/// an engine whose effect span is not armed nor a run that did not settle.
#[test]
fn a_single_gate_check_passes_over_what_it_cannot_judge() {
    let fx = LinkedFixture::new();
    let mut unarmed = moved_gate(&fx, "unarmed", false);
    let mut armed = moved_gate(&fx, "unjudged", true);
    let body = armed.bundle.seats["work"].body.clone();
    let at = gate_at(&body, "unjudged");
    let mut unsettled = succeeded_report();
    unsettled.cleanup = Cleanup::Unresolved {
        reason: Unsettled::Group { group: 42 },
    };

    let ran = DriverRun::Ran(succeeded_report());
    assert!(!unarmed.check_single_gate_private_head(&at, &ran).unwrap());
    for run in [
        DriverRun::SpawnFailed("no driver".into()),
        DriverRun::Ran(unsettled),
    ] {
        assert!(!armed.check_single_gate_private_head(&at, &run).unwrap());
    }

    for eng in [&unarmed, &armed] {
        assert!(eng.attempt.private_git.is_some());
        let events = eng.store.load(&eng.run_id).unwrap();
        assert!(!events.iter().any(|e| e.event_type == EffectIndeterminate));
    }
}

#[test]
fn a_single_gate_that_moved_its_head_concludes_there() {
    let fx = LinkedFixture::new();
    let mut eng = moved_gate(&fx, "concluded", true);
    let body = eng.bundle.seats["work"].body.clone();
    let at = gate_at(&body, "concluded");

    eng.conclude_single_run(
        &at,
        DriverRun::Ran(succeeded_report()),
        &Selection::default(),
    )
    .unwrap();

    assert_eq!(moved_heads(&eng).head_at_start, Some(fx.base_oid.clone()));
    let events = eng.store.load(&eng.run_id).unwrap();
    assert!(!events.iter().any(|e| e.event_type == EffectSucceeded));
    assert!(eng.attempt.private_git.is_none());
    assert_eq!(
        git_ok(&fx.main, &["rev-parse", "refs/heads/brokkr/entry-1"]),
        fx.base_oid
    );
}

#[test]
fn a_single_gate_move_the_journal_refuses_is_the_engines_error() {
    let fx = LinkedFixture::new();
    let mut eng = moved_gate(&fx, "single-unjournaled", true);
    fail_event(
        &fx.root.join("single-unjournaled.db"),
        "effect/indeterminate",
    );
    let body = eng.bundle.seats["work"].body.clone();
    let at = gate_at(&body, "single-unjournaled");
    journal_refused(eng.check_single_gate_private_head(&at, &DriverRun::Ran(succeeded_report())));
}

#[test]
fn a_gate_panel_move_the_journal_refuses_is_the_engines_error() {
    let fx = LinkedFixture::new();
    let label = "panel-unjournaled";
    let (mut eng, path) = fx.stage_engine(label, label, BranchPolicy::AllowDetached);
    let _ = eng.begin_effect_span(true, true, false);
    fail_event(&fx.root.join(format!("{label}.db")), "effect/indeterminate");
    let commit = private_commit_prelude(&fx.wt_a, &path.join("worktrees/wt-a"), "base.txt", label);
    let succeeded = AttemptOutcome::Succeeded {
        result: json!({"result": "pass"}),
    };
    let command = with_driver_prelude(driver_command(label, label, succeeded), &commit);
    let ran = try_private_panel(&mut eng, &fx.root, [label, label], SeatClass::Gate, command);
    journal_refused(ran);
}

/// The private branch moved before the gate-only sequence's one step, so
/// only the completion check, not the step's own span, finds the move.
#[test]
fn a_gate_only_sequence_move_the_journal_refuses_is_the_engines_error() {
    let fx = LinkedFixture::new();
    let label = "sequence-unjournaled";
    let (mut eng, path) = fx.stage_engine(label, label, BranchPolicy::RequireBranch);
    commit_in_wt_store(&fx.wt_a, &path.join("worktrees/wt-a"), "base.txt", label);
    let succeeded = AttemptOutcome::Succeeded {
        result: json!({"result": "complete", "notes": "done"}),
    };
    let command = driver_command(label, label, succeeded);
    std::fs::write(fx.root.join("role.md"), "# gate\n").unwrap();
    let (step, input) =
        single_seq_fixture(&fx.root, "review", SeatClass::Gate, command, "seq.json");
    fail_event(&fx.root.join(format!("{label}.db")), "effect/indeterminate");
    let at = SequenceAt::new(label, label, "work");
    journal_refused(run_sequence(
        &mut eng,
        &at,
        &[step],
        &input,
        10,
        &Selection::default(),
    ));
}

/// A refused arm parks before start (design DD11): when the journal refuses
/// that park, the drive ends with the journal's error, no attempt start was
/// journaled, and no private store was staged.
#[test]
fn an_admission_refusal_the_journal_refuses_ends_the_drive() {
    let fx = LinkedFixture::new();
    let host = Host::new();
    let _coord = Coordinated::at(host.home());
    let (mut eng, db) = malformed_gitfile_engine(&fx, "refused");
    fail_event(&db, "run/parked");

    journal_refused(eng.drive());

    let events = eng.store.load(&eng.run_id).unwrap();
    assert!(!events.iter().any(|e| e.event_type == EffectStarted));
    assert!(eng.attempt.private_git.is_none());
}

/// A gate span armed before admission staged the private store reads the
/// host index at its start. Admission re-reads that tree from the private
/// index, so an entry the host staged, which the private index starts
/// without, is no changed tree at the span's end.
#[test]
fn a_host_staged_entry_is_no_changed_tree_for_a_span_armed_before_admission() {
    own_engine!();
    let fx = LinkedFixture::new();
    let host = Host::new();
    let _coord = Coordinated::at(host.home());
    std::fs::write(fx.wt_a.join("staged.txt"), "host\n").unwrap();
    git_ok(&fx.wt_a, &["add", "staged.txt"]);
    let mut eng = fx.boxed_engine(&fx.wt_a, &fx.root.join("staged.db"), "staged");
    let _ = eng.begin_effect_span(true, true, false);
    assert!(eng.attempt.private_git.is_none());

    assert!(admit_fixture_work(&mut eng, "e-staged", "a-staged"));

    assert!(eng.attempt.private_git.is_some());
    assert_eq!(
        eng.check_gate_span(crate::engine::heads::Span::Effect, "e-staged"),
        None
    );
    assert_eq!(eng.checked_head_of("e-staged"), Some(fx.base_oid.as_str()));
}

#[test]
fn an_indeterminate_panel_names_its_refused_promotion_in_its_reason() {
    let lost = AttemptOutcome::Indeterminate {
        reason: "member lost".into(),
    };
    assert_panel_refuses_concurrent_host_move(
        driver_command("eff-p", "att-p", lost),
        EffectIndeterminate,
        "reason",
        "uncertain_outcome_undeclared",
    );
}

/// A boxed writer staged the private store, and the sequence's gate step
/// then ran unboxed, straight against the host `.git`: `host_command`, its
/// driver's prelude, is run with the work step committing nothing.
fn unboxed_gate_sequence(fx: &LinkedFixture, label: &str, host_command: &str) -> Engine {
    let (mut eng, _) = fx.stage_engine(label, label, BranchPolicy::RequireBranch);
    let succeeded = AttemptOutcome::Succeeded {
        result: json!({"result": "complete", "notes": "done"}),
    };
    let work_cmd = driver_command(label, label, succeeded.clone());
    let gate_cmd = with_driver_prelude(driver_command(label, label, succeeded), host_command);
    let (steps, input) = two_step_seq_fixture(
        &fx.root,
        ("implement", SeatClass::Work, work_cmd),
        ("review", SeatClass::Gate, gate_cmd),
        label,
    );
    run_private_sequence(&mut eng, [label, label], &steps, &input);
    eng
}

/// An unboxed gate step that commits on the host branch leaves the private
/// `HEAD` where it was, and its span still finds the host's moved `HEAD`.
#[test]
fn an_unboxed_gate_that_moves_the_host_head_beside_a_private_store_is_refused() {
    let fx = LinkedFixture::new();
    let commit = format!(
        "git -C '{}' -c user.name=Gate -c user.email=g@e -c commit.gpgsign=false \
         commit --allow-empty -q -m 'unboxed gate commit'",
        fx.wt_a.display()
    );
    let eng = unboxed_gate_sequence(&fx, "unboxed-head", &commit);

    let host_head = git_ok(&fx.wt_a, &["rev-parse", "HEAD"]);
    assert_ne!(host_head, fx.base_oid);
    assert_eq!(
        moved_heads(&eng),
        MovedHead {
            head_at_start: Some(fx.base_oid.clone()),
            head_at_end: Some(host_head),
        }
    );
    let events = eng.store.load(&eng.run_id).unwrap();
    assert!(!events.iter().any(|e| e.event_type == EffectSucceeded));
}

/// An unboxed gate step that unstages a tracked file changes only the host
/// index, which the private index never sees, and its span still finds the
/// host's changed tree.
#[test]
fn an_unboxed_gate_that_changes_the_host_tree_beside_a_private_store_is_refused() {
    let fx = LinkedFixture::new();
    let unstage = format!("git -C '{}' rm -q --cached base.txt", fx.wt_a.display());
    let eng = unboxed_gate_sequence(&fx, "unboxed-tree", &unstage);

    let reason = indeterminate_event(&eng).payload["reason"]
        .as_str()
        .unwrap()
        .to_string();
    let evidence: serde_json::Value = gate_moved_head::decode_tree(&reason)
        .unwrap_or_else(|| panic!("expected GATE-CHANGED-TREE, got {reason}"))
        .unwrap();
    assert_eq!(evidence["paths"], json!(["base.txt"]));
    let events = eng.store.load(&eng.run_id).unwrap();
    assert!(!events.iter().any(|e| e.event_type == EffectSucceeded));
}

/// A span armed before admission staged the private store keeps its host
/// reading as the host's start, so an unboxed seat's commit on the host
/// branch is the span's moved `HEAD` though the private `HEAD` never moved.
#[test]
fn a_host_commit_is_a_moved_head_for_a_span_armed_before_admission() {
    own_engine!();
    let fx = LinkedFixture::new();
    let host = Host::new();
    let _coord = Coordinated::at(host.home());
    let mut eng = fx.boxed_engine(&fx.wt_a, &fx.root.join("host-moved.db"), "host-moved");
    let _ = eng.begin_effect_span(true, true, false);
    assert!(admit_fixture_work(&mut eng, "e-moved", "a-moved"));
    git_ok(
        &fx.wt_a,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-q",
            "-m",
            "unboxed",
        ],
    );

    let moved = MovedHead {
        head_at_start: Some(fx.base_oid.clone()),
        head_at_end: Some(git_ok(&fx.wt_a, &["rev-parse", "HEAD"])),
    };
    assert_eq!(
        eng.check_gate_span(crate::engine::heads::Span::Effect, "e-moved"),
        Some(gate_moved_head::encode(&moved))
    );
    assert_eq!(eng.checked_head_of("e-moved"), None);
}

/// A private tree the arm cannot read refuses the arm with its cause, and the
/// arm does not wait on the same objects again for the host's. Mutation:
/// `read_gate_start` reading the host before the private tree's refusal.
#[test]
fn an_arm_that_cannot_read_the_private_tree_refuses_after_one_wait() {
    own_engine!();
    use brokkr_hands::hands::corpus::{stall_loose_objects, stalled};
    let fx = LinkedFixture::new();
    let (mut eng, _) = fx.stage_engine("stalled", "run-stalled", BranchPolicy::AllowDetached);
    stall_loose_objects(&fx.main);
    let (armed, waited) = stalled(|| eng.begin_effect_span(true, true, false).map(drop));
    let refused = crate::engine::heads::arm_refused_evidence(&armed.unwrap_err().into_error());
    let unanswered = json!({"arm_refused": fx.wt_a, "cause": {"unanswered": "deadline"}});
    assert_eq!((refused, waited), (unanswered, 1));
}

/// Admission reads the private tree again once it staged the store. One Git
/// gives no answer of settles the admitted attempt as a refused arm with that
/// cause, and releases its lease, before any driver starts. Mutation:
/// `admit_in` taking a refused restage for an admission, or settling nothing.
#[test]
fn an_admission_that_cannot_read_the_private_tree_settles_the_attempt() {
    own_engine!();
    use crate::engine::broker::admission::tests::{last, Coordinated, Host};
    use brokkr_hands::hands::corpus::{fifo, stalled};
    let fx = LinkedFixture::new();
    let (mut eng, _) = fx.stage_engine("restaged", "run-restaged", BranchPolicy::AllowDetached);
    std::fs::write(fx.wt_a.join("base.txt"), "dirty\n").unwrap();
    let blob = git_ok(&fx.main, &["rev-parse", "HEAD:base.txt"]);
    let armed = eng.begin_effect_span(true, true, false).map(drop);
    assert!(armed.is_ok());
    let host = Host::new();
    let seat = eng.bundle.seats["work"].clone();
    let (body, _) = seat.body.selected(None).unwrap();
    let _home = Coordinated::at(host.home());
    let selection = crate::engine::selection::Selection::new();
    // The tree's diff opens the blob; staging the store does not.
    let blob = fx
        .main
        .join(".git/objects")
        .join(&blob[..2])
        .join(&blob[2..]);
    std::fs::remove_file(&blob).unwrap();
    fifo(&blob, 0o600);
    let (admitted, waited) = stalled(|| {
        let ids = crate::engine::broker::Attempt {
            effect: "effect",
            attempt: "attempt",
            site: "work",
        };
        eng.admit(
            &ids,
            crate::engine::broker::admission::Target { body, gate: false },
            &selection,
            std::time::Instant::now(),
            std::time::Duration::from_secs(60),
            &observed(),
        )
    });
    assert_eq!((admitted.unwrap(), waited), (false, 1));
    let (event, payload) = last(&eng);
    let unanswered = json!({"arm_refused": fx.wt_a, "cause": {"unanswered": "deadline"}});
    let reason = format!("GATE-CHANGED-TREE {unanswered}");
    let told = payload["reason"].as_str().unwrap();
    assert_eq!(event, EffectIndeterminate);
    assert!(told.starts_with(&reason), "{told}");
    assert_eq!(eng.attempt.held, None);
    let (standing, settled) = host.attempts(&fx.wt_a, &eng.run_id);
    assert_eq!((standing.len(), settled.len()), (0, 1));
}
