//! Unit tests for `SeatArgv`, `ArgvBuilder`, `Dispatch`, `HarnessDriver`,
//! `DriverError`, and the shared `read_stream_rows` / `run_held_on` loop
//! (decision 0133).

use std::io::{self, BufRead, BufReader, Cursor, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use super::agy::AgyDriver;
use super::claude::{run_claude_on_hold, ClaudeDriver};
use super::codex::CodexDriver;
use super::dsh::DshDriver;
use super::exec::ExecDriver;
use super::qoder::QoderDriver;
use super::{
    drive_fed, read_stream_rows, ArgvBuilder, Driver, DriverError, DriverRun, FedTarget,
    HarnessDriver, HeldFold, LaunchContext, RefusalClassifier, RowOutcome, SeatArgv, StreamSink,
};
use crate::adapter_data::{driver_kind, AdapterKind, TranscriptKind};
use crate::adapters::probe::ProbeAnswer;
use crate::adapters::row::Row;
use crate::adapters::spawn::{
    armed_kill_gate_for_test, capture_fd_with, capture_reader, capture_settled_probe,
    settle_prompt_fd_for_test, spawn_fed_custom, spawn_fed_custom_ready, spawn_fed_in,
    spawn_fed_with_spawners, wait_ready_for_test, wait_then_reap_for_test, write_prompt_ready,
    ConcludeError, FedChild, FoldDisposition, StderrEnd, Unstarted, WaitReady,
};
use crate::adapters::step::{Emitted, Step};
use crate::adapters::stream_turn::Unconcluded;
use crate::adapters::tests::invoke;
use crate::adapters::{
    split_codex_sandbox, split_effort, LaunchHold, LaunchPlan, EFFORT_NOT_APPLICABLE,
    EFFORT_NOT_REPORTED, MODEL_NOT_APPLICABLE, MODEL_NOT_REPORTED,
};
use crate::env_guard::EnvGuard;
use crate::overrides::Override;
use crate::RefusalClass;

pub(crate) mod fake_harness;
pub(crate) mod helpers;
mod shipped_argv;

use helpers::strings;

#[test]
fn seat_argv_parses_per_harness_slots_once_and_preserves_raw() {
    // Claude / Lanetally: `--model` (split/`=`) and `--effort`; ignores sandbox/patch.
    let claude_extra = strings(&[
        "--permission-mode",
        "acceptEdits",
        "--model",
        "claude-opus-5-5",
        "--effort=high",
        "--sandbox",
        "workspace-write",
        "--patch",
        "overlays/route.yml",
        "--tools",
        "",
    ]);
    let claude = SeatArgv::parse_for(AdapterKind::Claude, &claude_extra);
    assert_eq!(claude.model.as_deref(), Some("claude-opus-5-5"));
    assert_eq!(claude.effort.as_deref(), Some("high"));
    assert_eq!(claude.sandbox, None);
    assert_eq!(claude.patch, None);
    assert_eq!(
        claude.passthrough,
        strings(&[
            "--permission-mode",
            "acceptEdits",
            "--sandbox",
            "workspace-write",
            "--patch",
            "overlays/route.yml",
            "--tools",
            "",
        ])
    );
    assert_eq!(claude.raw(), claude_extra.as_slice());
    assert!(claude.placed().is_none());

    let lanetally = SeatArgv::parse_for(
        AdapterKind::Lanetally,
        &strings(&["--model=claude-fable-5-2", "--effort", "max"]),
    );
    assert_eq!(lanetally.model.as_deref(), Some("claude-fable-5-2"));
    assert_eq!(lanetally.effort.as_deref(), Some("max"));
    assert!(lanetally.passthrough.is_empty());
    assert!(lanetally.placed().is_some());

    // Codex: short `-m` (split/`=`/attached), `--sandbox` (split/`=`), `-s` split only.
    let codex_split = SeatArgv::parse_for(
        AdapterKind::Codex,
        &strings(&["-m", "gpt-5", "--sandbox=read-only", "--effort", "high"]),
    );
    assert_eq!(codex_split.model.as_deref(), Some("gpt-5"));
    assert_eq!(codex_split.sandbox.as_deref(), Some("read-only"));
    assert_eq!(codex_split.effort.as_deref(), Some("high"));
    assert!(codex_split.passthrough.is_empty());

    let codex_short = SeatArgv::parse_for(
        AdapterKind::Codex,
        &strings(&["-m=gpt-5-eq", "-s", "workspace-write"]),
    );
    assert_eq!(codex_short.model.as_deref(), Some("gpt-5-eq"));
    assert_eq!(codex_short.sandbox.as_deref(), Some("workspace-write"));

    let codex_att = SeatArgv::parse_for(
        AdapterKind::Codex,
        &strings(&["-mgpt-5-att", "-s=read-only"]),
    );
    assert_eq!(codex_att.model.as_deref(), Some("gpt-5-att"));
    assert_eq!(codex_att.sandbox, None);
    assert_eq!(codex_att.passthrough, strings(&["-s=read-only"]));

    // DSH: separate `--model` and `--patch` ONLY (joined forms stay in passthrough).
    let dsh = SeatArgv::parse_for(
        AdapterKind::Dsh,
        &strings(&[
            "--model",
            "dashscope/qwen3.8-max",
            "--patch",
            "overlays/route.yml",
            "--effort=max",
        ]),
    );
    assert_eq!(dsh.model.as_deref(), Some("dashscope/qwen3.8-max"));
    assert_eq!(dsh.patch.as_deref(), Some("overlays/route.yml"));
    assert_eq!(dsh.effort.as_deref(), Some("max"));
    assert_eq!(dsh.sandbox, None);
    assert!(dsh.passthrough.is_empty());

    let dsh_joined = SeatArgv::parse_for(
        AdapterKind::Dsh,
        &strings(&["--model=deepseek/r1", "--patch=/overlays/route.yml"]),
    );
    assert_eq!(dsh_joined.model, None);
    assert_eq!(dsh_joined.patch, None);
    assert_eq!(
        dsh_joined.passthrough,
        strings(&["--model=deepseek/r1", "--patch=/overlays/route.yml"])
    );
}

#[test]
fn seat_argv_parses_qoder_agy_and_exec_slots_with_exact_grammar() {
    // Qoder: separate `-m` and `--reasoning-effort` ONLY (matches qoder.rs CONTROLS).
    let qoder = SeatArgv::parse_for(
        AdapterKind::Qoder,
        &strings(&[
            "-m",
            "Qwen4-Max",
            "--reasoning-effort",
            "high",
            "--allowed-tools",
            "Bash",
        ]),
    );
    assert_eq!(qoder.model.as_deref(), Some("Qwen4-Max"));
    assert_eq!(qoder.effort.as_deref(), Some("high"));
    assert_eq!(qoder.sandbox, None);
    assert_eq!(qoder.patch, None);
    assert_eq!(qoder.passthrough, strings(&["--allowed-tools", "Bash"]));
    assert!(qoder.placed().is_none());

    let qoder_unadmitted = SeatArgv::parse_for(
        AdapterKind::Qoder,
        &strings(&[
            "--model",
            "Qwen4-Max",
            "--effort",
            "high",
            "-m=Fast",
            "--reasoning-effort=low",
        ]),
    );
    assert_eq!(qoder_unadmitted.model, None);
    assert_eq!(qoder_unadmitted.effort, None);
    assert_eq!(qoder_unadmitted.passthrough, qoder_unadmitted.raw());

    // Agy: separate `--model` and `--effort` ONLY (matches agy.rs CONTROLS).
    let agy = SeatArgv::parse_for(
        AdapterKind::Agy,
        &strings(&[
            "--model",
            "agy-1",
            "--effort",
            "high",
            "--allow",
            "Shell(ls)",
        ]),
    );
    assert_eq!(agy.model.as_deref(), Some("agy-1"));
    assert_eq!(agy.effort.as_deref(), Some("high"));
    assert_eq!(agy.passthrough, strings(&["--allow", "Shell(ls)"]));

    let agy_joined = SeatArgv::parse_for(
        AdapterKind::Agy,
        &strings(&["--model=agy-1", "--effort=high"]),
    );
    assert_eq!(agy_joined.model, None);
    assert_eq!(agy_joined.effort, None);
    assert_eq!(agy_joined.passthrough, agy_joined.raw());

    // Exec: verbatim template in passthrough, zero slot parsing.
    let template = strings(&[
        "my-tool", "--model", "foo", "--effort", "high", "--patch", "x",
    ]);
    let exec_seat = SeatArgv::parse_for(AdapterKind::Exec, &template);
    assert_eq!(exec_seat.model, None);
    assert_eq!(exec_seat.effort, None);
    assert_eq!(exec_seat.sandbox, None);
    assert_eq!(exec_seat.patch, None);
    assert_eq!(exec_seat.passthrough, template);
    assert_eq!(exec_seat.raw(), template.as_slice());
    assert!(exec_seat.placed().is_none());
}

#[test]
fn seat_argv_keeps_flag_occupied_empty_dangling_and_duplicate_slots_in_passthrough() {
    // Flag-occupied split slot must never consume the next flag as its value.
    let flag_after_model = SeatArgv::parse_for(
        AdapterKind::Claude,
        &strings(&["--model", "--effort", "high"]),
    );
    assert_eq!(flag_after_model.model, None);
    assert_eq!(flag_after_model.effort.as_deref(), Some("high"));
    assert_eq!(flag_after_model.passthrough, strings(&["--model"]));

    let flag_after_sandbox = SeatArgv::parse_for(
        AdapterKind::Codex,
        &strings(&["-s", "--model", "o3", "--sandbox", "--effort", "low"]),
    );
    assert_eq!(flag_after_sandbox.sandbox, None);
    assert_eq!(flag_after_sandbox.model.as_deref(), Some("o3"));
    assert_eq!(flag_after_sandbox.effort.as_deref(), Some("low"));
    assert_eq!(
        flag_after_sandbox.passthrough,
        strings(&["-s", "--sandbox"])
    );

    let flag_after_short =
        SeatArgv::parse_for(AdapterKind::Codex, &strings(&["-m", "--effort", "medium"]));
    assert_eq!(flag_after_short.model, None);
    assert_eq!(flag_after_short.effort.as_deref(), Some("medium"));
    assert_eq!(flag_after_short.passthrough, strings(&["-m"]));

    // Empty and dangling values stay in passthrough.
    let empty_codex = SeatArgv::parse_for(
        AdapterKind::Codex,
        &strings(&[
            "--model=",
            "-m=",
            "--model",
            "",
            "--sandbox=",
            "--effort",
            "not valid!",
            "-s",
            "-m",
        ]),
    );
    assert_eq!(empty_codex.model, None);
    assert_eq!(empty_codex.sandbox, None);
    assert_eq!(empty_codex.effort, None);
    assert_eq!(
        empty_codex.passthrough,
        strings(&[
            "--model=",
            "-m=",
            "--model",
            "",
            "--sandbox=",
            "--effort",
            "not valid!",
            "-s",
            "-m",
        ])
    );

    let bad_dsh = SeatArgv::parse_for(
        AdapterKind::Dsh,
        &strings(&["--patch", "-flag", "--patch", "", "--patch"]),
    );
    assert_eq!(bad_dsh.patch, None);
    assert_eq!(
        bad_dsh.passthrough,
        strings(&["--patch", "-flag", "--patch", "", "--patch"])
    );

    // Codex duplicates: model/effort keep first-wins (matching `pinned_model`
    // and `split_effort`), while sandbox is last-wins consuming every valid
    // `--sandbox`/`-s` occurrence (matching `split_codex_sandbox`).
    let codex_dup_argv = strings(&[
        "--model=first",
        "--model",
        "second",
        "--effort",
        "low",
        "--effort=high",
        "--sandbox",
        "read-only",
        "-s",
        "danger-full-access",
    ]);
    let dup_codex = SeatArgv::parse_for(AdapterKind::Codex, &codex_dup_argv);
    assert_eq!(dup_codex.model.as_deref(), Some("first"));
    assert_eq!(dup_codex.effort.as_deref(), Some("low"));
    assert_eq!(dup_codex.sandbox.as_deref(), Some("danger-full-access"));
    assert_eq!(
        dup_codex.passthrough,
        strings(&["--model", "second", "--effort=high"])
    );
}

#[test]
fn seat_argv_matches_legacy_codex_and_dsh_splitters() {
    // Direct parity with legacy splitters on Codex and DSH inputs.
    let codex_sandbox_pair = strings(&["--sandbox", "read-only", "-s", "danger-full-access"]);
    let (legacy_sandbox, legacy_rest) = split_codex_sandbox(&codex_sandbox_pair);
    let parsed_sandbox = SeatArgv::parse_for(AdapterKind::Codex, &codex_sandbox_pair);
    assert_eq!(parsed_sandbox.sandbox, legacy_sandbox);
    assert_eq!(parsed_sandbox.passthrough, legacy_rest);

    let codex_effort_pair = strings(&["--effort", "high", "--effort", "low"]);
    let (legacy_effort, legacy_effort_rest) = split_effort(&codex_effort_pair);
    let parsed_effort = SeatArgv::parse_for(AdapterKind::Codex, &codex_effort_pair);
    assert_eq!(parsed_effort.effort, legacy_effort);
    assert_eq!(parsed_effort.passthrough, legacy_effort_rest);

    let dsh_valid = strings(&[
        "--model",
        "dashscope/qwen3.8-max",
        "--patch",
        "overlays/route.yml",
        "--effort=max",
    ]);
    let prod_dsh = crate::drivers::dsh::dsh_argv(&dsh_valid, &json!({}), false).unwrap();
    let parsed_dsh = SeatArgv::parse_for(AdapterKind::Dsh, &dsh_valid);
    assert_eq!(parsed_dsh.model, prod_dsh.model);
    assert_eq!(parsed_dsh.patch, prod_dsh.route);
    assert_eq!(parsed_dsh.effort, prod_dsh.effort);
    assert!(parsed_dsh.passthrough.is_empty());

    let dup_dsh = SeatArgv::parse_for(
        AdapterKind::Dsh,
        &strings(&["--patch", "a.yml", "--patch", "b.yml"]),
    );
    assert_eq!(dup_dsh.patch.as_deref(), Some("a.yml"));
    assert_eq!(dup_dsh.passthrough, strings(&["--patch", "b.yml"]));
}

#[test]
fn argv_builder_preserves_exact_token_order_and_optional_flags() {
    let cold = ArgvBuilder::new("claude")
        .arg("-p")
        .args(["--output-format", "stream-json", "--verbose"])
        .flag_opt("--resume", None)
        .build();
    assert_eq!(
        cold,
        strings(&[
            "claude",
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
        ])
    );

    let resumed = ArgvBuilder::new("claude")
        .args(["-p", "--verbose"])
        .flag_opt("--resume", Some("sess-42"))
        .build();
    assert_eq!(
        resumed,
        strings(&["claude", "-p", "--verbose", "--resume", "sess-42"])
    );
}

#[test]
fn driver_of_maps_every_adapter_kind_exhaustively() {
    assert_eq!(
        Driver::of(AdapterKind::Claude),
        Driver::Claude(ClaudeDriver::plain())
    );
    assert_eq!(
        Driver::of(AdapterKind::Lanetally),
        Driver::Claude(ClaudeDriver::lanetally())
    );
    assert_eq!(Driver::of(AdapterKind::Exec), Driver::Exec(ExecDriver));
    assert_eq!(Driver::of(AdapterKind::Codex), Driver::Codex(CodexDriver));
    assert_eq!(Driver::of(AdapterKind::Dsh), Driver::Dsh(DshDriver));
    assert_eq!(Driver::of(AdapterKind::Qoder), Driver::Qoder(QoderDriver));
    assert_eq!(Driver::of(AdapterKind::Agy), Driver::Agy(AgyDriver));
}

#[test]
fn migrated_drivers_report_exact_metadata_transcript_agreement_and_refusal_contract() {
    let claude = ClaudeDriver::plain();
    assert_eq!(claude.binary_override(), Override::ClaudeBin);
    assert_eq!(claude.driver_name(), "claude-code");
    assert_eq!(claude.provider_name(), "claude");
    assert!(claude.supports_resume());
    assert!(claude.advertises_probe());
    assert_eq!(claude.transcript_kind(), TranscriptKind::ClaudeSession);
    assert_eq!(
        Some(claude.transcript_kind().label()),
        driver_kind(AdapterKind::Claude)
    );
    assert_eq!(
        claude.default_sentinels(),
        (MODEL_NOT_REPORTED, EFFORT_NOT_REPORTED)
    );

    let lanetally = ClaudeDriver::lanetally();
    assert_eq!(lanetally.binary_override(), Override::LanetallyBin);
    assert_eq!(lanetally.driver_name(), "claude-lanetally");
    assert_eq!(lanetally.provider_name(), "lanetally");
    assert!(lanetally.supports_resume());
    assert!(lanetally.advertises_probe());
    assert_eq!(lanetally.transcript_kind(), TranscriptKind::ClaudeSession);
    assert_eq!(
        Some(lanetally.transcript_kind().label()),
        driver_kind(AdapterKind::Lanetally)
    );

    let exec = ExecDriver;
    assert_eq!(exec.binary_override(), Override::ExecName);
    assert_eq!(exec.provider_name(), "exec");
    assert!(!exec.supports_resume());
    assert!(!exec.advertises_probe());
    assert_eq!(exec.transcript_kind(), TranscriptKind::None);
    assert_eq!(driver_kind(AdapterKind::Exec), None);
    assert_eq!(
        exec.default_sentinels(),
        (MODEL_NOT_APPLICABLE, EFFORT_NOT_APPLICABLE)
    );

    let refusal_event = json!({
        "type": "rate_limit_event",
        "message": "quota exceeded"
    });
    let refusal_row = Row::new(&refusal_event, &[]);
    assert_eq!(
        claude.classify_refusal(&refusal_row).map(|r| r.class()),
        Some(RefusalClass::RateLimit)
    );
    assert_eq!(exec.classify_refusal(&refusal_row), None);

    let assistant_event = json!({"type": "assistant", "message": {"content": []}});
    let assistant_row = Row::new(&assistant_event, &[]);
    assert!(claude.is_probe_answer(&assistant_row));
    assert!(!exec.is_probe_answer(&assistant_row));

    let api_err_assistant = json!({
        "type": "assistant",
        "isApiErrorMessage": true,
        "error": "rate_limit"
    });
    assert!(!claude.is_probe_answer(&Row::new(&api_err_assistant, &[])));

    // Pin typed `ConcludeError` -> `DriverError` conversions and Display text.
    let unconcluded = DriverError::from(ConcludeError::Unconcluded(Unconcluded(io::Error::other(
        "wait failed",
    ))));
    assert!(matches!(
        unconcluded,
        DriverError::Unconcluded(Unconcluded(_))
    ));
    assert_eq!(
        unconcluded.to_string(),
        "agent CLI did not conclude: wait failed"
    );
    let prompt_err = DriverError::from(ConcludeError::Unstarted(Unstarted::Prompt(
        io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
    )));
    assert!(matches!(
        prompt_err,
        DriverError::Unstarted(Unstarted::Prompt(_))
    ));
    assert_eq!(prompt_err.to_string(), "could not write the prompt: denied");
    assert_eq!(
        String::from(ConcludeError::Unconcluded(Unconcluded(io::Error::other(
            "lost",
        )))),
        "agent CLI did not conclude: lost"
    );
}

struct FailingRead;

impl Read for FailingRead {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("broken stdout pipe"))
    }
}

fn spawn_tracked_stderr_thread(
    joined: Arc<AtomicBool>,
    job: Box<dyn FnOnce() + Send + 'static>,
) -> io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new().spawn(move || {
        job();
        // Used only by case 5b (`spawn_fed_with_spawners`, which hides the
        // private `StderrBuffer`): holding briefly after `job()` catches an
        // unjoined drop, while a joined reader always finishes before return
        // at any scheduling delay.
        std::thread::sleep(Duration::from_millis(50));
        joined.store(true, Ordering::SeqCst);
    })
}

struct StderrHolderGuard {
    pid: Option<rustix::process::Pid>,
}

impl Drop for StderrHolderGuard {
    fn drop(&mut self) {
        let _ = self
            .pid
            .take()
            .map(|pid| rustix::process::kill_process(pid, rustix::process::Signal::KILL));
    }
}

struct SlowWrite(Arc<AtomicBool>);

impl Write for SlowWrite {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        std::thread::sleep(Duration::from_millis(40));
        self.0.store(true, Ordering::SeqCst);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct FailingWrite(io::ErrorKind, &'static str);

impl Write for FailingWrite {
    fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        Err(io::Error::new(self.0, self.1))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct DropMarkerRead {
    inner: Cursor<Vec<u8>>,
    marker: PathBuf,
}

impl Read for DropMarkerRead {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf)
    }
}

impl BufRead for DropMarkerRead {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.inner.fill_buf()
    }

    fn consume(&mut self, amt: usize) {
        self.inner.consume(amt);
    }
}

impl Drop for DropMarkerRead {
    fn drop(&mut self) {
        let _ = std::fs::write(&self.marker, b"dropped");
    }
}

fn count_and_classify(
    row: &Row<'_>,
    classify: RefusalClassifier<'_>,
    seen: &mut usize,
    _meta: &mut Map<String, Value>,
    _emit: &mut dyn FnMut(&Emitted),
) -> RowOutcome {
    *seen += 1;
    RowOutcome {
        refusal: classify(row),
        produced_result: row.is("/type", "result"),
        drift: None,
    }
}

fn count_and_emit_turn(
    _row: &Row<'_>,
    _classify: RefusalClassifier<'_>,
    seen: &mut usize,
    _meta: &mut Map<String, Value>,
    emit: &mut dyn FnMut(&Emitted),
) -> RowOutcome {
    *seen += 1;
    emit(&Emitted::new(Step::SeatTurn, json!({"turn": 1})));
    RowOutcome::default()
}

#[test]
fn read_stream_rows_skips_noise_and_invalid_utf8_latches_refusal_and_stops_on_probe() {
    let driver = ClaudeDriver::plain();

    let mut stream = Vec::new();
    stream.extend_from_slice(b"not json noise\n");
    stream.extend_from_slice(b"\xff\xfe\n");
    stream.extend_from_slice(b"{\"type\":\"rate_limit_event\",\"message\":\"first\"}\n");
    stream.extend_from_slice(b"{\"type\":\"rate_limit_event\",\"message\":\"second\"}\n");
    stream.extend_from_slice(b"{\"type\":\"assistant\",\"message\":{\"content\":[]}}\n");
    let mut probe = ProbeAnswer::new(false);
    let mut seen = 0usize;
    let mut meta = Map::new();
    let mut bytes = stream.as_slice();
    let mut sink = StreamSink {
        bindings: &[],
        probe: &mut probe,
        state: &mut seen,
        session_meta: &mut meta,
        fold_row: count_and_classify,
    };
    let outcome = read_stream_rows(&driver, &mut bytes, &mut sink, &mut |_| {}).unwrap();
    assert!(!outcome.stopped);
    assert!(!outcome.produced_result);
    assert_eq!(seen, 3);
    assert_eq!(
        outcome.refusal.as_ref().map(|r| r.class()),
        Some(RefusalClass::RateLimit)
    );
    assert!(outcome.refusal.unwrap().words().contains("first"));

    let mut probe_stream = Vec::new();
    probe_stream.extend_from_slice(b"\xff\n");
    probe_stream.extend_from_slice(b"{\"type\":\"assistant\",\"message\":{\"content\":[]}}\n");
    probe_stream
        .extend_from_slice(b"{\"type\":\"result\",\"is_error\":true,\"result\":\"trailing\"}\n");
    let mut probe = ProbeAnswer::new(true);
    let mut probe_seen = 0usize;
    let mut probe_meta = Map::new();
    let mut probe_bytes = probe_stream.as_slice();
    let mut probe_sink = StreamSink {
        bindings: &[],
        probe: &mut probe,
        state: &mut probe_seen,
        session_meta: &mut probe_meta,
        fold_row: count_and_emit_turn,
    };
    let outcome =
        read_stream_rows(&driver, &mut probe_bytes, &mut probe_sink, &mut |_| {}).unwrap();
    assert!(outcome.stopped);
    assert_eq!(outcome.refusal, None);
    assert_eq!(probe_seen, 1);
    assert!(probe.answered());

    let mut probe = ProbeAnswer::new(false);
    let mut err_seen = 0usize;
    let mut err_meta = Map::new();
    let mut failing = BufReader::new(FailingRead);
    let mut err_sink = StreamSink {
        bindings: &[],
        probe: &mut probe,
        state: &mut err_seen,
        session_meta: &mut err_meta,
        fold_row: count_and_classify,
    };
    let err = read_stream_rows(&driver, &mut failing, &mut err_sink, &mut |_| {}).unwrap_err();
    assert!(matches!(
        err,
        DriverError::StdoutRead(ref io_err)
            if io_err.kind() == io::ErrorKind::Other && io_err.to_string() == "broken stdout pipe"
    ));
    assert_eq!(err_seen, 0);
}

#[test]
fn run_held_on_finishes_transcript_before_joining_stderr_and_classifies_live_refusal() {
    let _env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let quoted_dir = dir.path().join("o'reilly");
    std::fs::create_dir(&quoted_dir).unwrap();
    let marker = quoted_dir.join("transcript-finished");

    let holder_script = r#"( i=0; while [ ! -f "$1" ] && [ $i -lt 200 ]; do sleep 0.01; i=$((i+1)); done; if [ -f "$1" ]; then printf 'marker-seen\n' >&2; else printf 'marker-missed\n' >&2; fi ) >/dev/null &"#;
    let plan = LaunchPlan::cold(
        strings(&["sh", "-c", holder_script, "--", marker.to_str().unwrap()]),
        TranscriptKind::ClaudeSession.label(),
        None,
    );
    let mut hold = LaunchHold::new("claude", plan);
    let mut probe = ProbeAnswer::new(false);
    let mut emitted_steps = Vec::new();
    let invocation = run_claude_on_hold(
        "",
        dir.path().to_str().unwrap(),
        crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
        &mut hold,
        &mut probe,
        &mut |data| {
            emitted_steps.push(data.step);
            if data.step == Step::Transcript {
                std::fs::write(&marker, b"done").unwrap();
            }
        },
    )
    .unwrap();
    assert!(emitted_steps.contains(&Step::Transcript));
    assert_eq!(invocation.stderr.trim(), "marker-seen");

    let fake_cli = write_exec_script(
        dir.path(),
        "fake-claude",
        "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"rate_limit_event\",\"message\":\"quota exceeded\"}'\nexit 1\n",
    );

    let driver = ClaudeDriver::plain();
    let seat = SeatArgv::parse_for(AdapterKind::Claude, &[]);
    let input = json!({"workdir": dir.path()});
    let ctx = LaunchContext {
        services: crate::DriverServices::default(),
        bin: fake_cli.to_str().unwrap(),
        seat: &seat,
        prompt: "hi",
        workdir: dir.path().to_str().unwrap(),
        input: &input,
        session: None,
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
        idempotency_key: None,
    };
    let plan = driver.plan_launch(&ctx, false).unwrap();
    let mut probe = ProbeAnswer::new(false);
    let mut noop_emit = |_: &Emitted| {};
    let mut no_stage = |_: &str| unreachable!();
    let mut run = DriverRun {
        observed_version: None,
        probe: &mut probe,
        emit: &mut noop_emit,
        stage: &mut no_stage,
    };
    let inv = driver.execute(plan, &ctx, &mut run).unwrap();
    assert_eq!(
        inv.refusal.as_ref().map(|r| r.class()),
        Some(RefusalClass::RateLimit)
    );

    let missing_ctx = LaunchContext {
        bin: "/nonexistent-brokkr-claude-347",
        ..ctx
    };
    let missing_plan = driver.plan_launch(&missing_ctx, false).unwrap();
    let spawn_err = driver
        .execute(missing_plan, &missing_ctx, &mut run)
        .err()
        .unwrap();
    assert!(matches!(spawn_err, DriverError::Unstarted(_)));
    assert!(spawn_err
        .to_string()
        .contains("could not invoke the agent CLI:"));
}

fn run_claude_script_bounded(
    script: &str,
    prompt: String,
    workdir: String,
    probing: bool,
    timeout_msg: &str,
) -> Result<crate::adapters::Invocation, String> {
    let plan = LaunchPlan::cold(
        strings(&["sh", "-c", script]),
        TranscriptKind::ClaudeSession.label(),
        None,
    );
    helpers::run_bounded(Duration::from_secs(10), timeout_msg, move || {
        let mut hold = LaunchHold::new("claude", plan);
        let mut probe = ProbeAnswer::new(probing);
        run_claude_on_hold(
            &prompt,
            &workdir,
            crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
            &mut hold,
            &mut probe,
            &mut |_| {},
        )
    })
}

fn drive_fed_claude<R: BufRead>(
    cmd: Vec<String>,
    fed: FedChild,
    stdout: R,
) -> Result<crate::adapters::Invocation, DriverError> {
    let driver = ClaudeDriver::plain();
    let plan = LaunchPlan::cold(cmd, TranscriptKind::ClaudeSession.label(), None);
    let mut hold = LaunchHold::new("claude", plan);
    let mut probe = ProbeAnswer::new(false);
    let mut emit = |_: &Emitted| {};
    drive_fed(
        &driver,
        FedTarget {
            hold: &mut hold,
            bindings: &[],
            probe: &mut probe,
            emit: &mut emit,
        },
        HeldFold {
            state: 0usize,
            fold_row: count_and_classify,
            finish: |_, _, _| {},
        },
        fed,
        stdout,
    )
}

#[test]
fn run_held_on_drains_stderr_while_writing_large_prompt() {
    let _env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let script = r"dd if=/dev/zero bs=1024 count=256 2>/dev/null | tr '\0' 'E' >&2; cat >/dev/null";
    let invocation = run_claude_script_bounded(
        script,
        "P".repeat(262_144),
        dir.path().to_str().unwrap().to_string(),
        false,
        "spawn_fed_in deadlocked writing large prompt against chatty stderr",
    )
    .unwrap();
    assert_eq!(invocation.exit_code, 0);
    assert_eq!(invocation.stderr.len(), 262_144);
}

#[test]
fn run_held_on_large_prompt_completes_when_child_fills_stdout_before_reading_stdin() {
    let _env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let script = concat!(
        r"dd if=/dev/zero bs=1024 count=192 2>/dev/null | tr '\0' 'O'; printf '\n'; ",
        r#"n=$(wc -c | tr -d ' '); printf '{"type":"result","num_turns":%s}\n' "$n""#,
    );
    let prompt_bytes = 192 * 1024;
    let invocation = run_claude_script_bounded(
        script,
        "P".repeat(prompt_bytes),
        dir.path().to_str().unwrap().to_string(),
        false,
        "run_held_on deadlocked writing large prompt against large stdout",
    )
    .unwrap();
    assert_eq!(invocation.exit_code, 0);
    assert_eq!(
        invocation.session_meta.get("num_turns"),
        Some(&json!(prompt_bytes))
    );
}

fn large_prompt_env() -> (EnvGuard, tempfile::TempDir, String) {
    (
        EnvGuard::lock(),
        tempfile::tempdir().unwrap(),
        "P".repeat(262_144),
    )
}

#[test]
fn run_held_on_epipe_absorbs_refusal_bare_result_and_non_zero_exit() {
    let (_env, dir, large_prompt) = large_prompt_env();
    let workdir = dir.path().to_str().unwrap();

    // 1a. Refusal-only absorb arm (exit 0, not stopped, no result row).
    let refusal_zero =
        r#"printf '%s\n' '{"type":"rate_limit_event","message":"quota exceeded"}'; exit 0"#;
    let inv = run_claude_script_bounded(
        refusal_zero,
        large_prompt.clone(),
        workdir.to_string(),
        false,
        "refusal exit-0 timed out",
    )
    .unwrap();
    assert_eq!(inv.exit_code, 0);
    assert_eq!(
        inv.refusal.as_ref().map(|r| r.class()),
        Some(RefusalClass::RateLimit)
    );
    assert!(inv.refusal.unwrap().words().contains("quota exceeded"));

    // 1b. Realistic refusal exiting 1 without reading a large prompt.
    let refusal_one =
        r#"printf '%s\n' '{"type":"rate_limit_event","message":"quota exceeded"}'; exit 1"#;
    let inv = run_claude_script_bounded(
        refusal_one,
        large_prompt.clone(),
        workdir.to_string(),
        false,
        "refusal exit-1 timed out",
    )
    .unwrap();
    assert_eq!(inv.exit_code, 1);
    assert_eq!(
        inv.refusal.as_ref().map(|r| r.class()),
        Some(RefusalClass::RateLimit)
    );

    // 2. Result-row-only absorb arm: bare `{"type":"result"}` with empty
    //    `session_meta` and exit 0 absorbs BrokenPipe.
    let bare_result = r#"printf '%s\n' '{"type":"result"}'; exit 0"#;
    let inv = run_claude_script_bounded(
        bare_result,
        large_prompt.clone(),
        workdir.to_string(),
        false,
        "bare result row timed out",
    )
    .unwrap();
    assert_eq!(inv.exit_code, 0);
    assert!(inv.session_meta.get("num_turns").is_none());
    assert!(inv.session_meta.get("model").is_none());

    // 3. Concluded non-zero exit arm: child exits 3 with stderr and empty
    //    stdout without reading stdin — preserves exit 3 and stderr.
    let non_zero = r#"printf 'bad flag\n' >&2; exit 3"#;
    let inv = run_claude_script_bounded(
        non_zero,
        large_prompt.clone(),
        workdir.to_string(),
        false,
        "non-zero exit timed out",
    )
    .unwrap();
    assert_eq!(inv.exit_code, 3);
    assert_eq!(inv.stderr.trim(), "bad flag");
}

fn assert_reaped(pid: rustix::process::Pid) {
    assert_eq!(
        rustix::process::test_kill_process(pid),
        Err(rustix::io::Errno::SRCH),
        "child pid {pid:?} must be killed and reaped (neither alive nor zombie)"
    );
}

fn wait_for_pidfile(path: &std::path::Path) -> rustix::process::Pid {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(raw) = std::fs::read_to_string(path) {
            if let Ok(num) = raw.trim().parse::<i32>() {
                return rustix::process::Pid::from_raw(num).unwrap();
            }
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for pidfile {path:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Stage an executable shim via the crate's child-staged helper (#255) so
/// parallel tests never hit `ETXTBSY` on a freshly written script.
fn write_exec_script(dir: &std::path::Path, name: &str, body: &str) -> PathBuf {
    crate::adapters::tests::executable(dir, name, body)
}

struct DelayedFailingWrite(Duration, io::ErrorKind, &'static str);

impl Write for DelayedFailingWrite {
    fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        std::thread::sleep(self.0);
        Err(io::Error::new(self.1, self.2))
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct StepWriter {
    steps: std::collections::VecDeque<io::Result<usize>>,
}

impl Write for StepWriter {
    fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        self.steps.pop_front().unwrap_or(Ok(0))
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct WouldBlockThenEof(bool);

impl Read for WouldBlockThenEof {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        if !self.0 {
            self.0 = true;
            return Err(io::Error::from(io::ErrorKind::WouldBlock));
        }
        Ok(0)
    }
}

#[test]
fn run_held_on_epipe_probe_stop_settles_descendant_and_rejects_unabsorbed_exit_zero() {
    let (_env, dir, large_prompt) = large_prompt_env();
    let workdir = dir.path().to_str().unwrap();

    // 4a. Stopped-only absorb arm: probe answer stops child via SIGKILL.
    let plain_probe =
        r#"printf '%s\n' '{"type":"assistant","message":{"content":[]}}'; exec sleep 30"#;
    let plain_inv = run_claude_script_bounded(
        plain_probe,
        large_prompt.clone(),
        workdir.to_string(),
        true,
        "plain probe stop deadlocked with large prompt",
    )
    .unwrap();
    assert!(plain_inv.answer.is_some());

    // 4b. Bounded cancel+join when a descendant inherits stdin on probe stop.
    let probe_script = concat!(
        r"exec 3<&0; (sleep 2 <&3) & ",
        r#"printf '%s\n' '{"type":"assistant","message":{"content":[]}}'; "#,
        r"exec sleep 30",
    );
    let started = Instant::now();
    let probe_inv = run_claude_script_bounded(
        probe_script,
        large_prompt.clone(),
        workdir.to_string(),
        true,
        "probe stop deadlocked with descendant holding stdin",
    )
    .unwrap();
    assert!(probe_inv.answer.is_some());
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "probe stop waited for stdin descendant: {:?}",
        started.elapsed()
    );

    // 4c. Direct child emits result and exits 0 while a descendant holds stdin
    //     open for 5s (conclude with ObservedOutcome, not stopped): settles and
    //     cancels/joins promptly instead of hanging for the descendant's lifetime.
    let exit_descendant_ok = concat!(
        r"exec 3<&0; (sleep 5 <&3) >/dev/null 2>&1 & ",
        r#"printf '%s\n' '{"type":"result"}'; exit 0"#,
    );
    let started = Instant::now();
    let inv = run_claude_script_bounded(
        exit_descendant_ok,
        large_prompt.clone(),
        workdir.to_string(),
        false,
        "conclude(ObservedOutcome) hung on descendant holding stdin",
    )
    .unwrap();
    assert_eq!(inv.exit_code, 0);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "conclude(ObservedOutcome) waited for stdin descendant: {:?}",
        started.elapsed()
    );

    // 4d. Direct child emits nothing and exits 0 while a descendant holds stdin:
    //     settles promptly and fails closed as BrokenPipe (unabsorbed Empty).
    let exit_descendant_empty = r"exec 3<&0; (sleep 5 <&3) >/dev/null 2>&1 & exit 0";
    let started = Instant::now();
    let err = run_claude_script_bounded(
        exit_descendant_empty,
        large_prompt.clone(),
        workdir.to_string(),
        false,
        "conclude(Empty) hung on descendant holding stdin",
    )
    .err()
    .unwrap();
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(err.contains("could not write the prompt:"));
}

#[test]
fn run_held_on_epipe_rejects_unabsorbed_exit_zero() {
    let _env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let large_prompt = "P".repeat(262_144);

    // 5a. Negative control: empty stdout + exit 0 surfaces typed BrokenPipe.
    let closed_cli = write_exec_script(dir.path(), "closed-stdin-cli", "#!/bin/sh\nexec 0<&-\n");
    let driver = ClaudeDriver::plain();
    let seat = SeatArgv::parse_for(AdapterKind::Claude, &[]);
    let input = json!({"workdir": dir.path()});
    let closed_ctx = LaunchContext {
        services: crate::DriverServices::default(),
        bin: closed_cli.to_str().unwrap(),
        seat: &seat,
        prompt: &large_prompt,
        workdir,
        input: &input,
        session: None,
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
        idempotency_key: None,
    };
    let closed_plan = driver.plan_launch(&closed_ctx, false).unwrap();
    let mut closed_probe = ProbeAnswer::new(false);
    let mut noop_emit = |_: &Emitted| {};
    let mut no_stage = |_: &str| unreachable!();
    let mut run = DriverRun::new(&mut closed_probe, &mut noop_emit, &mut no_stage);
    let err = driver
        .execute(closed_plan, &closed_ctx, &mut run)
        .err()
        .unwrap();
    assert!(matches!(
        err,
        DriverError::Unstarted(Unstarted::Prompt(ref io_err))
            if io_err.kind() == io::ErrorKind::BrokenPipe
    ));

    // 5b. Negative control: `session_id`-only `system` row with exit 0 MUST NOT
    //     absorb BrokenPipe into a success with no result.
    let system_only = r#"printf '%s\n' '{"type":"system","session_id":"sess-1"}'; exit 0"#;
    let err = run_claude_script_bounded(
        system_only,
        large_prompt,
        workdir.to_string(),
        false,
        "system-only exit-0 timed out",
    )
    .err()
    .unwrap();
    assert!(err.contains("could not write the prompt:"));
}

#[test]
fn drive_fed_binds_stdout_drop_order_read_error_and_abort_settle() {
    let _env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap().to_string();

    // 1. Binds `drop(stdout)` BEFORE `fed.conclude`: child waits for `marker`
    //    written solely by `DropMarkerRead::drop` and exits 42 if missing.
    let drop_marker = dir.path().join("stdout-dropped");
    let wait_for_drop = strings(&[
        "sh",
        "-c",
        r#"i=0; while [ ! -f "$1" ] && [ $i -lt 50 ]; do sleep 0.01; i=$((i+1)); done; [ -f "$1" ] || exit 42"#,
        "--",
        drop_marker.to_str().unwrap(),
    ]);
    let fed = spawn_fed_in(&wait_for_drop, "", (&workdir, &[]), &[]).unwrap();
    let reader = DropMarkerRead {
        inner: Cursor::new(Vec::new()),
        marker: drop_marker,
    };
    let inv = drive_fed_claude(wait_for_drop, fed, reader).unwrap();
    assert_eq!(inv.exit_code, 0);

    // 2. Simulated stdout `io::Error` returns `DriverError::StdoutRead`, kills
    //    and reaps `exec sleep 30`, disarms the kill gate, and joins both threads.
    let sleeper_cmd = strings(&["sh", "-c", "exec sleep 30"]);
    let prompt_done = Arc::new(AtomicBool::new(false));
    let (stderr_cap, stderr_probe) = capture_settled_probe();
    let fed = spawn_fed_custom(
        &sleeper_cmd,
        &workdir,
        Some(stderr_cap),
        SlowWrite(Arc::clone(&prompt_done)),
        b"hi".to_vec(),
    );
    let pid = rustix::process::Pid::from_raw(i32::try_from(fed.child().id()).unwrap()).unwrap();
    let gate = fed.kill_gate();
    let read_err = drive_fed_claude(sleeper_cmd.clone(), fed, BufReader::new(FailingRead))
        .err()
        .unwrap();
    assert!(matches!(
        read_err,
        DriverError::StdoutRead(ref io_err) if io_err.kind() == io::ErrorKind::Other
    ));
    assert_eq!(
        read_err.to_string(),
        "could not read agent CLI output: broken stdout pipe"
    );
    assert_reaped(pid);
    assert!(!gate.is_armed());
    assert!(prompt_done.load(Ordering::SeqCst));
    stderr_probe.assert_settled();

    // 3a. Binds `Drop` on an unconcluded `FedChild` (unwind safety): kills and
    //     reaps child, disarms gate, and joins both background threads.
    let drop_prompt_done = Arc::new(AtomicBool::new(false));
    let (drop_stderr_cap, drop_stderr_probe) = capture_settled_probe();
    let fed = spawn_fed_custom(
        &sleeper_cmd,
        &workdir,
        Some(drop_stderr_cap),
        SlowWrite(Arc::clone(&drop_prompt_done)),
        b"hi".to_vec(),
    );
    let drop_pid =
        rustix::process::Pid::from_raw(i32::try_from(fed.child().id()).unwrap()).unwrap();
    let drop_gate = fed.kill_gate();
    drop(fed);
    assert_reaped(drop_pid);
    assert!(!drop_gate.is_armed());
    assert!(drop_prompt_done.load(Ordering::SeqCst));
    drop_stderr_probe.assert_settled();
}

#[test]
fn drive_fed_binds_cancelable_worker_pipe_join_and_retries() {
    // 3b. Direct kernel-level proof that cancelling/settling BOTH workers on
    //     open pipes actually exits and joins them (closing their pipe FDs)
    //     instead of detaching live worker threads.
    let (mut stdin_r, stdin_w) = std::io::pipe().unwrap();
    let started = Instant::now();
    assert!(settle_prompt_fd_for_test(stdin_w, vec![b'P'; 262_144]));
    assert!(started.elapsed() < Duration::from_secs(1));
    let mut drained = Vec::new();
    stdin_r.read_to_end(&mut drained).unwrap();
    assert!(!drained.is_empty() && drained.len() < 262_144);

    let (stderr_r, _stderr_w) = std::io::pipe().unwrap();
    let (worker_done, done) = std::sync::mpsc::channel();
    let cap = capture_fd_with(stderr_r, |job| {
        std::thread::Builder::new().spawn(move || {
            job();
            worker_done.send(()).unwrap();
        })
    })
    .unwrap();
    let started = Instant::now();
    let captured = cap.take(true);
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(matches!(captured.end(), StderrEnd::Incomplete));
    assert_eq!(done.try_recv(), Ok(()));

    // 3c. Covers retry branches (`Interrupted`, `WouldBlock`), `WriteZero`,
    //     cancel (`ready -> false`), and `WouldBlock` retry in stderr reader.
    let mut writer = StepWriter {
        steps: [
            Err(io::Error::from(io::ErrorKind::Interrupted)),
            Err(io::Error::from(io::ErrorKind::WouldBlock)),
            Ok(2),
        ]
        .into_iter()
        .collect(),
    };
    assert!(write_prompt_ready(&mut writer, b"ok", || WaitReady::Ready)
        .unwrap()
        .is_ok());
    let mut zero = StepWriter {
        steps: [Ok(0)].into_iter().collect(),
    };
    assert_eq!(
        write_prompt_ready(&mut zero, b"ok", || WaitReady::Ready)
            .unwrap()
            .unwrap_err()
            .kind(),
        io::ErrorKind::WriteZero
    );
    assert!(write_prompt_ready(io::sink(), b"ok", || WaitReady::Cancelled).is_none());
    assert_eq!(
        write_prompt_ready(io::sink(), b"ok", || {
            WaitReady::Error(io::Error::new(io::ErrorKind::OutOfMemory, "poll enomem"))
        })
        .unwrap()
        .unwrap_err()
        .kind(),
        io::ErrorKind::OutOfMemory
    );
    let cap = capture_reader(WouldBlockThenEof(false)).take(false);
    assert!(matches!(cap.end(), StderrEnd::Eof));
}

fn sleeper_env() -> (EnvGuard, tempfile::TempDir, String, Vec<String>) {
    let env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap().to_string();
    (env, dir, workdir, strings(&["sh", "-c", "exec sleep 30"]))
}

fn fed_pid(fed: &FedChild) -> rustix::process::Pid {
    rustix::process::Pid::from_raw(i32::try_from(fed.child().id()).unwrap()).unwrap()
}

fn drive_fatal_prompt(
    cmd: Vec<String>,
    mut fed: FedChild,
) -> (
    DriverError,
    Duration,
    rustix::process::Pid,
    crate::adapters::spawn::ChildKillGate,
) {
    let pid = fed_pid(&fed);
    let gate = fed.kill_gate();
    let live_stdout = BufReader::new(fed.take_stdout());
    let started = Instant::now();
    let err = drive_fed_claude(cmd, fed, live_stdout).err().unwrap();
    (err, started.elapsed(), pid, gate)
}

#[test]
fn drive_fed_binds_fatal_prompt_kill_thread_spawn_error_and_wait_failure_settle() {
    let (_env, _dir, workdir, sleeper_cmd) = sleeper_env();

    // 4a. Fatal non-`BrokenPipe` prompt error unblocks a live child holding
    //     stdout open (`exec sleep 30`), reaps it, disarms gate, and joins stderr.
    let (stderr_cap, stderr_probe) = capture_settled_probe();
    let fed = spawn_fed_custom(
        &sleeper_cmd,
        &workdir,
        Some(stderr_cap),
        FailingWrite(io::ErrorKind::PermissionDenied, "stdin denied"),
        b"hi".to_vec(),
    );
    let (prompt_err, elapsed, pid, gate) = drive_fatal_prompt(sleeper_cmd.clone(), fed);
    assert!(
        elapsed < Duration::from_secs(5),
        "fatal prompt error waited on sleeping child: {elapsed:?}"
    );
    assert!(matches!(
        prompt_err,
        DriverError::Unstarted(Unstarted::Prompt(ref io_err))
            if io_err.kind() == io::ErrorKind::PermissionDenied
    ));
    assert_eq!(
        prompt_err.to_string(),
        "could not write the prompt: stdin denied"
    );
    assert_reaped(pid);
    assert!(!gate.is_armed());
    stderr_probe.assert_settled();

    // 4b. Child closes stdout immediately then sleeps 30s; delayed fatal prompt
    //     error arriving DURING `conclude`'s wait still kills it via `ChildKillGate`
    //     because `conclude` uses `waitid(WNOWAIT)` before disarming and reaping.
    let close_stdout_sleep = strings(&["sh", "-c", "exec 1>&-; exec sleep 30"]);
    let fed = spawn_fed_custom(
        &close_stdout_sleep,
        &workdir,
        None,
        DelayedFailingWrite(
            Duration::from_millis(50),
            io::ErrorKind::PermissionDenied,
            "late stdin denied",
        ),
        b"hi".to_vec(),
    );
    let (err, elapsed, pid, gate) = drive_fatal_prompt(close_stdout_sleep, fed);
    assert!(
        elapsed < Duration::from_secs(1),
        "late fatal prompt error waited on sleeping child after stdout EOF: {elapsed:?}"
    );
    assert!(matches!(
        err,
        DriverError::Unstarted(Unstarted::Prompt(ref io_err))
            if io_err.kind() == io::ErrorKind::PermissionDenied
    ));
    assert_reaped(pid);
    assert!(!gate.is_armed());
}

#[test]
fn drive_fed_binds_kill_gate_disarm_and_non_brokenpipe_refusal() {
    let (_env, _dir, workdir, sleeper_cmd) = sleeper_env();

    // 4c. Directly binds `ChildKillGate::disarm`: disarming prevents `kill()`
    //     from signalling a live child (`exec sleep 30`).
    let fed = spawn_fed_in(&sleeper_cmd, "", (&workdir, &[]), &[]).unwrap();
    let pid = fed_pid(&fed);
    let gate = fed.kill_gate();
    assert!(gate.is_armed());
    gate.disarm_for_test();
    assert!(!gate.is_armed());
    gate.kill_for_test();
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(
        rustix::process::test_kill_process(pid),
        Ok(()),
        "disarmed ChildKillGate must not kill live child"
    );
    fed.abort();
    assert_reaped(pid);

    // 4d. Non-`BrokenPipe` prompt error is NEVER absorbed even when stdout
    //     observed a refusal row and the child exited non-zero (`absorb_epipe == true`).
    let refusal_cmd = strings(&[
        "sh",
        "-c",
        r#"printf '%s\n' '{"type":"rate_limit_event","message":"quota exceeded"}'; exit 1"#,
    ]);
    let mut fed = spawn_fed_custom(
        &refusal_cmd,
        &workdir,
        None,
        DelayedFailingWrite(
            Duration::from_millis(40),
            io::ErrorKind::PermissionDenied,
            "stdin denied",
        ),
        b"hi".to_vec(),
    );
    let stdout = BufReader::new(fed.take_stdout());
    let prompt_err = drive_fed_claude(refusal_cmd, fed, stdout).err().unwrap();
    assert!(matches!(
        prompt_err,
        DriverError::Unstarted(Unstarted::Prompt(ref io_err))
            if io_err.kind() == io::ErrorKind::PermissionDenied
    ));
}

fn assert_prompt_spawn_failure_settles_stderr(dir: &std::path::Path, workdir: &str) {
    let prompt_pidfile = dir.join("prompt-fail.pid");
    let holder_pidfile = dir.join("prompt-holder.pid");
    let prompt_fail_cmd = strings(&[
        "sh",
        "-c",
        r#"sleep 30 </dev/null >/dev/null 2>&2 & printf '%s\n' "$!" > "$2"; printf '%s\n' $$ > "$1"; exec sleep 30"#,
        "--",
        prompt_pidfile.to_str().unwrap(),
        holder_pidfile.to_str().unwrap(),
    ]);
    let stderr_joined = Arc::new(AtomicBool::new(false));
    let stderr_flag = Arc::clone(&stderr_joined);
    let mut prompt_pid = None;
    let mut holder_guard = StderrHolderGuard { pid: None };
    let mut err_at = None;
    let spawn_err = spawn_fed_with_spawners(
        &prompt_fail_cmd,
        "hi",
        (workdir, &[]),
        &[],
        move |job| spawn_tracked_stderr_thread(stderr_flag, job),
        |_| {
            prompt_pid = Some(wait_for_pidfile(&prompt_pidfile));
            holder_guard.pid = Some(wait_for_pidfile(&holder_pidfile));
            err_at = Some(Instant::now());
            Err(io::Error::new(io::ErrorKind::WouldBlock, "thread limit"))
        },
    )
    .err()
    .unwrap();
    let settle_elapsed = err_at.unwrap().elapsed();
    drop(holder_guard);
    assert!(
        settle_elapsed < Duration::from_secs(5),
        "prompt-thread startup failure waited on stderr holder: {settle_elapsed:?}"
    );
    assert!(matches!(
        spawn_err,
        Unstarted::Prompt(ref io_err) if io_err.kind() == io::ErrorKind::WouldBlock
    ));
    assert_reaped(prompt_pid.unwrap());
    assert!(
        stderr_joined.load(Ordering::SeqCst),
        "prompt-thread startup failure must settle and join stderr before returning"
    );
}

#[test]
fn drive_fed_binds_fallible_thread_spawn_and_wait_failure_settle() {
    let _env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap().to_string();

    // 5a. Binds fallible stderr-thread startup: kills and reaps live child and
    //     returns typed `Unstarted::Stderr` instead of panicking.
    let stderr_pidfile = dir.path().join("stderr-fail.pid");
    let stderr_fail_cmd = strings(&[
        "sh",
        "-c",
        r#"printf '%s\n' $$ > "$1"; exec sleep 30"#,
        "--",
        stderr_pidfile.to_str().unwrap(),
    ]);
    let mut observed_pid = None;
    let err = spawn_fed_with_spawners(
        &stderr_fail_cmd,
        "hi",
        (&workdir, &[]),
        &[],
        |_| {
            observed_pid = Some(wait_for_pidfile(&stderr_pidfile));
            Err(io::Error::new(io::ErrorKind::WouldBlock, "stderr limit"))
        },
        |_| unreachable!(),
    )
    .err()
    .unwrap();
    assert!(matches!(
        err,
        Unstarted::Stderr(ref io_err) if io_err.kind() == io::ErrorKind::WouldBlock
    ));
    assert_eq!(
        err.to_string(),
        "could not capture agent CLI stderr: stderr limit"
    );
    assert_reaped(observed_pid.unwrap());

    // 5b. Binds prompt-thread startup failure: kills/reaps live child AND
    //     boundedly settles/joins the already-started stderr reader even while
    //     a background descendant still holds stderr open.
    assert_prompt_spawn_failure_settles_stderr(dir.path(), &workdir);

    // 6. Binds `FedChild::conclude` wait-failure path joining BOTH prompt and
    //    stderr threads and disarming the kill gate.
    let wait_prompt_done = Arc::new(AtomicBool::new(false));
    let (wait_stderr_cap, wait_stderr_probe) = capture_settled_probe();
    let quick_cmd = strings(&["sh", "-c", "exit 0"]);
    let fed = spawn_fed_custom(
        &quick_cmd,
        &workdir,
        Some(wait_stderr_cap),
        SlowWrite(Arc::clone(&wait_prompt_done)),
        b"hi".to_vec(),
    );
    let gate = fed.kill_gate();
    let pid = rustix::process::Pid::from_raw(i32::try_from(fed.child().id()).unwrap()).unwrap();
    assert!(
        rustix::process::waitpid(Some(pid), rustix::process::WaitOptions::empty())
            .unwrap()
            .is_some()
    );
    let wait_err = fed.conclude(FoldDisposition::Empty).err().unwrap();
    assert!(matches!(wait_err, ConcludeError::Unconcluded(_)));
    assert!(!gate.is_armed());
    assert!(wait_prompt_done.load(Ordering::SeqCst));
    wait_stderr_probe.assert_settled();
}

#[test]
fn legacy_harnesses_feed_concurrently_and_bind_uniform_epipe_disposition() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let large_prompt = "P".repeat(262_144);

    // --- Codex ---
    // 1a. Large stdout (192 KiB) before reading 192 KiB prompt completes cleanly.
    let codex_fill = write_exec_script(
        dir.path(),
        "codex-fill",
        concat!(
            "#!/bin/sh\n",
            "dd if=/dev/zero bs=1024 count=192 2>/dev/null | tr '\\0' 'O'\n",
            "printf '\\n'\n",
            "cat >/dev/null\n",
            "printf '%s\\n' '{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":1,\"output_tokens\":1}}'\n",
        ),
    );
    env.set("BROKKR_CODEX_BIN", codex_fill.to_str().unwrap());
    let workdir_owned = workdir.to_string();
    let inv = helpers::run_bounded(
        Duration::from_secs(10),
        "CodexDriver deadlocked writing large prompt against large stdout",
        move || {
            invoke(
                AdapterKind::Codex,
                &[],
                &"P".repeat(192 * 1024),
                &json!({"workdir": workdir_owned}),
                None,
                &[],
                &mut |_| {},
            )
            .unwrap()
        },
    );
    assert_eq!(inv.exit_code, 0);

    // 1b. Codex exit 0 with `turn.completed` (and no `turn.started`) absorbs
    //     BrokenPipe via `FoldDisposition::ObservedOutcome`.
    let codex_done_zero = write_exec_script(
        dir.path(),
        "codex-done-zero",
        "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":1,\"output_tokens\":1}}'\nexit 0\n",
    );
    env.set("BROKKR_CODEX_BIN", codex_done_zero.to_str().unwrap());
    let inv = invoke_large_prompt(AdapterKind::Codex, &[], &large_prompt, workdir).unwrap();
    assert_eq!(inv.exit_code, 0);

    // 1c. Codex exit 0 with typed refusal absorbs BrokenPipe (binds refusal arm
    //     without non-zero exit masking it).
    let codex_refuse_zero = write_exec_script(
        dir.path(),
        "codex-refuse-zero",
        "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"error\",\"status\":429,\"codex_error_info\":\"usage_limit_exceeded\",\"message\":\"usage limit\"}'\nexit 0\n",
    );
    env.set("BROKKR_CODEX_BIN", codex_refuse_zero.to_str().unwrap());
    let inv = invoke_large_prompt(AdapterKind::Codex, &[], &large_prompt, workdir).unwrap();
    assert_eq!(inv.exit_code, 0);
    assert_eq!(
        inv.refusal.as_ref().map(|r| r.class()),
        Some(RefusalClass::RateLimit)
    );

    // 1d. Codex negative control: `thread.started` only + exit 0 surfaces BrokenPipe.
    let codex_empty = write_exec_script(
        dir.path(),
        "codex-empty",
        "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"t-1\"}'\nexit 0\n",
    );
    env.set("BROKKR_CODEX_BIN", codex_empty.to_str().unwrap());
    let err = invoke_large_prompt(AdapterKind::Codex, &[], &large_prompt, workdir)
        .err()
        .unwrap();
    assert!(err.contains("could not write the prompt:"));
}

fn invoke_large_prompt(
    kind: AdapterKind,
    extra: &[String],
    prompt: &str,
    workdir: &str,
) -> Result<crate::adapters::Invocation, String> {
    invoke(
        kind,
        extra,
        prompt,
        &json!({"workdir": workdir}),
        None,
        &[],
        &mut |_| {},
    )
}

#[test]
fn legacy_qoder_binds_uniform_epipe_disposition() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let large_prompt = "P".repeat(262_144);

    // --- Qoder ---
    let qoder_extra = strings(&["-m", "qoder-pin"]);
    // 2a. Qoder exit 0 with matching `init` + `result` row (`num_turns: 1`, NO
    //     `assistant` row) absorbs BrokenPipe and preserves the folded result.
    let qoder_result_only = write_exec_script(
        dir.path(),
        "qoder-result-only",
        concat!(
            "#!/bin/sh\n",
            "printf '%s\\n' '{\"type\":\"system\",\"subtype\":\"init\",\"model\":\"qoder-pin\"}'\n",
            "printf '%s\\n' '{\"type\":\"result\",\"num_turns\":1,\"usage\":{\"input_tokens\":5,\"output_tokens\":2}}'\n",
            "exit 0\n",
        ),
    );
    env.set("BROKKR_QODER_BIN", qoder_result_only.to_str().unwrap());
    let inv =
        invoke_large_prompt(AdapterKind::Qoder, &qoder_extra, &large_prompt, workdir).unwrap();
    assert_eq!(inv.exit_code, 0);
    assert_eq!(inv.session_meta.get("num_turns"), Some(&json!(1)));

    // 2b. Qoder negative control: `init` only + exit 0 surfaces BrokenPipe.
    let qoder_init_only = write_exec_script(
        dir.path(),
        "qoder-init-only",
        "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"system\",\"subtype\":\"init\",\"model\":\"qoder-pin\"}'\nexit 0\n",
    );
    env.set("BROKKR_QODER_BIN", qoder_init_only.to_str().unwrap());
    let err = invoke_large_prompt(AdapterKind::Qoder, &qoder_extra, &large_prompt, workdir)
        .err()
        .unwrap();
    assert!(err.contains("could not write the prompt:"));
}

#[test]
fn legacy_agy_binds_uniform_epipe_disposition() {
    let mut env = EnvGuard::lock();
    let dir = crate::adapters::agy::tests::workspace_tempdir();
    let workdir = dir.path().to_str().unwrap();
    let large_prompt = "P".repeat(262_144);

    // --- Agy ---
    let agy_home = dir.path().join("agy-home");
    let agy_auth = agy_home.join(".gemini/antigravity-cli");
    std::fs::create_dir_all(&agy_auth).unwrap();
    std::fs::write(agy_auth.join("antigravity-oauth-token"), "token").unwrap();
    env.set("HOME", agy_home.to_str().unwrap());
    let agy_extra = strings(&["--model", "agy-pin"]);
    let agy_result_path = dir.path().join("agy-result.json");
    std::fs::write(&agy_result_path, r#"{"result":"complete"}"#).unwrap();
    let agy_input = json!({"workdir": workdir, "result_path": agy_result_path});

    // 3a. Agy exit 0 with `init` + `step_update` + `SUCCESS` `result` absorbs
    //     BrokenPipe and preserves the folded answer.
    let agy_success = write_exec_script(
        dir.path(),
        "agy-success",
        concat!(
            "#!/bin/sh\n",
            "printf '%s\\n' '{\"event\":\"init\",\"init\":{\"model\":\"agy-pin\"}}'\n",
            "printf '%s\\n' '{\"event\":\"step_update\",\"step_update\":{\"step_type\":\"AGENT_RESPONSE\",\"state\":\"DONE\"}}'\n",
            "printf '%s\\n' '{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"done\"}}'\n",
            "exit 0\n",
        ),
    );
    env.set("BROKKR_AGY_BIN", agy_success.to_str().unwrap());
    let inv = invoke(
        AdapterKind::Agy,
        &agy_extra,
        &large_prompt,
        &agy_input,
        None,
        &[],
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(inv.exit_code, 0);
    assert_eq!(inv.answer, Some(json!("done")));

    // 3b. Agy exit 0 with `init` + `SIGNED_OUT` `result` absorbs BrokenPipe and
    //     preserves its typed Auth refusal.
    let agy_signed_out = write_exec_script(
        dir.path(),
        "agy-signed-out",
        concat!(
            "#!/bin/sh\n",
            "printf '%s\\n' '{\"event\":\"init\",\"init\":{\"model\":\"agy-pin\"}}'\n",
            "printf '%s\\n' '{\"event\":\"result\",\"result\":{\"status\":\"ERROR\",\"error\":\"authentication failed or timed out\"}}'\n",
            "exit 0\n",
        ),
    );
    env.set("BROKKR_AGY_BIN", agy_signed_out.to_str().unwrap());
    let inv = invoke_large_prompt(AdapterKind::Agy, &agy_extra, &large_prompt, workdir).unwrap();
    assert_eq!(inv.exit_code, 0);
    assert_eq!(
        inv.refusal.as_ref().map(|r| r.class()),
        Some(RefusalClass::Other)
    );

    // 3c. Agy negative control: `init` only + exit 0 surfaces BrokenPipe.
    let agy_init_only = write_exec_script(
        dir.path(),
        "agy-init-only",
        "#!/bin/sh\nprintf '%s\\n' '{\"event\":\"init\",\"init\":{\"model\":\"agy-pin\"}}'\nexit 0\n",
    );
    env.set("BROKKR_AGY_BIN", agy_init_only.to_str().unwrap());
    let err = invoke_large_prompt(AdapterKind::Agy, &agy_extra, &large_prompt, workdir)
        .err()
        .unwrap();
    assert!(err.contains("could not write the prompt:"));
}

type DispatchCase = (
    AdapterKind,
    Override,
    &'static str,
    &'static str,
    bool,
    bool,
    (&'static str, &'static str),
);

const DISPATCH_CASES: &[DispatchCase] = &[
    (
        AdapterKind::Claude,
        Override::ClaudeBin,
        "claude-code",
        "claude",
        true,
        true,
        (MODEL_NOT_REPORTED, EFFORT_NOT_REPORTED),
    ),
    (
        AdapterKind::Lanetally,
        Override::LanetallyBin,
        "claude-lanetally",
        "lanetally",
        true,
        true,
        (MODEL_NOT_REPORTED, EFFORT_NOT_REPORTED),
    ),
    (
        AdapterKind::Exec,
        Override::ExecName,
        "exec",
        "exec",
        false,
        false,
        (MODEL_NOT_APPLICABLE, EFFORT_NOT_APPLICABLE),
    ),
    (
        AdapterKind::Codex,
        Override::CodexBin,
        "codex",
        "codex",
        true,
        true,
        (MODEL_NOT_REPORTED, EFFORT_NOT_REPORTED),
    ),
    (
        AdapterKind::Dsh,
        Override::DshBin,
        "deepseek-harness",
        "dsh",
        true,
        true,
        (MODEL_NOT_REPORTED, EFFORT_NOT_REPORTED),
    ),
    (
        AdapterKind::Qoder,
        Override::QoderBin,
        "qoder-cli",
        "qoder",
        true,
        false,
        (MODEL_NOT_REPORTED, EFFORT_NOT_REPORTED),
    ),
    (
        AdapterKind::Opencode,
        Override::OpencodeBin,
        "opencode-cli",
        "opencode",
        true,
        false,
        (MODEL_NOT_REPORTED, EFFORT_NOT_REPORTED),
    ),
    (
        AdapterKind::Agy,
        Override::AgyBin,
        "agy-cli",
        "agy",
        true,
        false,
        (MODEL_NOT_REPORTED, EFFORT_NOT_REPORTED),
    ),
    (
        AdapterKind::Pi,
        Override::PiBin,
        "pi",
        "pi",
        true,
        false,
        (MODEL_NOT_REPORTED, EFFORT_NOT_REPORTED),
    ),
    (
        AdapterKind::Grok,
        Override::GrokBin,
        "grok-cli",
        "grok",
        true,
        false,
        (MODEL_NOT_REPORTED, EFFORT_NOT_REPORTED),
    ),
    (
        AdapterKind::Muse,
        Override::MuseBin,
        "muse-code",
        "muse",
        true,
        false,
        (MODEL_NOT_REPORTED, EFFORT_NOT_REPORTED),
    ),
    (
        AdapterKind::Vibe,
        Override::VibeBin,
        "vibe-cli",
        "vibe",
        true,
        false,
        (MODEL_NOT_REPORTED, EFFORT_NOT_REPORTED),
    ),
];

#[test]
fn all_drivers_cover_driver_dispatch_methods_exhaustively() {
    assert_eq!(DISPATCH_CASES.len(), AdapterKind::ALL.len());
    for kind in AdapterKind::ALL {
        assert_eq!(
            DISPATCH_CASES.iter().filter(|case| case.0 == *kind).count(),
            1
        );
    }
    let noop = json!({"type": "noop"});
    let noop_row = Row::new(&noop, &[]);
    for &(kind, ov, name, prov, resumes, probes, sentinels) in DISPATCH_CASES {
        let driver = Driver::of(kind);
        assert_eq!(driver.binary_override(), ov, "{kind:?}");
        assert_eq!(driver.driver_name(), name, "{kind:?}");
        assert_eq!(driver.provider_name(), prov, "{kind:?}");
        assert_eq!(driver.supports_resume(), resumes, "{kind:?}");
        assert_eq!(driver.advertises_probe(), probes, "{kind:?}");
        assert_eq!(driver.default_sentinels(), sentinels, "{kind:?}");
        assert!(!driver.is_probe_answer(&noop_row), "{kind:?}");
        assert_eq!(driver.classify_refusal(&noop_row), None, "{kind:?}");
    }
}

#[test]
fn dispatch_routes_positive_probes_and_refusals() {
    let claude = json!({"type": "assistant", "message": {"content": []}});
    let codex = json!({"type": "item.completed", "item": {"type": "agent_message"}});
    let dsh = json!({"type": "assistant/message"});
    let rate_limit = json!({"type": "rate_limit_event", "message": "quota exceeded"});
    let error = json!({"type": "error", "message": "failed"});
    let quota = json!({"data": {"reason": {"kind": "error", "error": {"status": 429}}}});

    for &kind in AdapterKind::ALL {
        let driver = Driver::of(kind);
        let claude_family = matches!(kind, AdapterKind::Claude | AdapterKind::Lanetally);
        for (event, expected) in [
            (&claude, claude_family),
            (&codex, kind == AdapterKind::Codex),
            (&dsh, kind == AdapterKind::Dsh),
        ] {
            assert_eq!(
                driver.is_probe_answer(&Row::new(event, &[])),
                expected,
                "{kind:?} {event}"
            );
        }
        for (event, expected) in [
            (
                &rate_limit,
                (claude_family || kind == AdapterKind::Qoder).then_some(RefusalClass::RateLimit),
            ),
            (
                &error,
                (kind == AdapterKind::Codex).then_some(RefusalClass::Other),
            ),
            (
                &quota,
                (kind == AdapterKind::Dsh).then_some(RefusalClass::RateLimit),
            ),
        ] {
            assert_eq!(
                driver
                    .classify_refusal(&Row::new(event, &[]))
                    .map(|r| r.class()),
                expected,
                "{kind:?} {event}"
            );
        }
    }
}

#[test]
fn pi_dispatch_does_not_classify_a_claude_refusal() {
    let event = json!({"type": "rate_limit_event", "message": "quota exceeded"});
    let row = Row::new(&event, &[]);
    assert_eq!(Driver::of(AdapterKind::Pi).classify_refusal(&row), None);
}

#[test]
fn pi_dispatch_does_not_recognize_a_probe_answer() {
    let event = json!({"type": "assistant", "message": {"content": []}});
    let row = Row::new(&event, &[]);
    assert!(!Driver::of(AdapterKind::Pi).is_probe_answer(&row));
}

#[test]
fn wait_then_reap_disarms_kill_gate_before_wait_on_ok_and_non_eintr_error() {
    // EINTR retries while keeping the kill gate armed; Ok(true) disarms before reap.
    let gate = armed_kill_gate_for_test();
    let mut calls = 0usize;
    let reaped = wait_then_reap_for_test(
        &gate,
        || {
            calls += 1;
            assert!(gate.is_armed(), "disarmed prematurely on call {calls}");
            if calls < 3 {
                Err(rustix::io::Errno::INTR)
            } else {
                Ok(true)
            }
        },
        || {
            assert!(!gate.is_armed(), "kill gate still armed when reap runs");
            42
        },
    );
    assert_eq!((calls, reaped, gate.is_armed()), (3, 42, false));

    // Non-EINTR error disarms BEFORE reap runs so a reaped PID is never killed.
    let err_gate = armed_kill_gate_for_test();
    let mut err_calls = 0usize;
    let err_reaped = wait_then_reap_for_test(
        &err_gate,
        || {
            err_calls += 1;
            assert!(err_gate.is_armed());
            Err(rustix::io::Errno::INVAL)
        },
        || {
            assert!(
                !err_gate.is_armed(),
                "kill gate must be disarmed before child.wait() on non-EINTR waitid error"
            );
            7
        },
    );
    assert_eq!((err_calls, err_reaped, err_gate.is_armed()), (1, 7, false));

    // Ok(false) also disarms BEFORE reap runs.
    let false_gate = armed_kill_gate_for_test();
    wait_then_reap_for_test(
        &false_gate,
        || Ok(false),
        || assert!(!false_gate.is_armed()),
    );
}

#[test]
fn wait_ready_distinguishes_ready_cancelled_and_poll_error_and_kills_on_prompt_error() {
    let mut calls = 0usize;
    let ready = wait_ready_for_test(10, libc::POLLIN, 11, |fds| {
        calls += 1;
        match calls {
            1 => (0, io::Error::other("timeout")),
            2 => (-1, io::Error::from(io::ErrorKind::Interrupted)),
            _ => {
                fds[0].revents = libc::POLLIN;
                fds[1].revents = 0;
                (1, io::Error::other("ready"))
            }
        }
    });
    assert!(matches!(ready, WaitReady::Ready));
    assert_eq!(calls, 3);

    let mut cancel_calls = 0usize;
    let cancelled = wait_ready_for_test(10, libc::POLLIN, 11, |fds| {
        cancel_calls += 1;
        if cancel_calls == 1 {
            (-1, io::Error::from(io::ErrorKind::Interrupted))
        } else {
            fds[1].revents = libc::POLLHUP;
            (1, io::Error::other("hup"))
        }
    });
    assert!(matches!(cancelled, WaitReady::Cancelled));
    assert_eq!(cancel_calls, 2);

    let mut err_calls = 0usize;
    let errored = wait_ready_for_test(10, libc::POLLIN, 11, |_| {
        err_calls += 1;
        (-1, io::Error::new(io::ErrorKind::InvalidInput, "einval"))
    });
    assert!(matches!(errored, WaitReady::Error(err) if err.kind() == io::ErrorKind::InvalidInput));
    assert_eq!(err_calls, 1);

    // A WaitReady::Error on the prompt writer records a fatal prompt error and
    // fires the child kill gate (immediately killing a sleeping child, and never
    // absorbed even on ObservedOutcome + exit 0).
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let survived = dir.path().join("survived");
    let sleeper = write_exec_script(
        dir.path(),
        "sleeper",
        &format!(
            "#!/bin/sh
sleep 2
touch '{}'
",
            survived.display()
        ),
    );
    let spawn_enomem = |bin: &std::path::Path| {
        spawn_fed_custom_ready(
            &[bin.to_string_lossy().into_owned()],
            workdir,
            None,
            io::sink(),
            b"truncated-prompt".to_vec(),
            || WaitReady::Error(io::Error::new(io::ErrorKind::OutOfMemory, "poll enomem")),
        )
    };
    let fed = spawn_enomem(&sleeper);
    let err = fed.conclude(FoldDisposition::Empty).err().unwrap();
    assert!(
        matches!(err, ConcludeError::Unstarted(Unstarted::Prompt(ref e)) if e.kind() == io::ErrorKind::OutOfMemory),
        "{err:?}"
    );
    assert!(!survived.exists(), "prompt poll error must kill child");

    let clean = write_exec_script(
        dir.path(),
        "clean",
        "#!/bin/sh
exit 0
",
    );
    let fed_obs = spawn_enomem(&clean);
    let err_obs = fed_obs
        .conclude(FoldDisposition::ObservedOutcome)
        .err()
        .unwrap();
    assert!(
        matches!(err_obs, ConcludeError::Unstarted(Unstarted::Prompt(ref e)) if e.kind() == io::ErrorKind::OutOfMemory),
        "{err_obs:?}"
    );
}

#[test]
#[should_panic(expected = "missing kept rejoin standing")]
fn a_kept_rule_requires_a_descriptor_standing() {
    use brokkr_protocol::DeclaredTranscriptKind;

    let driver = AdapterKind::Pi;
    let kind = DeclaredTranscriptKind::PiSession;
    let version = "1.2.3";
    let rule = super::kept_rejoin::Rule::kept(driver, kind.clone(), version);
    assert_eq!(Some(rule.standing), driver.kept_rejoin_standing());
    super::kept_rejoin::Rule::kept(AdapterKind::Exec, kind, version);
}

#[test]
fn opencode_attempt_deadline_uses_shared_watchdog_instant_and_fixed_reserve() {
    use std::time::Duration;

    use brokkr_protocol::adapter_data::ATTEMPT_DEADLINE_MONO_MS;
    use brokkr_protocol::process::{DriverProcess, MonoInstant, SpawnEnv};
    use serde_json::json;

    use super::opencode::{attempt_deadline_from_input, usable_deadline, WATCHDOG_RESERVE};

    assert_eq!(WATCHDOG_RESERVE, Duration::from_millis(500));

    let now = MonoInstant::from_millis(10_000);
    // 10 s attempt with 8.8 s elapsed (1.2 s left): export gets 700 ms (1200 ms - 500 ms reserve).
    let watchdog = now.saturating_add(Duration::from_millis(1_200));
    assert_eq!(
        usable_deadline(watchdog).saturating_duration_since(now),
        Duration::from_millis(700)
    );
    // Fresh 10 s attempt: export gets everything before the 500 ms reserve (9.5 s).
    assert_eq!(
        usable_deadline(now.saturating_add(Duration::from_secs(10))).saturating_duration_since(now),
        Duration::from_millis(9_500)
    );
    // Less than the reserve remaining yields zero remaining past `now`.
    assert_eq!(
        usable_deadline(now.saturating_add(Duration::from_millis(400)))
            .saturating_duration_since(now),
        Duration::ZERO
    );
    assert_eq!(
        usable_deadline(now).saturating_duration_since(now),
        Duration::ZERO
    );

    // Input decoding: absent or non-u64 values yield None; valid monotonic ms
    // decodes directly on CLOCK_MONOTONIC without sampling any clock or clamping.
    assert_eq!(attempt_deadline_from_input(&json!({})), None);
    assert_eq!(
        attempt_deadline_from_input(&json!({ATTEMPT_DEADLINE_MONO_MS: "2000"})),
        None
    );
    assert_eq!(
        attempt_deadline_from_input(&json!({ATTEMPT_DEADLINE_MONO_MS: -5})),
        None
    );
    let dir = tempfile::tempdir().unwrap();
    let eight_days = Duration::from_secs(8 * 24 * 60 * 60);
    let proc = DriverProcess::spawn(
        &["true".into()],
        dir.path(),
        Some(eight_days),
        &SpawnEnv::Inherit,
    )
    .unwrap();
    let encoded = proc.deadline_mono_ms().expect("armed 8-day deadline");
    let input = json!({ATTEMPT_DEADLINE_MONO_MS: encoded});
    let first = attempt_deadline_from_input(&input).expect("8-day deadline must decode");
    std::thread::sleep(Duration::from_millis(30));
    let second = attempt_deadline_from_input(&input).expect("re-decode across pause");
    drop(proc.run_attempt("test", "e", "a", "work", json!({}), |_| {}));
    // G1: Decoding across a pause leaves the exact same CLOCK_MONOTONIC instant.
    assert_eq!(first, second);
    assert_eq!(
        first,
        MonoInstant::from_millis(encoded).saturating_sub(WATCHDOG_RESERVE)
    );
    // G2: An 8-day authored timeout is not clamped to 7 days.
    assert!(
        first.saturating_duration_since(MonoInstant::now())
            > Duration::from_secs(7 * 24 * 60 * 60 + 23 * 60 * 60),
        "8-day deadline was clamped below 8 days: {first:?}"
    );
}
