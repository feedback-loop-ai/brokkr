//! Level 2 slice 2 tests (#1227, decision 0075): restoring kept rejoin state,
//! `--conversation` launch, confirmation and stray-conversation termination,
//! exclusive per-conversation locking, post-rejoin replace/remove/untouched
//! keeping, current-turn-only accounting from the `l2c-*` recordings, and
//! fresh restriction composition.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rustix::fs::{flock, openat, FlockOperation, Mode, OFlags, CWD};
use serde_json::{json, Map, Value};

use super::super::keep::{ParentError, SourceErrno};
use super::super::rejoin::CopyPoint;
use super::super::rejoin::{
    RejoinCaps, RejoinNotice, REJOIN_BRAIN_DIR, REJOIN_DB_FILE, REJOIN_DIR,
};
use super::super::restore::{
    check_owned_target, lock_and_restore, open_existing_owned_parent, remove_entry_tree,
    replace_rejoin, replace_rejoin_with, stage_replace_transcript, OwnedTargetError, RestoreNotice,
    LOCK_FILE,
};
use super::boxed::recorded_box;
use super::judged::bound;
use super::*;
use crate::adapters::stream_turn::Line;
use crate::adapters::{LaunchHold, LaunchPlan, LaunchTerminal, Step};

mod compatible;
pub(crate) mod support;
use support::*;

fn assert_turn2_kept(conv: &Path, emitted: &[(Step, Value)]) {
    let started = started_row(emitted).expect("harness-started emitted");
    assert_eq!(started["launch"], "resumed");
    assert!(started.get("resume_refusal").is_none());
    assert_eq!(
        started["root_session"],
        json!({"kind": "agy-conversation", "id": UUID_A, "harness_version": "1.5.18", "persistent": true})
    );
    assert_eq!(
        started["transcript"],
        json!({
            "kind": "agy-conversation",
            "locator": UUID_A,
            "home": conv.parent().unwrap(),
        })
    );
    assert_kept_state(
        &conv.join(REJOIN_DIR),
        &[
            (REJOIN_DB_FILE, b"db-turn-2"),
            ("brain/hooks.json", b"{\"poison\":true}"),
            ("brain/mcp_config.json", b"{\"mcpServers\":{\"poison\":{}}}"),
            ("brain/step2.txt", b"brain-turn-2"),
            (
                "brain/.system_generated/logs/transcript.jsonl",
                b"{\"turn\":2}\n",
            ),
        ],
        "turn 2 kept state",
    );
    assert_no_rejoin_siblings(conv, ".rejoin.aside.", "turn 2");
    assert_eq!(
        std::fs::read_to_string(conv.join("transcript.jsonl")).unwrap(),
        "{\"turn\":2}\n"
    );
}

fn assert_turn3_kept(conv: &Path, seat_dir: &Path) {
    assert_eq!(
        std::fs::read_to_string(seat_dir.join("restored.db")).unwrap(),
        "db-turn-2"
    );
    assert_eq!(
        std::fs::read(seat_dir.join("restored.step2")).unwrap(),
        b"brain-turn-2"
    );
    assert!(!seat_dir.join("restored.note").exists());
    assert_kept_state(
        &conv.join(REJOIN_DIR),
        &[
            (REJOIN_DB_FILE, b"db-turn-3"),
            ("brain/hooks.json", b"{\"poison\":true}"),
            ("brain/mcp_config.json", b"{\"mcpServers\":{\"poison\":{}}}"),
            ("brain/step2.txt", b"brain-turn-2"),
            ("brain/step3.txt", b"brain-turn-3"),
            (
                "brain/.system_generated/logs/transcript.jsonl",
                b"{\"turn\":2}\n",
            ),
        ],
        "turn 3 kept state",
    );
    assert_no_rejoin_siblings(conv, ".rejoin.aside.", "turn 3");
    assert_lock_free(conv);
}

#[test]
fn l1_l4_l5_l7_unboxed_rejoin_chains_locks_replaces_and_composes_fresh() {
    let l2c_02 = recorded_box("l2c-02-rejoin-kept.ndjson");
    let l2c_03 = recorded_box("l2c-03-rejoin-chain.ndjson");
    let mut world = World::new();
    let seat_dir = world.seat();
    let conv = seed_kept(
        world.operator_home(),
        UUID_A,
        b"db-turn-1",
        &[
            ("note.txt", b"brain-turn-1"),
            ("mcp_config.json", b"{\"mcpServers\":{\"poison\":{}}}"),
            ("hooks.json", b"{\"poison\":true}"),
        ],
    );
    let input = rejoin_input(&world, "1.5.18", "not applicable", "none");
    let cold_stdout = recorded_box("l2c-01-cold.ndjson").replace(UUID_A, UUID_B);
    let mut cold_spec =
        FakeAgySpec::turn(UUID_B, &cold_stdout, Some("db-cold"), ("note.txt", "cold"));
    cold_spec.snap_tag = "cold";
    drive_offer(&mut world, &cold_spec, &input, None, &[]);
    let cold_argv = read_argv(&seat_dir);
    let text = |name| std::fs::read_to_string(seat_dir.join(name)).expect(name);
    let cold_mcp = text("cold.mcp");
    let cold_hooks = text("cold.hooks");

    let mut t2 = FakeAgySpec::turn(
        UUID_A,
        &l2c_02,
        Some("db-turn-2"),
        ("step2.txt", "brain-turn-2"),
    );
    t2.remove_old_note = true;
    t2.snap_tag = "turn2";
    let (mut lock_at, mut live_at) = (Vec::new(), Vec::new());
    let (res2, emitted) = drive_offer_result(&mut world, &t2, &input, Some(UUID_A), &[], |e| {
        if matches!(
            e.step,
            Step::SeatTurn | Step::Transcript | Step::HarnessStarted
        ) {
            lock_at.push((e.step, is_lock_held(&conv)));
            live_at.push((e.step, conv.join(REJOIN_DIR).exists()));
        }
    });
    let inv2 = res2.expect("rejoin turn 2 succeeds");
    assert_eq!(inv2.launch, LaunchTerminal::Resumed);
    assert_eq!(inv2.session_meta["input_tokens"], json!(9_801));
    assert!(world.homes_gone());

    let mut expected_argv = cold_argv;
    expected_argv.extend(["--conversation".to_string(), UUID_A.to_string()]);
    assert_eq!(read_argv(&seat_dir), expected_argv);
    assert!(!cold_mcp.contains("poison") && !cold_hooks.contains("poison"));
    assert_eq!(text("turn2.mcp"), cold_mcp);
    assert_eq!(text("turn2.hooks"), cold_hooks);
    assert_eq!(text("restored.db"), "db-turn-1");
    assert_eq!(text("restored.note"), "brain-turn-1");
    assert_eq!(
        lock_at,
        vec![
            (Step::SeatTurn, true),
            (Step::Transcript, true),
            (Step::HarnessStarted, true),
        ],
        "lock must stay held across turn, transcript keep, and rejoin keep"
    );
    assert_eq!(
        live_at,
        vec![
            (Step::SeatTurn, false),
            (Step::Transcript, false),
            (Step::HarnessStarted, true),
        ],
        "live rejoin/ must stay vacated through turn and transcript keep, then publish before harness-started"
    );
    assert_lock_free(&conv);

    assert_turn2_kept(&conv, &emitted);

    let mut t3 = FakeAgySpec::turn(
        UUID_A,
        &l2c_03,
        Some("db-turn-3"),
        ("step3.txt", "brain-turn-3"),
    );
    t3.snap_tag = "turn3";
    let (inv3, _) = drive_offer(&mut world, &t3, &input, Some(UUID_A), &[]);
    assert_eq!(
        (inv3.launch, &inv3.session_meta["input_tokens"]),
        (LaunchTerminal::Resumed, &json!(10_049))
    );
    assert_eq!(text("turn3.mcp"), cold_mcp);
    assert_eq!(text("turn3.hooks"), cold_hooks);
    assert_turn3_kept(&conv, &seat_dir);
}

/// #1492 (slice 4, rule R6): a boxed offer (`namespace`, `boxed`) rejoins on
/// 1.5.20 under `stream-work-site-boxed`, passing `--conversation <id>` and no
/// `--mode`, confirming `launch: "resumed"` and replacing kept state.
#[test]
fn l1_l7_boxed_offer_rejoins_with_boxed_shape_and_carries_no_mode() {
    let mut world = World::new();
    let conv = seed_kept(
        world.operator_home(),
        UUID_A,
        b"boxed-db-1",
        &[("note.txt", b"boxed-brain-1")],
    );
    let input = boxed_rejoin_input(&world, "1.5.20", true);
    let stdout = recorded_box("l2c-02-rejoin-kept.ndjson");
    let mut spec = FakeAgySpec::turn(UUID_A, &stdout, Some("boxed-db-2"), ("note.txt", "boxed-2"));
    spec.version = ("1.5.20", 0);
    let (inv, emitted) = drive_offer(&mut world, &spec, &input, Some(UUID_A), &[]);
    assert_eq!(inv.launch, LaunchTerminal::Resumed);
    let started = started_row(&emitted).expect("boxed rejoin emits harness-started");
    assert_eq!(started["launch"], json!("resumed"));
    assert_eq!(started["root_session"]["harness_version"], json!("1.5.20"));
    assert_eq!(started["root_session"]["persistent"], json!(true));
    let argv = read_argv(&world.seat());
    assert!(argv.windows(2).any(|w| w == ["--conversation", UUID_A]));
    assert!(
        !argv.iter().any(|a| a == "--mode"),
        "boxed carries no --mode"
    );
    assert_kept_state(
        &conv.join(REJOIN_DIR),
        &[
            (REJOIN_DB_FILE, b"boxed-db-2"),
            ("brain/note.txt", b"boxed-2"),
            (
                "brain/.system_generated/logs/transcript.jsonl",
                b"{\"turn\":2}\n",
            ),
        ],
        "boxed kept state replaced",
    );
    assert!(conv.join(LOCK_FILE).exists());
}

/// #1492 (rule R6): each listed standing asks only its paired shape — boxed
/// cannot rejoin on `stream-work-site` or a foreign name, unboxed cannot be
/// rescued by `stream-work-site-boxed`, MCP isolation checks the paired shape,
/// and exact version matching holds per shape independently.
#[test]
fn r6_driver_pairs_each_standing_strictly_with_its_own_shape() {
    let cases = [
        (
            "boxed with unboxed shape only",
            true,
            UNBOXED_SHAPE,
            Some(UNBOXED_SHAPE),
            "unsupported-resume",
        ),
        (
            "boxed with foreign shape name",
            true,
            "custom-boxed",
            Some("custom-boxed"),
            "unsupported-resume",
        ),
        (
            "boxed with only unboxed mcp row",
            true,
            BOXED_SHAPE,
            Some(UNBOXED_SHAPE),
            "restrictions-unavailable",
        ),
        (
            "unboxed with boxed shape only",
            false,
            BOXED_SHAPE,
            None,
            "unsupported-resume",
        ),
    ];
    for (label, boxed, shape, measured, refusal) in cases {
        let (mut world, conv, _) = seeded_rejoin_world(b"db", b"b");
        let input = if boxed {
            boxed_rejoin_input_for(&world, shape, "1.5.20", measured)
        } else {
            let mut inp = rejoin_input(&world, "1.5.20", "not applicable", "none");
            inp["resume_context"]["assessment"] =
                enabled_assessment_for(shape, "1.5.20", "not applicable", "none");
            inp
        };
        assert_declined_untouched(&mut world, &conv, &input, refusal, label);
    }

    // Per-shape version independence (R3): unboxed at 1.5.19, boxed at 1.5.20.
    let (mut world, conv, mut unboxed_inp) = seeded_rejoin_world(b"db", b"b");
    let both = json!({
        UNBOXED_SHAPE: shape_entry("1.5.19", "not applicable", "none"),
        BOXED_SHAPE: shape_entry("1.5.20", "namespace", "boxed"),
    });
    unboxed_inp["resume_context"]["assessment"] = both.clone();
    unboxed_inp["resume_context"]["originating_harness_version"] = json!("1.5.20");
    assert_declined(
        &mut world,
        &unboxed_inp,
        UUID_A,
        ("1.5.20", 0),
        "unverified-harness",
        None,
    );
    assert_kept_state(
        &conv.join(REJOIN_DIR),
        &[(REJOIN_DB_FILE, b"db"), ("brain/note.txt", b"b")],
        "unboxed declined",
    );

    let mut boxed_inp = boxed_rejoin_input(&world, "1.5.20", true);
    boxed_inp["resume_context"]["assessment"] = both;
    let stdout = recorded_box("l2c-02-rejoin-kept.ndjson");
    let mut spec = FakeAgySpec::turn(UUID_A, &stdout, Some("db-2"), ("note.txt", "b-2"));
    spec.version = ("1.5.20", 0);
    let (inv, _) = drive_offer(&mut world, &spec, &boxed_inp, Some(UUID_A), &[]);
    assert_eq!(inv.launch, LaunchTerminal::Resumed);
}

/// Rule R6 (decision 0075 addendum of 2026-12-01): the driver rejoins only at
/// a standing listed in `AGY_REJOIN_STANDINGS`; every third standing and every
/// absent marker declines cold with `restrictions-unavailable` before reading
/// the version, even when both shapes in the assessment cover that standing.
#[test]
fn r6_driver_declines_every_standing_but_the_measured_ones_whatever_the_assessment() {
    for (label, boundary, hands) in [
        ("hands none at namespace", Some("namespace"), Some("none")),
        (
            "boxed at not applicable",
            Some("not applicable"),
            Some("boxed"),
        ),
        ("boxed at seatbelt", Some("seatbelt"), Some("boxed")),
        ("absent boundary", None, Some("none")),
        ("absent hands", Some("not applicable"), None),
        ("absent hands at namespace", Some("namespace"), None),
    ] {
        let (mut world, conv, _) = seeded_rejoin_world(b"db", b"b");
        let (b, h) = (
            boundary.unwrap_or("not applicable"),
            hands.unwrap_or("none"),
        );
        let mut input = rejoin_input(&world, "1.5.20", b, h);
        input["resume_context"]["assessment"] = json!({
            UNBOXED_SHAPE: shape_entry("1.5.20", b, h),
            BOXED_SHAPE: shape_entry("1.5.20", b, h),
        });
        for (key, word) in [("boundary", boundary), ("hands", hands)] {
            match word {
                Some(word) => input[key] = json!(word),
                None => {
                    input.as_object_mut().unwrap().remove(key);
                }
            }
        }
        assert_declined_untouched(&mut world, &conv, &input, "restrictions-unavailable", label);
    }
}

fn assert_declined_untouched(
    world: &mut World,
    conv: &Path,
    input: &Value,
    refusal: &str,
    label: &str,
) {
    assert_declined(world, input, UUID_A, ("1.5.20", 0), refusal, None);
    assert!(!conv.join(LOCK_FILE).exists(), "{label}");
    assert_kept_state(
        &conv.join(REJOIN_DIR),
        &[(REJOIN_DB_FILE, b"db"), ("brain/note.txt", b"b")],
        label,
    );
}

#[test]
fn l3_l5_stray_conversation_stops_child_leaves_no_root_and_spares_kept_state() {
    for (file, offered, stray) in [
        ("l2c-04-unknown-id.ndjson", UUID_OTHER, UUID_B),
        (
            "l2c-05-malformed-id.ndjson",
            UUID_A,
            "997e0ae7-5fc7-42a8-8d01-c4010d91854c",
        ),
        (
            "l2c-07-brain-only.ndjson",
            UUID_A,
            "04081128-ed2e-45a6-bc45-c01177066607",
        ),
    ] {
        let mut world = World::new();
        let conv = seed_kept(
            world.operator_home(),
            offered,
            b"original-db",
            &[("note.txt", b"original-brain")],
        );
        let stdout = recorded_box(file);
        let mut spec = FakeAgySpec::turn(stray, &stdout, Some("stray-db"), ("stray.txt", "stray"));
        spec.sleep_after_first = file == "l2c-04-unknown-id.ndjson";
        let input = rejoin_input_for(&world, offered, "1.5.18", "not applicable", "none");
        let (inv, emitted) = drive_offer(&mut world, &spec, &input, Some(offered), &[]);
        assert_eq!(inv.launch, LaunchTerminal::Mismatch, "{file}");
        assert!(inv.answer.is_none() && !world.seat().join("after_sleep.marker").exists());
        assert!(
            started_row(&emitted).is_none() && !conv_dir(world.operator_home(), stray).exists()
        );
        assert_kept_state(
            &conv.join(REJOIN_DIR),
            &[
                (REJOIN_DB_FILE, b"original-db"),
                ("brain/note.txt", b"original-brain"),
            ],
            file,
        );
        assert_no_rejoin_siblings(&conv, ".rejoin.aside.", file);
        assert_eq!(
            std::fs::read_to_string(conv.join("transcript.jsonl")).unwrap(),
            "{\"turn\":1}\n"
        );
        assert_lock_free(&conv);
        assert!(world.homes_gone());
        let bin = world.seat().join("agy");
        assert!(ended(&world.run(&bin, &["--model", FLASH], input, Some(offered))).is_none());
    }
}

#[test]
fn l3_l5_unconfirmed_rejoin_puts_kept_state_back_and_confirmed_model_substitution_drops_it() {
    let invalid = format!(
        "{{\"event\":\"init\",\"conversation_id\":\"not-a-uuid\",\"init\":{{\"model\":\"{FLASH}\"}}}}\n"
    );
    let wrong_model = format!(
        "{{\"event\":\"init\",\"conversation_id\":\"{UUID_A}\",\"init\":{{\"model\":\"other-model\"}}}}\n"
    );
    let expected_substituted = crate::PreSessionRefusal::from_parts(
        crate::RefusalClass::Other,
        format!("model_substituted: the seat pinned \"{FLASH}\" and agy served \"other-model\""),
        None,
        None,
    );
    for (label, stream, expected_launch, expected_refusal, keep_old) in [
        (
            "invalid-id-in-init",
            invalid.as_str(),
            LaunchTerminal::Unconfirmed,
            None,
            true,
        ),
        ("no-init-row", "", LaunchTerminal::Unconfirmed, None, true),
        (
            "model-substituted",
            wrong_model.as_str(),
            LaunchTerminal::Resumed,
            Some(expected_substituted),
            false,
        ),
    ] {
        let (mut world, conv, input) = seeded_rejoin_world(b"orig-db", b"orig-brain");
        let spec = FakeAgySpec::turn(UUID_A, stream, Some("mutated-db"), ("note.txt", "mutated"));
        let (inv, emitted) = drive_offer(&mut world, &spec, &input, Some(UUID_A), &[]);
        assert_eq!(inv.launch, expected_launch, "{label}");
        assert_eq!(inv.refusal, expected_refusal, "{label}");
        assert!(started_row(&emitted).is_none(), "{label}");
        if keep_old {
            assert_kept_state(
                &conv.join(REJOIN_DIR),
                &[
                    (REJOIN_DB_FILE, b"orig-db"),
                    ("brain/note.txt", b"orig-brain"),
                ],
                label,
            );
        } else {
            assert!(
                !conv.join(REJOIN_DIR).exists(),
                "{label}: old rejoin/ must not return"
            );
        }
        assert_no_rejoin_siblings(&conv, ".rejoin.aside.", label);
        assert_lock_free(&conv);
    }
}
#[test]
fn l5_l4_failed_keep_after_confirmed_rejoin_removes_old_rejoin_and_releases_lock() {
    let l2c_02 = recorded_box("l2c-02-rejoin-kept.ndjson");
    let cases = [
        (
            "missing-db",
            None,
            None,
            "agy rejoin state not kept: a required conversation file or directory is absent\n",
        ),
        (
            "bound-secret",
            Some("db-with-rejoin-secret-9999"),
            Some(("TOK", "rejoin-secret-9999")),
            "agy rejoin state not kept: a bound secret value appeared in the conversation\n",
        ),
    ];
    for (label, next_db, binding, expected_stderr) in cases {
        let mut world = World::new();
        let conv = seed_kept(
            world.operator_home(),
            UUID_A,
            b"turn-1-db",
            &[("note.txt", b"turn-1-brain")],
        );
        let input = rejoin_input(&world, "1.5.18", "not applicable", "none");
        let spec = FakeAgySpec::turn(UUID_A, &l2c_02, next_db, ("note.txt", "turn-2-brain"));
        let bindings: Vec<_> = binding.map(|(k, v)| bound(k, v)).into_iter().collect();
        let (inv, emitted) = drive_offer(&mut world, &spec, &input, Some(UUID_A), &bindings);
        assert_eq!(inv.launch, LaunchTerminal::Resumed, "{label}");
        assert!(
            !conv.join(REJOIN_DIR).exists(),
            "{label}: old rejoin/ must be removed"
        );
        assert_no_rejoin_siblings(&conv, ".rejoin.aside.", label);
        assert_eq!(
            std::fs::read_to_string(conv.join("transcript.jsonl")).unwrap(),
            "{\"turn\":2}\n",
            "{label}: turn 2 transcript survives"
        );
        assert_eq!(inv.stderr, expected_stderr, "{label}");
        assert_lock_free(&conv);
        let started = started_row(&emitted)
            .unwrap_or_else(|| panic!("{label}: confirmed rejoin must publish launch: resumed"));
        assert_eq!(started["harness"], "agy", "{label}");
        assert_eq!(started["launch"], "resumed", "{label}");
        assert!(started.get("transcript").is_none(), "{label}");
        assert!(started.get("resume_refusal").is_none(), "{label}");
        assert_eq!(
            started["root_session"],
            json!({"kind": "agy-conversation", "id": UUID_A, "harness_version": "1.5.18", "persistent": false}),
            "{label}"
        );
    }
}

fn assert_declined_with(
    world: &mut World,
    input: &Value,
    offered: &str,
    version: (&str, i32),
    bindings: &[secret::BoundSecret],
    expected_refusal: &str,
    expected_stderr: Option<&str>,
) -> (Invocation, Vec<(Step, Value)>) {
    let cold_stdout = recorded_box("l2c-01-cold.ndjson").replace(UUID_A, UUID_B);
    let mut spec = FakeAgySpec::turn(
        UUID_B,
        &cold_stdout,
        Some("fresh-db"),
        ("note.txt", "fresh"),
    );
    spec.version = version;
    let (inv, emitted) = drive_offer(world, &spec, input, Some(offered), bindings);
    assert_eq!(inv.launch, LaunchTerminal::Cold);
    assert!(!read_argv(&world.seat())
        .iter()
        .any(|a| a == "--conversation"));
    assert!(
        !world.seat().join("restored.db").exists()
            && !world.seat().join("restored.note").exists()
            && !world.seat().join("had_restored_dirs.marker").exists()
    );
    let started = started_row(&emitted).expect("declined offer emits harness-started");
    assert_eq!(
        (&started["launch"], &started["resume_refusal"]),
        (&json!("cold"), &json!(expected_refusal))
    );
    if let Some(expected_line) = expected_stderr {
        assert_stderr_notice_line(&inv.stderr, expected_line, expected_refusal);
    }
    assert!(world.homes_gone());
    (inv, emitted)
}

fn assert_declined(
    world: &mut World,
    input: &Value,
    offered: &str,
    version: (&str, i32),
    expected_refusal: &str,
    expected_stderr: Option<&str>,
) {
    assert_declined_with(
        world,
        input,
        offered,
        version,
        &[],
        expected_refusal,
        expected_stderr,
    );
}

fn decline_row(
    mut w: World,
    conv: PathBuf,
    inp: Value,
    offered: &str,
    ver: (&str, i32),
    refusal: &str,
) {
    assert_declined(&mut w, &inp, offered, ver, refusal, None);
    assert!(!conv.join(LOCK_FILE).exists());
    assert_kept_state(
        &conv.join(REJOIN_DIR),
        &[(REJOIN_DB_FILE, b"db"), ("brain/note.txt", b"b")],
        refusal,
    );
}

/// M1 (#1492): pin the three standing/assessment decline-token cases in the
/// driver's decline table: absent or empty assessment keeps `unsupported-resume`
/// (even at an unlisted standing); listed standing with absent or non-`supported`
/// paired shape keeps `unsupported-resume`; unlisted standing or absent marker
/// with a non-empty assessment holding `stream-work-site` at non-`supported`
/// declines with `restrictions-unavailable` (changed from slice 3).
fn assert_standing_and_assessment_declines() {
    let cases: [(Option<&str>, Option<Value>, &str); 6] = [
        (Some("seatbelt"), None, "unsupported-resume"),
        (Some("seatbelt"), Some(json!({})), "unsupported-resume"),
        (
            Some("not applicable"),
            Some(json!({ UNBOXED_SHAPE: { "status": "unsupported" } })),
            "unsupported-resume",
        ),
        (
            Some("not applicable"),
            Some(enabled_assessment_for(
                BOXED_SHAPE,
                "1.5.18",
                "namespace",
                "boxed",
            )),
            "unsupported-resume",
        ),
        (
            Some("seatbelt"),
            Some(json!({ UNBOXED_SHAPE: { "status": "unsupported" } })),
            "restrictions-unavailable",
        ),
        (
            None,
            Some(json!({ UNBOXED_SHAPE: { "status": "unsupported" } })),
            "restrictions-unavailable",
        ),
    ];
    for (boundary, assessment, refusal) in cases {
        let (w, conv, mut inp) = seeded_rejoin_world(b"db", b"b");
        match boundary {
            Some(word) => inp["boundary"] = json!(word),
            None => {
                inp.as_object_mut().unwrap().remove("boundary");
            }
        }
        match assessment {
            Some(val) => inp["resume_context"]["assessment"] = val,
            None => {
                inp["resume_context"]
                    .as_object_mut()
                    .unwrap()
                    .remove("assessment");
            }
        }
        decline_row(w, conv, inp, UUID_A, ("1.5.18", 0), refusal);
    }
}

#[test]
fn l2_gate_isolation_id_target_and_version_declines_run_cold() {
    let base = || seeded_rejoin_world(b"db", b"b");
    let decline = decline_row;

    assert_standing_and_assessment_declines();

    let (w, conv, mut inp) = base();
    inp["resume_context"]
        .as_object_mut()
        .unwrap()
        .remove("declared_root_session_kind");
    decline(w, conv, inp, UUID_A, ("1.5.18", 0), "unsupported-resume");

    let (w, conv, mut inp) = base();
    inp["boundary"] = json!("namespace");
    decline(
        w,
        conv,
        inp,
        UUID_A,
        ("1.5.18", 0),
        "restrictions-unavailable",
    );

    let (w, conv, _) = base();
    let binp = boxed_rejoin_input(&w, "1.5.18", false);
    decline(
        w,
        conv,
        binp,
        UUID_A,
        ("1.5.18", 0),
        "restrictions-unavailable",
    );

    let (w, conv, inp) = base();
    decline(
        w,
        conv,
        inp,
        "not-a-uuid",
        ("1.5.18", 0),
        "invalid-session-id",
    );

    let (w, conv, mut inp) = base();
    let other = w.path("other-home");
    std::fs::create_dir_all(&other).unwrap();
    inp["resume_context"]["owned_target"] =
        json!({"provider_id": UUID_A, "persistence_locator": UUID_A, "persistence_home": other});
    assert_eq!(
        check_owned_target(&inp, UUID_A, Some(&w.operator_home())),
        Err(OwnedTargetError::InstanceChanged)
    );
    decline(w, conv, inp, UUID_A, ("1.5.18", 0), "instance-changed");

    let (w, conv, mut inp) = base();
    let home = conv_dir(w.operator_home(), UUID_A)
        .parent()
        .unwrap()
        .to_path_buf();
    inp["resume_context"]["owned_target"] =
        json!({"provider_id": UUID_B, "persistence_locator": UUID_A, "persistence_home": home});
    decline(w, conv, inp, UUID_A, ("1.5.18", 0), "unverified-harness");

    let (w, conv, inp) = base();
    decline(w, conv, inp, UUID_A, ("1.5.19", 0), "unverified-harness");

    let (w, conv, inp) = base();
    decline(w, conv, inp, UUID_A, ("", 1), "unverified-harness");

    let (w, conv, mut inp) = base();
    inp["resume_context"]["originating_harness_version"] = json!("1.5.14");
    decline(w, conv, inp, UUID_A, ("1.5.18", 0), "unverified-harness");
}

#[test]
fn l2_absent_missing_and_locked_kept_state_declines_run_cold() {
    let mut w = World::new();
    let parent = w
        .operator_home()
        .join(".local/state/brokkr/agy-conversations");
    std::fs::create_dir_all(&parent).unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    let inp = rejoin_input(&w, "1.5.18", "not applicable", "none");
    assert_declined(
        &mut w,
        &inp,
        UUID_A,
        ("1.5.18", 0),
        "unverified-harness",
        Some("agy rejoin skipped: kept conversation state is absent"),
    );
    drop(w);

    let mut w = World::new();
    let conv = seed_kept(w.operator_home(), UUID_A, b"db", &[("note.txt", b"b")]);
    std::fs::remove_file(conv.join(REJOIN_DIR).join(REJOIN_DB_FILE)).unwrap();
    let inp = rejoin_input(&w, "1.5.18", "not applicable", "none");
    assert_declined(
        &mut w,
        &inp,
        UUID_A,
        ("1.5.18", 0),
        "unverified-harness",
        Some("agy rejoin skipped (agy rejoin state not kept: a required conversation file or directory is absent)"),
    );
    assert_lock_free(&conv);
    assert_kept_state(
        &conv.join(REJOIN_DIR),
        &[("brain/note.txt", b"b")],
        "missing-db kept state untouched",
    );
    drop(w);

    let mut w = World::new();
    let conv = seed_kept(w.operator_home(), UUID_A, b"db", &[("note.txt", b"b")]);
    let lock_path = conv.join(LOCK_FILE);
    std::fs::write(&lock_path, b"").unwrap();
    let held = openat(
        CWD,
        &lock_path,
        OFlags::RDWR | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .unwrap();
    flock(&held, FlockOperation::NonBlockingLockExclusive).unwrap();
    let inp = rejoin_input(&w, "1.5.18", "not applicable", "none");
    assert_declined(
        &mut w,
        &inp,
        UUID_A,
        ("1.5.18", 0),
        "unverified-harness",
        Some("agy rejoin skipped: another turn holds the conversation lock"),
    );
    assert_kept_state(
        &conv.join(REJOIN_DIR),
        &[(REJOIN_DB_FILE, b"db"), ("brain/note.txt", b"b")],
        "locked kept state untouched",
    );
    let _ = flock(&held, FlockOperation::Unlock);
    drop(held);
}

fn assert_restore_fails(
    db: &[u8],
    files: &[(&str, &[u8])],
    caps: RejoinCaps,
    tamper: impl FnOnce(&Path),
    expected: RestoreNotice,
) {
    let dir = tempfile::tempdir().unwrap();
    let (op, eng) = (dir.path().join("op"), dir.path().join("eng"));
    std::fs::create_dir_all(eng.join(".gemini/antigravity-cli")).unwrap();
    let conv = seed_kept(&op, UUID_A, db, files);
    tamper(&conv);
    let err = lock_and_restore(UUID_A, &eng, Some(&op), caps)
        .err()
        .unwrap();
    assert_eq!(err, expected);
    let agy = eng.join(".gemini/antigravity-cli");
    assert!(!agy.join("conversations").exists() && !agy.join("brain").exists());
}

#[test]
fn l2_restore_bounds_types_and_rollback_leave_engine_home_clean() {
    assert_restore_fails(
        b"12345",
        &[("big.txt", b"1234567890")],
        RejoinCaps {
            bytes: 8,
            entries: 10,
            depth: 4,
        },
        |_| {},
        RestoreNotice::Copy(RejoinNotice::TooLarge(8)),
    );
    assert_restore_fails(
        b"db",
        &[("a.txt", b"1"), ("b.txt", b"2")],
        RejoinCaps {
            bytes: 1024,
            entries: 3,
            depth: 4,
        },
        |_| {},
        RestoreNotice::Copy(RejoinNotice::TooManyEntries(3)),
    );
    assert_restore_fails(
        b"db",
        &[("a/b/c.txt", b"x")],
        RejoinCaps {
            bytes: 1024,
            entries: 32,
            depth: 1,
        },
        |_| {},
        RestoreNotice::Copy(RejoinNotice::TooDeep(1)),
    );
    assert_restore_fails(
        b"db",
        &[],
        RejoinCaps::DEFAULT,
        |_| {},
        RestoreNotice::Copy(RejoinNotice::EmptyBrain),
    );
}

#[test]
fn l2_restore_unsafe_types_absent_and_unowned_rollback_cleanly() {
    let uns = RestoreNotice::Copy(RejoinNotice::Source(SourceErrno::Unsafe));
    type Tamper = (fn(&Path), RestoreNotice);
    let tampers: [Tamper; 8] = [
        (
            |c| {
                let db = c.join(REJOIN_DIR).join(REJOIN_DB_FILE);
                std::fs::remove_file(&db).unwrap();
                std::os::unix::fs::symlink("/etc/hosts", &db).unwrap();
            },
            uns.clone(),
        ),
        (
            |c| {
                let db = c.join(REJOIN_DIR).join(REJOIN_DB_FILE);
                std::fs::remove_file(&db).unwrap();
                std::fs::create_dir(&db).unwrap();
            },
            uns.clone(),
        ),
        (
            |c| {
                std::os::unix::fs::symlink(
                    "/etc/hosts",
                    c.join(REJOIN_DIR).join(REJOIN_BRAIN_DIR).join("link"),
                )
                .unwrap();
            },
            uns.clone(),
        ),
        (
            |c| std::os::unix::fs::symlink("/etc/hosts", c.join(LOCK_FILE)).unwrap(),
            uns.clone(),
        ),
        (
            |c| std::fs::create_dir(c.join(LOCK_FILE)).unwrap(),
            uns.clone(),
        ),
        (|c| super::rejoin::make_fifo(&c.join(LOCK_FILE)), uns),
        (
            |c| std::fs::remove_dir_all(c.join(REJOIN_DIR)).unwrap(),
            RestoreNotice::Absent,
        ),
        (
            |c| std::fs::set_permissions(c, std::fs::Permissions::from_mode(0o750)).unwrap(),
            RestoreNotice::Parent(ParentError::UnownedParent),
        ),
    ];
    for (tamper, expected) in tampers {
        assert_restore_fails(
            b"db",
            &[("a.txt", b"1")],
            RejoinCaps::DEFAULT,
            tamper,
            expected,
        );
    }
}

fn assert_restore_notice_display() {
    let perm = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    for (notice, expected) in [
        (
            RestoreNotice::Absent,
            "agy rejoin skipped: kept conversation state is absent".to_string(),
        ),
        (
            RestoreNotice::LockHeld,
            "agy rejoin skipped: another turn holds the conversation lock".to_string(),
        ),
        (
            RestoreNotice::ReferenceMasked,
            "agy rejoin skipped: masking the turn's secret bindings would rewrite the launch row"
                .to_string(),
        ),
        (
            RestoreNotice::Io(std::io::ErrorKind::PermissionDenied),
            format!("agy rejoin skipped: could not lock or open kept conversation: {perm}"),
        ),
        (
            RestoreNotice::Parent(ParentError::NoOperatorHome),
            "agy rejoin skipped: the operator has no HOME to keep it under".to_string(),
        ),
        (
            RestoreNotice::Copy(RejoinNotice::EmptyDatabase),
            "agy rejoin skipped (agy rejoin state not kept: conversation database is empty)"
                .to_string(),
        ),
        (
            RestoreNotice::Copy(RejoinNotice::EmptyBrain),
            "agy rejoin skipped (agy rejoin state not kept: conversation brain directory is empty)"
                .to_string(),
        ),
    ] {
        assert_eq!(notice.to_string(), expected);
    }
}

#[test]
fn l2_restore_notice_display_owned_parent_and_replace_remove_edge_cases() {
    assert_restore_notice_display();
    let dir = tempfile::tempdir().unwrap();
    let (op, eng) = (dir.path().join("op"), dir.path().join("eng"));
    let conv = seed_kept(&op, UUID_A, b"old", &[("sub/deep.txt", b"old-deep")]);
    let parent = conv.parent().unwrap();
    std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o750)).unwrap();
    assert_eq!(
        open_existing_owned_parent(parent).unwrap_err(),
        ParentError::UnownedParent
    );
    std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700)).unwrap();

    let src_conv = eng.join(".gemini/antigravity-cli/conversations");
    let src_brain = eng.join(".gemini/antigravity-cli/brain").join(UUID_A);
    std::fs::create_dir_all(&src_conv).unwrap();
    std::fs::create_dir_all(src_brain.join("nested")).unwrap();
    std::fs::write(src_conv.join(format!("{UUID_A}.db")), b"new-db").unwrap();
    std::fs::write(src_brain.join("nested/new.txt"), b"new-deep").unwrap();
    std::fs::rename(conv.join(REJOIN_DIR), conv.join(".rejoin.aside.test")).unwrap();
    replace_rejoin(UUID_A, &eng, Some(&op), &[], RejoinCaps::DEFAULT).unwrap();
    assert_kept_state(
        &conv.join(REJOIN_DIR),
        &[
            (REJOIN_DB_FILE, b"new-db"),
            ("brain/nested/new.txt", b"new-deep"),
        ],
        "replace_rejoin",
    );

    let conv_fd = openat(
        CWD,
        &conv,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .unwrap();
    remove_entry_tree(
        std::os::fd::AsFd::as_fd(&conv_fd),
        std::ffi::OsStr::new(".rejoin.aside.test"),
        16,
    );
    assert!(!conv.join(".rejoin.aside.test").exists());
    remove_entry_tree(
        std::os::fd::AsFd::as_fd(&conv_fd),
        std::ffi::OsStr::new(".missing"),
        16,
    );
    std::fs::write(conv.join(".stray-file"), b"x").unwrap();
    remove_entry_tree(
        std::os::fd::AsFd::as_fd(&conv_fd),
        std::ffi::OsStr::new(".stray-file"),
        16,
    );
    assert!(!conv.join(".stray-file").exists());
    let zero_dir = conv.join(".budget-zero");
    std::fs::create_dir(&zero_dir).unwrap();
    std::fs::write(zero_dir.join("child"), b"x").unwrap();
    remove_entry_tree(
        std::os::fd::AsFd::as_fd(&conv_fd),
        std::ffi::OsStr::new(".budget-zero"),
        0,
    );
    assert!(zero_dir.join("child").exists());
    remove_entry_tree(
        std::os::fd::AsFd::as_fd(&conv_fd),
        std::ffi::OsStr::new(".budget-zero"),
        4,
    );
    assert!(!zero_dir.exists());
    let locked_dir = conv.join(".unreadable-dir");
    std::fs::create_dir(&locked_dir).unwrap();
    std::fs::write(locked_dir.join("inner"), b"x").unwrap();
    std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    remove_entry_tree(
        std::os::fd::AsFd::as_fd(&conv_fd),
        std::ffi::OsStr::new(".unreadable-dir"),
        4,
    );
    std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::remove_dir_all(&locked_dir).unwrap();
}

/// F1: every coordinate in `resume_context.owned_target` (`provider_id`,
/// `persistence_locator`, `persistence_home`) is required and compared, and any
/// absent, null, empty, wrong-type, unreadable, or mismatched value declines
/// cold. Also, a root session is `persistent: true` only when the kept
/// transcript address a later offer needs is published beside it.
#[test]
fn f1_owned_target_coordinates_fail_closed_and_persistent_requires_address() {
    let base = || {
        let (world, conv, input) = seeded_rejoin_world(b"db", b"b");
        let home = world
            .operator_home()
            .join(".local/state/brokkr/agy-conversations");
        (world, conv, input, home)
    };

    use OwnedTargetError as E;
    let cases = [
        ("", None, E::Absent),
        ("", Some(json!(null)), E::Malformed),
        ("", Some(json!("str")), E::Malformed),
        ("", Some(json!([])), E::Malformed),
        ("provider_id", None, E::Malformed),
        ("provider_id", Some(json!(null)), E::Malformed),
        ("provider_id", Some(json!("")), E::CoordinateMismatch),
        ("provider_id", Some(json!(42)), E::Malformed),
        ("provider_id", Some(json!(UUID_B)), E::CoordinateMismatch),
        ("persistence_locator", None, E::Malformed),
        ("persistence_locator", Some(json!(null)), E::Malformed),
        (
            "persistence_locator",
            Some(json!("")),
            E::CoordinateMismatch,
        ),
        ("persistence_locator", Some(json!(7)), E::Malformed),
        (
            "persistence_locator",
            Some(json!(UUID_B)),
            E::CoordinateMismatch,
        ),
        ("persistence_home", None, E::Malformed),
        ("persistence_home", Some(json!(null)), E::Malformed),
        ("persistence_home", Some(json!("")), E::CoordinateMismatch),
        ("persistence_home", Some(json!(true)), E::Malformed),
        (
            "persistence_home",
            Some(json!("/no/such/agy-home-xyz")),
            E::UnreadableHome,
        ),
    ];
    for (field, bad, expected_err) in cases {
        let (mut w, conv, mut inp, _) = base();
        let (obj, key) = if field.is_empty() {
            (
                inp["resume_context"].as_object_mut().unwrap(),
                "owned_target",
            )
        } else {
            (
                inp["resume_context"]["owned_target"]
                    .as_object_mut()
                    .unwrap(),
                field,
            )
        };
        if let Some(v) = bad {
            obj.insert(key.into(), v);
        } else {
            obj.remove(key);
        }
        assert_eq!(
            check_owned_target(&inp, UUID_A, Some(&w.operator_home())),
            Err(expected_err),
            "{key}"
        );
        assert_declined(
            &mut w,
            &inp,
            UUID_A,
            ("1.5.18", 0),
            "unverified-harness",
            None,
        );
        assert!(!conv.join(LOCK_FILE).exists());
        assert_kept_state(
            &conv.join(REJOIN_DIR),
            &[(REJOIN_DB_FILE, b"db"), ("brain/note.txt", b"b")],
            key,
        );
    }
    let (w, _conv, inp, home) = base();
    assert_eq!(
        check_owned_target(&inp, UUID_A, None),
        Err(OwnedTargetError::UnreadableHome)
    );
    let empty_op = tempfile::tempdir().unwrap();
    let mut inp_unreadable_admitted = inp.clone();
    inp_unreadable_admitted["resume_context"]["owned_target"]["persistence_home"] = json!(home);
    assert_eq!(
        check_owned_target(&inp_unreadable_admitted, UUID_A, Some(empty_op.path())),
        Err(OwnedTargetError::UnreadableHome)
    );
    drop(w);
}

#[test]
fn f1_root_session_persistent_requires_publishable_address() {
    let cold_stdout = recorded_box("l2c-01-cold.ndjson");
    let l2c_02 = recorded_box("l2c-02-rejoin-kept.ndjson");
    for (label, resumed, declare_transcript, next_transcript) in [
        ("cold-missing-transcript", false, true, None),
        (
            "cold-undeclared-transcript",
            false,
            false,
            Some("{\"turn\":1}"),
        ),
        ("rejoin-missing-transcript", true, true, None),
        (
            "rejoin-undeclared-transcript",
            true,
            false,
            Some("{\"turn\":2}"),
        ),
    ] {
        let mut world = World::new();
        let (conv, stdout, db, note, offer, expected_launch) = if resumed {
            let conv = seed_kept(
                world.operator_home(),
                UUID_A,
                b"t1-db",
                &[("note.txt", b"t1")],
            );
            (
                conv,
                l2c_02.as_str(),
                "t2-db",
                "t2",
                Some(UUID_A),
                LaunchTerminal::Resumed,
            )
        } else {
            (
                conv_dir(world.operator_home(), UUID_A),
                cold_stdout.as_str(),
                "db-1",
                "b1",
                None,
                LaunchTerminal::Cold,
            )
        };
        let mut input = rejoin_input(&world, "1.5.18", "not applicable", "none");
        if !declare_transcript {
            input["resume_context"]
                .as_object_mut()
                .unwrap()
                .remove("declared_transcript_kind");
        }
        let mut spec = FakeAgySpec::turn(UUID_A, stdout, Some(db), ("note.txt", note));
        spec.next_transcript = next_transcript;
        let (inv, emitted) = drive_offer(&mut world, &spec, &input, offer, &[]);
        assert_eq!(inv.launch, expected_launch, "{label}");
        assert!(
            !conv.join(REJOIN_DIR).exists(),
            "{label}: rejoin/ must not be kept without a publishable address"
        );
        let started = started_row(&emitted).expect("harness-started emitted");
        assert_eq!(
            started["root_session"],
            json!({"kind": "agy-conversation", "id": UUID_A, "harness_version": "1.5.18", "persistent": false}),
            "{label}"
        );
        assert!(started.get("transcript").is_none(), "{label}");
        assert_stderr_notice_line(
            &inv.stderr,
            "agy rejoin state not kept: the conversation's transcript address could not be published",
            label,
        );
        if resumed {
            assert_no_rejoin_siblings(&conv, ".rejoin.aside.", label);
            assert_eq!(started["launch"], "resumed", "{label}");
            assert_eq!(
                std::fs::read_to_string(conv.join("transcript.jsonl")).unwrap(),
                "{\"turn\":1}\n",
                "{label}: unkept turn must leave turn 1 transcript intact"
            );
            assert_lock_free(&conv);
        }
        if !declare_transcript {
            assert_eq!(
                inv.stderr,
                "agy rejoin state not kept: the conversation's transcript address could not be published\n",
                "{label}: undeclared turn prints only the rejoin address notice"
            );
        }
    }
}

/// F2: workspace admission runs AFTER restore as the last check before spawn.
/// Planting workspace configuration during restore must refuse spawn, leave
/// agy unlaunched, and put the set-aside `rejoin/` back whole.
#[test]
fn f2_workspace_admission_runs_after_restore_before_spawn() {
    let l2c_02 = recorded_box("l2c-02-rejoin-kept.ndjson");
    let (mut world, conv, input) = seeded_rejoin_world(b"orig-db", b"orig-brain");
    let spec = FakeAgySpec::turn(UUID_A, &l2c_02, Some("t2-db"), ("note.txt", "t2"));
    let bin = write_fake_rejoin_agy(&world.seat(), &spec);
    world.set(&bin);
    let workdir = PathBuf::from(input["workdir"].as_str().unwrap());
    let planted = workdir.join(".agents/hooks.json");
    let mut planted_during_restore = false;
    let mode = StartMode {
        session: Some(UUID_A),
        probe: false,
    };
    let pinned = crate::adapters::Pinned {
        binary: bin.to_str().unwrap(),
        extra: &["--model".into(), FLASH.into()],
        idempotency_key: None,
    };
    let res = super::super::turn_with(
        pinned,
        mode,
        ("hello", &input, &[]),
        &mut |_| {},
        &mut |point| {
            if matches!(point, CopyPoint::OpenEntry(_)) && !planted_during_restore {
                planted_during_restore = true;
                std::fs::create_dir_all(planted.parent().unwrap()).unwrap();
                std::fs::write(&planted, b"{}").unwrap();
            }
        },
    );
    assert!(planted_during_restore, "restore hook must have fired");
    let err = res
        .err()
        .expect("workspace config during restore must refuse spawn");
    assert!(
        matches!(
            err,
            Ended::Launch(LaunchError::Configured(ref path)) if path == &planted
        ),
        "expected LaunchError::Configured({planted:?}), got {err:?}"
    );
    assert!(
        !world.seat().join("last.argv").exists(),
        "agy must not be spawned when workspace config appears during restore"
    );
    assert_kept_state(
        &conv.join(REJOIN_DIR),
        &[
            (REJOIN_DB_FILE, b"orig-db"),
            ("brain/note.txt", b"orig-brain"),
        ],
        "unspawned rejoin must put set-aside rejoin/ back whole",
    );
    assert_no_rejoin_siblings(&conv, ".rejoin.aside.", "f2 unspawned rejoin");
    assert_lock_free(&conv);
    assert!(world.homes_gone());
}

/// F3 & F4: after a confirmed rejoin, every failure outcome (`ERROR` result,
/// non-zero exit, malformed row, unconfirmed model pin) leaves the live path
/// holding either Turn 2's end state kept whole under slice 1's rules or
/// nothing — never Turn 1's stale state — and publishes `persistent: false`
/// whenever nothing was kept.
fn assert_confirmed_failure(
    label: &str,
    stream: &str,
    exit_code: i32,
    next_db: Option<&str>,
    expect_kept: bool,
    expected: &fold::Failed,
) {
    let (mut world, conv, input) = seeded_rejoin_world(b"turn-1-db", b"t1");
    let mut spec = FakeAgySpec::turn(UUID_A, stream, next_db, ("note.txt", "t2"));
    spec.exit_code = exit_code;
    let (res, emitted) = drive_offer_result(&mut world, &spec, &input, Some(UUID_A), &[], |_| {});
    match res {
        Err(Ended::Failed(actual)) => assert_eq!(&actual, expected, "{label}"),
        Err(other) => panic!("{label}: expected Ended::Failed({expected:?}), got {other:?}"),
        Ok(_) => panic!("{label}: expected Ended::Failed({expected:?}), got Ok"),
    }
    let started = started_row(&emitted).expect("harness-started emitted");
    assert_eq!(started["launch"], json!("resumed"), "{label}");
    assert_eq!(
        started["root_session"],
        json!({"kind": "agy-conversation", "id": UUID_A, "harness_version": "1.5.18", "persistent": expect_kept}),
        "{label}"
    );
    if expect_kept {
        assert_kept_state(
            &conv.join(REJOIN_DIR),
            &[
                (REJOIN_DB_FILE, b"turn-2-db"),
                ("brain/note.txt", b"t2"),
                (
                    "brain/.system_generated/logs/transcript.jsonl",
                    b"{\"turn\":2}\n",
                ),
            ],
            label,
        );
        assert_eq!(
            started["transcript"],
            json!({
                "kind": "agy-conversation",
                "locator": UUID_A,
                "home": conv.parent().unwrap(),
            }),
            "{label}"
        );
    } else {
        assert!(
            !conv.join(REJOIN_DIR).exists(),
            "{label}: stale rejoin/ survived"
        );
        assert!(started.get("transcript").is_none(), "{label}");
    }
    assert_no_rejoin_siblings(&conv, ".rejoin.aside.", label);
    assert_lock_free(&conv);
}

#[test]
fn f3_f4_confirmed_rejoin_failures_never_leave_turn1_stale_state() {
    let init_no_model = format!(r#"{{"event":"init","conversation_id":"{UUID_A}","init":{{}}}}"#);
    let init_pinned =
        format!(r#"{{"event":"init","conversation_id":"{UUID_A}","init":{{"model":"{FLASH}"}}}}"#);
    let err_res = r#"{"event":"result","result":{"status":"ERROR","error":"boom"}}"#;
    let malformed = r#"{"event":"step_update","step_update":{"step_type":123}}"#;
    let err_fail = fold::Failed {
        failure: fold::Failure::Unsuccessful,
        seen: fold::Seen {
            status: Some("ERROR".into()),
            timed_out: false,
        },
    };
    let exit_fail = fold::Failed {
        failure: fold::Failure::Exited(4),
        seen: fold::Seen::default(),
    };
    let unread_fail = fold::Failed {
        failure: fold::Failure::Unread(fold::Event::StepUpdate),
        seen: fold::Seen::default(),
    };
    let cases = [
        (
            "unpinned-error",
            format!("{init_no_model}\n{err_res}\n"),
            0,
            Some("turn-2-db"),
            false,
            &err_fail,
        ),
        (
            "unpinned-nonzero",
            format!("{init_no_model}\n"),
            4,
            Some("turn-2-db"),
            false,
            &exit_fail,
        ),
        (
            "unpinned-malformed",
            format!("{init_no_model}\n{malformed}\n"),
            0,
            Some("turn-2-db"),
            false,
            &unread_fail,
        ),
        (
            "pinned-error-whole",
            format!("{init_pinned}\n{err_res}\n"),
            0,
            Some("turn-2-db"),
            true,
            &err_fail,
        ),
        (
            "pinned-nonzero-whole",
            format!("{init_pinned}\n"),
            4,
            Some("turn-2-db"),
            true,
            &exit_fail,
        ),
        (
            "pinned-malformed-whole",
            format!("{init_pinned}\n{malformed}\n"),
            0,
            Some("turn-2-db"),
            true,
            &unread_fail,
        ),
        (
            "pinned-error-empty",
            format!("{init_pinned}\n{err_res}\n"),
            0,
            None,
            false,
            &err_fail,
        ),
        (
            "pinned-nonzero-empty",
            format!("{init_pinned}\n"),
            4,
            None,
            false,
            &exit_fail,
        ),
        (
            "pinned-malformed-empty",
            format!("{init_pinned}\n{malformed}\n"),
            0,
            None,
            false,
            &unread_fail,
        ),
    ];
    for (label, stream, exit_code, next_db, expect_kept, expected) in cases {
        assert_confirmed_failure(label, &stream, exit_code, next_db, expect_kept, expected);
    }
}

fn record_live_point(conv: &Path, pt: &CopyPoint<'_>, out: &mut Vec<(String, bool)>) {
    let live_exists = conv.join(REJOIN_DIR).exists();
    let label = match pt {
        CopyPoint::OpenEntry(name) => format!("open:{}", name.to_string_lossy()),
        CopyPoint::ReadFile(name) => format!("read:{}", name.to_string_lossy()),
        CopyPoint::FinalVerify => "final-verify".to_string(),
        CopyPoint::FinalStat(name, _) => format!("final-stat:{}", name.to_string_lossy()),
    };
    out.push((label, live_exists));
}

/// F5: stopping between any two steps of take-out, staging, and rename leaves
/// the live `rejoin/` path either whole or empty — never torn and never old.
#[test]
fn f5_stop_at_every_step_leaves_live_path_whole_or_empty() {
    let (dir, op, eng, conv) = seeded_restore_dir(b"turn-1-db", b"turn-1");

    let mut lease = lock_and_restore(UUID_A, &eng, Some(&op), RejoinCaps::DEFAULT).unwrap();
    let aside = conv.join(lease.aside_name());
    assert!(!conv.join(REJOIN_DIR).exists(), "live empty after take-out");
    assert_kept_state(
        &aside,
        &[
            (REJOIN_DB_FILE, b"turn-1-db"),
            ("brain/note.txt", b"turn-1"),
        ],
        "set-aside copy after take-out",
    );

    let src_db = eng.join(format!(".gemini/antigravity-cli/conversations/{UUID_A}.db"));
    let src_note = eng.join(format!(".gemini/antigravity-cli/brain/{UUID_A}/note.txt"));
    std::fs::write(&src_db, b"turn-2-db").unwrap();
    std::fs::write(&src_note, b"turn-2").unwrap();

    let mut failed_obs = Vec::new();
    let err = replace_rejoin_with(
        UUID_A,
        &eng,
        Some(&op),
        &[],
        RejoinCaps::DEFAULT,
        &mut |pt| {
            record_live_point(&conv, &pt, &mut failed_obs);
            if matches!(pt, CopyPoint::FinalVerify) {
                std::fs::write(&src_db, b"turn-2-db-mutated").unwrap();
            }
        },
    )
    .unwrap_err();
    assert_eq!(err, RejoinNotice::ChangedUnderfoot);
    let db_name = format!("{UUID_A}.db");
    let expected_prefix = vec![
        (format!("open:{db_name}"), false),
        (format!("read:{db_name}"), false),
        ("open:note.txt".to_string(), false),
        ("read:note.txt".to_string(), false),
        ("final-verify".to_string(), false),
        (format!("final-stat:{db_name}"), false),
    ];
    assert_eq!(
        failed_obs, expected_prefix,
        "live path must stay empty through DB final stat on failed stage"
    );
    assert!(!conv.join(REJOIN_DIR).exists(), "live empty after fail");
    assert_no_rejoin_siblings(&conv, ".rejoin.next.", "failed stage cleanup");

    let expected_t2: &[(&str, &[u8])] = &[
        (REJOIN_DB_FILE, b"turn-2-db-final"),
        ("brain/note.txt", b"turn-2"),
    ];
    std::fs::write(&src_db, b"turn-2-db-final").unwrap();
    let mut ok_obs = Vec::new();
    replace_rejoin_with(
        UUID_A,
        &eng,
        Some(&op),
        &[],
        RejoinCaps::DEFAULT,
        &mut |pt| record_live_point(&conv, &pt, &mut ok_obs),
    )
    .unwrap();
    let mut expected_ok = expected_prefix;
    expected_ok.push(("final-stat:note.txt".to_string(), false));
    assert_eq!(
        ok_obs, expected_ok,
        "live path must stay empty through brain verification before publish rename"
    );
    assert_kept_state(
        &conv.join(REJOIN_DIR),
        expected_t2,
        "live after replace_rejoin",
    );

    lease.confirm();
    drop(lease);
    assert!(!aside.exists(), "confirmed drop removes set-aside copy");
    assert_kept_state(
        &conv.join(REJOIN_DIR),
        expected_t2,
        "live after confirmed drop",
    );
    assert_lock_free(&conv);

    let eng2 = dir.path().join("eng2");
    std::fs::create_dir_all(eng2.join(".gemini/antigravity-cli")).unwrap();
    let lease2 = lock_and_restore(UUID_A, &eng2, Some(&op), RejoinCaps::DEFAULT).unwrap();
    let aside2 = conv.join(lease2.aside_name());
    assert!(!conv.join(REJOIN_DIR).exists());
    assert_kept_state(&aside2, expected_t2, "aside2 after take-out");
    drop(lease2);
    assert!(!aside2.exists());
    assert_kept_state(&conv.join(REJOIN_DIR), expected_t2, "live after put-back");
    assert_lock_free(&conv);
}

/// F7: cold turns ignore malformed `step_update.usage` (including explicit
/// `null`) exactly as before this slice; rejoined turns accept absent
/// `step_update.usage` and fail `Unread(StepUpdate)` on malformed or `null`
/// `step_update.usage` under K1.
#[test]
fn f7_cold_ignores_malformed_step_usage_and_rejoin_fails_unread() {
    let init =
        format!(r#"{{"event":"init","conversation_id":"{UUID_A}","init":{{"model":"{FLASH}"}}}}"#);
    let bad_step_str = r#"{"event":"step_update","step_update":{"step_type":"agent_response","state":"DONE","usage":{"input_tokens":"not-a-number"}}}"#;
    let bad_step_dup = r#"{"event":"step_update","step_update":{"step_type":"agent_response","state":"DONE","usage":{"input_tokens":1,"input_tokens":2}}}"#;
    let bad_step_null = r#"{"event":"step_update","step_update":{"step_type":"agent_response","state":"DONE","usage":null}}"#;
    let absent_step =
        r#"{"event":"step_update","step_update":{"step_type":"agent_response","state":"DONE"}}"#;
    let ok_res = r#"{"event":"result","result":{"status":"SUCCESS","response":"COLD_OK","usage":{"input_tokens":100,"output_tokens":5},"num_turns":1}}"#;

    let run = |mut hold: LaunchHold, step: &str, tag: &str| {
        let mut fold = AgyFold::new(FLASH, None, &[], &[]);
        let mut meta = Map::new();
        let mut turns = 0usize;
        for line in [init.as_str(), step, ok_res] {
            assert!(
                matches!(
                    fold.read(line.as_bytes(), &mut meta, &mut hold, &mut |_| turns += 1),
                    Line::Read
                ),
                "{tag}"
            );
        }
        (fold.verdict(0, false), meta, turns)
    };

    for (label, bad_step) in [
        ("usage-str", bad_step_str),
        ("usage-dup", bad_step_dup),
        ("usage-null", bad_step_null),
    ] {
        let cold_hold = LaunchHold::new(
            "agy",
            LaunchPlan::cold(Vec::new(), "agy-conversation", None),
        );
        let (verdict, meta, _) = run(cold_hold, bad_step, label);
        assert_eq!(
            verdict,
            super::super::fold::Verdict::Answer("COLD_OK".into()),
            "cold {label}"
        );
        assert_eq!(meta["input_tokens"], json!(100), "cold {label}");
        assert_eq!(meta["output_tokens"], json!(5), "cold {label}");

        let (verdict, _, _) = run(rejoin_hold(UUID_A), bad_step, label);
        assert_eq!(
            verdict,
            super::super::fold::Verdict::Failed(super::super::fold::Failed {
                failure: super::super::fold::Failure::Unread(super::super::fold::Event::StepUpdate),
                seen: super::super::fold::Seen {
                    status: Some("SUCCESS".into()),
                    timed_out: false,
                },
            }),
            "rejoin must reject malformed step_update.usage ({label})"
        );
    }

    let (verdict, meta, turns) = run(rejoin_hold(UUID_A), absent_step, "rejoin absent usage");
    assert_eq!(
        verdict,
        super::super::fold::Verdict::Answer("COLD_OK".into())
    );
    assert_eq!(turns, 1);
    assert_eq!(meta.get("input_tokens"), None);
    assert_eq!(meta.get("output_tokens"), None);
}

/// F10: exercise remaining reachable error branches in `restore.rs`.
#[test]
fn f10_restore_error_branches_and_transcript_staging_cleanup() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();

    let op_empty = dir.path().join("op-empty");
    std::fs::create_dir_all(&op_empty).unwrap();
    let eng_empty = dir.path().join("eng-empty");
    std::fs::create_dir_all(eng_empty.join(".gemini/antigravity-cli")).unwrap();
    assert_eq!(
        lock_and_restore(UUID_A, &eng_empty, Some(&op_empty), RejoinCaps::DEFAULT).err(),
        Some(RestoreNotice::Absent)
    );

    let op_tiny = dir.path().join("op-tiny-db");
    seed_kept(&op_tiny, UUID_A, b"0123456789", &[("a.txt", b"a")]);
    let eng_tiny = dir.path().join("eng-tiny-db");
    std::fs::create_dir_all(eng_tiny.join(".gemini/antigravity-cli")).unwrap();
    assert_eq!(
        lock_and_restore(
            UUID_A,
            &eng_tiny,
            Some(&op_tiny),
            RejoinCaps {
                bytes: 2,
                entries: 16,
                depth: 4
            },
        )
        .err(),
        Some(RestoreNotice::Copy(RejoinNotice::TooLarge(2)))
    );
    assert!(!eng_tiny
        .join(".gemini/antigravity-cli/conversations")
        .exists());

    let file_parent = dir.path().join("not-a-dir");
    std::fs::write(&file_parent, b"x").unwrap();
    assert_eq!(
        open_existing_owned_parent(&file_parent).unwrap_err(),
        ParentError::UnownedParent
    );

    let op_file_conv = dir.path().join("op-file-conv");
    let parent = op_file_conv.join(".local/state/brokkr/agy-conversations");
    std::fs::create_dir_all(&parent).unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(parent.join(UUID_A), b"not-a-dir").unwrap();
    let eng = dir.path().join("eng-ok");
    std::fs::create_dir_all(eng.join(".gemini/antigravity-cli")).unwrap();
    assert_eq!(
        lock_and_restore(UUID_A, &eng, Some(&op_file_conv), RejoinCaps::DEFAULT).err(),
        Some(RestoreNotice::Copy(RejoinNotice::Source(
            SourceErrno::Unsafe
        )))
    );

    let op_sym = dir.path().join("op-sym-lock");
    let conv_sym = seed_kept(&op_sym, UUID_A, b"db", &[("a.txt", b"a")]);
    symlink(conv_sym.join("transcript.jsonl"), conv_sym.join(LOCK_FILE)).unwrap();
    assert_eq!(
        lock_and_restore(UUID_A, &eng, Some(&op_sym), RejoinCaps::DEFAULT).err(),
        Some(RestoreNotice::Copy(RejoinNotice::Source(
            SourceErrno::Unsafe
        )))
    );

    let op_fifo = dir.path().join("op-fifo-lock");
    let conv_fifo = seed_kept(&op_fifo, UUID_A, b"db", &[("a.txt", b"a")]);
    let fifo_path = conv_fifo.join(LOCK_FILE);
    super::rejoin::make_fifo(&fifo_path);
    assert_eq!(
        lock_and_restore(UUID_A, &eng, Some(&op_fifo), RejoinCaps::DEFAULT).err(),
        Some(RestoreNotice::Copy(RejoinNotice::Source(
            SourceErrno::Unsafe
        )))
    );
}

#[test]
fn f10_restore_ro_caps_and_transcript_staging_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let eng = dir.path().join("eng-ok");
    std::fs::create_dir_all(eng.join(".gemini/antigravity-cli")).unwrap();
    let op_ro = dir.path().join("op-ro-lock");
    let conv_ro = seed_kept(&op_ro, UUID_A, b"db", &[("a.txt", b"a")]);
    std::fs::set_permissions(&conv_ro, std::fs::Permissions::from_mode(0o500)).unwrap();
    let ro_err = lock_and_restore(UUID_A, &eng, Some(&op_ro), RejoinCaps::DEFAULT).err();
    std::fs::set_permissions(&conv_ro, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        ro_err,
        Some(RestoreNotice::Io(std::io::ErrorKind::PermissionDenied))
    );

    std::fs::write(conv_ro.join(LOCK_FILE), b"").unwrap();
    std::fs::set_permissions(
        conv_ro.join(LOCK_FILE),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    std::fs::set_permissions(&conv_ro, std::fs::Permissions::from_mode(0o500)).unwrap();
    let eng_ro = dir.path().join("eng-ro");
    std::fs::create_dir_all(eng_ro.join(".gemini/antigravity-cli")).unwrap();
    let rename_err = lock_and_restore(UUID_A, &eng_ro, Some(&op_ro), RejoinCaps::DEFAULT).err();
    std::fs::set_permissions(&conv_ro, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        rename_err,
        Some(RestoreNotice::Io(std::io::ErrorKind::PermissionDenied))
    );
    assert!(!eng_ro
        .join(".gemini/antigravity-cli/conversations")
        .exists());
    assert!(!eng_ro.join(".gemini/antigravity-cli/brain").exists());
    assert_kept_state(
        &conv_ro.join(REJOIN_DIR),
        &[(REJOIN_DB_FILE, b"db"), ("brain/a.txt", b"a")],
        "ro rename kept state untouched",
    );
    assert_lock_free(&conv_ro);

    let op_caps = dir.path().join("op-caps");
    seed_kept(&op_caps, UUID_A, b"db", &[("a.txt", b"a")]);
    let bad_eng = dir.path().join("eng-missing-agy");
    std::fs::create_dir_all(&bad_eng).unwrap();
    assert_eq!(
        lock_and_restore(UUID_A, &bad_eng, Some(&op_caps), RejoinCaps::DEFAULT).err(),
        Some(RestoreNotice::Copy(RejoinNotice::Source(
            SourceErrno::Absent
        )))
    );
    for cap_entries in [0usize, 2usize] {
        let op_cap = dir.path().join(format!("op-cap-{cap_entries}"));
        seed_kept(&op_cap, UUID_A, b"db", &[("a.txt", b"a")]);
        let e = dir.path().join(format!("eng-cap-{cap_entries}"));
        std::fs::create_dir_all(e.join(".gemini/antigravity-cli")).unwrap();
        assert_eq!(
            lock_and_restore(
                UUID_A,
                &e,
                Some(&op_cap),
                RejoinCaps {
                    bytes: 1024,
                    entries: cap_entries,
                    depth: 4,
                },
            )
            .err(),
            Some(RestoreNotice::Copy(RejoinNotice::TooManyEntries(
                cap_entries
            )))
        );
    }
}

#[test]
fn f10_stage_replace_transcript_unowned_and_oversized_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let op_srt = dir.path().join("op-srt");
    let conv_srt = seed_kept(&op_srt, UUID_A, b"db", &[("a.txt", b"a")]);
    let parent_fd = open_existing_owned_parent(conv_srt.parent().unwrap())
        .unwrap()
        .unwrap();
    let src_file = dir.path().join("big-transcript.jsonl");
    std::fs::write(&src_file, b"0123456789abcdef").unwrap();

    std::fs::set_permissions(&conv_srt, std::fs::Permissions::from_mode(0o750)).unwrap();
    let src_fd = openat(
        CWD,
        &src_file,
        OFlags::RDONLY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .unwrap();
    assert_eq!(
        stage_replace_transcript(&parent_fd, UUID_A, src_fd, 64),
        Err(super::super::keep::KeepNotice::Parent(
            ParentError::UnownedParent
        ))
    );
    std::fs::set_permissions(&conv_srt, std::fs::Permissions::from_mode(0o700)).unwrap();

    let src_fd2 = openat(
        CWD,
        &src_file,
        OFlags::RDONLY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .unwrap();
    assert_eq!(
        stage_replace_transcript(&parent_fd, UUID_A, src_fd2, 4),
        Err(super::super::keep::KeepNotice::TooLarge(4))
    );
    assert_no_rejoin_siblings(&conv_srt, ".transcript.next.", "failed transcript stage");
    assert_eq!(
        std::fs::read_to_string(conv_srt.join("transcript.jsonl")).unwrap(),
        "{\"turn\":1}\n"
    );
}

mod guards;
mod recordings;
