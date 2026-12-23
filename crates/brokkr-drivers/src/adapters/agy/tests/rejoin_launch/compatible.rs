//! A boxed `agy` rejoin across releases of one major version (#1240).

use serde_json::{json, Value};

use super::support::*;
use super::*;

/// A boxed offer of a root `root` opened, whose shape is measured at 1.5.20
/// and declares the semver range.
fn offer(world: &World, root: Value) -> Value {
    let mut input = boxed_rejoin_input(world, "1.5.20", true);
    let context = &mut input["resume_context"];
    context["originating_harness_version"] = root;
    context["assessment"][BOXED_SHAPE]["identity"]["semver_compatible"] = json!(true);
    input
}

/// Rejoin on `version` and return the launch row, the argv and the staged
/// hooks and MCP files.
fn rejoin(version: &str, bindings: &[secret::BoundSecret]) -> (Value, [String; 3]) {
    let (mut world, _conv, _) = seeded_rejoin_world(b"db", b"b");
    let input = offer(&world, json!("1.5.20"));
    let stdout = recorded_box("l2c-02-rejoin-kept.ndjson");
    let mut spec = FakeAgySpec::turn(UUID_A, &stdout, Some("db-2"), ("note.txt", "b-2"));
    spec.version = (version, 0);
    let (inv, emitted) = drive_offer(&mut world, &spec, &input, Some(UUID_A), bindings);
    assert_eq!(inv.launch, LaunchTerminal::Resumed, "{version}");
    let seat = world.seat();
    let at = world.operator_home().parent().unwrap().to_path_buf();
    let read = |name: &str| {
        let text = std::fs::read_to_string(seat.join(name)).unwrap();
        text.replace(at.to_str().unwrap(), "<world>")
    };
    let row = started_row(&emitted).expect("a rejoin has a launch row");
    let restrictions = ["last.argv", "snap.hooks", "snap.mcp"].map(read);
    (row.clone(), restrictions)
}

#[test]
fn a_later_release_rejoins_under_the_same_restrictions_and_its_row_says_so() {
    let (measured, restrictions) = rejoin("1.5.20", &[]);
    assert_eq!(measured["step_name"], Value::Null);
    let [argv, hooks, mcp] = &restrictions;
    assert!(argv.contains(&format!("--conversation\n{UUID_A}\n")));
    assert!(argv.contains("--settings\n") && !argv.contains("--mode\n"));
    assert!(hooks.contains("PreToolUse") && mcp.contains("brokkr"));

    let (later, same) = rejoin("1.6.2", &[]);
    assert_eq!(
        later["step_name"],
        "unmeasured harness 1.6.2 (measured 1.5.20, root 1.5.20)"
    );
    assert_eq!(later["launch"], "resumed");
    assert_eq!(later["root_session"]["harness_version"], "1.6.2");
    assert_eq!(same, restrictions);
}

#[test]
fn a_version_outside_the_declared_range_leaves_the_kept_state_alone() {
    for (installed, root) in [
        ("1.5.19", json!("1.5.20")),
        ("2.0.0", json!("1.5.20")),
        ("1.6.2-beta", json!("1.5.20")),
        ("1.6.2", json!("1.5.19")),
        ("1.6.2", json!("2.0.0")),
        ("1.6.2", json!("")),
        ("1.6.2", Value::Null),
    ] {
        let (mut world, conv, _) = seeded_rejoin_world(b"db", b"b");
        let input = offer(&world, root.clone());
        let version = (installed, 0);
        assert_declined(
            &mut world,
            &input,
            UUID_A,
            version,
            "unverified-harness",
            None,
        );
        assert!(!conv.join(LOCK_FILE).exists(), "{installed} over {root}");
        assert_kept_state(
            &conv.join(REJOIN_DIR),
            &[(REJOIN_DB_FILE, b"db"), ("brain/note.txt", b"b")],
            &format!("{installed} over {root}"),
        );
    }
}

/// The note is part of the row a secret binding must not rewrite.
#[test]
fn a_binding_that_would_mask_the_note_declines_the_rejoin() {
    let bindings = [bound("WORD", "unmeasured harness")];
    rejoin("1.5.20", &bindings);

    let (mut world, conv, _) = seeded_rejoin_world(b"db", b"b");
    let input = offer(&world, json!("1.5.20"));
    let version = ("1.6.2", 0);
    let refusal = "unverified-harness";
    assert_declined_with(
        &mut world, &input, UUID_A, version, &bindings, refusal, None,
    );
    assert!(!conv.join(LOCK_FILE).exists());
}
