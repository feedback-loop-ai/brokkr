//! The provisional Grok Build driver and its native terminal tool gate.

use std::io;

use brokkr_core::seat::GROK_TRANSCRIPT_KIND;
use serde_json::Map;

use super::{
    kept_rejoin::{checked_decline, checked_retraction, publish_decline, track_launch},
    DriverError, DriverRun, HarnessDriver, LaunchContext, VersionProbeTarget,
};
use crate::{
    adapter_data::AdapterKind,
    adapters::{
        escapes::plain_evidence,
        lost,
        spawn::{refuse_config_bindings, spawn_null_clean, CleanCommand},
        stderr::StderrEnd,
        step::Emitted,
        stream_turn::streamed_lines,
        Invocation, LaunchTerminal,
    },
    hands::{SERVER_NAME, TOOL_NAME},
    overrides::Override,
    secret, PreSessionRefusal, REFUSAL_WORDS_LIMIT,
};

mod boxed;
mod fold;
mod gate;
mod kept;
mod launch;
mod rows;
mod session;
mod tools;
mod wire;

const PROVIDER: &str = "grok";

/// Grok Build qualifies MCP tools as `<server>__<tool>`.
pub(crate) fn workspace_tool() -> String {
    format!("{SERVER_NAME}__{TOOL_NAME}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GrokDriver;

impl HarnessDriver for GrokDriver {
    type Plan = launch::Plan;

    fn supports_resume(&self) -> bool {
        true
    }

    fn qualifies_rejoin(&self, plan: &Self::Plan) -> bool {
        plan.turn.qualifies_rejoin()
    }

    fn binary_override(&self) -> Override {
        Override::GrokBin
    }

    fn provider_name(&self) -> &'static str {
        PROVIDER
    }

    fn driver_name(&self) -> String {
        AdapterKind::Grok.capability_name().into()
    }

    fn plan_launch(&self, ctx: &LaunchContext<'_>, probe: bool) -> Result<Self::Plan, DriverError> {
        launch::Plan::build(ctx, probe)
    }

    fn pre_spawn_check(
        &self,
        plan: &Self::Plan,
        ctx: &LaunchContext<'_>,
    ) -> Result<(), DriverError> {
        let bindings = ctx.secrets.current();
        refuse_config_bindings("grok", &bindings, &plan.env, &["GROK_"], None)
            .map_err(|conflict| launch::masked(conflict, ctx))
    }

    fn version_probe_target<'a>(
        &self,
        plan: &'a Self::Plan,
        _ctx: &'a LaunchContext<'_>,
    ) -> Option<VersionProbeTarget<'a>> {
        Some(VersionProbeTarget::Isolated {
            bin: &plan.argv[0],
            workdir: &plan.directory,
            env: &plan.env,
            hints: crate::adapters::spawn::Hints::Apply,
            inherit: None,
        })
    }

    fn execute(
        &self,
        mut plan: Self::Plan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        let version = run.observed_version.take();
        let (result, launched) = track_launch(run.emit, |emit| {
            plan.observe_version(version)
                .map_err(|err| launch::masked(err, ctx))?;
            run_turn(&plan, ctx, emit)
        });
        if launched {
            return result;
        }
        publish_decline(
            AdapterKind::Grok,
            GROK_TRANSCRIPT_KIND,
            plan.turn.decline(),
            &ctx.secrets.current(),
            &mut *run.emit,
            launch::Error::MaskedAddress,
        )
        .map_err(|err| launch::masked(err, ctx))?;
        result
    }
}

fn run_turn(
    plan: &launch::Plan,
    ctx: &LaunchContext<'_>,
    emit: &mut dyn FnMut(&Emitted),
) -> Result<Invocation, DriverError> {
    let bindings = ctx.secrets.current();
    let retraction = plan
        .turn
        .rejoining()
        .map(|id| {
            checked_retraction(
                AdapterKind::Grok,
                GROK_TRANSCRIPT_KIND,
                id,
                kept::VERSION,
                &bindings,
                launch::Error::MaskedAddress,
            )
        })
        .transpose()
        .map_err(|error| launch::masked(error, ctx))?;
    if let Some(reason) = plan.turn.decline() {
        checked_decline(
            AdapterKind::Grok,
            GROK_TRANSCRIPT_KIND,
            reason,
            &bindings,
            launch::Error::MaskedAddress,
        )
        .map_err(|error| launch::masked(error, ctx))?;
    }
    let child = spawn_null_clean(CleanCommand {
        command: &plan.argv,
        workdir: &plan.directory,
        env: &plan.env,
        bindings: &bindings,
    })?;
    let mut fold = fold::Fold::new_for(plan.pin, plan.surface);
    let read = |state: &mut fold::Fold, line: &[u8]| state.read(line, emit);
    let turn = streamed_lines(child, &mut fold, read, fold::Fold::observed_result)?;
    settle(
        fold,
        plan,
        &turn,
        ctx.input,
        retraction.as_ref(),
        &ctx.secrets.current(),
        emit,
    )
}

fn settle(
    fold: fold::Fold,
    plan: &launch::Plan,
    turn: &crate::adapters::stream_turn::Turn,
    input: &serde_json::Value,
    retraction: Option<&Emitted>,
    bindings: &[secret::BoundSecret],
    emit: &mut dyn FnMut(&Emitted),
) -> Result<Invocation, DriverError> {
    let worked = fold.worked();
    let unsettled_launch = if plan.turn.rejoining().is_some() {
        LaunchTerminal::Unconfirmed
    } else {
        LaunchTerminal::Cold
    };
    match finish(fold, plan, turn, bindings) {
        Ok((finished, proof)) => {
            let mut session_meta = finished.telemetry(plan.pin.served);
            let launch = match (&plan.turn, proof) {
                (kept::TurnPlan::Kept(kept), Some(proof)) => kept::publish(
                    kept,
                    &finished.session,
                    &plan.cwd,
                    &proof,
                    &mut session_meta,
                    bindings,
                    emit,
                )
                .map_err(|error| launch::masked_in(error, input, bindings))?,
                _ => LaunchTerminal::Cold,
            };
            let answer = finished.emit(bindings, emit);
            let mut invocation =
                super::success_invocation(session_meta, String::new(), Some(answer));
            invocation.launch = launch;
            Ok(invocation)
        }
        Err(_) if turn.exit_code < 0 => Ok(Invocation {
            exit_code: turn.exit_code,
            session_meta: Map::new(),
            notes: String::new(),
            failure_diagnostic: String::new(),
            stderr: String::new(),
            state: None,
            refusal: None,
            refusal_after_start: None,
            answer: None,
            launch: unsettled_launch,
            result_exists: None,
        }),
        Err(error) if error.is_pre_session() => {
            let words = masked_words(&error, bindings);
            let mut invocation = refused(error, turn.exit_code, unsettled_launch, bindings);
            let mut observed = None;
            invocation.refusal = lost::refusal_to_start(
                invocation.refusal,
                worked,
                || *observed.insert(lost::ResultFile::observe(input).exists()),
                invocation.exit_code,
                invocation.launch,
            );
            invocation.result_exists = observed;
            match invocation.refusal {
                Some(_) => Ok(invocation),
                None => Err(DriverError::MaskedGrok(words)),
            }
        }
        Err(error) => {
            if error.should_retract() {
                if let Some(row) = retraction {
                    emit(row);
                }
            }
            Err(DriverError::MaskedGrok(masked_words(&error, bindings)))
        }
    }
}

fn finish(
    mut fold: fold::Fold,
    plan: &launch::Plan,
    turn: &crate::adapters::stream_turn::Turn,
    bindings: &[secret::BoundSecret],
) -> Result<(fold::Finished, Option<session::HistoryProof>), fold::Error> {
    if turn.unread {
        return Err(fold::Error::Unreadable);
    }
    if let Some(error) = fold.take_malformed() {
        return Err(error);
    }
    if !matches!(turn.captured.end(), StderrEnd::Eof) {
        return Err(fold::Error::Unreadable);
    }
    let finished = fold.finish(turn.exit_code, turn.captured.bytes(), bindings)?;
    let proof = finished.verify_turn(
        &plan.home,
        plan.pin,
        plan.turn.expected_session(),
        plan.turn.pre_turn(),
    )?;
    Ok((finished, proof))
}

const OBSERVED_VALUE_LIMIT: usize = 80;
const TRUNCATED_SUFFIX: &str = "...(truncated)";

fn mask_for_refusal(text: &str, bindings: &[secret::BoundSecret]) -> String {
    let clean = plain_evidence(text.as_bytes(), bindings);
    secret::mask_projected(&clean, bindings)
}

fn bounded_observed(text: &str) -> String {
    let normalized = bounded_quoted_line(text, OBSERVED_VALUE_LIMIT + 1);
    if normalized.chars().count() > OBSERVED_VALUE_LIMIT {
        let mut prefix: String = normalized.chars().take(OBSERVED_VALUE_LIMIT).collect();
        prefix.push_str(TRUNCATED_SUFFIX);
        prefix
    } else {
        normalized
    }
}

fn bounded_quoted_line(text: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut in_string = false;
    let mut escaped = false;
    let mut pending_space = false;
    for ch in text.chars() {
        if out.chars().count() >= limit {
            break;
        }
        let neutral = if ch.is_control() { ' ' } else { ch };
        if in_string {
            out.push(neutral);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        if neutral.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space && !out.is_empty() {
            out.push(' ');
        }
        pending_space = false;
        out.push(neutral);
        if neutral == '"' {
            in_string = true;
        }
    }
    out.chars().take(limit).collect()
}

fn masked_words(error: &fold::Error, bindings: &[secret::BoundSecret]) -> String {
    let text = match error {
        fold::Error::MalformedRow {
            line,
            kind,
            detail:
                fold::MalformedDetail::UnexpectedModelKey {
                    key,
                    observed,
                    expected,
                },
        } => {
            let masked = bounded_observed(&mask_for_refusal(observed, bindings));
            fold::Error::MalformedRow {
                line: *line,
                kind: kind.clone(),
                detail: fold::MalformedDetail::UnexpectedModelKey {
                    key: key.clone(),
                    observed: masked,
                    expected,
                },
            }
            .to_string()
        }
        fold::Error::Session(session::Error::Model { observed, expected }) => {
            let masked = bounded_observed(&mask_for_refusal(observed, bindings));
            fold::Error::Session(session::Error::Model {
                observed: masked,
                expected,
            })
            .to_string()
        }
        _ => mask_for_refusal(&error.to_string(), bindings),
    };
    bounded_quoted_line(&text, REFUSAL_WORDS_LIMIT)
}

fn refused(
    error: fold::Error,
    exit_code: i32,
    launch: LaunchTerminal,
    bindings: &[secret::BoundSecret],
) -> Invocation {
    Invocation {
        exit_code,
        session_meta: Map::new(),
        notes: String::new(),
        failure_diagnostic: String::new(),
        stderr: String::new(),
        state: None,
        refusal: Some(PreSessionRefusal::from_parts(
            error.class(),
            masked_words(&error, bindings),
            error.status(),
            None,
        )),
        refusal_after_start: None,
        answer: None,
        launch,
        result_exists: None,
    }
}

/// Serve one PreToolUse hook event when the Grok driver is invoked in gate mode.
pub fn serve_grok_gate(kind: AdapterKind, extra: &[String]) -> Option<io::Result<()>> {
    let (mode, grants) = extra.split_first()?;
    (kind == AdapterKind::Grok && mode == gate::MODE)
        .then(|| gate::write_decision(grants, io::stdin().lock(), io::stdout().lock()))
}

#[cfg(test)]
mod tests;
