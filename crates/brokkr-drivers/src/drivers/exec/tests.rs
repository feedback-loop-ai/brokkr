//! A dialect check's notes are its validator's stdout, its stderr named
//! only by evidence over the masked bytes captured (#1199).

use std::io::{self, Write};

use serde_json::{json, Value};

use super::{dialect_notes, ExecDriver};
use crate::adapters::probe::ProbeAnswer;
use crate::adapters::step::{Emitted, Step};
use crate::adapters::{run_cli, start, write_prompt, AdapterKind};
use crate::drivers::{
    Driver, DriverError, DriverRun, HarnessDriver, LaunchContext, PromptStageError, SeatArgv,
};
use crate::{env_guard::EnvGuard, process::Evidence, Body, Message, ResultStatus};

/// The SHA-256 prefix the evidence line names for `stderr`.
fn digest(stderr: &[u8]) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(stderr))[..16].to_string()
}

#[test]
fn a_dialect_checks_notes_are_its_stdout_and_its_stderr_by_evidence() {
    let said = b"UNBOUND-SENTINEL-1199\n";
    let evidence = format!(
        "validator stderr: 22 bytes (first byte: letter; sha256: {})",
        digest(said)
    );
    assert_eq!(dialect_notes(b"", said), evidence);
    assert_eq!(
        dialect_notes(b"  diag\n", said),
        format!("diag\n{evidence}")
    );
    assert_eq!(
        dialect_notes(b" diag \n", b""),
        "diag",
        "empty stderr adds nothing"
    );
    assert_eq!(dialect_notes(b"\n", b""), "");
}

/// A byte that is not UTF-8 is counted and digested as the one byte it
/// is, never as the three its lossy reading would be.
#[test]
fn a_dialect_checks_stderr_evidence_is_over_its_raw_bytes() {
    assert_eq!(
        dialect_notes(b"", &[0xff]),
        "validator stderr: 1 bytes (first byte: non-ASCII; sha256: a8100ae6aa1940d0)"
    );
    assert_eq!(digest(&[0xff]), "a8100ae6aa1940d0");
}

#[test]
fn a_broken_pipe_on_the_exec_prompt_means_input_was_declined() {
    struct ClosedPipe;

    impl Write for ClosedPipe {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    assert_eq!(write_prompt(&mut ClosedPipe, "prompt"), Ok(()));
}

fn assert_validator_verdict(exit_code: u8, verdict: &str) {
    let _env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let role = dir.path().join("role.md");
    // The validator cannot accept this whole prompt into the pipe buffer.
    std::fs::write(&role, "x".repeat(1_000_000)).unwrap();
    let (hello, start) = start::hello_and_start(json!({
        "role_path": role,
        "workdir": dir.path(),
        "result_path": dir.path().join("result.json"),
        "dialect_exec": {"success_result": "clear", "failure_result": "ambiguous"},
    }));
    let script = format!(
        "printf 'validator verdict\\n'; printf 'validator diagnostic\\n' >&2; exit {exit_code}"
    );
    let extra = ["sh".into(), "-c".into(), script];
    let input = format!("{hello}\n{start}\n");
    let mut output = Vec::new();
    start::serve_io(AdapterKind::Exec, &extra, input.as_bytes(), &mut output).unwrap();

    let output = String::from_utf8(output).unwrap();
    let mut lines = output.lines().rev();
    let terminal: Message = serde_json::from_str(lines.next().expect("terminal message")).unwrap();
    let evidence = Evidence::of(b"validator diagnostic\n");
    let notes = format!("validator verdict\nvalidator stderr: {evidence}");
    assert!(
        matches!(&terminal.body, Body::Result {
            status: ResultStatus::Succeeded, result: Some(result), error: None, ..
        } if result["result"] == verdict && result["notes"] == notes),
        "expected validator verdict {verdict:?} with its output, got {terminal:?}"
    );
    let checkpoint: Message = serde_json::from_str(lines.next().expect("exit checkpoint")).unwrap();
    assert!(
        matches!(&checkpoint.body, Body::Checkpoint { data, .. }
            if data["step"] == "exec-session-finished" && data["exit_code"] == exit_code),
        "expected validator exit {exit_code}, got {checkpoint:?}"
    );
}

#[test]
fn a_validator_that_declines_its_prompt_delivers_its_success_verdict() {
    assert_validator_verdict(0, "clear");
}

#[test]
fn a_validator_that_declines_its_prompt_delivers_its_failure_verdict() {
    assert_validator_verdict(7, "ambiguous");
}

#[test]
fn exec_shipped_recipe_launch_argv_is_byte_identical() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = dir.path().join("secrets.env");
    std::fs::write(&secrets, "API_TOKEN=supersecret\n").unwrap();
    std::fs::set_permissions(
        &secrets,
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )
    .unwrap();
    let bindings = crate::secret::resolve_bindings(&secrets, &["API_TOKEN".to_string()]).unwrap();

    // Shipped `recipes/brokkr-fast/bundle.json` shape with `{prompt_file}`.
    let fast_template: Vec<String> = ["bash", "./scripts/verify-seat.sh", "{prompt_file}"]
        .into_iter()
        .map(str::to_string)
        .collect();
    let seat = SeatArgv::parse_for(AdapterKind::Exec, &fast_template);
    let input = Value::Object(Default::default());
    let ctx = LaunchContext {
        services: crate::DriverServices::default(),
        bin: "exec",
        seat: &seat,
        prompt: "verify prompt",
        workdir: "/work/repo",
        input: &input,
        session: None,
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(bindings),
        idempotency_key: None,
    };
    let plan = ExecDriver.plan_launch(&ctx, false).unwrap();
    assert!(plan.needs_prompt_file);
    assert_eq!(plan.state_argv, None);
    assert_eq!(
        plan.resolve_command(
            ctx.workdir,
            "/tmp/staged-prompt.md",
            &ctx.secrets.current(),
            None
        ),
        vec![
            "bash".to_string(),
            "./scripts/verify-seat.sh".to_string(),
            "/tmp/staged-prompt.md".to_string(),
        ]
    );

    // Inline command with `{workdir}`, `{{secret:NAME}}`, and raw `--model` passthrough.
    let inline_template: Vec<String> = [
        "bash",
        "-c",
        "cd {workdir} && run --model custom --token {{secret:API_TOKEN}}",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let inline_seat = SeatArgv::parse_for(AdapterKind::Exec, &inline_template);
    let inline_ctx = LaunchContext {
        seat: &inline_seat,
        ..ctx.clone()
    };
    let inline_plan = ExecDriver.plan_launch(&inline_ctx, false).unwrap();
    assert!(!inline_plan.needs_prompt_file);
    assert_eq!(
        inline_plan.resolve_command(inline_ctx.workdir, "", &inline_ctx.secrets.current(), None),
        vec![
            "bash".to_string(),
            "-c".to_string(),
            "cd /work/repo && run --model custom --token $API_TOKEN".to_string(),
        ]
    );

    // Empty command template refuses with typed variant and exact operator text.
    let empty_seat = SeatArgv::parse_for(AdapterKind::Exec, &[]);
    let empty_ctx = LaunchContext {
        seat: &empty_seat,
        ..ctx.clone()
    };
    let empty_err = ExecDriver.plan_launch(&empty_ctx, false).unwrap_err();
    assert!(matches!(empty_err, DriverError::EmptyExecTemplate));
    assert_eq!(
        empty_err.to_string(),
        "exec driver needs a command template after '--'"
    );

    // Template naming `{idempotency_key}` without an attempt key refuses loudly.
    let key_template = ["echo".to_string(), "{idempotency_key}".to_string()];
    let key_seat = SeatArgv::parse_for(AdapterKind::Exec, &key_template);
    let key_ctx = LaunchContext {
        seat: &key_seat,
        ..ctx.clone()
    };
    let key_err = ExecDriver.plan_launch(&key_ctx, false).unwrap_err();
    assert!(matches!(key_err, DriverError::MissingIdempotencyKey));
    let ok_ctx = LaunchContext {
        idempotency_key: Some("run-1:3"),
        ..key_ctx
    };
    assert!(ExecDriver.plan_launch(&ok_ctx, false).is_ok());
}

#[test]
fn exec_staging_failure_emits_transcript_and_exec_started_before_failing() {
    let template: Vec<String> = ["sh", "-c", "cat {prompt_file}"]
        .into_iter()
        .map(str::to_string)
        .collect();
    let seat = SeatArgv::parse_for(AdapterKind::Exec, &template);
    let input = json!({});
    let ctx = LaunchContext {
        services: crate::DriverServices::default(),
        bin: "exec",
        seat: &seat,
        prompt: "verify prompt",
        workdir: ".",
        input: &input,
        session: None,
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
        idempotency_key: None,
    };
    let mut emitted = Vec::new();
    let mut probe = ProbeAnswer::new(false);
    let mut record_emit = |data: &Emitted| emitted.push((data.step, data.row.clone()));
    let mut fail_stage = |prompt: &str| {
        assert_eq!(prompt, "verify prompt");
        Err(PromptStageError::Create(std::io::Error::other(
            "staging refused",
        )))
    };
    let mut run = DriverRun {
        observed_version: None,
        probe: &mut probe,
        emit: &mut record_emit,
        stage: &mut fail_stage,
    };
    let err = Driver::Exec(ExecDriver)
        .invoke(&ctx, &mut run)
        .err()
        .unwrap();
    assert!(matches!(
        err,
        DriverError::PromptStage(PromptStageError::Create(ref e))
            if e.to_string() == "staging refused"
    ));
    assert_eq!(
        err.to_string(),
        "could not stage the prompt: staging refused"
    );
    assert_eq!(emitted.len(), 2);
    assert_eq!(emitted[0].0, Step::Transcript);
    assert_eq!(emitted[0].1["transcript"]["kind"], "none");
    assert_eq!(emitted[1].0, Step::ExecStarted);

    // By contrast, an empty template fails in `plan_launch` before any checkpoint.
    let empty_seat = SeatArgv::parse_for(AdapterKind::Exec, &[]);
    let empty_ctx = LaunchContext {
        seat: &empty_seat,
        ..ctx.clone()
    };
    let mut empty_emitted = Vec::new();
    let mut empty_probe = ProbeAnswer::new(false);
    let mut empty_emit = |data: &Emitted| empty_emitted.push(data.step);
    let mut no_stage = |_: &str| unreachable!("empty template never stages");
    let mut empty_run = DriverRun {
        observed_version: None,
        probe: &mut empty_probe,
        emit: &mut empty_emit,
        stage: &mut no_stage,
    };
    let empty_err = Driver::Exec(ExecDriver)
        .invoke(&empty_ctx, &mut empty_run)
        .err()
        .unwrap();
    assert!(matches!(empty_err, DriverError::EmptyExecTemplate));
    assert!(empty_emitted.is_empty());

    // And when staging succeeds, `{prompt_file}` is passed to the command and read back.
    let mut ok_probe = ProbeAnswer::new(false);
    let mut noop_emit = |_: &Emitted| {};
    let mut ok_stage = |prompt: &str| {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(prompt.as_bytes()).unwrap();
        Ok(file)
    };
    let mut ok_run = DriverRun {
        observed_version: None,
        probe: &mut ok_probe,
        emit: &mut noop_emit,
        stage: &mut ok_stage,
    };
    let ok_inv = Driver::Exec(ExecDriver).invoke(&ctx, &mut ok_run).unwrap();
    assert_eq!(ok_inv.exit_code, 0);
    assert_eq!(ok_inv.notes, "verify prompt");
}

#[test]
fn exec_driver_dialect_state_failure_appends_stderr_evidence_only_when_stderr_non_empty() {
    let missing_bin = "/nonexistent-brokkr-state-bin-347";
    let base_err = run_cli(&[missing_bin.to_string()], None, ".", &[]).unwrap_err();
    let input = json!({
        "dialect_exec": { "state": [missing_bin] }
    });
    let with_stderr_cmd: Vec<String> = ["sh", "-c", "printf 'diagnostic\n' >&2"]
        .into_iter()
        .map(str::to_string)
        .collect();
    let seat = SeatArgv::parse_for(AdapterKind::Exec, &with_stderr_cmd);
    let ctx = LaunchContext {
        prompt: "",
        ..crate::drivers::tests::helpers::launch_ctx("exec", &seat, ".", &input)
    };
    let plan = ExecDriver.plan_launch(&ctx, false).unwrap();
    let with_stderr =
        crate::drivers::tests::helpers::run_with(false, |run| ExecDriver.execute(plan, &ctx, run))
            .err()
            .unwrap();
    let evidence = Evidence::of(b"diagnostic\n");
    let expected_with_stderr = format!("{base_err}\nvalidator stderr: {evidence}");
    assert!(
        matches!(with_stderr, DriverError::ExecCommand(ref msg) if msg == &expected_with_stderr)
    );
    assert_eq!(with_stderr.to_string(), expected_with_stderr);

    let silent_cmd: Vec<String> = ["true"].into_iter().map(str::to_string).collect();
    let silent_seat = SeatArgv::parse_for(AdapterKind::Exec, &silent_cmd);
    let silent_ctx = LaunchContext {
        seat: &silent_seat,
        ..ctx.clone()
    };
    let silent_plan = ExecDriver.plan_launch(&silent_ctx, false).unwrap();
    let without_stderr = crate::drivers::tests::helpers::run_with(false, |run| {
        ExecDriver.execute(silent_plan, &silent_ctx, run)
    })
    .err()
    .unwrap();
    assert!(matches!(without_stderr, DriverError::ExecCommand(ref msg) if msg == &base_err));
    assert_eq!(without_stderr.to_string(), base_err);

    // Direct exec command spawn failure also surfaces typed `DriverError::ExecCommand`.
    let missing_seat = SeatArgv::parse_for(AdapterKind::Exec, &[missing_bin.to_string()]);
    let missing_ctx = LaunchContext {
        seat: &missing_seat,
        ..ctx.clone()
    };
    let missing_plan = ExecDriver.plan_launch(&missing_ctx, false).unwrap();
    let exec_err = crate::drivers::tests::helpers::run_with(false, |run| {
        ExecDriver.execute(missing_plan, &missing_ctx, run)
    })
    .err()
    .unwrap();
    assert!(matches!(exec_err, DriverError::ExecCommand(ref msg) if msg == &base_err));
}

#[test]
fn exec_driver_preserves_caller_tmpdir_on_verify_phase() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("repo");
    std::fs::create_dir_all(&workdir).unwrap();
    let workdir_str = workdir.to_string_lossy().into_owned();
    let expected_tmp = std::env::var("TMPDIR").unwrap_or_default();

    let input = json!({"phase": "verify"});
    let cmd: Vec<String> = ["sh", "-c", r#"printf '%s' "${TMPDIR:-}""#]
        .into_iter()
        .map(str::to_string)
        .collect();
    let seat = SeatArgv::parse_for(AdapterKind::Exec, &cmd);
    let ctx = LaunchContext {
        prompt: "",
        ..crate::drivers::tests::helpers::launch_ctx("exec", &seat, &workdir_str, &input)
    };
    let plan = ExecDriver.plan_launch(&ctx, false).unwrap();
    let (inv, _) =
        crate::drivers::tests::helpers::run_with(false, |run| ExecDriver.execute(plan, &ctx, run))
            .unwrap();
    assert_eq!(inv.exit_code, 0);
    assert_eq!(
        inv.notes.trim(),
        expected_tmp,
        "ExecDriver must preserve runtime/boxed TMPDIR instead of spawning a second temp dir"
    );
}

#[test]
fn stage_prompt_outside_in_skips_roots_inside_workdir() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("worktree");
    let inside = workdir.join(".tmp");
    let outside = dir.path().join("outside");
    let missing = dir.path().join("does-not-exist");
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    let readonly = dir.path().join("readonly");
    std::fs::create_dir_all(&readonly).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&readonly, std::fs::Permissions::from_mode(0o500)).unwrap();

    let canonical_workdir = std::fs::canonicalize(&workdir).unwrap();
    let staged = crate::adapters::stage_prompt_outside_in(
        "verify prompt",
        Some(&canonical_workdir),
        &[
            missing,
            inside.clone(),
            workdir.clone(),
            readonly.clone(),
            outside.clone(),
        ],
    )
    .unwrap();
    std::fs::set_permissions(&readonly, std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = staged.path().to_path_buf();
    assert!(
        path.starts_with(&outside),
        "staged under {}",
        path.display()
    );
    assert!(!path.starts_with(&workdir));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "verify prompt");
    drop(staged);
    assert!(!path.exists());

    // Fails closed when every candidate root lies inside workdir.
    let err = crate::adapters::stage_prompt_outside_in(
        "verify prompt",
        Some(&canonical_workdir),
        &[inside, workdir],
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("could not stage the prompt"),
        "got: {err}"
    );
}

#[test]
fn stage_prompt_outside_with_falls_back_to_current_dir_when_workdir_omitted() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().join("current-worktree");
    let inside_cwd = cwd.join(".tmp");
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&inside_cwd).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    // Omitted workdir falls back to current_dir, skipping roots inside cwd.
    let staged = crate::adapters::stage_prompt_outside_with(
        "prompt body",
        "",
        || Ok(cwd.clone()),
        &[inside_cwd.clone(), cwd.clone(), outside.clone()],
    )
    .unwrap();
    assert!(staged.path().starts_with(&outside));
    assert!(!staged.path().starts_with(&cwd));

    // Fails closed when workdir is omitted and every candidate lies inside cwd.
    let err = crate::adapters::stage_prompt_outside_with(
        "prompt body",
        "",
        || Ok(cwd.clone()),
        &[inside_cwd.clone(), cwd.clone()],
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("could not stage the prompt"),
        "got: {err}"
    );

    // Explicit workdir (including a non-existent path whose canonicalize falls
    // back verbatim) takes precedence over current_dir.
    let staged_explicit = crate::adapters::stage_prompt_outside_with(
        "prompt body",
        outside.to_str().unwrap(),
        || Ok(cwd.clone()),
        &[outside.clone(), inside_cwd.clone()],
    )
    .unwrap();
    assert!(staged_explicit.path().starts_with(&inside_cwd));
    let missing_workdir = dir.path().join("nonexistent-workdir-1571");
    let staged_missing = crate::adapters::stage_prompt_outside_with(
        "prompt body",
        missing_workdir.to_str().unwrap(),
        || Ok(cwd.clone()),
        std::slice::from_ref(&outside),
    )
    .unwrap();
    assert!(staged_missing.path().starts_with(&outside));

    let staged_default = crate::adapters::stage_prompt("default body").unwrap();
    assert_eq!(
        std::fs::read_to_string(staged_default.path()).unwrap(),
        "default body"
    );

    // If current_dir fails when workdir is omitted, staging fails closed.
    let err_no_cwd = crate::adapters::stage_prompt_outside_with(
        "prompt body",
        "",
        || Err(std::io::Error::other("cwd removed")),
        std::slice::from_ref(&outside),
    )
    .unwrap_err();
    assert!(
        err_no_cwd
            .to_string()
            .contains("could not stage the prompt"),
        "got: {err_no_cwd}"
    );
}

#[test]
fn stage_prompt_outside_with_guards_enclosing_git_root_and_allows_non_git_root() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let repo_src = repo.join("src");
    let repo_scratch = repo.join("scratch");
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(&repo_src).unwrap();
    std::fs::create_dir_all(&repo_scratch).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    // cwd = /repo/src, TMPDIR = /repo/scratch -> refuses /repo/scratch, stages outside /repo.
    let staged = crate::adapters::stage_prompt_outside_with(
        "prompt body",
        "",
        || Ok(repo_src.clone()),
        &[repo_scratch.clone(), outside.clone()],
    )
    .unwrap();
    assert!(staged.path().starts_with(&outside));
    assert!(!staged.path().starts_with(&repo));

    // Only candidate inside enclosing git root -> fails closed.
    let err = crate::adapters::stage_prompt_outside_with(
        "prompt body",
        "",
        || Ok(repo_src),
        std::slice::from_ref(&repo_scratch),
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("could not stage the prompt"),
        "got: {err}"
    );

    // Linked worktree (`.git` file, not directory) is also recognized as enclosing repo root.
    let linked = dir.path().join("linked");
    let linked_src = linked.join("src");
    let linked_scratch = linked.join("scratch");
    std::fs::create_dir_all(&linked_src).unwrap();
    std::fs::create_dir_all(&linked_scratch).unwrap();
    std::fs::write(
        linked.join(".git"),
        "gitdir: /nonexistent
",
    )
    .unwrap();
    let staged_linked = crate::adapters::stage_prompt_outside_with(
        "prompt body",
        "",
        || Ok(linked_src),
        &[linked_scratch, outside.clone()],
    )
    .unwrap();
    assert!(staged_linked.path().starts_with(&outside));

    // cwd = / with no enclosing .git root -> does not block /tmp staging.
    let staged_at_root = crate::adapters::stage_prompt_outside_with(
        "prompt body",
        "",
        || Ok(std::path::PathBuf::from("/")),
        &[std::path::PathBuf::from("/tmp")],
    )
    .unwrap();
    assert!(staged_at_root.path().starts_with("/tmp"));
}

#[test]
fn stage_prompt_in_uses_workspace_scratch_dir_when_provided() {
    let dir = tempfile::tempdir().unwrap();
    let scratch = dir.path().join(".brokkr/work/scratch");
    let staged = crate::adapters::stage_prompt_in("hello container", Some(&scratch)).unwrap();
    assert!(
        staged.path().starts_with(&scratch),
        "expected prompt inside {}, got {}",
        scratch.display(),
        staged.path().display()
    );
    assert_eq!(
        std::fs::read_to_string(staged.path()).unwrap(),
        "hello container"
    );

    let fallback = crate::adapters::stage_prompt_in("hello tmp", None).unwrap();
    assert!(!fallback.path().starts_with(&scratch));
}
