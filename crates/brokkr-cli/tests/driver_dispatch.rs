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
use brokkr_store::Store;
use serde_json::json;

const REFUSAL_SUFFIX: &str =
    "; the engine reads a built-in driver only as <engine> driver <kind> [--] ...";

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

fn start_message(dir: &Path, label: &str) -> Vec<u8> {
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
    assert_eq!(
        String::from_utf8_lossy(&unknown.stderr),
        "error: unknown driver 'nope'; known: claude, lanetally, codex, dsh, qoder, agy, exec\n"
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
    std::fs::create_dir_all(&bundle).unwrap();
    std::fs::write(
        bundle.join("policy.json"),
        serde_json::to_vec_pretty(&json!({
            "schema": "forge.phase-machine/v2",
            "description": "escaped driver proof",
            "phases": ["work", "review", "done", "stop"],
            "initial": "work",
            "terminal": ["done", "stop"],
            "shippable_from": ["review"],
            "rules": [
                {"id": "W1", "from": "work", "result": "complete", "next": "review", "reason": "work done"},
                {"id": "R1", "from": "review", "result": "clean", "next": "done", "reason": "review clean"},
                {"id": "R2", "from": "review", "result": "security-hold", "next": "stop", "severity": "hard", "reason": "security hold"}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(
        bundle.join("bundle.json"),
        serde_json::to_vec_pretty(&json!({
            "name": "escaped-driver-proof",
            "policy": "policy.json",
            "seats": {
                "work": {
                    "class": "work",
                    "agent": "escaped-worker",
                    "results": ["complete"],
                    "limits": { "max_attempts": 2, "timeout_seconds": 30 }
                },
                "review": {
                    "class": "gate",
                    "agent": "gate-reviewer",
                    "results": ["clean", "security-hold"],
                    "limits": { "max_attempts": 1, "timeout_seconds": 30 }
                }
            }
        }))
        .unwrap(),
    )
    .unwrap();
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

    let indeterminate: Vec<&str> = events
        .iter()
        .filter(|e| e.event_type == EventType::EffectIndeterminate)
        .filter_map(|e| e.payload.get("reason").and_then(|v| v.as_str()))
        .collect();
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
