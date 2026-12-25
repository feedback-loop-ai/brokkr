//! A gate over a repository whose files stall Git, without a namespace: the
//! engine refuses at the arm or the close with the unanswered question's
//! cause, and waits the deadline out once.

use std::path::Path;

use brokkr_core::envelope::EventType;
use brokkr_core::realms::Boundary;
use brokkr_hands::hands::corpus::{
    stall_branch, stall_included_config, stall_loose_objects, stalled, Fixture,
};
use brokkr_hands::hands::corpus::{Layout, Ordinary};
use brokkr_hands::hands::{counting_question_deadlines, HandsBoundary};
use serde_json::{json, Value};

use super::{
    assert_settled_refusal, body_with, canonical, drive_parked, engine_for_fixture,
    replay_same_park,
};
use crate::bundle::GateAssessment;
use crate::engine::heads::{arm_refused_evidence, HeadReads};
use crate::engine::tests::{own_engine, FIFO_QUESTION_DEADLINE};
use crate::engine::Engine;

fn plain() -> Fixture {
    Layout::Ordinary(Ordinary::Plain).build()
}

/// A gate over `fixture` whose body runs `commands` and touches `marker`,
/// its heads read by real Git.
fn gate_running(fixture: &Fixture, marker: &Path, commands: &str) -> (tempfile::TempDir, Engine) {
    let (dir, mut engine) = engine_for_fixture(
        fixture,
        Boundary::Namespace,
        GateAssessment::AllGate,
        body_with(marker, commands),
    );
    engine.heads = HeadReads::default();
    (dir, engine)
}

fn driven(engine: &mut Engine) -> (Vec<brokkr_core::EventEnvelope>, Value) {
    let (parked, waited) =
        counting_question_deadlines(FIFO_QUESTION_DEADLINE, || drive_parked(engine));
    assert_eq!(waited, 1, "{}", parked.1);
    parked
}

fn mkfifo_over(path: &Path) -> String {
    format!("rm -f '{0}'\nmkfifo '{0}'\n", path.display())
}

/// The arm's direction questions read the branch before its `HEAD` does, so
/// a drive refuses there; a branch that stalls between the two refuses the
/// arm as well. Mutation: `read_gate_start` reading an unanswered `HEAD` as
/// none, which arms a span whose close finds none too, and accepts.
#[test]
fn a_head_the_arm_cannot_read_refuses_the_arm() {
    own_engine!();
    let fixture = plain();
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("ran");
    let (_dir, mut engine) = gate_running(&fixture, &marker, "");
    let pin = engine.arm_span_checkout();
    engine.spans.effect_pin = Some(pin.unwrap_or_else(|refused| panic!("{}", refused.error)));
    stall_branch(&fixture.repo);
    let (start, waited) = stalled(|| engine.read_gate_start());
    let refused = arm_refused_evidence(&start.unwrap_err());
    let unanswered = json!({
        "arm_refused": canonical(&fixture.repo),
        "cause": {"unanswered": "deadline"},
    });
    assert_eq!((refused, waited), (unanswered, 1));

    let (_, parked) = driven(&mut engine);
    let evidence = &parked["evidence"];
    assert_eq!(evidence["arm_refused"], json!(canonical(&fixture.repo)));
    assert_eq!(evidence["cause"]["outcome"], "deadline");
    assert!(!marker.exists(), "the body ran past a refused arm");
}

/// Mutation: `close_gate` reading an unanswered `HEAD` as none, which calls
/// it a moved head.
#[test]
fn a_head_the_close_cannot_read_settles_with_the_unanswered_cause() {
    own_engine!();
    let fixture = plain();
    let head = std::fs::read_to_string(fixture.repo.join(".git/HEAD")).unwrap();
    let branch = head.strip_prefix("ref: ").unwrap().trim();
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("ran");
    let commands = mkfifo_over(&fixture.repo.join(".git").join(branch));
    let (_dir, mut engine) = gate_running(&fixture, &marker, &commands);
    let (events, parked) = driven(&mut engine);
    let unanswered = json!({
        "close_unanswered": canonical(&fixture.repo),
        "cause": "deadline",
    });
    assert_eq!(parked["evidence"], unanswered);
    let settled: Vec<_> = events
        .iter()
        .filter(|event| event.event_type == EventType::EffectIndeterminate)
        .map(|event| event.payload["reason"].as_str().unwrap())
        .collect();
    let told = format!("GATE-CHANGED-TREE {unanswered};");
    assert!(
        matches!(settled[..], [reason] if reason.starts_with(&told)),
        "{settled:?}"
    );
    assert!(marker.exists());
}

/// The boxed included-config case without its box: the close refuses on the
/// changed include before it asks Git, and the run's anchor, the one read
/// after it, is what waits. Mutation: `GitPins::resolve_with` asking its next
/// question past an unanswered one.
#[test]
fn an_included_config_a_seat_made_a_fifo_is_waited_on_once() {
    own_engine!();
    let fixture = plain();
    let include = fixture.repo.join(".git/inc.cfg");
    fixture.run(&fixture.repo, &["config", "include.path", "inc.cfg"]);
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("ran");
    let (_dir, mut engine) = gate_running(&fixture, &marker, &mkfifo_over(&include));
    let (events, parked) = driven(&mut engine);
    assert_settled_refusal(&events, &parked);
    let evidence = &parked["evidence"];
    assert_eq!(evidence["direction_changed"], json!(canonical(&include)));
    let ((), waited) = counting_question_deadlines(FIFO_QUESTION_DEADLINE, || {
        replay_same_park(&mut engine, &events);
    });
    assert_eq!(waited, 1, "the replay is a drive of its own");
}

/// Mutation: `docs_class` asking for the class past an unanswered pin.
#[test]
fn a_stalled_repository_declares_no_docs_class_after_one_wait() {
    own_engine!();
    use brokkr_hands::hands::corpus::stall_alternate_chain;
    let stalls: [fn(&Path); 2] = [
        |repo| drop(stall_included_config(repo)),
        stall_alternate_chain,
    ];
    for stall in stalls {
        let fixture = plain();
        let head = crate::engine::worktree::git_head(&fixture.repo).unwrap();
        stall(&fixture.repo);
        let read = || crate::engine::docs_class(&fixture.repo, &head, HandsBoundary::Namespace);
        let (class, waited) = stalled(read);
        assert_eq!((class.is_none(), waited), (true, 1));
    }
}

/// The arm reads a head and then a tree Git stalls on: it refuses with that
/// cause, no host is asked, and the unread tree was waited on once. Mutation:
/// `tree::reading` calling a refused tree none, which arms a span that closes
/// on an unread tree and names no cause.
#[test]
fn a_tree_the_arm_cannot_read_refuses_the_arm() {
    own_engine!();
    let fixture = plain();
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("ran");
    let (_dir, mut engine) = gate_running(&fixture, &marker, "");
    stall_loose_objects(&fixture.repo);
    let (start, waited) = stalled(|| engine.read_gate_start());
    let refused = arm_refused_evidence(&start.unwrap_err());
    let unanswered = json!({
        "arm_refused": canonical(&fixture.repo),
        "cause": {"unanswered": "deadline"},
    });
    assert_eq!((&refused, waited), (&unanswered, 1));

    let (events, parked) = driven(&mut engine);
    assert_eq!(parked["evidence"], unanswered);
    let started = |event: &brokkr_core::EventEnvelope| event.event_type == EventType::EffectStarted;
    assert!(!events.iter().any(started) && !marker.exists());
}

/// The close's tree is the first thing Git stalls on. Mutation: `gate_end`
/// comparing an unanswered tree as an unread one.
#[test]
fn a_tree_the_close_cannot_read_settles_with_the_unanswered_cause() {
    own_engine!();
    let fixture = plain();
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("ran");
    let stall = format!(
        "find '{}' -type f | while read -r object; do rm -f \"$object\"; mkfifo \"$object\"; done\n",
        fixture.repo.join(".git/objects").display()
    );
    let (_dir, mut engine) = gate_running(&fixture, &marker, &stall);
    let (_, parked) = driven(&mut engine);
    let unanswered = json!({
        "close_unanswered": canonical(&fixture.repo),
        "cause": "deadline",
    });
    assert_eq!(parked["evidence"], unanswered);
    assert!(marker.exists());
}
