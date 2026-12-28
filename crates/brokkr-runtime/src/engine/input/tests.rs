//! A seat's input carries its realm's house rules: none for an unhoused
//! realm, and a refusal rather than no rules for a house the world can no
//! longer read (`#1455` Slice 2B).

use std::path::{Path, PathBuf};

use super::GateReadRequest;
use brokkr_core::fold::Cursor;

use crate::engine::tests::{engine_in, own_engine, state, world_over, world_with_house};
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
            carried_findings: Vec::new(),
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

#[test]
fn opencode_dispatch_hands_the_driver_its_recorded_durable_home() {
    own_engine!();
    assert_opencode_durable_home("work", "complete", crate::engine::tests::single_body);
}

#[test]
fn opencode_panel_member_receives_the_recorded_durable_home() {
    use crate::bundle::{Aggregate, Invocation, SeatBody};
    use crate::engine::tests::member;

    own_engine!();
    assert_opencode_durable_home("work:member", "pass", |command| {
        SeatBody::Invocation(Invocation::Panel {
            members: vec![member("member", command)],
            aggregate: Aggregate::UnanimousPass,
        })
    });
}

#[test]
fn opencode_sequence_step_receives_the_recorded_durable_home() {
    use crate::bundle::{SeatBody, SeatClass};
    use crate::engine::tests::step_body;

    own_engine!();
    assert_opencode_durable_home("work:step", "complete", |command| SeatBody::Sequence {
        steps: vec![uncompiled_sequence_step! {
            name: "step".into(),
            class: SeatClass::Work,
            results: vec!["complete".into()],
            body: step_body(command),
        }],
    });
}

#[test]
fn the_dispatch_with_no_kept_session_home_records_an_unready_attempt() {
    own_engine!();
    assert_kept_home(
        "work",
        "complete",
        DispatchHome::MissingEngineHome,
        crate::engine::tests::single_body,
    );
}

#[test]
fn a_driver_with_no_declared_kept_session_receives_no_home() {
    own_engine!();
    assert_kept_home(
        "work",
        "complete",
        DispatchHome::Undeclared,
        crate::engine::tests::single_body,
    );
}

#[test]
fn pi_dispatch_keeps_legacy_scratch_absent() {
    own_engine!();
    assert_kept_home(
        "work",
        "complete",
        DispatchHome::Pi,
        crate::engine::tests::single_body,
    );
}

enum DispatchHome {
    Declared,
    Pi,
    Undeclared,
    MissingEngineHome,
}

fn assert_opencode_durable_home(
    site: &str,
    result: &str,
    body: impl FnOnce(Vec<String>) -> crate::bundle::SeatBody,
) {
    assert_kept_home(site, result, DispatchHome::Declared, body);
}

fn assert_kept_home(
    site: &str,
    result: &str,
    home: DispatchHome,
    body: impl FnOnce(Vec<String>) -> crate::bundle::SeatBody,
) {
    use crate::engine::capability_tests::provision_tests::survey_tests::installed;
    use crate::engine::effect_replay::tests::{request_work_effect, worktree_engine};
    use crate::engine::tests::{capturing_driver_command, execute_work};

    let files = tempfile::tempdir().unwrap();
    let seen = files.path().join("start.json");
    let script = files.path().join("driver.sh");
    let driver = capturing_driver_command(
        "effect",
        "attempt",
        &seen,
        serde_json::json!({"result": result}),
    );
    std::fs::write(&script, format!("#!/bin/sh\n{}\n", driver[2])).unwrap();
    let binary = installed(files.path(), "driver", &script);
    let driver = if matches!(home, DispatchHome::Pi) {
        "pi"
    } else {
        "opencode"
    };
    let command = [binary.to_str().unwrap(), "driver", driver];
    let (_dir, mut engine) = worktree_engine(body(command.map(str::to_owned).to_vec()), &[site]);
    engine
        .bundle
        .sites
        .entry(site.to_owned())
        .or_default()
        .hands = crate::bundle::HandsState::NoHands;
    if !matches!(home, DispatchHome::Undeclared) {
        crate::engine::kept_sessions::tests::install_test_adapters(&mut engine, files.path());
    }
    if matches!(home, DispatchHome::MissingEngineHome) {
        crate::engine::seat_tree::HOME.set(None);
    }

    engine
        .append(
            brokkr_core::EventType::PhaseEntered,
            serde_json::json!({"phase": "work"}),
            None,
        )
        .unwrap();
    request_work_effect(&mut engine, "effect");
    let events = engine.store.load(&engine.run_id).unwrap();
    execute_work(&mut engine, &events).unwrap();

    if matches!(home, DispatchHome::MissingEngineHome) {
        let events = engine.store.load(&engine.run_id).unwrap();
        let event = events.last().unwrap();
        assert_eq!(event.event_type, brokkr_core::EventType::EffectFailed);
        assert!(event.payload["error"]
            .as_str()
            .unwrap()
            .ends_with("the engine has no HOME"));
        assert_eq!(
            std::fs::read(seen).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
        return;
    }
    let bytes = std::fs::read(seen).unwrap_or_else(|error| {
        panic!(
            "{error}: {:?}",
            engine.store.load(&engine.run_id).unwrap().last()
        )
    });
    let start: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let rows = engine.store.seat_trees(&engine.run_id).unwrap();
    if matches!(home, DispatchHome::Undeclared) {
        assert_eq!(rows, []);
        assert_eq!(
            start["input"].get(brokkr_protocol::adapter_data::KEPT_SESSION_HOME),
            None
        );
        return;
    }
    let [row] = rows.as_slice() else {
        panic!("expected one seat-tree record, got {rows:?}")
    };
    assert_eq!(row.effect_id, "effect");
    assert_eq!(start["input"]["seat"], site);
    assert_eq!(start["attempt_id"], row.attempt_id);
    let home = start["input"][brokkr_protocol::adapter_data::KEPT_SESSION_HOME]
        .as_str()
        .unwrap();
    let home = Path::new(home);
    assert_eq!(
        home.parent(),
        Some(row.root.join(&row.attempt_id).as_path())
    );
    assert!(home.is_dir());
    assert!(!home.starts_with(engine.workdir()));
    assert!(!brokkr_hands::hands::legacy_seat_root(&row.root));
    assert!(!engine
        .run_local()
        .join(crate::engine::SEAT_SCRATCH)
        .exists());
}

#[test]
fn workspace_scratch_supplies_scratch_dir_and_default_profile_never_falls_back() {
    use crate::bundle::{Invocation, SeatBody};
    use brokkr_hands::hands::ContainerProfile;
    use brokkr_protocol::adapter_data::AdapterKind;

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let mut engine = engine_in(dir.path(), None, &repo);
    let seat = engine.bundle.seats.get_mut("work").unwrap();
    if let SeatBody::Invocation(Invocation::Single { command, .. }) = &mut seat.body {
        *command = vec![
            "/bin/brokkr".into(),
            "driver".into(),
            AdapterKind::Muse.command_name().into(),
            "--".into(),
        ];
    } else {
        panic!("expected single invocation work seat");
    }
    let without_scratch = engine
        .seat_input(
            &state(Some("work"), Cursor::RequestEffect),
            "work",
            "effect",
        )
        .unwrap();
    assert_eq!(
        without_scratch.get("scratch_dir"),
        None,
        "{without_scratch}"
    );
    assert!(!engine
        .run_local()
        .join(crate::engine::SEAT_SCRATCH)
        .exists());

    engine.set_container_profile(ContainerProfile {
        workspace_scratch: Some(true),
        ..ContainerProfile::default()
    });
    let with_scratch = engine
        .seat_input(
            &state(Some("work"), Cursor::RequestEffect),
            "work",
            "effect",
        )
        .unwrap();
    let expected = crate::places::workspace_work_dir(&repo).join(crate::engine::SEAT_SCRATCH);
    assert_eq!(
        with_scratch["scratch_dir"].as_str(),
        expected.to_str(),
        "{with_scratch}"
    );
}
