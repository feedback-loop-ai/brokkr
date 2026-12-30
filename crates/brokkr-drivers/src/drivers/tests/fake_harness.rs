//! Fake fifth-harness locality proof test (decision 0133 ruling 7;
//! decision 0075 ruling 1; `#347` Slice 3).
//!
//! Proves a self-contained new [`HarnessDriver`] can be wired end-to-end —
//! argv planning via [`SeatArgv`] + [`ArgvBuilder`], concurrent large-prompt
//! feeding, live JSONL streaming fold, probe early-stop, pre-session refusal
//! classification, and secret masking across both stdout rows and stderr —
//! entirely within one module under `drivers/` with zero edits outside it.

use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use super::helpers::{executable, launch_ctx, run_bounded, run_with, shell_quote, strings};
use crate::adapter_data::{AdapterKind, TranscriptKind};
use crate::adapters::row::Row;
use crate::adapters::step::{Emitted, Step};
use crate::adapters::tests::binding;
use crate::adapters::{Invocation, LaunchPlan, EFFORT_NOT_REPORTED, MODEL_NOT_REPORTED};
use crate::drivers::{
    run_held, ArgvBuilder, Driver, DriverError, DriverRun, HarnessDriver, HeldFold, HeldLaunch,
    LaunchContext, RefusalClassifier, RowOutcome, SeatArgv,
};
use crate::overrides::Override;
use crate::{PreSessionRefusal, RefusalClass};

/// A self-contained fifth harness living solely in this test module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FakeHarnessDriver;

#[derive(Default)]
struct FakeFoldState {
    answers: u64,
}

const FAKE: Driver = Driver::Fake(FakeHarnessDriver);

impl HarnessDriver for FakeHarnessDriver {
    type Plan = LaunchPlan;

    fn binary_override(&self) -> Override {
        Override::ExecName
    }

    fn driver_name(&self) -> String {
        "fake-fifth-cli".to_string()
    }

    fn provider_name(&self) -> &'static str {
        "fake-fifth"
    }

    fn supports_resume(&self) -> bool {
        true
    }

    fn advertises_probe(&self) -> bool {
        true
    }

    fn transcript_kind(&self) -> TranscriptKind {
        TranscriptKind::None
    }

    fn default_sentinels(&self) -> (&'static str, &'static str) {
        (MODEL_NOT_REPORTED, EFFORT_NOT_REPORTED)
    }

    fn plan_launch(
        &self,
        ctx: &LaunchContext<'_>,
        _probe: bool,
    ) -> Result<Self::Plan, DriverError> {
        if ctx.seat.passthrough.iter().any(|arg| arg == "--forbidden") {
            return Err(DriverError::LaunchComposition(
                "fake-fifth refuses --forbidden before spawning".to_string(),
            ));
        }
        let command = ArgvBuilder::new(ctx.bin)
            .args(["--mode", "stream"])
            .flag_opt("--model", ctx.seat.model.as_deref())
            .flag_opt("--effort", ctx.seat.effort.as_deref())
            .flag_opt("--resume", ctx.session)
            .args(&ctx.seat.passthrough)
            .build();
        let mut plan = LaunchPlan::cold(command, "none", None);
        plan.rejoining = ctx.session.map(str::to_string);
        plan.harness_version = Some("1.0.0-fake".to_string());
        Ok(plan)
    }

    fn classify_refusal(&self, event: &Row<'_>) -> Option<PreSessionRefusal> {
        if !event.is("/type", "error") {
            return None;
        }
        let words = event.text("/message")?;
        let status = event.count("/status");
        Some(PreSessionRefusal::from_parts(
            RefusalClass::RateLimit,
            words,
            status,
            Some(30),
        ))
    }

    fn is_probe_answer(&self, event: &Row<'_>) -> bool {
        event.is("/type", "answer") && self.classify_refusal(event).is_none()
    }

    fn execute(
        &self,
        plan: Self::Plan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        let held = HeldLaunch {
            harness: "fake-fifth",
            plan,
        };
        let fold = HeldFold {
            state: FakeFoldState::default(),
            fold_row: fold_fake_row,
            finish: finish_fake_stream,
        };
        run_held(self, held, ctx, run.probe, run.emit, fold)
    }
}

fn fold_fake_row(
    event: &Row<'_>,
    classify: RefusalClassifier<'_>,
    state: &mut FakeFoldState,
    session_meta: &mut Map<String, Value>,
    emit: &mut dyn FnMut(&Emitted),
) -> RowOutcome {
    if let Some(refusal) = classify(event) {
        return RowOutcome {
            refusal: Some(refusal),
            ..RowOutcome::default()
        };
    }
    if event.is("/type", "init") {
        if let Some(id) = event.text("/session_id") {
            session_meta.insert("session_id".into(), json!(id));
        }
        if let Some(model) = event.text("/model") {
            session_meta.insert("model".into(), json!(model));
        }
        emit(&Emitted::new(Step::HarnessStarted, json!({"type": "init"})));
        return RowOutcome::default();
    }
    if event.is("/type", "answer") {
        state.answers += 1;
        let text = event.text("/text").unwrap_or_default();
        emit(&Emitted::new(
            Step::ItemCompleted,
            json!({"type": "answer", "text": text}),
        ));
        return RowOutcome::default();
    }
    if event.is("/type", "result") {
        if let Some(bytes) = event.count("/prompt_bytes") {
            session_meta.insert("prompt_bytes".into(), json!(bytes));
        }
        emit(&Emitted::new(
            Step::TurnCompleted,
            json!({"type": "result"}),
        ));
        return RowOutcome {
            produced_result: true,
            ..RowOutcome::default()
        };
    }
    RowOutcome::default()
}

fn finish_fake_stream(
    state: FakeFoldState,
    session_meta: &mut Map<String, Value>,
    emit: &mut dyn FnMut(&Emitted),
) {
    session_meta.insert("answers".into(), json!(state.answers));
    emit(&Emitted::new(
        Step::SeatTurn,
        json!({"answers": state.answers}),
    ));
}

#[test]
fn fake_fifth_harness_plans_argv_and_refuses_forbidden_flag_before_spawn() {
    assert_eq!(FAKE.binary_override(), Override::ExecName);
    assert_eq!(FAKE.driver_name(), "fake-fifth-cli");
    assert_eq!(FAKE.provider_name(), "fake-fifth");
    assert!(FAKE.supports_resume());
    assert!(FAKE.advertises_probe());
    assert_eq!(FakeHarnessDriver.transcript_kind(), TranscriptKind::None);
    assert_eq!(
        FAKE.default_sentinels(),
        (MODEL_NOT_REPORTED, EFFORT_NOT_REPORTED)
    );

    let answer = json!({"type": "answer", "text": "ready"});
    assert!(FAKE.is_probe_answer(&Row::new(&answer, &[])));
    let error = json!({"type": "error", "status": 429, "message": "quota hit"});
    let refusal = FAKE.classify_refusal(&Row::new(&error, &[])).unwrap();
    assert_eq!(refusal.class(), RefusalClass::RateLimit);
    assert_eq!(refusal.status(), Some(429));

    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let input = json!({"workdir": workdir});

    let extra = strings(&["--model", "fifth-v1", "--effort", "high", "--extra-flag"]);
    let seat = SeatArgv::parse_for(AdapterKind::Claude, &extra);
    let cold_ctx = launch_ctx("fake-fifth", &seat, workdir, &input);
    let cold = FakeHarnessDriver.plan_launch(&cold_ctx, false).unwrap();
    assert_eq!(
        cold.command,
        strings(&[
            "fake-fifth",
            "--mode",
            "stream",
            "--model",
            "fifth-v1",
            "--effort",
            "high",
            "--extra-flag",
        ])
    );

    let resumed_ctx = LaunchContext {
        session: Some("sess-99"),
        ..cold_ctx
    };
    let resumed = FakeHarnessDriver.plan_launch(&resumed_ctx, false).unwrap();
    assert_eq!(
        resumed.command,
        strings(&[
            "fake-fifth",
            "--mode",
            "stream",
            "--model",
            "fifth-v1",
            "--effort",
            "high",
            "--resume",
            "sess-99",
            "--extra-flag",
        ])
    );

    let marker = dir.path().join("must-not-run");
    let bin = executable(
        dir.path(),
        "fake-refused",
        &format!(
            "#!/bin/sh\ntouch {}\n",
            shell_quote(&marker.to_string_lossy())
        ),
    );
    let bad_extra = strings(&["--forbidden"]);
    let bad_seat = SeatArgv::parse_for(AdapterKind::Claude, &bad_extra);
    let bad_ctx = launch_ctx(&bin, &bad_seat, workdir, &input);
    let err = run_with(false, |run| FAKE.invoke(&bad_ctx, run))
        .err()
        .expect("--forbidden must refuse before spawning");
    assert!(
        matches!(
            err,
            DriverError::LaunchComposition(ref msg)
                if msg == "fake-fifth refuses --forbidden before spawning"
        ),
        "{err:?}"
    );
    assert!(!marker.exists(), "refused launch must not spawn the binary");
}

#[test]
fn fake_fifth_harness_feeds_large_prompt_concurrently_folds_stream_and_masks_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap().to_string();
    let secret_val = "sk-fake-fifth-secret-9481";

    // Emit 192 KiB of stdout BEFORE reading the 256 KiB prompt from stdin so
    // both directions exceed OS pipe buffers simultaneously: a synchronous
    // parent that writes all stdin before draining stdout deadlocks here and
    // fails the `run_bounded` deadline instead of hanging `cargo test`.
    let script = format!(
        r#"#!/bin/sh
dd if=/dev/zero bs=1024 count=192 2>/dev/null | tr '\0' 'O'
printf '\n'
printf 'not-json-noise\n'
printf '{{"type":"init","session_id":"sess-42","model":"fifth-v1"}}\n'
printf '{{"type":"answer","text":"saw {secret_val}"}}\n'
printf 'diagnostic leaked {secret_val}\n' >&2
bytes=$(cat | wc -c | tr -d ' ')
printf '{{"type":"result","prompt_bytes":%s}}\n' "$bytes"
"#
    );
    let bin = executable(dir.path(), "fake-fifth-stream", &script);
    let (invocation, emitted) = run_bounded(
        Duration::from_secs(10),
        "FakeHarnessDriver deadlocked writing large prompt against large stdout",
        move || {
            let input = json!({"workdir": workdir});
            let secrets = [binding("FAKE_TOKEN", secret_val)];
            let extra = strings(&["--model", "fifth-v1", "--effort", "medium"]);
            let seat = SeatArgv::parse_for(AdapterKind::Claude, &extra);
            let large_prompt = "P".repeat(256 * 1024);
            let ctx = LaunchContext {
                prompt: &large_prompt,
                secrets: crate::drivers::secret_mask::AttemptSecrets::new(secrets.into()),
                ..launch_ctx(&bin, &seat, &workdir, &input)
            };
            run_with(false, |run| FAKE.invoke(&ctx, run)).unwrap()
        },
    );
    assert_eq!(invocation.exit_code, 0);
    assert_eq!(invocation.refusal, None);
    assert_eq!(invocation.session_meta["session_id"], json!("sess-42"));
    assert_eq!(invocation.session_meta["model"], json!("fifth-v1"));
    assert_eq!(invocation.session_meta["prompt_bytes"], json!(256 * 1024));
    assert_eq!(invocation.session_meta["answers"], json!(1));

    assert!(
        invocation.stderr.contains("[secret:FAKE_TOKEN]")
            && !invocation.stderr.contains(secret_val),
        "stderr must mask secret: {:?}",
        invocation.stderr
    );
    let answer_row = emitted
        .iter()
        .find(|(step, _)| *step == Step::ItemCompleted)
        .map(|(_, row)| row)
        .expect("answer checkpoint emitted");
    assert_eq!(answer_row["text"], json!("saw [secret:FAKE_TOKEN]"));
    for (_, row) in &emitted {
        let rendered = row.to_string();
        assert!(
            !rendered.contains(secret_val),
            "emitted row leaked raw secret: {rendered}"
        );
    }
}

#[test]
fn fake_fifth_harness_stops_on_probe_answer_and_classifies_refusals() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let input = json!({"workdir": workdir});
    let seat = SeatArgv::parse_for(AdapterKind::Claude, &[]);

    let probe_bin = executable(
        dir.path(),
        "fake-fifth-probe",
        "#!/bin/sh\nprintf '{\"type\":\"init\",\"session_id\":\"p-1\",\"model\":\"fifth-v1\"}\n'\nprintf '{\"type\":\"answer\",\"text\":\"ready\"}\n'\nexec sleep 15\n",
    );
    let probe_ctx = launch_ctx(&probe_bin, &seat, workdir, &input);
    let started = Instant::now();
    let (probe_inv, _) = run_with(true, |run| FAKE.invoke(&probe_ctx, run)).unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "probe stop must not wait out the 15s sleeper"
    );
    assert_eq!(
        probe_inv.answer,
        Some(json!({"step": "item-completed", "type": "answer", "text": "ready"})),
        "probe answer must capture the exact answer row"
    );
    assert_eq!(probe_inv.refusal, None);

    let secret_val = "sk-fake-refusal-secret-77";
    let secrets = [binding("FAKE_REFUSAL_KEY", secret_val)];
    let refusal_bin = executable(
        dir.path(),
        "fake-fifth-refusal",
        &format!(
            "#!/bin/sh\nprintf '{{\"type\":\"ignored\"}}\n'\nprintf '{{\"type\":\"error\",\"status\":429,\"message\":\"quota hit for {secret_val}\"}}\n'\nexit 1\n"
        ),
    );
    let refusal_ctx = LaunchContext {
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(secrets.into()),
        ..launch_ctx(&refusal_bin, &seat, workdir, &input)
    };
    let (refusal_inv, _) = run_with(false, |run| FAKE.invoke(&refusal_ctx, run)).unwrap();
    assert_eq!(refusal_inv.exit_code, 1);
    let refusal = refusal_inv
        .refusal
        .expect("error row must classify as PreSessionRefusal");
    assert_eq!(refusal.class(), RefusalClass::RateLimit);
    assert_eq!(refusal.status(), Some(429));
    assert_eq!(refusal.retry_after_seconds(), Some(30));
    assert_eq!(refusal.words(), "quota hit for [secret:FAKE_REFUSAL_KEY]");
}
