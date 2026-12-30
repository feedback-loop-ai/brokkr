use super::*;
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;

const DATA: &str = r#"[
    {"package":"a","target":"lib","test":"m::one","issue":41,"context":"load","reruns":2},
    {"package":"b","target":"it","test":"m::two","issue":42,"context":"runner","reruns":1}
]"#;

fn suite(test: &str, passed: bool) -> String {
    let line = if passed { "ok" } else { "FAILED" };
    let block = if passed {
        String::new()
    } else {
        format!("\nfailures:\n    {test}\n")
    };
    format!("running 1 test\ntest {test} ... {line}\n{block}\ntest result: {line}. {} passed; {} failed; 0 ignored; 0 measured; 1 filtered out; finished in 0.01s\n",
        usize::from(passed), usize::from(!passed))
}

fn failure(test: &str, target: &str) -> String {
    let body = suite(test, false);
    format!("     Running unittests src/lib.rs (target/debug/deps/a-0123abcd)\n{body}\n{TARGET}`{target}`\nerror: 1 target failed:\n    `{target}`\n")
}

fn output(code: i32, stdout: String, stderr: String) -> Output {
    Output {
        status: ExitStatus::from_raw(code << 8),
        stdout: stdout.into_bytes(),
        stderr: stderr.into_bytes(),
    }
}

fn failed() -> Output {
    output(101, suite("m::one", false), String::new())
}

fn built() -> Output {
    let messages = r#"{"reason":"compiler-artifact","manifest_path":"/crates/a/Cargo.toml","target":{"name":"a","kind":["lib"]},"profile":{"test":true},"executable":"/deps/a"}
{"reason":"compiler-artifact","manifest_path":"/crates/b/Cargo.toml","target":{"name":"it","kind":["test"]},"profile":{"test":true},"executable":"/deps/it"}
{"reason":"build-finished","success":true}"#;
    output(0, messages.into(), String::new())
}

fn no_run(_: &mut Command) -> std::io::Result<Output> {
    panic!("a refused batch started a retry")
}

#[test]
fn listed_failures_run_one_at_a_time_and_record_the_issues() {
    let logs = [
        failure("m::one", "-p a --lib"),
        failure("m::two", "-p b --test it"),
    ];
    let mut calls = Vec::new();
    let notes = judge(DATA, &logs, true, |cmd| {
        if let Some(dir) = cmd.get_current_dir() {
            let env: BTreeMap<_, _> = cmd.get_envs().collect();
            let value = |key: &str| env[std::ffi::OsStr::new(key)];
            assert_eq!(value("CARGO_PKG_NAME"), dir.file_name());
            assert_eq!(value("CARGO_MANIFEST_DIR"), Some(dir.as_os_str()));
            assert_eq!(
                value("CARGO_MANIFEST_PATH"),
                Some(dir.join("Cargo.toml").as_os_str())
            );
            let crate_name = if dir.ends_with("a") { "a" } else { "it" };
            assert_eq!(
                value("CARGO_CRATE_NAME"),
                Some(std::ffi::OsStr::new(crate_name))
            );
            assert_eq!(value("CARGO_BIN_NAME"), None);
            assert_eq!(value("CARGO_PKG_DESCRIPTION"), None);
        }
        let cwd = cmd
            .get_current_dir()
            .map(|dir| dir.to_str().unwrap())
            .unwrap_or("");
        let args = cmd
            .get_args()
            .map(|arg| arg.to_str().unwrap())
            .collect::<Vec<_>>();
        calls.push((
            cwd.to_owned(),
            cmd.get_program().to_str().unwrap().to_owned(),
            args.join(" "),
        ));
        Ok(match calls.len() {
            1 => built(),
            2 => failed(),
            3 => output(0, suite("m::one", true), String::new()),
            _ => output(0, suite("m::two", true), String::new()),
        })
    })
    .unwrap();
    let isolated = |directory: &str, binary: &str, test: &str| {
        (
            directory.into(),
            binary.into(),
            format!("{test} --exact --test-threads=1"),
        )
    };
    assert_eq!(
        calls,
        [
            (
                "".into(),
                "cargo".into(),
                "test --workspace --locked --no-run --message-format=json --all-features".into()
            ),
            isolated("/crates/a", "/deps/a", "m::one"),
            isolated("/crates/a", "/deps/a", "m::one"),
            isolated("/crates/b", "/deps/it", "m::two"),
        ]
    );
    assert_eq!(
        notes,
        [
            "flake #41 m::one passed alone on rerun 2/2 (load)",
            "flake #42 m::two passed alone on rerun 1/1 (runner)",
        ]
    );
}

#[test]
fn a_mixed_batch_refuses_before_any_retry() {
    for (name, target) in [("m::one_more", "-p a --lib"), ("m::one", "-p b --lib")] {
        let logs = [failure("m::one", "-p a --lib"), failure(name, target)];
        assert!(matches!(judge(DATA, &logs, false, no_run),
            Err(Refusal::Unlisted(test, unit)) if test == name && unit == target));
    }
}

#[test]
fn broken_or_incomplete_accounts_cannot_clear_a_failure() {
    assert_eq!(
        suite_end(&["running 1 test", "test m::one ... FAILED"]),
        None
    );
    let log = failure("m::one", "-p a --lib");
    let second = failure("m::two", "-p b --test it");
    let joined = format!(
        "{}{}error: 2 targets failed:\n    `-p a --lib`\n    `-p b --test it`\n",
        log.split_once("error: 1 target").unwrap().0,
        second.split_once("error: 1 target").unwrap().0
    );
    assert_eq!(
        failures(&joined).unwrap(),
        [
            ("-p a --lib".into(), "m::one".into()),
            ("-p b --test it".into(), "m::two".into())
        ]
    );
    for broken in [
        format!("error: could not compile\n{log}"),
        log.replace("1 failed;", "2 failed;"),
        log.replace("    m::one", "    m::other"),
        log.replace("    m::one", "    m::one\n    m::other"),
        log.replace("test m::one ... FAILED", "test m::one ... ok"),
        log.replace("error: 1 target failed:", "error: could not compile"),
        log.replace("    `-p a --lib`", ""),
        log.replace("test result: FAILED.", "test result: ok."),
        log.replace("running 1 test", "missing"),
        log.replace(TARGET, "missing: "),
        log.replace("running 1 test", "running 1 test\n   Doc-tests other"),
        log.replace(
            "error: 1 target failed:",
            "trailing output\nerror: 1 target failed:",
        ),
        log.replace("failures:", "missing:"),
        log.replace(
            "test result: FAILED. 0 passed; 1 failed;",
            "test result: ok. 1 passed; 0 failed;",
        ),
        log.replace("0 ignored;", "unknown ignored;"),
        log.replace("0 measured", "1 measured"),
        log.replace("0.01s", "-0.01s"),
        log.replace("0.01s", "NaNs"),
        log.replace("0.01s", "infs"),
        log.replace("1 target failed:", "1 targets failed:"),
        log.replace(
            "test m::one ... FAILED",
            "test m::one ... FAILED\ntest m::one ... FAILED",
        )
        .replace("1 failed;", "2 failed;"),
    ] {
        assert!(matches!(
            judge(DATA, &[broken], false, no_run),
            Err(Refusal::Incomplete)
        ));
    }
}

#[test]
fn isolation_stops_at_the_row_limit_and_demands_one_named_pass() {
    let logs = [failure("m::one", "-p a --lib")];
    assert!(matches!(
        judge(DATA, &[logs[0].clone(), logs[0].clone()], false, no_run),
        Err(Refusal::Incomplete)
    ));
    for (code, text, stderr) in [
        (101, String::new(), ""),
        (101, suite("m::one", true), ""),
        (101, suite("m::other", false), ""),
        (0, suite("m::one", true), "error: lost child"),
        (1, suite("m::one", false), ""),
    ] {
        let verdict = judge(DATA, &logs, false, |cmd| {
            if cmd.get_program() == "cargo" {
                return Ok(built());
            }
            Ok(output(code, text.clone(), stderr.into()))
        });
        assert!(matches!(verdict, Err(Refusal::Incomplete)));
    }
    let mut count = 0;
    let verdict = judge(DATA, &logs, false, |cmd| {
        if cmd.get_program() == "cargo" {
            assert!(cmd.get_args().any(|arg| arg == "--workspace"));
            assert!(!cmd.get_args().any(|arg| arg == "--all-features"));
            return Ok(built());
        }
        count += 1;
        Ok(failed())
    });
    assert!(matches!(verdict, Err(Refusal::Failed(41, name)) if name == "m::one"));
    assert_eq!(count, 2);
    for text in [
        suite("m::other", true),
        format!("{}{}", suite("m::one", true), suite("m::one", true)),
        format!("error: child\n{}", suite("m::one", true)),
        suite("m::one", true).replace("1 passed", "0 passed"),
    ] {
        assert!(matches!(
            judge(DATA, &logs, false, |cmd| Ok(
                if cmd.get_program() == "cargo" {
                    built()
                } else {
                    output(0, text.clone(), String::new())
                }
            )),
            Err(Refusal::Incomplete)
        ));
    }
}

#[test]
fn the_list_rejects_duplicate_and_unbounded_rules() {
    for data in [
        DATA.replace(r#""a""#, r#""-a""#),
        DATA.replace(r#""lib""#, r#""bad target""#),
        DATA.replace("load", " "),
        DATA.replace("load", "load\\n"),
        DATA.replace("41", "0"),
        DATA.replace("2", "0"),
        DATA.replace("2", "6"),
        DATA.replace("m::two", "m::one")
            .replace("\"b\"", "\"a\"")
            .replace("\"it\"", "\"lib\""),
    ] {
        assert!(matches!(rows(&data), Err(Refusal::Row(name)) if name == "m::one"));
    }
    assert!(matches!(
        rows(&DATA.replace("context", "unknown")),
        Err(Refusal::Data(_))
    ));
    assert!(matches!(rows("[]"), Err(Refusal::Incomplete)));
    assert!(
        matches!(rows(&DATA.replace("m::one", "m::")), Err(Refusal::Row(name)) if name == "m::")
    );
}

#[test]
fn inherited_child_passes_leave_the_runtime_failure_for_isolation() {
    let target = "-p brokkr-runtime --lib";
    let outer = failure("m::one", target);
    let child = suite("child", true);
    let banner = "     Running tests/child.rs (target/debug/deps/child-0123abcd)";
    let with_child = |output: &str| outer.replace("test m::one", &format!("{output}\ntest m::one"));
    let log = with_child(&format!("{banner}\n{child}"));
    assert_eq!(failures(&log), Some(vec![(target.into(), "m::one".into())]));
    let data = DATA.replace(r#""a""#, r#""brokkr-runtime""#);
    let mut retries = 0;
    let notes = judge(&data, &[log], false, |cmd| {
        if cmd.get_program() == "cargo" {
            let json = String::from_utf8(built().stdout).unwrap();
            return Ok(output(
                0,
                json.replace("/crates/a/", "/crates/brokkr-runtime/"),
                String::new(),
            ));
        }
        retries += 1;
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            ["m::one", "--exact", "--test-threads=1"]
        );
        Ok(output(0, suite("m::one", true), String::new()))
    })
    .unwrap();
    assert_eq!(retries, 1);
    assert_eq!(notes, ["flake #41 m::one passed alone on rerun 1/2 (load)"]);

    let nested = with_child(&format!(
        "running 0 tests\n{banner}\n{child}{}",
        child
            .lines()
            .last()
            .unwrap()
            .replace("1 passed", "0 passed")
    ));
    assert_eq!(failures(&nested), failures(&outer));
    for invalid in [
        format!("{TARGET}child\n{child}"),
        format!("{banner}\nrunning child process\n{child}"),
        format!("{banner}\nrunning 1 test case\n{child}"),
        child.replace("ok. 1 passed; 0 failed", "FAILED. 0 passed; 1 failed"),
        "running 1 test".into(),
    ] {
        assert_eq!(failures(&with_child(&invalid)), None, "{invalid}");
    }
}

#[test]
fn captured_target_hint_refuses_the_whole_suite() {
    let hint = format!("{TARGET}`-p b --test it`");
    let log = failure("m::one", "-p a --lib").replace(
        "failures:\n",
        &format!("failures:\n---- m::one stdout ----\n{hint}\nfailures:\n"),
    );
    let lines: Vec<_> = log
        .lines()
        .skip(1)
        .filter(|line| !line.is_empty())
        .collect();
    let end = suite_end(&lines).unwrap();
    assert_eq!(lines[end - 1], hint);
    assert_eq!(failures(&log), None);
    assert!(matches!(
        judge(DATA, &[log], false, no_run),
        Err(Refusal::Incomplete)
    ));
}

fn judge_rerun_sequence(log: String, mut on_attempt: impl FnMut(usize) -> Output) -> Vec<String> {
    let mut attempts = 0;
    judge(DATA, &[log], false, |cmd| {
        if cmd.get_program() == "cargo" {
            return Ok(built());
        }
        attempts += 1;
        Ok(on_attempt(attempts))
    })
    .unwrap()
}

#[test]
fn should_panic_results_keep_the_exact_test_name_on_each_attempt() {
    let marked = |body: String| body.replace("test m::one ...", "test m::one - should panic ...");
    let log = marked(failure("m::one", "-p a --lib"));
    let notes = judge_rerun_sequence(log, |attempt| {
        let passed = attempt == 2;
        output(
            if passed { 0 } else { 101 },
            marked(suite("m::one", passed)),
            String::new(),
        )
    });
    assert_eq!(notes, ["flake #41 m::one passed alone on rerun 2/2 (load)"]);
}

#[test]
fn captured_child_results_do_not_count_as_parent_failures() {
    let child = format!(
        "     Running tests/child.rs (target/debug/deps/child-0123abcd)\n{}\n   Doc-tests child\n{}",
        suite("m::child", false),
        suite("m::doc", true)
    );
    let nested = |body: String| {
        body.replace(
            "failures:\n",
            &format!("failures:\n\n---- m::one stdout ----\nerror: child\n{child}\nfailures:\n"),
        )
    };
    let passing = suite("m::other", true).replace(
        "running 1 test",
        "running 1 test\nRunning child process\nerror: a real defect",
    );
    let log = format!(
        "     Running tests/other.rs (target/debug/deps/other)\n{passing}\n   Doc-tests other\n{passing}\n{}",
        nested(failure("m::one", "-p a --lib"))
    );
    let notes = judge_rerun_sequence(log, |attempt| {
        if attempt == 1 {
            output(101, nested(suite("m::one", false)), String::new())
        } else {
            output(0, suite("m::one", true), String::new())
        }
    });
    assert_eq!(notes, ["flake #41 m::one passed alone on rerun 2/2 (load)"]);
}

#[test]
fn missing_or_ambiguous_workspace_binaries_stop_the_batch() {
    let logs = [
        failure("m::one", "-p a --lib"),
        failure("m::two", "-p b --test it"),
    ];
    let json = String::from_utf8(built().stdout).unwrap();
    assert!(matches!(
        judge(DATA, &logs, true, |_| Ok(output(
            101,
            String::new(),
            "error: build".into()
        ))),
        Err(Refusal::Incomplete)
    ));
    assert!(matches!(
        judge(DATA, &logs, true, |_| Ok(output(
            0,
            "bad".into(),
            String::new()
        ))),
        Err(Refusal::Data(_))
    ));
    for body in [
        json.replace("/crates/a/Cargo.toml", "/"),
        json.replace(r#""lib""#, r#""bin""#),
        json.replace(r#"["test"]"#, r#"["bin"]"#),
        json.replace("\"test\":true", "\"test\":false"),
        json.replace("\"/deps/it\"", "null"),
        json.replace("\"name\":\"it\"", "\"name\":\"other\""),
        format!("{json}\n{json}"),
    ] {
        let verdict = judge(DATA, &logs, true, |cmd| {
            assert_eq!(cmd.get_program(), "cargo");
            Ok(output(0, body.clone(), String::new()))
        });
        assert!(matches!(verdict, Err(Refusal::Incomplete)));
    }
}

#[test]
fn the_entry_point_reads_the_reviewed_list_and_the_supplied_log() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let data = std::fs::read_to_string(root.join("quality/quarantine.json")).unwrap();
    let list = rows(&data).unwrap();
    let file = tempfile::NamedTempFile::new().unwrap();
    assert!(matches!(
        run(&root, ["bad".to_owned()].into_iter(), no_run),
        Err(Refusal::Incomplete)
    ));
    assert!(matches!(
        run(&root, ["ci".to_owned()].into_iter(), no_run),
        Err(Refusal::Incomplete)
    ));
    for name in [
        "engine::cooldown::tests::held_settlement::a_wall_clock_step_past_the_stored_end_while_the_probe_runs_finds_the_route_still_held",
        "engine::cooldown::tests::panel::an_inline_members_own_command_is_probed_and_retried",
    ] {
        let row = &list[&("-p brokkr-runtime --lib".into(), name.into())];
        assert_eq!(row.issue, 1110);
        std::fs::write(file.path(), failure(name, &row.target())).unwrap();
        let args = ["verify".to_owned(), file.path().display().to_string()];
        let notes = run(&root, args.into_iter(), |cmd| {
            if cmd.get_program() == "cargo" {
                let artifact = serde_json::json!({
                    "reason": "compiler-artifact",
                    "manifest_path": root.join("crates").join(&row.package).join("Cargo.toml"),
                    "target": {"name":row.target, "kind":["lib"]},
                    "profile":{"test":true},
                    "executable":"/deps/test"
                });
                return Ok(output(0, artifact.to_string(), String::new()));
            }
            assert_eq!(cmd.get_args().next().unwrap(), row.test.as_str());
            Ok(output(0, suite(&row.test, true), String::new()))
        })
        .unwrap();
        assert_eq!(
            notes,
            [format!(
                "flake #{} {} passed alone on rerun 1/{} ({})",
                row.issue, row.test, row.reruns, row.context
            )]
        );
    }
}

#[test]
fn missing_inputs_report_the_io_error_and_the_operator_text() {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let missing = dir.path().join("missing.log").display().to_string();
    for (base, args) in [
        (dir.path(), vec!["verify".to_owned()]),
        (root.as_path(), vec!["ci".to_owned(), missing]),
    ] {
        let error = run(base, args.into_iter(), no_run).unwrap_err();
        let Refusal::Io(source) = &error else {
            panic!("expected an I/O refusal, got {error}");
        };
        assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
        assert_eq!(error.to_string(), format!("quarantine: {source}"));
    }
    assert_eq!(
        Refusal::Failed(41, "m::one".into()).to_string(),
        "quarantine: #41 m::one failed in isolation"
    );
    assert_eq!(
        Refusal::Incomplete.to_string(),
        "quarantine: incomplete or inconsistent test results"
    );
}
