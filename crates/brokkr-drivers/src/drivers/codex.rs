//! The `codex` harness driver implementing [`HarnessDriver`] (decision
//! 0133).

use serde_json::{Map, Value};

use super::{
    run_held_on, ArgvBuilder, DriverError, DriverRun, HarnessDriver, HeldFold, LaunchContext,
    RefusalClassifier, RowOutcome, SeatArgv, VersionProbeTarget,
};
use crate::adapter_data::{AdapterKind, TranscriptKind};
use crate::adapters::capability_calls::codex_item_is;
use crate::adapters::codex::{self, launch_on_host_seat};
use crate::adapters::codex_fold::fold_codex_row_with;
use crate::adapters::refusal::{codex_refusal, epoch_now_nanos, Now};
use crate::adapters::row::{Ident, Row};
use crate::adapters::step::Emitted;
use crate::adapters::{
    attached, codex_effort_config, composed_launch, delivered_result, lost, mcp, model_in_header,
    originating_harness_version, placed, qualify, resume_gate, served, split_codex_sandbox,
    split_effort, CodexThreadEcho, Invocation, LaunchHold, LaunchPlan, ResumeGate,
};
use crate::native_controls::grammar::{Bound, Command};
use crate::overrides::Override;
use crate::transcript::Transcript;
use crate::PreSessionRefusal;

/// The named execution shape Codex declares its measurements under (proposed
/// decision 0056 ruling 5).
pub(crate) const CODEX_SHAPE: &str = "work-site";

/// The sandbox classes `codex exec -s|--sandbox` takes — read-only,
/// workspace-write, danger-full-access (verified against codex-cli 0.148.0).
const CODEX_SANDBOX_CLASSES: [&str; 3] = ["read-only", "workspace-write", "danger-full-access"];

/// Passthrough flags admitted on `codex exec resume`.
pub(crate) const CODEX_RESUME_VALUE_FLAGS: [&str; 7] = [
    "-m",
    "--model",
    "-i",
    "--image",
    "-o",
    "--output-last-message",
    "--output-schema",
];
pub(crate) const CODEX_RESUME_BARE_FLAGS: [&str; 4] = [
    "--json",
    "--strict-config",
    "--skip-git-repo-check",
    "--ephemeral",
];

/// The one part of a codex seat's argv that selects a session on the cold path.
const CODEX_SELECTOR: &str = "resume";

/// The `codex` driver implementing [`HarnessDriver`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CodexDriver;

/// Validated Codex launch plan alongside the validated cold replacement command
/// (decision 0066 ruling 2; rebuild unit 15).
pub(crate) struct CodexPlan {
    pub(crate) plan: LaunchPlan,
    pub(crate) validated_cold: Vec<String>,
}

struct CodexStream<'a> {
    transcript: Transcript,
    echo: CodexThreadEcho<'a>,
    turn: u64,
    started: Option<i128>,
    workdir: &'a str,
    saw_refusal: bool,
    early_refusal: &'a mut Option<PreSessionRefusal>,
}

impl HarnessDriver for CodexDriver {
    type Plan = CodexPlan;

    fn binary_override(&self) -> Override {
        Override::CodexBin
    }

    fn driver_name(&self) -> String {
        "codex".to_string()
    }

    fn provider_name(&self) -> &'static str {
        "codex"
    }

    fn supports_resume(&self) -> bool {
        true
    }

    fn advertises_probe(&self) -> bool {
        true
    }

    fn transcript_kind(&self) -> TranscriptKind {
        TranscriptKind::CodexThread
    }

    fn plan_launch(
        &self,
        ctx: &LaunchContext<'_>,
        _probe: bool,
    ) -> Result<Self::Plan, DriverError> {
        let (plan, validated_cold) = launch_on_host_seat(ctx, codex::present)?;
        Ok(CodexPlan {
            plan,
            validated_cold,
        })
    }

    fn pre_spawn_check(
        &self,
        _plan: &Self::Plan,
        _ctx: &LaunchContext<'_>,
    ) -> Result<(), DriverError> {
        Transcript::resolve(TranscriptKind::CodexThread)?;
        Ok(())
    }

    fn version_probe_target<'a>(
        &self,
        plan: &'a Self::Plan,
        ctx: &'a LaunchContext<'_>,
    ) -> Option<VersionProbeTarget<'a>> {
        Some(VersionProbeTarget::in_workdir(
            &plan.plan.command[0],
            ctx.workdir,
        ))
    }

    fn classify_refusal(&self, event: &Row<'_>) -> Option<PreSessionRefusal> {
        codex_refusal(event)
    }

    fn is_probe_answer(&self, event: &Row<'_>) -> bool {
        event.is("/type", "item.completed") && codex_item_is(event, "agent_message")
    }

    fn execute(
        &self,
        planned: Self::Plan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        let mut hold = LaunchHold::new("codex", planned.plan);
        let invocation = self.run_attempt(&mut hold, ctx, run)?;
        // Ruling 8's ONE pre-work replacement, and only on evidence that no
        // session opened at all: unconfirmed rejoin, no work row, non-zero
        // exit, and no delivered result file.
        if !run.probe.requested()
            && hold.unconfirmed_rejoin()
            && !hold.began_work
            && lost::exited_non_zero(invocation.exit_code)
            && !delivered_result(ctx.input)
        {
            let cold = LaunchPlan::cold(
                planned.validated_cold,
                TranscriptKind::CodexThread.label(),
                Some("harness-refused"),
            );
            let mut replacement = LaunchHold::new("codex", cold);
            // No recursion: a failed replacement reports its own outcome.
            return self.run_attempt(&mut replacement, ctx, run);
        }
        Ok(invocation)
    }
}

impl CodexDriver {
    fn run_attempt(
        &self,
        hold: &mut LaunchHold,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        let transcript = Transcript::resolve(self.transcript_kind())?;
        let mut echo = CodexThreadEcho::new(ctx.bindings);
        if let Some(handle) = &hold.plan.rejoining {
            echo.locate(transcript.home(), Ident::from_offered(handle));
        }
        let started = epoch_now_nanos();
        let mut early_refusal = None;
        let state = CodexStream {
            transcript,
            echo,
            turn: 0,
            started,
            workdir: ctx.workdir,
            saw_refusal: false,
            early_refusal: &mut early_refusal,
        };
        let mut invocation = run_held_on(
            self,
            hold,
            ctx,
            run.probe,
            run.emit,
            HeldFold {
                state,
                fold_row: fold_codex_stream_row,
                finish: finish_codex_stream,
            },
        )?;
        if !invocation.session_meta.contains_key("model") {
            if let Some(model) = model_in_header(&invocation.stderr, ctx.seat.model.as_deref()) {
                invocation
                    .session_meta
                    .insert("model".into(), Value::String(model));
            }
        }
        if invocation.refusal.is_none() {
            invocation.refusal = early_refusal;
        }
        hold.finish(&mut |data| (run.emit)(data));
        invocation.launch = hold.terminal();
        Ok(invocation)
    }
}

fn fold_codex_stream_row(
    row: &Row<'_>,
    classify: RefusalClassifier<'_>,
    state: &mut CodexStream<'_>,
    session_meta: &mut Map<String, Value>,
    emit: &mut dyn FnMut(&Emitted),
) -> RowOutcome {
    let outcome = fold_codex_row_with(
        row,
        &mut state.turn,
        session_meta,
        &mut state.transcript,
        &mut state.echo,
        &mut |data| emit(data),
        classify,
    );
    if outcome.refusal.is_some() {
        state.saw_refusal = true;
    }
    outcome
}

fn finish_codex_stream(
    mut state: CodexStream<'_>,
    session_meta: &mut Map<String, Value>,
    emit: &mut dyn FnMut(&Emitted),
) {
    let (model, effort) = state.echo.echo();
    if let Some(model) = model {
        session_meta
            .entry("model")
            .or_insert_with(|| Value::String(model));
    }
    if let Some(effort) = effort {
        session_meta
            .entry("effort")
            .or_insert_with(|| Value::String(effort));
    }
    if !state.saw_refusal && state.turn == 0 {
        *state.early_refusal = codex_early_refusal(
            &mut state.echo,
            state.transcript.home(),
            state.started,
            state.workdir,
        );
    }
    state
        .transcript
        .finish(session_meta, &mut |data| emit(data));
}

fn codex_early_refusal(
    echo: &mut CodexThreadEcho<'_>,
    home: &std::path::Path,
    started_nanos: Option<i128>,
    workdir: &str,
) -> Option<PreSessionRefusal> {
    let started_nanos = started_nanos?;
    let now = Now::read();
    echo.refusal(started_nanos, workdir, now.as_ref())
        .or_else(|| echo.unannounced_refusal(home, started_nanos, workdir, now.as_ref()))
}

/// The cold argv: `codex exec --json -C <workdir>`, the permission profile when
/// a store is handed, the pinned effort as `-c model_reasoning_effort=…`, the
/// seat's passthrough, and last the engine-managed native controls (decision
/// 0065 ruling 4; U9c2), assembled through [`ArgvBuilder`].
pub(crate) fn codex_cold(
    bin: &str,
    extra: &[String],
    workdir: &str,
    store: Option<&str>,
    managed: &[String],
) -> Vec<String> {
    let (effort, passthrough) = split_effort(extra);
    let (profile, passthrough) = codex::profiled(passthrough, Bound { workdir, store });
    let effort_cfg = effort.as_deref().map(codex_effort_config);
    ArgvBuilder::new(bin)
        .args(["exec", "--json", "-C", workdir])
        .args(profile)
        .flag_opt("-c", effort_cfg.as_deref())
        .args(passthrough)
        .args(managed.iter().cloned())
        .build()
}

/// The rejoin command of one validated Codex launch and the class it
/// re-imposes, or the token that declines the rejoin (rebuild unit 13-fix-c,
/// R4): shared by the driver's plan and `serving_command`, assembled through
/// [`ArgvBuilder`].
pub(crate) fn codex_rejoin(
    bin: &str,
    extra: &[String],
    workdir: &str,
    store: Option<&str>,
    managed: &[String],
    session: &str,
) -> Result<(Vec<String>, String), &'static str> {
    let (effort, remainder) = split_effort(extra);
    let (class, passthrough) = split_codex_sandbox(&remainder);
    let Some(class) = class else {
        return Err("sandbox-unavailable");
    };
    if !CODEX_SANDBOX_CLASSES.contains(&class.as_str()) {
        return Err("unsupported-sandbox");
    }
    if codex_resume_blocker(&passthrough).is_some() {
        return Err("incompatible-argv");
    }
    let effort_cfg = effort.as_deref().map(codex_effort_config);
    let command = ArgvBuilder::new(bin)
        .args(["exec", "resume", "--json"])
        .args(codex::rejoined(&class, Bound { workdir, store }))
        .flag_opt("-c", effort_cfg.as_deref())
        .args(passthrough)
        .args(managed.iter().cloned())
        .arg(session)
        .arg("-")
        .build();
    Ok((command, class))
}

/// The first part of the seat's passthrough that may not travel to a resume, if
/// there is one.
pub(crate) fn codex_resume_blocker(passthrough: &[String]) -> Option<String> {
    use crate::native_controls::grammar::isolation;
    if let Some(command) = placed("codex", passthrough) {
        return command
            .nodes
            .iter()
            .find(|node| {
                let name = node.name();
                !(CODEX_RESUME_VALUE_FLAGS.contains(&name)
                    || CODEX_RESUME_BARE_FLAGS.contains(&name)
                    || matches!(isolation(node), Some(Ok(_))))
                    || attached(passthrough, node)
            })
            .map(|node| passthrough[node.at].clone());
    }
    let mut parts = passthrough.iter();
    while let Some(part) = parts.next() {
        if CODEX_RESUME_BARE_FLAGS.contains(&part.as_str()) {
            continue;
        }
        if CODEX_RESUME_VALUE_FLAGS.contains(&part.as_str()) {
            if parts.next().is_some() {
                continue;
            }
            return Some(part.clone());
        }
        match part.split_once('=') {
            Some((name, _)) if CODEX_RESUME_VALUE_FLAGS.contains(&name) => continue,
            _ => return Some(part.clone()),
        }
    }
    None
}

fn codex_selector_conflict_in(extra: &[String], parsed: Option<&Command>) -> Option<&'static str> {
    if parsed.is_some() {
        return None;
    }
    extra
        .iter()
        .any(|part| part == CODEX_SELECTOR)
        .then_some(CODEX_SELECTOR)
}

#[cfg(test)]
pub(crate) fn codex_selector_conflict(extra: &[String]) -> Option<&'static str> {
    codex_selector_conflict_in(extra, placed("codex", extra).as_ref())
}

pub(crate) fn plain_thread_id(id: &str) -> bool {
    !id.starts_with('-')
        && !id.is_empty()
        && id.len() <= 128
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Plan one validated Codex launch from a once-parsed [`SeatArgv`], returning
/// both the active [`LaunchPlan`] and the validated cold replacement command.
pub(crate) fn codex_launch_and_cold_seat(
    bin: &str,
    seat: &SeatArgv,
    workdir: &str,
    session: Option<&str>,
    input: &Value,
    bindings: &[crate::secret::BoundSecret],
) -> Result<(LaunchPlan, Vec<String>), String> {
    let extra = seat.raw();
    if let Some(conflict) = codex_selector_conflict_in(extra, seat.placed()) {
        return Err(format!(
            "refusing to invoke the agent CLI: the seat's arguments carry '{conflict}', which \
             selects a codex session to rejoin. The engine decides which session an attempt \
             rejoins (proposed decision 0056 ruling 4); an argument that decides it instead is \
             refused before any provider work rather than dropped in silence"
        ));
    }
    let composed = composed_launch("codex", extra, input)?;
    let edge = mcp::Edge::new(input);
    let isolated = mcp::isolated("codex", &edge, &composed.extra, session.is_some())
        .map_err(|refusal| refusal.at_launch())?;
    let (argv, store) = (isolated.argv.as_slice(), codex::store(input));
    let cold = codex_cold(bin, argv, workdir, store, &composed.managed);
    let mut plan = codex_plan(
        bin,
        &isolated,
        workdir,
        session,
        (input, bindings),
        &composed.managed,
    );
    let (rejoin, isolating) = (plan.rejoining.is_some(), &argv[composed.extra.len()..]);
    codex::inline_final(input, &composed, isolating, workdir, &plan.command, rejoin)?;
    codex::inline_final(input, &composed, isolating, workdir, &cold, false)?;
    let chosen = |session| crate::native_controls::Serving {
        program: bin,
        workdir,
        store,
        session,
        ..Default::default()
    };
    let session = plan.rejoining.clone();
    plan.command = served(
        "codex",
        plan.command,
        extra,
        &edge,
        chosen(session.as_deref()),
    )?;
    let cold = served("codex", cold, extra, &edge, chosen(None))?;
    Ok((plan, cold))
}

#[cfg(test)]
pub(crate) fn codex_launch_and_cold(
    bin: &str,
    extra: &[String],
    workdir: &str,
    session: Option<&str>,
    input: &Value,
) -> Result<(LaunchPlan, Vec<String>), String> {
    let seat = SeatArgv::parse_for(AdapterKind::Codex, extra);
    codex_launch_and_cold_seat(bin, &seat, workdir, session, input, &[])
}

#[cfg(test)]
pub(crate) fn codex_launch(
    bin: &str,
    extra: &[String],
    workdir: &str,
    session: Option<&str>,
    input: &Value,
) -> Result<LaunchPlan, String> {
    codex_launch_and_cold(bin, extra, workdir, session, input).map(|(plan, _)| plan)
}

fn codex_plan(
    bin: &str,
    isolated: &mcp::Isolated,
    workdir: &str,
    session: Option<&str>,
    (input, bindings): (&Value, &[crate::secret::BoundSecret]),
    managed: &[String],
) -> LaunchPlan {
    let (extra, store) = (isolated.argv.as_slice(), codex::store(input));
    let gate = match resume_gate(input, CODEX_SHAPE) {
        ResumeGate::Enabled { .. } if !isolated.resumes("codex", CODEX_SHAPE) => {
            ResumeGate::Disabled("restrictions-unavailable")
        }
        gate => gate,
    };
    let probe = vec![bin.to_string(), "--version".to_string()];
    let cold = |refusal: Option<&'static str>, version: Option<String>| LaunchPlan {
        command: codex_cold(bin, extra, workdir, store, managed),
        rejoining: None,
        refusal,
        sandbox: None,
        kind: TranscriptKind::CodexThread.label(),
        harness_version: version,
        wrapper_digest: None,
        persistent: true,
        confirms_from_locator: true,
        effort: None,
    };
    let Some(session) = session else {
        let qualification = qualify(&gate, &probe, None, (workdir, bindings));
        return cold(None, qualification.observed);
    };
    if let ResumeGate::Disabled(reason) = &gate {
        return cold(Some(reason), None);
    }
    if !plain_thread_id(session) {
        return cold(Some("invalid-session-id"), None);
    }
    let (command, class) = match codex_rejoin(bin, extra, workdir, store, managed, session) {
        Ok(rejoin) => rejoin,
        Err(refusal) => return cold(Some(refusal), None),
    };
    let qualification = qualify(
        &gate,
        &probe,
        originating_harness_version(input),
        (workdir, bindings),
    );
    if let Some(refusal) = qualification.refusal {
        return cold(Some(refusal), qualification.observed);
    }
    LaunchPlan {
        command,
        rejoining: Some(session.to_string()),
        refusal: None,
        sandbox: Some(class),
        kind: TranscriptKind::CodexThread.label(),
        harness_version: qualification.observed,
        wrapper_digest: None,
        persistent: true,
        confirms_from_locator: true,
        effort: None,
    }
}

/// The command a Codex launch WOULD spawn for this driver argv and input,
/// composed and refused exactly as a real launch composes it — beneath the
/// driver's door (`codex::launch_on_host_seat`) so compile can read an
/// adapter's command without a host or run store (U9c2).
pub fn codex_command(
    bin: &str,
    extra: &[String],
    workdir: &str,
    session: Option<&str>,
    input: &Value,
) -> Result<Vec<String>, String> {
    let seat = SeatArgv::parse_for(AdapterKind::Codex, extra);
    codex_launch_and_cold_seat(bin, &seat, workdir, session, input, &[])
        .map(|(plan, _)| plan.command)
}

#[cfg(test)]
pub(crate) use tests::run_codex_on_hold;

#[cfg(test)]
mod tests;
