//! Unit tests for [`QoderDriver`]: byte-identical Level 1 unboxed launch argv,
//! refusal classification, masked `DriverError::MaskedQoder` errors, unread
//! stdout refusal, and end-to-end execution through `Driver::of(AdapterKind::Qoder)`.

use std::io;

use serde_json::json;

use super::*;

mod kept;
use crate::adapter_data::{AdapterKind, TranscriptKind};
use crate::adapters::qoder::{tests::tool_less_rows, Hands, ModelPin, QoderFold};
use crate::adapters::spawn::{capture_reader_ready, spawn_fed_custom, StderrEnd, WaitReady};
use crate::adapters::stream_turn::Observed;
use crate::adapters::tests::binding;
use crate::drivers::tests::helpers::{executable, invoke_kind, launch_ctx, run_with, strings};
use crate::drivers::SeatArgv;
use crate::RefusalClass;

impl QoderDriver {
    pub(crate) fn execute_on(
        &self,
        plan: QoderPlan,
        fed: crate::adapters::spawn::FedChild,
        stdout: impl std::io::BufRead,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        let mut emit = |data: &crate::adapters::step::Emitted| (run.emit)(data);
        Self::finish_turn(
            qoder::invoke_on(
                &plan.launch,
                fed,
                stdout,
                ctx.input,
                &ctx.secrets.current(),
                &mut emit,
            ),
            &ctx.secrets.current(),
        )
    }
}

#[test]
fn qoder_shipped_recipe_launch_argv_is_byte_identical_level_1_unboxed() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let extra = strings(&["-m", "Fast", "--reasoning-effort", "high"]);
    let seat = SeatArgv::parse_for(AdapterKind::Qoder, &extra);
    assert_eq!(seat.model.as_deref(), Some("Fast"));
    assert_eq!(seat.effort.as_deref(), Some("high"));

    let input = json!({"workdir": workdir});
    let ctx = launch_ctx("qodercli", &seat, workdir, &input);
    let plan = QoderDriver.plan_launch(&ctx, false).unwrap();
    let mcp_idx = plan
        .launch
        .command
        .iter()
        .position(|arg| arg == "--mcp-config")
        .expect("--mcp-config present");
    let mcp_path = plan.launch.command[mcp_idx + 1].clone();
    assert!(mcp_path.ends_with("/mcp.json"), "{mcp_path}");
    assert_eq!(
        plan.launch.command,
        strings(&[
            "qodercli",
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
            &mcp_path,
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

#[test]
fn qoder_driver_refuses_resume_masks_errors_and_classifies_provider_refusals() {
    let seat = SeatArgv::parse_for(AdapterKind::Qoder, &strings(&["-m", "Fast"]));
    let input = json!({});
    let resumed_ctx = LaunchContext {
        session: Some("sess-1"),
        ..launch_ctx("qodercli", &seat, "/w", &input)
    };
    let err = QoderDriver.plan_launch(&resumed_ctx, false).err().unwrap();
    assert!(
        matches!(err, DriverError::MaskedQoder(ref msg) if msg.contains("engine-owned kept config root")),
        "{err:?}"
    );

    let secret = [binding("TOK", "topsecret")];
    let bad_seat = SeatArgv::parse_for(
        AdapterKind::Qoder,
        &strings(&["-m", "Fast", "--topsecret-flag"]),
    );
    let masked_ctx = LaunchContext {
        seat: &bad_seat,
        session: None,
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(secret.into()),
        ..resumed_ctx
    };
    let masked_err = QoderDriver.plan_launch(&masked_ctx, false).err().unwrap();
    assert!(
        matches!(masked_err, DriverError::MaskedQoder(ref msg) if msg.contains("[secret:TOK]") && !msg.contains("topsecret")),
        "{masked_err:?}"
    );

    let rl = json!({"type": "rate_limit_event", "apiErrorStatus": 429, "message": "raw secret"});
    let classified = QoderDriver.classify_refusal(&Row::new(&rl, &[])).unwrap();
    assert_eq!(classified.class(), RefusalClass::RateLimit);
    assert_eq!(classified.status(), Some(429));
    assert!(!classified.words().contains("raw secret"));

    let fold = QoderFold::new(&ModelPin::parse("Fast").unwrap(), &Hands::Native);
    let (kind, unread) = fold
        .ended_reading(None, true, &Observed::of(b""), &StderrEnd::Eof, 0)
        .expect("unread stdout must refuse as stream_unmeasured");
    assert_eq!(kind, crate::adapters::qoder::LateKind::Other);
    assert!(
        unread.words().starts_with("stream_unmeasured:"),
        "{unread:?}"
    );
}

#[test]
fn qoder_driver_executes_end_to_end_through_driver_of() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let rows_path = dir.path().join("rows.jsonl");
    std::fs::write(&rows_path, tool_less_rows()).unwrap();
    let bin = executable(
        dir.path(),
        "qodercli",
        &format!("#!/bin/sh\ncat >/dev/null\ncat '{}'\n", rows_path.display()),
    );
    let seat = SeatArgv::parse_for(AdapterKind::Qoder, &strings(&["-m", "Fast"]));
    let input = json!({"workdir": workdir, "result_path": dir.path().join("result.json")});
    let ctx = launch_ctx(&bin, &seat, workdir, &input);
    let (invocation, _) = invoke_kind(AdapterKind::Qoder, &ctx, false).unwrap();
    assert_eq!(invocation.exit_code, 0);
    assert_eq!(invocation.refusal, None);
    assert_eq!(invocation.session_meta["model"], "Fast");
    assert_eq!(QoderDriver.transcript_kind(), TranscriptKind::None);
}

struct FailingStdout;

impl io::Read for FailingStdout {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("simulated stdout pipe error"))
    }
}

fn qoder_fast_seat(dir: &std::path::Path) -> (SeatArgv, serde_json::Value) {
    let workdir = dir.to_str().unwrap();
    let seat = SeatArgv::parse_for(AdapterKind::Qoder, &strings(&["-m", "Fast"]));
    let input = json!({"workdir": workdir, "result_path": dir.join("result.json")});
    (seat, input)
}

#[test]
fn qoder_driver_execute_stops_child_on_unread_stdout_and_returns_stream_unmeasured() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let survived = dir.path().join("survived");
    let bin = executable(
        dir.path(),
        "qodercli",
        &format!(
            "#!/bin/sh\nsleep 2\ntouch '{}'\nexit 0\n",
            survived.display()
        ),
    );
    let (seat, input) = qoder_fast_seat(dir.path());
    let ctx = launch_ctx(&bin, &seat, workdir, &input);
    let plan = QoderDriver.plan_launch(&ctx, false).unwrap();
    let fed = spawn_fed_custom(
        std::slice::from_ref(&bin),
        workdir,
        None,
        io::sink(),
        Vec::new(),
    );
    let (invocation, _) = run_with(false, |run| {
        QoderDriver.execute_on(plan, fed, io::BufReader::new(FailingStdout), &ctx, run)
    })
    .unwrap();
    assert!(
        !survived.exists(),
        "unread stdout must stop child before conclude"
    );
    assert_eq!(invocation.exit_code, 1);
    let refusal = invocation.refusal.expect("unread stdout must refuse");
    assert!(
        refusal.words().starts_with("stream_unmeasured:"),
        "{refusal:?}"
    );
}

fn run_qoder_with_stderr(
    ctx: &LaunchContext<'_>,
    bin: &String,
    rows: &[u8],
    stderr: crate::adapters::spawn::StderrCapture,
) -> Result<Invocation, DriverError> {
    let plan = QoderDriver.plan_launch(ctx, false).unwrap();
    let fed = spawn_fed_custom(
        std::slice::from_ref(bin),
        ctx.workdir,
        Some(stderr),
        io::sink(),
        Vec::new(),
    );
    run_with(false, |run| {
        QoderDriver.execute_on(plan, fed, io::Cursor::new(rows), ctx, run)
    })
    .map(|(inv, _)| inv)
}

#[test]
fn qoder_driver_fails_closed_when_stderr_capture_errors_or_is_incomplete() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let clean = executable(dir.path(), "qodercli", "#!/bin/sh\nexit 0\n");
    let seat = SeatArgv::parse_for(AdapterKind::Qoder, &strings(&["-m", "Fast"]));
    let input = json!({"workdir": workdir, "result_path": dir.path().join("result.json")});
    let ctx = launch_ctx(&clean, &seat, workdir, &input);
    let init_only = format!("{}\n", tool_less_rows().lines().next().unwrap());

    // Simulated poll error on stderr after confirmed init + exit 0 refuses instead of succeeding.
    let stderr_err = capture_reader_ready(io::empty(), || {
        WaitReady::Error(io::Error::new(io::ErrorKind::OutOfMemory, "poll enomem"))
    });
    let inv = run_qoder_with_stderr(&ctx, &clean, init_only.as_bytes(), stderr_err).unwrap();
    let refusal = inv
        .refusal
        .expect("stderr poll error after confirmed init + exit 0 must fail closed");
    assert!(
        refusal.words().starts_with("model_unconfirmed:")
            && refusal.words().contains("stderr capture failed before EOF"),
        "{refusal:?}"
    );
    assert!(
        inv.stderr.contains("stderr capture ended unreadable:"),
        "{}",
        inv.stderr
    );

    // Simulated cancelled/incomplete stderr after confirmed init + exit 0 also fails closed.
    let stderr_inc = capture_reader_ready(io::empty(), || WaitReady::Cancelled);
    let inv_inc = run_qoder_with_stderr(&ctx, &clean, init_only.as_bytes(), stderr_inc).unwrap();
    let inc_refusal = inv_inc
        .refusal
        .expect("incomplete stderr after confirmed init + exit 0 must fail closed");
    assert!(
        inc_refusal.words().starts_with("model_unconfirmed:")
            && inc_refusal.words().contains("ended incomplete before EOF"),
        "{inc_refusal:?}"
    );

    // Full folded turn + exit 0 + stderr poll error fails closed with Err (never Ok success).
    let stderr_late = capture_reader_ready(io::empty(), || {
        WaitReady::Error(io::Error::new(io::ErrorKind::OutOfMemory, "poll enomem"))
    });
    let err = run_qoder_with_stderr(&ctx, &clean, tool_less_rows().as_bytes(), stderr_late)
        .err()
        .expect("worked turn with stderr poll error must fail closed");
    assert!(
        matches!(err, DriverError::MaskedQoder(ref msg) if msg.starts_with("model_unconfirmed:")),
        "{err:?}"
    );
}

#[test]
fn qoder_driver_execute_masks_bound_secrets_in_refusal_words_and_turn_errors() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let secret = [binding("QODER_PIN_SECRET", "qoder-pin-secret-42")];
    let seat = SeatArgv::parse_for(AdapterKind::Qoder, &strings(&["-m", "qoder-pin-secret-42"]));
    let input = json!({"workdir": workdir, "result_path": dir.path().join("result.json")});

    // Ok(Invocation) refusal path (`drivers/qoder.rs:83` words_masked): no init row ->
    // `model_unconfirmed` echoes the pin, which execute MUST mask.
    let silent = executable(
        dir.path(),
        "qoder-silent",
        "#!/bin/sh\ncat >/dev/null\nexit 0\n",
    );
    let ctx = LaunchContext {
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(secret.into()),
        ..launch_ctx(&silent, &seat, workdir, &input)
    };
    let (inv, _) = invoke_kind(AdapterKind::Qoder, &ctx, false).unwrap();
    let refusal = inv.refusal.expect("missing init must refuse");
    assert!(
        refusal.words().contains("[secret:QODER_PIN_SECRET]")
            && !refusal.words().contains("qoder-pin-secret-42"),
        "{refusal:?}"
    );

    // Err(DriverError::MaskedQoder) turn error path: confirmed init + assistant turn +
    // fallback notice on stderr -> late refusal echoes pin in Err, which execute MUST mask.
    let rows_path = dir.path().join("secret_rows.jsonl");
    std::fs::write(
        &rows_path,
        tool_less_rows().replace("\"Fast\"", "\"qoder-pin-secret-42\""),
    )
    .unwrap();
    let fallback = executable(
        dir.path(),
        "qoder-fallback",
        &format!(
            "#!/bin/sh\ncat >/dev/null\ncat '{}'\necho 'model is not available right now; using Auto' >&2\n",
            rows_path.display()
        ),
    );
    let err_ctx = LaunchContext {
        bin: &fallback,
        ..ctx
    };
    let err = invoke_kind(AdapterKind::Qoder, &err_ctx, false)
        .err()
        .expect("late fallback behind worked turn must error");
    assert!(
        matches!(
            err,
            DriverError::MaskedQoder(ref msg)
                if msg.contains("[secret:QODER_PIN_SECRET]")
                    && !msg.contains("qoder-pin-secret-42")
        ),
        "{err:?}"
    );
}
