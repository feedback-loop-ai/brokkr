#![cfg(unix)]

//! Built-in driver dispatch admission (#1481): `brokkr driver` runs a built-in
//! driver only under an argv that `brokkr_runtime::argv::driver_dispatch`
//! reads as that exact kind and tail.

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Output, Stdio};

use brokkr_core::fold::{fold, Status};
use brokkr_core::EventType;
use brokkr_drivers::adapters::AdapterKind;
use brokkr_store::Store;
use serde_json::{json, Value};

const REFUSAL_SUFFIX: &str =
    "; the engine reads a built-in driver only as <engine> driver <kind> [--] ...";

pub(super) fn adapter_recording(path: &Path) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
}

fn run_driver(argv: &[&str], stdin_bytes: &[u8]) -> Output {
    let mut child = crate::built::brokkr(argv)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn brokkr");
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(stdin_bytes);
    }
    child.wait_with_output().expect("wait on brokkr")
}

fn v10_conformance(record: &Value) -> jsonschema::Validator {
    use brokkr_store::{validate_seat_record, SeatRecordVersion};

    let contract =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/seat-record.v10.schema.json");
    let schema: Value = serde_json::from_slice(&std::fs::read(&contract).unwrap()).unwrap();
    let validator = jsonschema::draft7::new(&schema).unwrap();
    assert!(
        validator.is_valid(record),
        "seat-record.v10 rejected {record}"
    );
    assert_eq!(
        validate_seat_record(record, 1, SeatRecordVersion::V10),
        Ok(()),
        "v10 fence rejected {record}"
    );
    validator
}

fn assert_v10_zero_refused(validator: &jsonschema::Validator, record: &Value, key: &str) {
    use brokkr_store::{validate_seat_record, SeatRecordError, SeatRecordVersion};

    let mut with_zero = record.clone();
    with_zero[key] = json!(0);
    assert!(
        !validator.is_valid(&with_zero),
        "{key}=0 must violate positive_count: {with_zero}"
    );
    assert_eq!(
        validate_seat_record(&with_zero, 1, SeatRecordVersion::V10),
        Err(SeatRecordError {
            seq: 1,
            path: "/".into(),
            contract: "contracts/seat-record.v10.schema.json",
            settled_member: None,
        }),
        "{key}=0"
    );
}

/// A driver checkpoint validates against the committed seat-record v10 contract
/// and the strict v10 fence, and writing `turn: 0` is refused by both (the
/// removal control for the positive-turn convention).
pub(super) fn assert_v10_checkpoint(checkpoint: &Value) {
    let validator = v10_conformance(checkpoint);
    assert_v10_zero_refused(&validator, checkpoint, "turn");
}

/// A driver result validates against the committed seat-record v10 contract
/// and the strict v10 fence, and inserting a zero into any `positive_count`
/// key is refused by both (the removal control for zero-counter regressions).
pub(super) fn assert_v10_result(result: &Value) {
    let validator = v10_conformance(result);
    for key in [
        "num_turns",
        "input_tokens",
        "output_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
        "cache_write_5m_tokens",
        "cache_write_1h_tokens",
        "reasoning_output_tokens",
        "billed_requests",
    ] {
        assert_v10_zero_refused(&validator, result, key);
    }
}

pub(super) fn start_message(dir: &Path, label: &str) -> Vec<u8> {
    let role = dir.join("role.md");
    std::fs::write(&role, "# role\n").unwrap();
    let msg = json!({
        "proto": "forge-driver/v1",
        "msg_id": "1",
        "type": "start",
        "effect_id": format!("e-{label}"),
        "attempt_id": format!("a-{label}"),
        "input": {
            "feature": "dispatch-check",
            "phase": "work",
            "seat": "work",
            "role_path": role,
            "workdir": dir,
            "result_path": dir.join(format!("result-{label}.json")),
            "allowed_results": ["complete"],
            "context": {},
            "attempt": 1,
            "timeout_seconds": 10
        }
    });
    format!("{msg}\n").into_bytes()
}

/// D2 & D3: every non-canonical form of invoking `brokkr driver` is refused
/// either by clap (exit 2) or by D1 (exit 1, single error line on stderr,
/// empty stdout, no process launched and no file written).
#[test]
fn driver_verb_refuses_every_non_canonical_spelling_before_launch() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("launched");
    let touch_cmd = format!("touch '{}'", marker.display());
    let start = start_message(dir.path(), "escaped");

    // Escape before kind (`driver -- <kind>`) with a live `start` message:
    // refused before starting `exec`, writing `marker`, or printing any
    // protocol line to stdout.
    let escaped_exec = run_driver(&["driver", "--", "exec", "sh", "-c", &touch_cmd], &start);
    assert_eq!(escaped_exec.status.code(), Some(1));
    assert!(
        escaped_exec.stdout.is_empty(),
        "expected empty stdout, got: {}",
        String::from_utf8_lossy(&escaped_exec.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&escaped_exec.stderr),
        format!("error: refused driver 'exec': engine read driver '--'{REFUSAL_SUFFIX}\n")
    );
    assert!(!marker.exists(), "exec must not run when refused by D1");

    // Escape before other kinds (including `agy`, `claude`, and an unknown
    // kind `nope`) hits the same D1 refusal.
    for kind in ["agy", "claude", "dsh", "nope"] {
        let out = run_driver(&["driver", "--", kind], b"");
        assert_eq!(out.status.code(), Some(1), "kind={kind}");
        assert!(out.stdout.is_empty(), "kind={kind}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            format!("error: refused driver '{kind}': engine read driver '--'{REFUSAL_SUFFIX}\n"),
            "kind={kind}"
        );
    }

    // Unknown kind WITHOUT an escape still returns the existing unknown-driver
    // error, unchanged.
    let unknown = run_driver(&["driver", "nope"], b"");
    assert_eq!(unknown.status.code(), Some(1));
    assert!(unknown.stdout.is_empty());
    let known = AdapterKind::ALL
        .iter()
        .map(|kind| kind.command_name())
        .collect::<Vec<_>>();
    assert_eq!(
        String::from_utf8_lossy(&unknown.stderr),
        format!(
            "error: unknown driver 'nope'; known: {}\n",
            known.join(", ")
        )
    );

    // Forms already refused by the parser (exit 2): option/escape before verb,
    // option between verb and kind, shortened verb, `=`-joined verb or flag.
    for argv in [
        &["--foo", "driver", "exec"][..],
        &["--", "driver", "exec"][..],
        &["driver", "--foo", "exec"][..],
        &["driv", "exec"][..],
        &["d", "exec"][..],
        &["driver=exec"][..],
        &["driver", "--kind=exec"][..],
    ] {
        let out = run_driver(argv, b"");
        assert_eq!(out.status.code(), Some(2), "parser must refuse {argv:?}");
        assert!(out.stdout.is_empty(), "{argv:?}");
    }

    // `=`-joined positional (`driver kind=exec`) is read identically by both
    // sides as kind `"kind=exec"` and refused as unknown driver.
    let eq_pos = run_driver(&["driver", "kind=exec"], b"");
    assert_eq!(eq_pos.status.code(), Some(1));
    assert!(eq_pos.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&eq_pos.stderr).starts_with("error: unknown driver 'kind=exec';"),
        "{}",
        String::from_utf8_lossy(&eq_pos.stderr)
    );

    // Kind given twice (`driver exec exec`): both sides agree `kind = "exec"`
    // and `tail = ["exec"]`; on EOF stdin the verb exits cleanly without a D1
    // refusal.
    let twice = run_driver(&["driver", "exec", "exec"], b"");
    assert_eq!(twice.status.code(), Some(0));
    assert!(twice.stderr.is_empty());
}

/// D4: for every admitted form (no escape, one escape, interior `--`, and an
/// argument beginning with `-` without an escape), the tail handed to `exec`
/// equals what `brokkr_runtime::argv::driver_dispatch` computes.
#[test]
fn driver_verb_hands_the_exact_tail_the_engine_reader_computes() {
    let dir = tempfile::tempdir().unwrap();
    let start = start_message(dir.path(), "tail");

    for (label, use_escape, extra_args, expected_seen) in [
        ("no-escape", false, &["plain", "arg"][..], "[plain][arg]"),
        ("one-escape", true, &["plain", "arg"][..], "[plain][arg]"),
        (
            "interior-escape-no-lead",
            false,
            &["a", "--", "b"][..],
            "[a][--][b]",
        ),
    ] {
        let seen = dir.path().join(format!("seen-{label}"));
        let script = format!("printf '[%s]' \"$@\" > '{}'", seen.display());
        let mut argv = vec!["driver", "exec"];
        if use_escape {
            argv.push("--");
        }
        argv.extend(["sh", "-c", &script, "_"]);
        argv.extend_from_slice(extra_args);

        let full: Vec<String> = std::iter::once("brokkr".to_owned())
            .chain(argv.iter().map(|s| (*s).to_owned()))
            .collect();
        let (engine_kind, engine_tail) =
            brokkr_runtime::argv::driver_dispatch(&full).expect("engine reads dispatch");
        assert_eq!(engine_kind, "exec", "{label}");
        assert_eq!(&engine_tail[4..], extra_args, "{label}");

        let out = run_driver(&argv, &start);
        assert_eq!(out.status.code(), Some(0), "{label}");
        assert_eq!(
            std::fs::read_to_string(&seen).unwrap(),
            expected_seen,
            "{label}"
        );
    }

    // An argument beginning with `-` directly behind `<kind>` and NO escape.
    let bin_dir = dir.path().join("bin");
    std::fs::create_dir(&bin_dir).unwrap();
    let seen_dash = dir.path().join("seen-dash");
    let dash_helper = bin_dir.join("-record-args");
    std::fs::write(
        &dash_helper,
        format!(
            "#!/bin/sh\nprintf '[%s]' \"$@\" > '{}'\n",
            seen_dash.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&dash_helper, std::fs::Permissions::from_mode(0o755)).unwrap();

    let path_env = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut child = crate::built::brokkr(["driver", "exec", "-record-args", "x", "--y"])
        .env("PATH", path_env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn brokkr");
    child.stdin.take().unwrap().write_all(&start).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(std::fs::read_to_string(&seen_dash).unwrap(), "[x][--y]");
}

/// D4 (two escapes): non-`dsh` adapters drop a second `--` via
/// `driver_extra_args`, so D1 refuses `driver <kind> -- -- ...` before launch
/// or stdout output; `dsh` keeps the second `--` and passes D1 with the exact
/// engine tail.
#[test]
fn driver_verb_refuses_two_escapes_where_driver_tail_would_differ_from_engine() {
    let dir = tempfile::tempdir().unwrap();
    let start = start_message(dir.path(), "two-escapes");
    let marker = dir.path().join("two-escapes-ran");
    let touch_cmd = format!("touch '{}'", marker.display());

    let two_exec = run_driver(
        &["driver", "exec", "--", "--", "sh", "-c", &touch_cmd],
        &start,
    );
    assert_eq!(two_exec.status.code(), Some(1));
    assert!(two_exec.stdout.is_empty());
    let exec_err = String::from_utf8_lossy(&two_exec.stderr);
    assert!(
        exec_err.starts_with("error: refused driver 'exec': engine read tail ['--', 'sh', '-c',"),
        "{exec_err}"
    );
    assert!(
        exec_err.ends_with(&format!("{REFUSAL_SUFFIX}\n")),
        "{exec_err}"
    );
    assert!(!marker.exists(), "exec must not run on two-escape mismatch");

    let two_claude = run_driver(&["driver", "claude", "--", "--", "--model", "m"], b"");
    assert_eq!(two_claude.status.code(), Some(1));
    assert!(two_claude.stdout.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&two_claude.stderr),
        format!(
            "error: refused driver 'claude': engine read tail ['--', '--model', 'm'] while the driver would receive ['--model', 'm']{REFUSAL_SUFFIX}\n"
        )
    );

    let two_dsh = run_driver(&["driver", "dsh", "--", "--", "--model", "p/m"], b"");
    assert_eq!(two_dsh.status.code(), Some(0));
    assert!(two_dsh.stderr.is_empty());
}

fn write_escaped_driver_bundle(root: &Path, marker: &Path) -> std::path::PathBuf {
    let touch_cmd = format!("touch '{}'", marker.display());
    crate::fake_office::hire_driver(
        root,
        ["escaped-worker", "escaped-exec"],
        json!(["{brokkr}", "driver", "--", "exec", "sh", "-c", touch_cmd]),
    );
    crate::fake_office::hire_driver(
        root,
        ["gate-reviewer", "gate-exec"],
        json!(["{brokkr}", "driver", "exec", "--", "true"]),
    );
    let gate_adapter = root.join("adapters/gate-exec.json");
    let mut gate: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&gate_adapter).unwrap()).unwrap();
    gate["trust_tier"] = json!("trusted");
    gate["judges"] = json!(["gate-reviewer"]);
    std::fs::write(&gate_adapter, serde_json::to_vec_pretty(&gate).unwrap()).unwrap();

    let bundle = root.join("bundle");
    write_minimal_policy(&bundle);
    write_bundle_seats(
        &bundle,
        "escaped-driver-proof",
        json!({
            "work": work_agent_seat("escaped-worker", 2),
            "review": gate_review_seat(),
        }),
    );
    bundle
}

/// D6: an adapter whose `driver` is spelled `["{brokkr}", "driver", "--", "exec", ...]`
/// loads and compiles (the loader is unchanged), and when the engine starts the
/// seat the child exits with D1's refusal before `exec` runs or writes anything;
/// the engine records `EffectIndeterminate` and parks immediately without retry.
#[test]
fn engine_records_refusal_when_adapter_spells_driver_with_escape_before_kind() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let marker = root.join("driver-should-not-run");
    let bundle = write_escaped_driver_bundle(root, &marker);

    let db = root.join("test.db");
    let out = crate::engine::brokkr_in(
        root,
        &[
            "run",
            "--bundle",
            bundle.to_str().unwrap(),
            "--feature",
            "escaped-driver-case",
            "--db",
            db.to_str().unwrap(),
        ],
    )
    .output()
    .expect("run brokkr");

    assert!(
        !marker.exists(),
        "the built-in exec driver must never run through `driver -- exec`"
    );

    let store = Store::open(&db).expect("open test journal");
    let runs = store.list_runs().expect("list runs");
    assert_eq!(
        runs.len(),
        1,
        "exactly one run recorded; exit={:?} stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    let events = store.load(&runs[0].0).expect("read run events");

    let started_count = events
        .iter()
        .filter(|e| e.event_type == EventType::EffectStarted)
        .count();
    assert_eq!(
        started_count, 1,
        "an indeterminate start refusal parks immediately without retrying"
    );

    let indeterminate = indeterminate_reasons(&events);
    assert_eq!(indeterminate.len(), 1, "indeterminate={indeterminate:?}");
    assert!(
        indeterminate[0].starts_with("driver exited before accepting the attempt; driver stderr:"),
        "unexpected indeterminate reason: {}",
        indeterminate[0]
    );

    let parked: Vec<&serde_json::Value> = events
        .iter()
        .filter(|e| e.event_type == EventType::RunParked)
        .map(|e| &e.payload)
        .collect();
    assert_eq!(parked.len(), 1, "parked={parked:?}");
    assert_eq!(parked[0]["cause"]["kind"], "infrastructure");
    assert_eq!(parked[0]["cause"]["retryable"], false);

    let engine_stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        engine_stderr.contains(&format!(
            "driver stderr: error: refused driver 'exec': engine read driver '--'{REFUSAL_SUFFIX}"
        )),
        "engine stderr must relay D1's refusal: {engine_stderr}"
    );

    let state = fold(&events).expect("fold journal");
    assert_eq!(state.run.status(), Status::AwaitingOperator);
    assert_eq!(out.status.code(), Some(2), "parked run exits 2");
}

fn smuggle_adapter(
    provider: &str,
    driver: serde_json::Value,
    model_flag: &str,
    model_name: &str,
    concrete: &str,
    extra: serde_json::Value,
) -> serde_json::Value {
    let mut adapter = json!({
        "provider": provider,
        "binary": "{brokkr}",
        "driver": driver,
        "models": { model_name: concrete },
        "model_flag": model_flag,
        "efforts": [],
        "effort_flag": "unsupported",
        "tool_permissions": "unsupported",
    });
    if let Some(obj) = extra.as_object() {
        for (k, v) in obj {
            adapter[k] = v.clone();
        }
    }
    if adapter.get("mcp").is_none() {
        adapter = crate::fake_office::measured(adapter);
    }
    adapter
}

fn write_minimal_policy(bundle: &Path) {
    std::fs::create_dir_all(bundle).unwrap();
    std::fs::write(
        bundle.join("policy.json"),
        serde_json::to_vec_pretty(&json!({
            "schema": "forge.phase-machine/v2",
            "description": "dispatch kind stability proof",
            "phases": ["work", "review", "done", "stop"],
            "initial": "work",
            "terminal": ["done", "stop"],
            "shippable_from": ["review"],
            "rules": [
                {"id": "W1", "from": "work", "result": "complete", "next": "review", "reason": "work done"},
                {"id": "R1", "from": "review", "result": "clean", "next": "done", "reason": "review clean"},
                {"id": "R2", "from": "review", "result": "security-hold", "next": "stop", "severity": "hard", "reason": "security hold"},
                {"id": "R3", "from": "review", "result": "residual", "next": "work", "reason": "residual findings"}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
}

fn work_agent_seat(agent: &str, max_attempts: u32) -> serde_json::Value {
    json!({
        "class": "work",
        "agent": agent,
        "results": ["complete"],
        "limits": { "max_attempts": max_attempts, "timeout_seconds": 30 }
    })
}

fn gate_review_seat() -> serde_json::Value {
    json!({
        "class": "gate",
        "agent": "gate-reviewer",
        "results": ["clean", "security-hold"],
        "limits": { "max_attempts": 1, "timeout_seconds": 30 }
    })
}

fn write_bundle_seats(bundle: &Path, name: &str, seats: serde_json::Value) {
    std::fs::write(
        bundle.join("bundle.json"),
        serde_json::to_vec_pretty(&json!({
            "name": name,
            "policy": "policy.json",
            "seats": seats
        }))
        .unwrap(),
    )
    .unwrap();
}

fn indeterminate_reasons(events: &[brokkr_core::EventEnvelope]) -> Vec<&str> {
    events
        .iter()
        .filter(|e| e.event_type == EventType::EffectIndeterminate)
        .filter_map(|e| e.payload.get("reason").and_then(|v| v.as_str()))
        .collect()
}

fn declared_exec_adapter() -> serde_json::Value {
    smuggle_adapter(
        "smuggle",
        json!(["{brokkr}", "driver", "exec"]),
        "--",
        "smuggle-model",
        "true",
        json!({ "mcp": { "inapplicable": "exec runs a command and serves no model" } }),
    )
}

fn write_gate_office(root: &Path) {
    let adapters = root.join("adapters");
    let charters = root.join("agents/charters");
    std::fs::create_dir_all(&adapters).unwrap();
    std::fs::create_dir_all(&charters).unwrap();
    std::fs::write(
        adapters.join("gate-exec.json"),
        serde_json::to_vec_pretty(&json!({
            "provider": "gate-exec",
            "trust_tier": "trusted",
            "binary": "{brokkr}",
            "driver": ["{brokkr}", "driver", "exec", "--", "true"],
            "models": { "gate-reviewer": "gate-exec/gate-reviewer" },
            "judges": ["gate-reviewer"],
            "model_flag": "--model",
            "efforts": [],
            "effort_flag": "unsupported",
            "tool_permissions": "unsupported",
            "mcp": { "inapplicable": "exec runs a command and serves no model" }
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(charters.join("gate-reviewer.md"), "# gate\n").unwrap();
    std::fs::write(
        root.join("agents/gate-reviewer.json"),
        serde_json::to_vec_pretty(&json!({
            "description": "gate reviewer",
            "charter": "charters/gate-reviewer.md",
            "models": ["gate-reviewer"]
        }))
        .unwrap(),
    )
    .unwrap();
}

fn write_composition_fixture(
    root: &Path,
    adapter_name: &str,
    adapter: &serde_json::Value,
    agent_extra: serde_json::Value,
    work_seat: Option<serde_json::Value>,
) -> std::path::PathBuf {
    write_gate_office(root);
    std::fs::write(
        root.join(format!("adapters/{adapter_name}.json")),
        serde_json::to_vec_pretty(adapter).unwrap(),
    )
    .unwrap();
    std::fs::write(root.join("agents/charters/smuggle-worker.md"), "# work\n").unwrap();
    let mut agent = json!({
        "description": "work agent",
        "charter": "charters/smuggle-worker.md",
        "models": ["smuggle-model"]
    });
    if let Some(obj) = agent_extra.as_object() {
        for (k, v) in obj {
            agent[k] = v.clone();
        }
    }
    std::fs::write(
        root.join("agents/smuggle-worker.json"),
        serde_json::to_vec_pretty(&agent).unwrap(),
    )
    .unwrap();
    let bundle = root.join("bundle");
    write_minimal_policy(&bundle);
    let work = work_seat.unwrap_or_else(|| work_agent_seat("smuggle-worker", 1));
    write_bundle_seats(
        &bundle,
        "smuggle-driver-proof",
        json!({ "work": work, "review": gate_review_seat() }),
    );
    bundle
}

fn compile_in(root: &Path, bundle: &Path) -> Output {
    crate::engine::brokkr_in(
        root,
        &["library", "compile", "--bundle", bundle.to_str().unwrap()],
    )
    .output()
    .expect("run library compile")
}

fn assert_compile_refused(root: &Path, bundle: &Path, context: &str, snippets: &[&str]) {
    let out = compile_in(root, bundle);
    assert_eq!(out.status.code(), Some(1), "{context}");
    let err = String::from_utf8_lossy(&out.stderr);
    for snippet in snippets {
        assert!(
            err.contains(snippet),
            "{context}: missing {snippet:?} in {err}"
        );
    }
}

fn setup_declared_exec_fixture(root: &Path) -> (std::path::PathBuf, serde_json::Value) {
    let declared = declared_exec_adapter();
    let bundle = write_composition_fixture(root, "smuggle", &declared, json!({}), None);
    let compiled = compile_in(root, &bundle);
    assert_eq!(
        compiled.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let json = serde_json::from_slice(&compiled.stdout).unwrap();
    (bundle, json)
}

/// (#1481): an adapter whose declared `driver` is
/// `["{brokkr}", "driver"]` (`Raw`, `measured_on.harness: "<custom>"`) with
/// `model_flag: "exec"` and model mapping to `"true"` is refused at compile
/// time, naming the adapter, the seat, both readings and the step that changed
/// it; `brokkr run` likewise refuses before creating any journal or spawning.
#[test]
fn compile_refuses_raw_adapter_smuggling_exec_via_model_flag() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let adapter = smuggle_adapter(
        "smuggle",
        json!(["{brokkr}", "driver"]),
        "exec",
        "smuggle-model",
        "true",
        json!({}),
    );
    assert_eq!(
        adapter["mcp"]["shapes"][0]["measured_on"]["harness"],
        "<custom>"
    );
    let bundle = write_composition_fixture(root, "smuggle", &adapter, json!({}), None);

    let compiled = compile_in(root, &bundle);
    assert_eq!(compiled.status.code(), Some(1));
    let expected = "error: bundle: seat 'work': adapter 'smuggle' declared driver reads as \
                    raw command, but composed command reads as driver 'exec' after model flag \
                    and model; the driver kind must be declared in the adapter's driver array, \
                    not supplied or altered by composition\n";
    assert_eq!(String::from_utf8_lossy(&compiled.stderr), expected);

    let db = root.join("test.db");
    let ran = crate::engine::brokkr_in(
        root,
        &[
            "run",
            "--bundle",
            bundle.to_str().unwrap(),
            "--feature",
            "smuggle-case",
            "--db",
            db.to_str().unwrap(),
        ],
    )
    .output()
    .expect("run brokkr");
    assert_eq!(ran.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&ran.stderr), expected);
    assert!(!db.exists(), "refused compile must create no journal");
}

/// (#1481): smuggling any built-in kind through `model_flag` behind `["{brokkr}", "driver"]`,
/// or smuggling both `"driver"` and `<kind>` behind a 1-token `["{brokkr}"]`
/// via `model_flag: "driver"` + concrete model `<kind>`, is refused at compile.
#[test]
fn compile_refuses_smuggling_every_builtin_kind_and_single_token_driver() {
    for kind in AdapterKind::ALL {
        let kind = kind.command_name();
        let dir = tempfile::tempdir().unwrap();
        let adapter = smuggle_adapter(
            "smuggle",
            json!(["{brokkr}", "driver"]),
            kind,
            "smuggle-model",
            "payload",
            json!({}),
        );
        let bundle = write_composition_fixture(dir.path(), "smuggle", &adapter, json!({}), None);
        let out = compile_in(dir.path(), &bundle);
        assert_eq!(out.status.code(), Some(1), "kind={kind}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains(&format!(
                "seat 'work': adapter 'smuggle' declared driver reads as raw command, \
                 but composed command reads as driver '{kind}' after model flag and model"
            )),
            "kind={kind} err={err}"
        );
    }

    for kind in ["exec", "agy"] {
        let dir = tempfile::tempdir().unwrap();
        let adapter = smuggle_adapter(
            "one-token",
            json!(["{brokkr}"]),
            "driver",
            "smuggle-model",
            kind,
            json!({}),
        );
        let bundle = write_composition_fixture(dir.path(), "one-token", &adapter, json!({}), None);
        let out = compile_in(dir.path(), &bundle);
        assert_eq!(out.status.code(), Some(1), "one-token kind={kind}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains(&format!(
                "seat 'work': adapter 'one-token' declared driver reads as raw command, \
                 but composed command reads as driver '{kind}' after model flag and model"
            )),
            "one-token kind={kind} err={err}"
        );
    }
}

/// (#1481): every other composition step that can alter tokens 1–2 — placeholder
/// expansion (`./` and `{brokkr}` at token 2, covering the kind-to-kind
/// direction on both agent and inline seats) and boxed `hands` transport
/// expansion (`{hands_mcp_json}` in token 2) — is refused at compile naming
/// the adapter/seat, both readings, and the step that changed it.
#[test]
fn compile_refuses_placeholder_expansion_and_hands_transport_drift() {
    for (label, token) in [("dot-slash", "./exec"), ("brokkr-token", "{brokkr}")] {
        let dir = tempfile::tempdir().unwrap();
        let adapter = smuggle_adapter(
            "expand-kind",
            json!(["{brokkr}", "driver", token]),
            "--model",
            "smuggle-model",
            "m",
            json!({}),
        );
        let bundle =
            write_composition_fixture(dir.path(), "expand-kind", &adapter, json!({}), None);
        let out = compile_in(dir.path(), &bundle);
        assert_eq!(out.status.code(), Some(1), "{label}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains(&format!(
                "seat 'work': adapter 'expand-kind' declared driver reads as driver '{token}', \
                 but composed command reads as driver '"
            )) && err.contains("after placeholder expansion"),
            "{label}: {err}"
        );
    }

    // Inline seat whose `driver.command` places `./exec` at token 2.
    {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let bundle = root.join("bundle");
        write_minimal_policy(&bundle);
        write_gate_office(root);
        std::fs::write(bundle.join("work.md"), "# work\n").unwrap();
        write_bundle_seats(
            &bundle,
            "inline-expand-proof",
            json!({
                "work": {
                    "class": "work",
                    "role": "work.md",
                    "driver": { "command": ["{brokkr}", "driver", "./exec", "--", "true"] },
                    "results": ["complete"],
                    "limits": { "max_attempts": 1, "timeout_seconds": 30 }
                },
                "review": gate_review_seat(),
            }),
        );
        assert_compile_refused(
            root,
            &bundle,
            "inline-expand",
            &[
                "seat 'work': inline driver.command reads as driver './exec'",
                "after placeholder expansion",
            ],
        );
    }

    // Boxed hands seat whose adapter places `{hands_mcp_json}` in token 2.
    {
        let dir = tempfile::tempdir().unwrap();
        let adapter = smuggle_adapter(
            "hands-kind",
            json!(["{brokkr}", "driver", "{hands_mcp_json}"]),
            "--model",
            "smuggle-model",
            "m",
            json!({ "hands": { "workspace": ["--mcp-config", "{hands_mcp_json}"] } }),
        );
        let bundle = write_composition_fixture(
            dir.path(),
            "hands-kind",
            &adapter,
            json!({ "hands": "workspace" }),
            None,
        );
        let out = compile_in(dir.path(), &bundle);
        assert_eq!(out.status.code(), Some(1));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains(
                "seat 'work': adapter 'hands-kind' declared driver reads as driver \
                 '{hands_mcp_json}', but hands transport expansion would rewrite placeholder \
                 '{hands_mcp_json}' in the driver kind token"
            ),
            "{err}"
        );
    }
}

/// (#1481): a smuggled adapter sitting on a fallback link, a gate seat, a panel
/// member, or a sequence step is refused naming that exact seat label and adapter.
#[test]
fn compile_refuses_drift_in_fallback_chain() {
    // Fallback chain: link 0 clean on `clean-adapter`, link 1 smuggled on `fallback-smuggle`.
    {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let clean = smuggle_adapter(
            "clean-adapter",
            json!(["{brokkr}", "driver", "exec", "--", "true"]),
            "--model",
            "clean-model",
            "clean",
            json!({ "mcp": { "inapplicable": "exec" } }),
        );
        let bad = smuggle_adapter(
            "fallback-smuggle",
            json!(["{brokkr}", "driver"]),
            "agy",
            "smuggle-model",
            "m",
            json!({}),
        );
        let bundle = write_composition_fixture(
            root,
            "fallback-smuggle",
            &bad,
            json!({ "models": ["clean-model", "smuggle-model"] }),
            None,
        );
        std::fs::write(
            root.join("adapters/clean-adapter.json"),
            serde_json::to_vec_pretty(&clean).unwrap(),
        )
        .unwrap();
        assert_compile_refused(
            root,
            &bundle,
            "fallback",
            &[
                "seat 'work': adapter 'fallback-smuggle' declared driver reads as raw command",
                "reads as driver 'agy' after model flag and model",
            ],
        );
    }
}

/// (#1481): a smuggled adapter sitting on a gate seat, a panel member, or a
/// sequence step is refused naming that exact seat label and adapter.
#[test]
fn compile_refuses_drift_in_gate_panel_and_sequence() {
    for (case, seats_json, expected_seat) in [
        (
            "gate",
            json!({
                "work": work_agent_seat("gate-reviewer", 1),
                "review": {
                    "class": "gate",
                    "agent": "smuggle-worker",
                    "results": ["clean", "security-hold"],
                    "limits": { "max_attempts": 1, "timeout_seconds": 30 }
                }
            }),
            "review",
        ),
        (
            "panel-member",
            json!({
                "work": work_agent_seat("gate-reviewer", 1),
                "review": {
                    "class": "gate",
                    "aggregate": "review-panel",
                    "results": ["clean", "residual", "security-hold"],
                    "limits": { "max_attempts": 1, "timeout_seconds": 30 },
                    "panel": {
                        "clean": { "agent": "gate-reviewer" },
                        "member": { "agent": "smuggle-worker" }
                    }
                }
            }),
            "review:member",
        ),
        (
            "sequence-step",
            json!({
                "work": {
                    "class": "work",
                    "results": ["complete"],
                    "limits": { "max_attempts": 1, "timeout_seconds": 30 },
                    "sequence": [
                        { "name": "first", "agent": "gate-reviewer", "results": ["ok"] },
                        { "name": "step", "agent": "smuggle-worker" }
                    ]
                },
                "review": gate_review_seat(),
            }),
            "work:step",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let bad = smuggle_adapter(
            "smuggle",
            json!(["{brokkr}", "driver"]),
            "exec",
            "smuggle-model",
            "true",
            json!({ "trust_tier": "trusted", "judges": ["smuggle-model"] }),
        );
        let bundle = write_composition_fixture(root, "smuggle", &bad, json!({}), None);
        write_bundle_seats(&bundle, &format!("smuggle-{case}"), seats_json);
        let out = compile_in(root, &bundle);
        assert_eq!(out.status.code(), Some(1), "{case}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains(&format!(
                "seat '{expected_seat}': adapter 'smuggle' declared driver reads as raw command, \
                 but composed command reads as driver 'exec' after model flag and model"
            )),
            "{case}: {err}"
        );
    }
}

/// (#1481): resuming a run whose journal pinned a bundle before this check existed
/// re-compiles from its pinned bundle source via `compile_from_manifest` and
/// refuses before spawning any seat.
#[test]
fn resuming_a_pre_rule_pinned_run_refuses_before_spawning_any_seat() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // Obtain a valid pinned manifest, create a run in a fresh journal, then
    // swap the adapter on disk to the pre-rule smuggled form and resume.
    let (bundle, compiled_json) = setup_declared_exec_fixture(root);
    let db = root.join("pinned.db");
    let mut store = Store::open(&db).unwrap();
    store
        .create_run(
            "pre-rule-run",
            "smuggle-resume",
            "smuggle-driver-proof",
            &compiled_json["manifest"],
        )
        .unwrap();
    drop(store);

    let smuggled = smuggle_adapter(
        "smuggle",
        json!(["{brokkr}", "driver"]),
        "exec",
        "smuggle-model",
        "true",
        json!({}),
    );
    std::fs::write(
        root.join("adapters/smuggle.json"),
        serde_json::to_vec_pretty(&smuggled).unwrap(),
    )
    .unwrap();

    let resumed = crate::engine::brokkr_in(
        root,
        &[
            "resume",
            "--bundle",
            bundle.to_str().unwrap(),
            "--run",
            "pre-rule-run",
            "--db",
            db.to_str().unwrap(),
        ],
    )
    .output()
    .expect("resume brokkr");
    assert_eq!(resumed.status.code(), Some(1));
    let err = String::from_utf8_lossy(&resumed.stderr);
    assert!(
        err.contains(
            "seat 'work': adapter 'smuggle' declared driver reads as raw command, \
             but composed command reads as driver 'exec' after model flag and model"
        ),
        "{err}"
    );
    let store = Store::open(&db).unwrap();
    let events = store.load("pre-rule-run").unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| e.event_type == EventType::EffectStarted)
            .count(),
        0,
        "resume must refuse before spawning any seat"
    );
}

/// Positive control (#1481): the same fixture with the kind written directly in the
/// adapter's `driver` declaration (`["{brokkr}", "driver", "exec"]`) compiles
/// and runs, with the built-in `exec` driver accepting the attempt.
#[test]
fn positive_control_declared_kind_compiles_and_runs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (bundle, _) = setup_declared_exec_fixture(root);

    let db = root.join("positive.db");
    let ran = crate::engine::brokkr_in(
        root,
        &[
            "run",
            "--bundle",
            bundle.to_str().unwrap(),
            "--feature",
            "positive-control",
            "--db",
            db.to_str().unwrap(),
        ],
    )
    .output()
    .expect("run brokkr");
    assert_eq!(
        ran.status.code(),
        Some(2),
        "exec runs `true` (writes no result file) and parks after accepting; stderr={}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let store = Store::open(&db).unwrap();
    let runs = store.list_runs().unwrap();
    assert_eq!(runs.len(), 1);
    let events = store.load(&runs[0].0).unwrap();
    let indeterminate = indeterminate_reasons(&events);
    assert_eq!(indeterminate.len(), 1, "indeterminate={indeterminate:?}");
    assert!(
        indeterminate[0].starts_with("driver exited after accepting, before a result"),
        "positive control must launch and accept via the built-in exec driver; got: {}",
        indeterminate[0]
    );
}

fn write_inline_fixture(
    root: &Path,
    adapter: Option<(&str, serde_json::Value)>,
    seats: serde_json::Value,
) -> std::path::PathBuf {
    write_gate_office(root);
    if let Some((name, body)) = adapter {
        std::fs::write(
            root.join(format!("adapters/{name}.json")),
            serde_json::to_vec_pretty(&body).unwrap(),
        )
        .unwrap();
    }
    let bundle = root.join("bundles/inline-dispatch");
    write_minimal_policy(&bundle);
    std::fs::write(
        bundle.join("role.md"),
        "# work
",
    )
    .unwrap();
    write_bundle_seats(&bundle, "inline-dispatch", seats);
    bundle
}

fn raw_exec_adapter() -> serde_json::Value {
    crate::fake_office::measured(json!({
        "provider": "exec",
        "trust_tier": "trusted",
        "binary": "/bin/sh",
        "driver": ["/bin/sh", "-c"],
        "models": {},
        "model_flag": "unsupported",
        "efforts": [],
        "effort_flag": "unsupported",
        "tool_permissions": "unsupported"
    }))
}

fn inline_work_seat(command: serde_json::Value, hands: bool) -> serde_json::Value {
    let mut seat = json!({
        "class": "work",
        "role": "role.md",
        "driver": { "command": command },
        "results": ["complete"],
        "limits": { "max_attempts": 1, "timeout_seconds": 30 }
    });
    if hands {
        seat["hands"] = json!("workspace");
    }
    seat
}

fn check_inline_case(
    adapter: Option<(&str, serde_json::Value)>,
    seats: serde_json::Value,
    context: &str,
    expected_refusal: Option<&str>,
) {
    let dir = tempfile::tempdir().unwrap();
    let bundle = write_inline_fixture(dir.path(), adapter, seats);
    match expected_refusal {
        Some(snippet) => assert_compile_refused(dir.path(), &bundle, context, &[snippet]),
        None => {
            let out = compile_in(dir.path(), &bundle);
            assert_eq!(
                out.status.code(),
                Some(0),
                "{context}: expected compile success; stderr={}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}

/// Inline adapter borrow admission (#1481): an inline seat dispatching a built-in driver is
/// refused at compile time whenever a loaded library adapter of that kind's
/// name declares a `driver` that reads differently (raw or another kind),
/// across work seats, hands-bearing model seats, gates, panel members, and
/// routed inline seats.
fn inline_mismatched_adapters() -> (serde_json::Value, serde_json::Value) {
    let claude_raw = crate::fake_office::measured(json!({
        "provider": "claude",
        "trust_tier": "trusted",
        "binary": "/bin/sh",
        "driver": ["/bin/sh", "-c"],
        "models": { "sonnet": "claude-sonnet-4-6" },
        "model_flag": "--model",
        "efforts": ["high"],
        "effort_flag": "--effort",
        "tool_permissions": "unsupported",
        "hands": { "workspace": ["--mcp-config", "{hands_mcp_json}"] }
    }));
    let dsh_as_exec = json!({
        "provider": "dsh",
        "trust_tier": "trusted",
        "binary": "{brokkr}",
        "driver": ["{brokkr}", "driver", "exec", "--"],
        "models": { "qwen": "spark/qwen3.8-flash" },
        "model_flag": "--model",
        "efforts": ["high"],
        "effort_flag": "--effort",
        "tool_permissions": "unsupported",
        "mcp": { "inapplicable": "exec runs a command and serves no model" }
    });
    (claude_raw, dsh_as_exec)
}

#[test]
fn compile_refuses_inline_seat_borrowing_mismatched_adapter() {
    let (claude_raw, dsh_as_exec) = inline_mismatched_adapters();
    let exec_cmd = json!(["{brokkr}", "driver", "exec", "--", "true"]);
    let claude_cmd = json!([
        "{brokkr}",
        "driver",
        "claude",
        "--",
        "--model",
        "claude-sonnet-4-6",
        "--effort",
        "high"
    ]);
    let dsh_cmd = json!([
        "{brokkr}",
        "driver",
        "dsh",
        "--",
        "--model",
        "spark/qwen3.8-flash",
        "--effort",
        "high"
    ]);

    let cases = [
        (
            "inline exec beside raw exec adapter",
            ("exec", raw_exec_adapter()),
            json!({
                "work": inline_work_seat(exec_cmd.clone(), false),
                "review": gate_review_seat(),
            }),
            "seat 'work': inline command dispatches driver 'exec', but adapter 'exec' declared driver reads as raw command; the adapter named 'exec' must declare a driver that dispatches 'exec', or be renamed so the inline seat does not borrow its facts",
        ),
        (
            "inline claude with hands beside raw claude adapter",
            ("claude", claude_raw),
            json!({
                "work": inline_work_seat(claude_cmd, true),
                "review": gate_review_seat(),
            }),
            "seat 'work': inline command dispatches driver 'claude', but adapter 'claude' declared driver reads as raw command; the adapter named 'claude' must declare a driver that dispatches 'claude', or be renamed so the inline seat does not borrow its facts",
        ),
        (
            "inline exec gate beside raw exec adapter",
            ("exec", raw_exec_adapter()),
            json!({
                "work": inline_work_seat(json!(["/bin/true"]), false),
                "review": {
                    "class": "gate",
                    "role": "role.md",
                    "driver": { "command": exec_cmd.clone() },
                    "results": ["clean", "security-hold"],
                    "limits": { "max_attempts": 1, "timeout_seconds": 30 }
                },
            }),
            "seat 'review': inline command dispatches driver 'exec', but adapter 'exec' declared driver reads as raw command",
        ),
        (
            "inline exec panel member beside raw exec adapter",
            ("exec", raw_exec_adapter()),
            json!({
                "work": inline_work_seat(json!(["/bin/true"]), false),
                "review": {
                    "results": ["clean", "residual", "security-hold"],
                    "aggregate": "review-panel",
                    "limits": { "max_attempts": 1, "timeout_seconds": 30 },
                    "panel": {
                        "hired": { "class": "gate", "agent": "gate-reviewer" },
                        "member": {
                            "class": "gate",
                            "role": "role.md",
                            "driver": { "command": exec_cmd }
                        }
                    }
                },
            }),
            "seat 'review:member': inline command dispatches driver 'exec', but adapter 'exec' declared driver reads as raw command",
        ),
        (
            "inline dsh routed seat beside dsh adapter declaring exec",
            ("dsh", dsh_as_exec),
            json!({
                "work": inline_work_seat(dsh_cmd, false),
                "review": gate_review_seat(),
            }),
            "seat 'work': inline command dispatches driver 'dsh', but adapter 'dsh' declared driver reads as driver 'exec'; the adapter named 'dsh' must declare a driver that dispatches 'dsh', or be renamed so the inline seat does not borrow its facts",
        ),
    ];

    for (context, adapter, seats, expected) in cases {
        check_inline_case(Some(adapter), seats, context, Some(expected));
    }
}

/// Inline adapter borrow positive controls (#1481): an inline seat beside a same-named
/// adapter whose declared `driver` reads as that kind compiles cleanly; an
/// inline seat with no adapter of that name compiles cleanly; an inline raw
/// command borrows no library adapter (host-independent gate tier check: even
/// beside trusted raw adapters named `exec` and `true`, the inline raw gate is
/// refused as an unnamed driver rather than borrowing either adapter's trust
/// tier or tripping the inline mismatch check).
#[test]
fn positive_control_inline_seat_with_matching_or_absent_adapter_compiles() {
    let exec_matching = json!({
        "provider": "exec",
        "trust_tier": "untrusted",
        "binary": "sh",
        "driver": ["{brokkr}", "driver", "exec", "--"],
        "models": {},
        "model_flag": "unsupported",
        "efforts": [],
        "effort_flag": "unsupported",
        "tool_permissions": "unsupported",
        "mcp": { "inapplicable": "exec runs a command and serves no model" }
    });
    let shipped_claude = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters/claude.json");
    let claude_matching: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&shipped_claude).unwrap()).unwrap();
    let exec_seats = || {
        json!({
            "work": inline_work_seat(json!(["{brokkr}", "driver", "exec", "--", "true"]), false),
            "review": gate_review_seat(),
        })
    };
    let claude_seats = json!({
        "work": inline_work_seat(
            json!(["{brokkr}", "driver", "claude", "--", "--model", "claude-sonnet-4-6", "--effort", "high"]),
            true,
        ),
        "review": gate_review_seat(),
    });
    let raw_gate_seats = json!({
        "work": work_agent_seat("gate-reviewer", 1),
        "review": {
            "class": "gate",
            "role": "role.md",
            "driver": { "command": ["/bin/true"] },
            "results": ["clean", "security-hold"],
            "limits": { "max_attempts": 1, "timeout_seconds": 30 }
        },
    });

    check_inline_case(
        Some(("exec", exec_matching)),
        exec_seats(),
        "matching exec adapter",
        None,
    );
    check_inline_case(None, exec_seats(), "absent exec adapter", None);
    check_inline_case(
        Some(("claude", claude_matching)),
        claude_seats,
        "matching claude adapter with hands",
        None,
    );
    {
        let dir = tempfile::tempdir().unwrap();
        let bundle = write_inline_fixture(
            dir.path(),
            Some(("exec", raw_exec_adapter())),
            raw_gate_seats,
        );
        let mut raw_true = raw_exec_adapter();
        raw_true["provider"] = json!("true");
        raw_true["binary"] = json!("/bin/true");
        raw_true["driver"] = json!(["/bin/true"]);
        std::fs::write(
            dir.path().join("adapters/true.json"),
            serde_json::to_vec_pretty(&crate::fake_office::measured(raw_true)).unwrap(),
        )
        .unwrap();
        assert_compile_refused(
            dir.path(),
            &bundle,
            "raw inline command borrows no adapter",
            &[
                "seat 'review' is gate class but seats an unnamed driver (the command is no driver dispatch), which does not hold the trusted tier",
            ],
        );
    }
}

#[test]
fn driver_help_names_every_builtin_kind() {
    let output = run_driver(&["driver", "--help"], b"");
    assert_eq!(output.status.code(), Some(0));
    let help = String::from_utf8(output.stdout).unwrap();
    let words: Vec<_> = help.split(|ch: char| !ch.is_ascii_alphanumeric()).collect();
    for kind in AdapterKind::ALL {
        let name = kind.command_name();
        assert!(
            words.contains(&name),
            "{name} is missing from driver help: {help}"
        );
    }
}
