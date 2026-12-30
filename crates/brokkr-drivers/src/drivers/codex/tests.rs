//! Unit tests for [`CodexDriver`]: byte-identical shipped-recipe argv,
//! `SeatArgv` wiring, typed `DriverError` refusals, and invalid-UTF-8 noise
//! handling before rate-limit refusals through `run_held_on`.

use std::path::Path;

use serde_json::json;

use super::*;
use crate::adapters::codex::{Unlaunchable, Unlaunched};
use crate::adapters::step::Step;
use crate::drivers::tests::helpers::{
    executable, invoke_kind, launch_ctx, resume_input_standing, strings,
};
use crate::drivers::{DriverRun, PromptStageError};
use crate::RefusalClass;

fn versioned_codex(dir: &Path, version: &str) -> String {
    executable(
        dir,
        "codex",
        &format!("#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"codex-cli {version}\"; exit 0; fi\nexit 0\n"),
    )
}

#[test]
fn codex_shipped_recipe_launch_argv_is_byte_identical_cold_and_resumed() {
    let dir = tempfile::tempdir().unwrap();
    let bin = versioned_codex(dir.path(), "0.162.1");
    let workdir = dir.path().to_str().unwrap();
    let input = resume_input_standing(CODEX_SHAPE, "0.162.1", "harness", "none", workdir);
    let extra = strings(&[
        "--model",
        "gpt-5.4",
        "--effort",
        "high",
        "--sandbox",
        "workspace-write",
    ]);
    let seat = SeatArgv::parse_for(AdapterKind::Codex, &extra);
    assert_eq!(seat.model.as_deref(), Some("gpt-5.4"));
    assert_eq!(seat.effort.as_deref(), Some("high"));
    assert_eq!(seat.sandbox.as_deref(), Some("workspace-write"));

    let cold_ctx = LaunchContext {
        prompt: "build",
        ..launch_ctx(&bin, &seat, workdir, &input)
    };
    let cold_plan = CodexDriver.plan_launch(&cold_ctx, false).unwrap();
    assert_eq!(
        cold_plan.plan.command,
        strings(&[
            &bin,
            "exec",
            "--json",
            "-C",
            workdir,
            "-c",
            "model_reasoning_effort=\"high\"",
            "--model",
            "gpt-5.4",
            "--sandbox",
            "workspace-write",
        ])
    );
    assert_eq!(
        codex_command(&bin, &extra, workdir, None, &input).unwrap(),
        cold_plan.plan.command
    );

    let resumed_ctx = LaunchContext {
        session: Some("thread-abc-123"),
        ..cold_ctx
    };
    let resumed_plan = CodexDriver.plan_launch(&resumed_ctx, false).unwrap();
    assert_eq!(
        resumed_plan.plan.command,
        strings(&[
            &bin,
            "exec",
            "resume",
            "--json",
            "-c",
            "sandbox_mode=\"workspace-write\"",
            "-c",
            "model_reasoning_effort=\"high\"",
            "--model",
            "gpt-5.4",
            "thread-abc-123",
            "-",
        ])
    );
    assert_eq!(resumed_plan.validated_cold, cold_plan.plan.command);
    assert_eq!(
        codex_command(&bin, &extra, workdir, Some("thread-abc-123"), &input).unwrap(),
        resumed_plan.plan.command
    );
}

#[test]
fn codex_driver_skips_invalid_utf8_noise_before_rate_limit_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    // Emit raw invalid UTF-8 bytes on line 1, then a typed rate-limit refusal
    // on line 2. Legacy `BufRead::lines()` stopped at line 1 and lost the
    // refusal; `run_held_on` skips noise per decision 0001.
    let raw_stream = dir.path().join("raw.bin");
    std::fs::write(
        &raw_stream,
        b"\xff\xfe noise\n{\"type\":\"error\",\"message\":\"You hit your usage limit (HTTP 429)\",\"codex_error_info\":\"usage_limit_exceeded\"}\n",
    )
    .unwrap();
    let bin = executable(
        dir.path(),
        "codex-utf8",
        &format!(
            "#!/bin/sh\ncat >/dev/null\ncat '{}'\nexit 1\n",
            raw_stream.display()
        ),
    );
    let extra = strings(&["--model", "gpt-5.4"]);
    let seat = SeatArgv::parse_for(AdapterKind::Codex, &extra);
    let input = json!({"workdir": workdir});
    let ctx = launch_ctx(&bin, &seat, workdir, &input);
    let (invocation, emitted) = invoke_kind(AdapterKind::Codex, &ctx, false).unwrap();
    let steps: Vec<Step> = emitted.into_iter().map(|(step, _)| step).collect();
    let refusal = invocation
        .refusal
        .expect("rate-limit refusal after invalid UTF-8 noise must survive");
    assert_eq!(refusal.class(), RefusalClass::RateLimit);
    assert_eq!(invocation.exit_code, 1);
    assert!(steps.contains(&Step::HarnessStarted));
    assert!(steps.contains(&Step::Transcript));
}

#[test]
fn codex_driver_returns_typed_launch_refusals_and_probe_answer_contract() {
    let extra = strings(&["resume", "thread-1"]);
    let seat = SeatArgv::parse_for(AdapterKind::Codex, &extra);
    let input = json!({});
    let ctx = launch_ctx("codex", &seat, "/w", &input);
    let err = CodexDriver.plan_launch(&ctx, false).err().unwrap();
    assert!(
        matches!(err, DriverError::CodexLaunch(Unlaunched::Composition(ref msg)) if msg.contains("'resume'")),
        "{err:?}"
    );

    let sealed_no_store = json!({"launch_record": {}, "serving_inputs": {}});
    let clean_seat = SeatArgv::parse_for(AdapterKind::Codex, &[]);
    let door_ctx = LaunchContext {
        seat: &clean_seat,
        input: &sealed_no_store,
        ..ctx
    };
    let door_err = CodexDriver.plan_launch(&door_ctx, false).err().unwrap();
    assert!(
        matches!(
            door_err,
            DriverError::CodexLaunch(Unlaunched::Door(Unlaunchable::Storeless))
        ),
        "{door_err:?}"
    );

    let answer = json!({"type": "item.completed", "item": {"type": "agent_message", "text": "ok"}});
    assert!(CodexDriver.is_probe_answer(&Row::new(&answer, &[])));
    let non_answer = json!({"type": "item.completed", "item": {"type": "command_execution"}});
    assert!(!CodexDriver.is_probe_answer(&Row::new(&non_answer, &[])));
    let refusal =
        json!({"type": "error", "message": "quota", "codex_error_info": "usage_limit_exceeded"});
    assert_eq!(
        CodexDriver
            .classify_refusal(&Row::new(&refusal, &[]))
            .map(|r| r.class()),
        Some(RefusalClass::RateLimit)
    );
}

pub(crate) fn run_codex_on_hold(
    model_pin: Option<&str>,
    prompt: &str,
    workdir: &str,
    secrets: crate::drivers::secret_mask::AttemptSecrets,
    hold: &mut LaunchHold,
    probe: &mut crate::adapters::probe::ProbeAnswer,
    emit: &mut impl FnMut(&Emitted),
) -> Result<Invocation, String> {
    let extra = model_pin.map_or_else(Vec::new, |m| vec!["--model".into(), m.into()]);
    let seat = SeatArgv::parse_for(AdapterKind::Codex, &extra);
    let input = serde_json::json!({});
    let ctx = LaunchContext {
        services: crate::DriverServices::default(),
        bin: "",
        seat: &seat,
        prompt,
        workdir,
        input: &input,
        session: None,
        secrets,
        idempotency_key: None,
    };
    let mut forward = |data: &Emitted| emit(data);
    let mut stage = |_: &str| Err(PromptStageError::Create(std::io::Error::other("unused")));
    let mut run = DriverRun::new(probe, &mut forward, &mut stage);
    CodexDriver
        .run_attempt(hold, &ctx, &mut run)
        .map_err(|e| e.to_string())
}

#[test]
fn codex_driver_mismatched_rejoin_fails_closed_on_prior_usage_baseline() {
    let mut env = crate::env_guard::EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let offered = "01a252ba-e109-7fd2-b3be-e79a55932d9c";
    let other = "01a252ba-e109-7fd2-b3be-e79a55932d99";
    crate::adapters::codex_fold::usage::tests::stage_rollout_baseline(
        dir.path(),
        offered,
        100,
        50,
        20,
    );
    env.set("CODEX_HOME", dir.path());

    let bin = executable(
        dir.path(),
        "codex",
        &format!(
            "#!/bin/sh\ncat >/dev/null\n\
             printf '{{\"type\":\"thread.started\",\"thread_id\":\"{other}\"}}\\n'\n\
             printf '{{\"type\":\"turn.started\"}}\\n'\n\
             printf '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":250,\"cached_input_tokens\":90,\"output_tokens\":60}}}}\\n'\n"
        ),
    );
    let plan = LaunchPlan {
        command: vec![bin],
        rejoining: Some(offered.into()),
        refusal: None,
        sandbox: Some("read-only".into()),
        kind: TranscriptKind::CodexThread.label(),
        harness_version: Some("0.166.0".into()),
        wrapper_digest: None,
        persistent: true,
        confirms_from_locator: true,
        effort: None,
        unmeasured: None,
    };
    let mut hold = LaunchHold::new("codex", plan);
    let mut probe = crate::adapters::probe::ProbeAnswer::new(false);
    let mut emitted = Vec::new();
    let workdir = dir.path().to_str().unwrap();
    let invocation = run_codex_on_hold(
        None,
        "continue",
        workdir,
        crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
        &mut hold,
        &mut probe,
        &mut |e| emitted.push((e.step, e.row.clone())),
    )
    .expect("mismatched attempt runs to completion");

    assert_eq!(invocation.launch, crate::adapters::LaunchTerminal::Mismatch);
    assert!(invocation.session_meta.get("input_tokens").is_none());
    assert!(invocation.session_meta.get("cache_read_tokens").is_none());
    assert!(invocation.session_meta.get("output_tokens").is_none());
    for (_, row) in &emitted {
        assert!(row.get("input_tokens").is_none());
        assert!(row.get("output_tokens").is_none());
    }
}

#[test]
fn container_codex_replaces_cold_and_rejoined_sandbox_without_changing_namespace() {
    use brokkr_hands::hands::{ContainerProfile, CONTAINER_SERVE};

    let dir = tempfile::tempdir().unwrap();
    let bin = versioned_codex(dir.path(), "0.166.0");
    let workdir = dir.path().to_str().unwrap();
    for class in ["read-only", "workspace-write"] {
        let extra = strings(&["--model", "gpt-6.2-sol", "--sandbox", class]);
        let mut input =
            resume_input_standing(CODEX_SHAPE, "0.166.0", "not applicable", "none", workdir);
        input["secrets_file"] = json!("/outside/store.env");
        for session in [None, Some("thread-abc-123")] {
            let lead: &[&str] = if session.is_some() {
                &[&bin, "exec", "resume", "--json"]
            } else {
                &[&bin, "exec", "--json", "-C", workdir]
            };
            let tail = strings(&[
                "--model",
                "gpt-6.2-sol",
                "--ignore-user-config",
                "--disable",
                "apps",
                "--disable",
                "plugins",
            ]);
            let end = session.map_or_else(Vec::new, |id| strings(&[id, "-"]));
            let bound = Bound {
                workdir,
                store: Some("/outside/store.env"),
            };
            let profile = crate::native_controls::grammar::rendered(class, bound).unwrap();
            assert_eq!(
                codex_command(&bin, &extra, workdir, session, &input).unwrap(),
                [strings(lead), profile, tail.clone(), end.clone()].concat(),
            );
            let mut container = input.clone();
            container[CONTAINER_SERVE] = json!(ContainerProfile::default().sealed_serve(None));
            let mut lead = strings(lead);
            lead.insert(
                if session.is_some() { 3 } else { 2 },
                "--dangerously-bypass-approvals-and-sandbox".into(),
            );
            assert_eq!(
                codex_command(&bin, &extra, workdir, session, &container).unwrap(),
                [lead, tail, end].concat(),
            );
        }
    }
}
