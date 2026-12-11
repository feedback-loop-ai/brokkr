//! A seat's input carries its realm's house rules: none for an unhoused
//! realm, and a refusal rather than no rules for a house the world can no
//! longer read (`#1455` Slice 2B).

use std::path::{Path, PathBuf};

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

#[test]
fn opencode_seat_input_names_the_keyed_durable_scratch_dir() {
    use crate::engine::tests::{engine, single_body};

    let command = [
        "brokkr",
        "driver",
        "opencode",
        "--",
        "-m",
        "deepseek/deepseek-flash",
    ];
    let (_dir, engine) = engine(single_body(command.map(str::to_owned).to_vec()));
    let scratch = engine
        .keyed()
        .unwrap()
        .path()
        .join(crate::engine::SEAT_SCRATCH);
    let input = engine
        .seat_input(
            &state(Some("work"), Cursor::RequestEffect),
            "work",
            "effect",
        )
        .unwrap();

    assert_eq!(input["durable_scratch_dir"], serde_json::json!(scratch));
    assert!(!scratch.starts_with(engine.workdir()));
    assert!(!brokkr_hands::hands::legacy_seat_root(&scratch));
}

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

fn assert_opencode_durable_home(
    site: &str,
    result: &str,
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
    let command = [binary.to_str().unwrap(), "driver", "opencode"];
    let (_dir, mut engine) = worktree_engine(body(command.map(str::to_owned).to_vec()), &[site]);
    request_work_effect(&mut engine, "effect");
    let events = engine.store.load(&engine.run_id).unwrap();
    execute_work(&mut engine, &events).unwrap();

    let start: serde_json::Value = serde_json::from_slice(&std::fs::read(seen).unwrap()).unwrap();
    let rows = engine.store.seat_trees(&engine.run_id).unwrap();
    let [row] = rows.as_slice() else {
        panic!("expected one seat-tree record, got {rows:?}")
    };
    assert_eq!(row.effect_id, "effect");
    assert_eq!(start["input"]["seat"], site);
    assert_eq!(start["attempt_id"], row.attempt_id);
    assert_eq!(
        start["input"]["durable_scratch_dir"],
        serde_json::json!(row.root.join(&row.attempt_id))
    );
}
