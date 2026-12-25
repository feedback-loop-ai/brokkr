//! Byte-identical launch argv regression test across the shipped recipe
//! harness shapes (`exec`, `claude`, `lanetally`, `codex`, `dsh`, `agy`,
//! `qoder`), plus shipped resume and gate shapes, exercised end-to-end through
//! `Driver::of(kind).invoke(...)` with NUL-delimited argv recording
//! (decision 0133 ruling 7; `#347` Slice 3).

use std::cell::RefCell;
use std::path::Path;

use serde_json::json;

use super::helpers::{
    argv_recorder, argv_recorder_with_hook, argv_recorder_with_version, invoke_kind, launch_ctx,
    read_logged_argv, resume_input, resume_input_standing, shell_quote, stage_temp_prompt, strings,
};
use crate::adapter_data::AdapterKind;
use crate::adapters::agy::tests::{FLASH, TOOL_LESS as AGY_TOOL_LESS};
use crate::adapters::probe::ProbeAnswer;
use crate::adapters::qoder::tests::tool_less_rows as qoder_tool_less_rows;
use crate::adapters::step::Emitted;
use crate::drivers::claude::{CLAUDE_SHAPE, CLAUDE_WORK_SITE_SHAPE};
use crate::drivers::codex::CODEX_SHAPE;
use crate::drivers::{Driver, DriverRun, LaunchContext, SeatArgv};

fn assert_exec_argv(dir: &Path, workdir: &str, log: &Path) {
    let prompt_copy = dir.join("exec.prompt.copy");
    let copy_q = shell_quote(&prompt_copy.to_string_lossy());
    let rec = argv_recorder_with_hook(dir, "exec-rec", log, &format!("cp \"$3\" {copy_q}"), "ok\n");
    let extra = strings(&[&rec, "--check", "{workdir}", "{prompt_file}"]);
    let seat = SeatArgv::parse_for(AdapterKind::Exec, &extra);
    let input = json!({"workdir": workdir});
    let ctx = LaunchContext {
        prompt: "hello-exec",
        ..launch_ctx("unused", &seat, workdir, &input)
    };
    let staged_path = RefCell::new(String::new());
    let mut probe = ProbeAnswer::new(false);
    let mut emit = |_data: &Emitted| {};
    let mut stage = |prompt: &str| {
        let file = stage_temp_prompt(prompt)?;
        *staged_path.borrow_mut() = file.path().to_string_lossy().into_owned();
        Ok(file)
    };
    let mut run = DriverRun::new(&mut probe, &mut emit, &mut stage);
    let inv = Driver::of(AdapterKind::Exec)
        .invoke(&ctx, &mut run)
        .unwrap();
    assert_eq!(inv.exit_code, 0);
    let expected_prompt_file = staged_path.into_inner();
    assert_eq!(
        read_logged_argv(log),
        strings(&["--check", workdir, &expected_prompt_file])
    );
    assert_eq!(std::fs::read_to_string(&prompt_copy).unwrap(), "hello-exec");
}

fn assert_claude_family_argv(
    kind: AdapterKind,
    dir: &Path,
    workdir: &str,
    log: &Path,
    extra: &[&str],
    expected: &[&str],
) {
    let rows = "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s-1\"}\n\
                {\"type\":\"result\",\"subtype\":\"success\"}\n";
    let rec = argv_recorder(dir, &format!("{}-rec", kind.command_name()), log, rows);
    let owned = strings(extra);
    let seat = SeatArgv::parse_for(kind, &owned);
    let input = json!({"workdir": workdir});
    let ctx = launch_ctx(&rec, &seat, workdir, &input);
    let (inv, _) = invoke_kind(kind, &ctx, false).unwrap();
    assert_eq!(inv.exit_code, 0);
    assert_eq!(read_logged_argv(log), strings(expected));
}

fn assert_claude_resume_argv(dir: &Path, workdir: &str) {
    let log = dir.join("claude-resume.argv");
    let rows = "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s-1\"}\n\
                {\"type\":\"result\",\"subtype\":\"success\"}\n";
    let rec = argv_recorder_with_version(
        dir,
        "claude-resume-rec",
        Some("2.1.114 (Claude Code)"),
        &log,
        rows,
    );
    let extra = strings(&[
        "--permission-mode",
        "acceptEdits",
        "--model",
        "claude-opus-5-5",
        "--effort",
        "high",
    ]);
    let seat = SeatArgv::parse_for(AdapterKind::Claude, &extra);
    let expected = strings(&[
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--permission-mode",
        "acceptEdits",
        "--model",
        "claude-opus-5-5",
        "--effort",
        "high",
        "--disallowedTools",
        "WebSearch,WebFetch",
        "--strict-mcp-config",
        "--mcp-config",
        r#"{"mcpServers":{}}"#,
        "--resume",
        "sess-resume-1",
    ]);
    let unboxed_raw = resume_input(CLAUDE_WORK_SITE_SHAPE, "2.1.114", workdir);
    let unboxed_input = crate::drivers::claude::seal_claude_unboxed_launch(
        unboxed_raw,
        &extra,
        strings(&["--model", "claude-opus-5-5", "--effort", "high"]),
        &[(
            CLAUDE_WORK_SITE_SHAPE,
            crate::native_controls::SealedAssessment::Measured,
        )],
    );
    let ctx = LaunchContext {
        session: Some("sess-resume-1"),
        ..launch_ctx(&rec, &seat, workdir, &unboxed_input)
    };
    let (inv, _) = invoke_kind(AdapterKind::Claude, &ctx, false).unwrap();
    assert_eq!(inv.exit_code, 0);
    assert_eq!(read_logged_argv(&log), expected);

    let boxed_raw = resume_input_standing(CLAUDE_SHAPE, "2.1.114", "namespace", "boxed", workdir);
    let (boxed_extra, boxed_input) = crate::drivers::claude::seal_claude_boxed_launch(
        boxed_raw,
        workdir,
        crate::native_controls::SealedBoundary::Namespace,
        &extra,
        strings(&["--model", "claude-opus-5-5", "--effort", "high"]),
        &[(
            CLAUDE_SHAPE,
            crate::native_controls::SealedAssessment::Measured,
        )],
    );
    let boxed_seat = SeatArgv::parse_for(AdapterKind::Claude, &boxed_extra);
    let boxed_ctx = LaunchContext {
        session: Some("sess-resume-1"),
        ..launch_ctx(&rec, &boxed_seat, workdir, &boxed_input)
    };
    let (boxed_inv, _) = invoke_kind(AdapterKind::Claude, &boxed_ctx, false).unwrap();
    assert_eq!(boxed_inv.exit_code, 0);
    let mut expected_boxed = strings(&["-p", "--output-format", "stream-json", "--verbose"]);
    expected_boxed.extend(boxed_extra);
    expected_boxed.extend(strings(&[
        "--disallowedTools",
        "WebSearch,WebFetch",
        "--resume",
        "sess-resume-1",
    ]));
    assert_eq!(read_logged_argv(&log), expected_boxed);
}

fn assert_codex_argv(dir: &Path, workdir: &str, log: &Path) {
    let rows = "{\"type\":\"thread.started\",\"thread_id\":\"t-1\"}\n\
                {\"type\":\"turn.completed\"}\n";
    let rec = argv_recorder(dir, "codex-rec", log, rows);
    let extra = strings(&[
        "--model",
        "gpt-6.3-astra",
        "--effort",
        "high",
        "--sandbox",
        "workspace-write",
    ]);
    let seat = SeatArgv::parse_for(AdapterKind::Codex, &extra);
    let input = json!({"workdir": workdir});
    let ctx = launch_ctx(&rec, &seat, workdir, &input);
    let (inv, _) = invoke_kind(AdapterKind::Codex, &ctx, false).unwrap();
    assert_eq!(inv.exit_code, 0);
    assert_eq!(
        read_logged_argv(log),
        strings(&[
            "exec",
            "--json",
            "-C",
            workdir,
            "-c",
            "model_reasoning_effort=\"high\"",
            "--model",
            "gpt-6.3-astra",
            "--sandbox",
            "workspace-write",
        ])
    );

    // Shipped Codex gate shape (`adapters/codex.json` `hands.harness.gate`:
    // `--sandbox read-only --output-last-message {result_path}`).
    let gate_log = dir.join("codex-gate.argv");
    let gate_rec = argv_recorder(dir, "codex-gate-rec", &gate_log, rows);
    let result_path = dir.join("codex-gate-result.json");
    let result_path_str = result_path.to_str().unwrap();
    let gate_extra = strings(&[
        "--model",
        "gpt-6.3-astra",
        "--effort",
        "high",
        "--sandbox",
        "read-only",
        "--output-last-message",
        result_path_str,
    ]);
    let gate_seat = SeatArgv::parse_for(AdapterKind::Codex, &gate_extra);
    let gate_input = json!({"workdir": workdir, "result_path": result_path_str});
    let gate_ctx = launch_ctx(&gate_rec, &gate_seat, workdir, &gate_input);
    let (gate_inv, _) = invoke_kind(AdapterKind::Codex, &gate_ctx, false).unwrap();
    assert_eq!(gate_inv.exit_code, 0);
    assert_eq!(
        read_logged_argv(&gate_log),
        strings(&[
            "exec",
            "--json",
            "-C",
            workdir,
            "-c",
            "model_reasoning_effort=\"high\"",
            "--model",
            "gpt-6.3-astra",
            "--sandbox",
            "read-only",
            "--output-last-message",
            result_path_str,
        ])
    );
}

fn assert_codex_resume_argv(dir: &Path, workdir: &str) {
    let rows = "{\"type\":\"thread.started\",\"thread_id\":\"t-1\"}\n\
                {\"type\":\"turn.completed\"}\n";
    let resume_log = dir.join("codex-resume.argv");
    let resume_rec = argv_recorder_with_version(
        dir,
        "codex-resume-rec",
        Some("codex-cli 0.162.1"),
        &resume_log,
        rows,
    );
    let extra = strings(&[
        "--model",
        "gpt-6.3-astra",
        "--effort",
        "high",
        "--sandbox",
        "workspace-write",
    ]);
    let seat = SeatArgv::parse_for(AdapterKind::Codex, &extra);
    let res_input = resume_input_standing(CODEX_SHAPE, "0.162.1", "harness", "none", workdir);
    let res_ctx = LaunchContext {
        session: Some("thread-resume-1"),
        ..launch_ctx(&resume_rec, &seat, workdir, &res_input)
    };
    let (res_inv, _) = invoke_kind(AdapterKind::Codex, &res_ctx, false).unwrap();
    assert_eq!(res_inv.exit_code, 0);
    assert_eq!(
        read_logged_argv(&resume_log),
        strings(&[
            "exec",
            "resume",
            "--json",
            "-c",
            "sandbox_mode=\"workspace-write\"",
            "-c",
            "model_reasoning_effort=\"high\"",
            "--model",
            "gpt-6.3-astra",
            "thread-resume-1",
            "-",
        ])
    );
}

fn assert_dsh_argv(dir: &Path, workdir: &str, log: &Path) {
    let overlay_copy = dir.join("dsh.overlay.yml");
    let stdin_copy = dir.join("dsh.stdin.txt");
    let copy_q = shell_quote(&overlay_copy.to_string_lossy());
    let stdin_q = shell_quote(&stdin_copy.to_string_lossy());
    let rec = argv_recorder_with_hook(
        dir,
        "dsh-rec",
        log,
        &format!("cp \"$4\" {copy_q}\ncat > {stdin_q}"),
        "",
    );
    let extra = strings(&["--model", "dashscope/glm-5.3", "--effort", "high"]);
    let seat = SeatArgv::parse_for(AdapterKind::Dsh, &extra);
    let input = json!({"workdir": workdir});
    let ctx = LaunchContext {
        prompt: "hello-dsh",
        ..launch_ctx(&rec, &seat, workdir, &input)
    };
    let (inv, _) = invoke_kind(AdapterKind::Dsh, &ctx, false).unwrap();
    assert_eq!(inv.exit_code, 0);
    let got = read_logged_argv(log);
    assert_eq!(got.len(), 5, "dsh argv: {got:?}");
    let overlay_path = Path::new(&got[3]);
    let overlay_name = overlay_path
        .file_name()
        .and_then(|name| name.to_str())
        .expect("utf-8 overlay file name");
    assert_eq!(
        overlay_path.parent(),
        Some(
            crate::adapters::mcp::host_config_root(workdir, &input)
                .unwrap()
                .as_path()
        ),
        "dsh overlay must be staged in temp dir: {}",
        got[3]
    );
    assert!(
        overlay_name.starts_with("brokkr-dsh-seat-") && overlay_name.ends_with(".yml"),
        "unexpected dsh overlay filename: {overlay_name}"
    );
    assert_eq!(
        got,
        strings(&["--profile", "headless", "--patch", &got[3], "-"])
    );
    assert_eq!(std::fs::read_to_string(&stdin_copy).unwrap(), "hello-dsh");
    let overlay_body = std::fs::read_to_string(&overlay_copy).unwrap();
    assert!(
        overlay_body.contains(
            "    provider: dashscope\n    model: glm-5.3\n    reasoningEffort: 'high'\n"
        ) && overlay_body.contains("brokkr-dsh-seat-settings-"),
        "staged dsh overlay must carry pinned provider, model, and effort settings:\n{overlay_body}"
    );
}

fn assert_agy_argv(dir: &Path, work: &Path, workdir: &str, log: &Path) {
    let rec = argv_recorder(dir, "agy-rec", log, AGY_TOOL_LESS);
    let extra = strings(&["--model", FLASH, "--effort", "high"]);
    let seat = SeatArgv::parse_for(AdapterKind::Agy, &extra);
    let input = json!({"workdir": workdir, "result_path": work.join("result.json")});
    let ctx = launch_ctx(&rec, &seat, workdir, &input);
    let (inv, _) = invoke_kind(AdapterKind::Agy, &ctx, false).unwrap();
    assert_eq!(inv.exit_code, 0);
    assert_eq!(
        read_logged_argv(log),
        strings(&[
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--mode",
            "accept-edits",
            "--model",
            FLASH,
            "--effort",
            "high",
            "--settings",
            r#"{"permissions":{"allow":[]}}"#,
        ])
    );
}

fn assert_qoder_argv(dir: &Path, workdir: &str, log: &Path) {
    let rows = qoder_tool_less_rows();
    let mcp_copy = dir.join("qoder.mcp.json.copy");
    let copy_q = shell_quote(&mcp_copy.to_string_lossy());
    let rec = argv_recorder_with_hook(
        dir,
        "qoder-rec",
        log,
        &format!(
            "mcp=\"\"\nwhile [ \"$#\" -gt 0 ]; do\n  if [ \"$1\" = \"--mcp-config\" ]; then mcp=\"$2\"; break; fi\n  shift\ndone\ncp \"$mcp\" {copy_q}"
        ),
        &rows,
    );
    let extra = strings(&["-m", "Fast", "--reasoning-effort", "high"]);
    let seat = SeatArgv::parse_for(AdapterKind::Qoder, &extra);
    let input = json!({"workdir": workdir});
    let ctx = launch_ctx(&rec, &seat, workdir, &input);
    let (inv, _) = invoke_kind(AdapterKind::Qoder, &ctx, false).unwrap();
    assert_eq!(inv.exit_code, 0);
    let got = read_logged_argv(log);
    let mcp_idx = got
        .iter()
        .position(|arg| arg == "--mcp-config")
        .expect("--mcp-config present");
    let mcp_path_str = got[mcp_idx + 1].clone();
    let mcp_path = Path::new(&mcp_path_str);
    let mcp_dir_name = mcp_path
        .parent()
        .and_then(|parent| parent.file_name())
        .and_then(|name| name.to_str())
        .expect("utf-8 qoder mcp dir name");
    assert_eq!(
        mcp_path.file_name().and_then(|name| name.to_str()),
        Some("mcp.json"),
        "unexpected qoder mcp filename: {mcp_path_str}"
    );
    assert!(
        mcp_dir_name.starts_with("brokkr-qoder-mcp-"),
        "unexpected qoder mcp staging dir: {mcp_dir_name}"
    );
    assert!(
        mcp_copy.is_file(),
        "staged qoder mcp.json must exist during harness launch"
    );
    assert_eq!(
        std::fs::read_to_string(&mcp_copy).unwrap(),
        r#"{"mcpServers":{}}"#
    );
    assert_eq!(
        got,
        strings(&[
            "-p",
            "--output-format",
            "stream-json",
            "--no-session-persistence",
            "--permission-mode",
            "accept_edits",
            "-m",
            "Fast",
            "--reasoning-effort",
            "high",
            "--strict-mcp-config",
            "--mcp-config",
            &mcp_path_str,
            "--setting-sources",
            "",
            "--tools",
            "Read",
            "Edit",
            "Write",
            "Glob",
            "Grep",
            "Bash",
            "--disallowed-tools",
            "mcp_call,mcp_get,mcp_list",
        ])
    );
}

/// Exhaustively verify exact outgoing launch argv for every shipped harness shape (plus shipped resume and gate shapes) through
/// `Driver::of(kind).invoke(...)`.
#[test]
fn all_shipped_recipe_harness_shapes_keep_byte_identical_launch_argv() {
    let dir = tempfile::tempdir().unwrap();
    let op_home = crate::adapters::agy::tests::operator_home(dir.path());
    let work = dir.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let mut env = crate::env_guard::EnvGuard::lock();
    env.set("HOME", &op_home);
    let workdir = work.to_str().unwrap();
    let agy_dir = crate::adapters::agy::tests::workspace_tempdir();
    let agy_work = agy_dir.path().join("work");
    std::fs::create_dir(&agy_work).unwrap();
    let agy_workdir = agy_work.to_str().unwrap();

    for &kind in AdapterKind::ALL {
        let log = dir.path().join(format!("{}.argv", kind.command_name()));
        match kind {
            AdapterKind::Exec => assert_exec_argv(dir.path(), workdir, &log),
            AdapterKind::Claude => {
                assert_claude_family_argv(
                    kind,
                    dir.path(),
                    workdir,
                    &log,
                    &[
                        "--permission-mode",
                        "acceptEdits",
                        "--model",
                        "claude-opus-5-5",
                        "--effort",
                        "high",
                    ],
                    &[
                        "-p",
                        "--output-format",
                        "stream-json",
                        "--verbose",
                        "--permission-mode",
                        "acceptEdits",
                        "--model",
                        "claude-opus-5-5",
                        "--effort",
                        "high",
                    ],
                );
                assert_claude_resume_argv(dir.path(), workdir);
            }
            AdapterKind::Lanetally => assert_claude_family_argv(
                kind,
                dir.path(),
                workdir,
                &log,
                &[
                    "--permission-mode",
                    "acceptEdits",
                    "--model",
                    "claude-opus-5-5",
                ],
                &[
                    "-p",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                    "--permission-mode",
                    "acceptEdits",
                    "--model",
                    "claude-opus-5-5",
                ],
            ),
            AdapterKind::Codex => {
                assert_codex_argv(dir.path(), workdir, &log);
                assert_codex_resume_argv(dir.path(), workdir);
            }
            AdapterKind::Dsh => assert_dsh_argv(dir.path(), workdir, &log),
            AdapterKind::Agy => assert_agy_argv(dir.path(), &agy_work, agy_workdir, &log),
            AdapterKind::Qoder => assert_qoder_argv(dir.path(), workdir, &log),
            AdapterKind::Opencode => {} // The example is not shipped in any recipe.
            // The example has its own goldens and is not hired by a shipped recipe.
            AdapterKind::Pi | AdapterKind::Grok | AdapterKind::Muse | AdapterKind::Vibe => continue,
        }
    }
}
