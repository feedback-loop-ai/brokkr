//! A seat's input carries its realm's house rules: none for an unhoused
//! realm, and a refusal rather than no rules for a house the world can no
//! longer read (`#1455` Slice 2B).

use std::path::{Path, PathBuf};

use super::GateReadRequest;
use brokkr_core::fold::Cursor;

use crate::engine::tests::{engine_in, state, world_over, world_with_house};
use crate::engine::{Engine, EngineError};
use crate::realms::{World, WorldError};

/// An engine started in a realm over `<dir>/repo` whose house is `house`.
fn housed(dir: &Path, house: &str) -> (PathBuf, Engine) {
    let repo = dir.join("repo");
    std::fs::create_dir(&repo).unwrap();
    let world = world_with_house(dir, &repo, house);
    let engine = engine_in(dir, Some(world), &repo);
    (repo, engine)
}

#[test]
fn every_seat_input_carries_the_realms_house_and_an_unhoused_realm_carries_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (_, engine) = housed(dir.path(), "One realm rule.\n");
    let input = engine
        .seat_input(
            &state(Some("work"), Cursor::RequestEffect),
            "work",
            "effect",
        )
        .unwrap();
    assert_eq!(input["house_rules"], "One realm rule.\n");

    let plain_dir = tempfile::tempdir().unwrap();
    let plain_repo = plain_dir.path().join("repo");
    std::fs::create_dir(&plain_repo).unwrap();
    let plain_world = world_over(plain_dir.path(), &plain_repo, "brokkr");
    let plain = engine_in(plain_dir.path(), Some(plain_world), &plain_repo)
        .seat_input(
            &state(Some("work"), Cursor::RequestEffect),
            "work",
            "effect",
        )
        .unwrap();
    assert!(plain.get("house_rules").is_none());
}

#[test]
fn a_house_the_world_could_not_read_refuses_the_seat_input() {
    let dir = tempfile::tempdir().unwrap();
    let (repo, mut engine) = housed(dir.path(), "One realm rule.\n");
    std::fs::remove_file(repo.join("HOUSE.md")).unwrap();
    let unread = World::load(&dir.path().join("realms.json")).unwrap();
    let expected = unread.house_for(&repo).unwrap_err().to_string();
    engine.world = Some(unread);

    let refused = engine
        .seat_input(
            &state(Some("work"), Cursor::RequestEffect),
            "work",
            "effect",
        )
        .unwrap_err();
    assert!(
        matches!(&refused, EngineError::World(err) if err.to_string() == expected),
        "{refused:?}"
    );
    assert!(matches!(
        refused,
        EngineError::World(WorldError::RealmText { .. })
    ));
}

/// The canonical JSON a seat input is digested over, with the run's own
/// temporary directory spelled `<dir>` so the text is the same every run.
fn canonical_seat_input(
    body: crate::bundle::SeatBody,
    prepare: impl FnOnce(&mut Engine, &mut brokkr_core::fold::RunState),
) -> String {
    let (dir, mut engine) = crate::engine::tests::engine(body);
    engine.bundle.seats.get_mut("work").unwrap().secrets = vec!["TOKEN".into()];
    let mut current = state(Some("work"), Cursor::RequestEffect);
    prepare(&mut engine, &mut current);
    let input = engine.seat_input(&current, "work", "effect").unwrap();
    let text = String::from_utf8(brokkr_core::canonical::to_bytes(&input)).unwrap();
    let canonical = dir.path().canonicalize().unwrap();
    (text.replace(canonical.to_str().unwrap(), "<dir>"))
        .replace(dir.path().to_str().unwrap(), "<dir>")
        .replace(&engine.run_id, "<run>")
}

/// #346: the typed seat input is digested over the very bytes the untyped
/// builder wrote, for a single seat on a return, a panel and a sequence
/// with an invocation, a panel and a dialect step. The goldens are that
/// builder's output at `92fa7a9969`, recorded before the type replaced it.
#[test]
fn the_typed_seat_input_writes_the_bytes_the_untyped_builder_wrote() {
    use crate::bundle::{Aggregate, DialectExecution, Invocation, SeatBody, SeatClass, StepBody};
    use crate::engine::tests::{draft_then_finish, member, single_body};
    // A return to a site whose hands resolved to none.
    let single = canonical_seat_input(single_body(vec!["fake-driver".into()]), |engine, at| {
        let no_hands = crate::bundle::SiteFacts {
            hands: crate::bundle::HandsState::NoHands,
            ..Default::default()
        };
        engine.bundle.sites.insert("work".into(), no_hands);
        at.visits.insert("work".into(), 2);
        at.last_result = Some(serde_json::json!({"result": "residual"}));
    });
    let panel = canonical_seat_input(
        SeatBody::Invocation(Invocation::Panel {
            members: vec![member("a", vec!["x".into()]), member("b", vec!["y".into()])],
            aggregate: Aggregate::ReviewPanel,
        }),
        |_, _| {},
    );
    let mut steps = draft_then_finish("role.md", vec!["d".into()], &["drafted"], {
        vec![member("m", vec!["z".into()])]
    });
    steps.push(uncompiled_sequence_step! {
        name: "check".into(),
        class: SeatClass::Gate,
        results: vec!["complete".into()],
        body: StepBody::Dialect {
            execution: DialectExecution {
                argv: vec!["validator".into(), "{change}".into()],
                state: Some(vec!["kept".into()]),
            },
        },
    });
    let sequence = canonical_seat_input(SeatBody::Sequence { steps }, |_, _| {});
    assert_eq!(single, SINGLE);
    assert_eq!(panel, PANEL);
    assert_eq!(sequence, SEQUENCE);
}

/// A delta remains part of the same requested input that feeds the digest.
#[test]
fn the_typed_seat_input_preserves_the_gate_delta_bytes() {
    use brokkr_core::gate_read::GateReadPlan;

    let (dir, engine) =
        crate::engine::tests::engine(crate::engine::tests::single_body(
            vec!["fake-driver".into()],
        ));
    let state = state(Some("work"), Cursor::RequestEffect);
    let bare = engine.seat_input(&state, "work", "effect").unwrap();
    let since = "a".repeat(40);
    let current = "b".repeat(40);
    let request = GateReadRequest::new(
        GateReadPlan::Delta {
            since_head: since.clone(),
            current_head: current.clone(),
            changed_files: vec!["src/lib.rs".into()],
            changed_files_total: 1,
            standing_findings: Vec::new(),
        },
        &[],
        "effect",
        1,
    );
    let mut expected = bare;
    let patch = dir.path().join("work/.forge/gate-reads/effect.patch");
    expected["gate_read"] = serde_json::json!({
        "mode": "delta",
        "since_head": since,
        "current_head": current,
        "changed_files": ["src/lib.rs"],
        "changed_files_total": 1,
        "changed_files_truncated": false,
        "patch_summary_path": patch,
        "standing_findings": [],
    });
    let input = engine
        .seat_input_with_gate_read(&state, "work", "effect", Some(&request))
        .unwrap();
    assert_eq!(
        brokkr_core::canonical::to_bytes(&input),
        brokkr_core::canonical::to_bytes(&expected)
    );
}

const SINGLE: &str = r#"{"allowed_results":["complete"],"boundary":"not applicable","context":{"last_decision":null,"returned_from":{"phase":null,"result":{"result":"residual"}},"run_id":"<run>"},"feature":"Feature: exact!","hands":"none","phase":"work","result_path":"<dir>/work/.forge/results/effect.json","role_path":"role.md","seat":"work","secrets":["TOKEN"],"secrets_file":"<dir>/work/.forge/secrets.env","workdir":"<dir>/work"}"#;
const PANEL: &str = r#"{"aggregate":"ReviewPanel","allowed_results":["complete"],"boundary":null,"context":{"last_decision":null,"run_id":"<run>"},"feature":"Feature: exact!","hands":null,"members":{"a":{"result_path":"<dir>/work/.forge/results/effect-a.json","role_path":"role.md"},"b":{"result_path":"<dir>/work/.forge/results/effect-b.json","role_path":"role.md"}},"phase":"work","seat":"work","secrets":["TOKEN"],"secrets_file":"<dir>/work/.forge/secrets.env","workdir":"<dir>/work"}"#;
const SEQUENCE: &str = r#"{"allowed_results":["complete"],"boundary":null,"context":{"last_decision":null,"run_id":"<run>"},"feature":"Feature: exact!","hands":null,"phase":"work","seat":"work","secrets":["TOKEN"],"secrets_file":"<dir>/work/.forge/secrets.env","steps":[{"allowed_results":["drafted"],"name":"draft","result_path":"<dir>/work/.forge/results/effect-draft.json","role_path":"role.md"},{"aggregate":"UnanimousPass","allowed_results":["pass","fail"],"members":{"m":{"result_path":"<dir>/work/.forge/results/effect-finish-m.json","role_path":"role.md"}},"name":"finish"},{"allowed_results":["complete"],"dialect":{"argv":["validator","{change}"],"state":["kept"]},"name":"check","result_path":"<dir>/work/.forge/results/effect-check.json","role_path":""}],"workdir":"<dir>/work"}"#;
