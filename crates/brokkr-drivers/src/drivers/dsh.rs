//! The `dsh` (`deepseek-harness`) harness driver implementing [`HarnessDriver`]
//! (decision 0133).

use serde_json::Value;

use super::{
    ArgvBuilder, DriverError, DriverRun, HarnessDriver, LaunchContext, SeatArgv, VersionProbeTarget,
};
use crate::adapter_data::{AdapterKind, DshStreamMode, TranscriptKind};
use crate::adapters::dsh_launch::{invoke_dsh_launch_observed, DshCommand};
use crate::adapters::dsh_stderr::name_the_pin_model;
use crate::adapters::refusal::dsh_refusal;
use crate::adapters::row::Row;
use crate::adapters::spawn::Spawned;
use crate::adapters::{
    composed_launch_with_overlay, dsh_child_env, dsh_launch_for_driver, lost, mcp, parse_dsh_model,
    served, DshArgv, DshLaunch, Invocation,
};

use crate::overrides::Override;
use crate::PreSessionRefusal;

/// The named execution shape DSH declares its measurements under (proposed
/// decision 0056 ruling 5).
#[cfg(test)]
pub(crate) const DSH_SHAPE: &str = crate::adapter_data::DshRejoinStanding::HeadlessWork.shape();

/// The positional token that instructs `dsh --profile headless` to read its
/// prompt from standard input instead of argv (#1674; measured on
/// `@deepseek-ai/dsh` `0.2.2-rc.1` and `0.2.2-rc.5` in
/// `docs/evidence/adapters/dsh-resume-0-2-2.md`).
pub(crate) const DSH_STDIN_PROMPT: &str = "-";

/// Linux's per-argument length ceiling (`MAX_ARG_STRLEN = PAGE_SIZE * 32`,
/// 131,072 bytes including the terminating NUL byte). The historical
/// `LegacyPlugin` route (`extensions/dsh/plugin-cli-session/`) reads its task
/// only from positional argv, so any prompt reaching or exceeding this limit is
/// refused at plan time with a typed cause rather than failing at spawn with
/// `E2BIG` (#1674).
pub(crate) const DSH_MAX_ARG_STRLEN: usize = 32 * 4096;

/// Why a positional DSH prompt cannot be passed on argv (#1674; decision 0071
/// ruling 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "dsh driver: prompt is {bytes} bytes, reaching or exceeding the {limit}-byte \
     per-argument limit (MAX_ARG_STRLEN) on the legacy plugin route, which reads its \
     prompt only from argv"
)]
pub(crate) struct DshPromptTooLarge {
    pub(crate) bytes: usize,
    pub(crate) limit: usize,
}

/// Whether `stream` accepts `-` as its prompt positional and reads the prompt
/// from standard input. Both the shipped cold headless route (`None`) and the
/// native `--json` route (`NativeJson`) do; the historical `LegacyPlugin` route
/// (`extensions/dsh/plugin-cli-session/`) reads only positional argv (#1674).
pub(crate) const fn dsh_uses_stdin_prompt(stream: Option<DshStreamMode>) -> bool {
    match stream {
        None | Some(DshStreamMode::NativeJson(_)) => true,
        Some(DshStreamMode::LegacyPlugin) => false,
    }
}

/// The prompt positional placed at the end of a DSH command's argv: `"-"` on
/// stdin-fed routes, or `prompt` verbatim on `LegacyPlugin` (refused at plan
/// time when it reaches Linux's `MAX_ARG_STRLEN` limit, #1674).
pub(crate) fn dsh_argv_prompt(
    stream: Option<DshStreamMode>,
    prompt: &str,
) -> Result<&str, DshPromptTooLarge> {
    if dsh_uses_stdin_prompt(stream) {
        return Ok(DSH_STDIN_PROMPT);
    }
    if prompt.len() >= DSH_MAX_ARG_STRLEN {
        return Err(DshPromptTooLarge {
            bytes: prompt.len(),
            limit: DSH_MAX_ARG_STRLEN,
        });
    }
    Ok(prompt)
}

/// The prompt payload written to the DSH child's standard input, or `None` on
/// the historical `LegacyPlugin` route where the prompt rides argv (#1674).
pub(crate) fn dsh_stdin_prompt(stream: Option<DshStreamMode>, prompt: &str) -> Option<&str> {
    dsh_uses_stdin_prompt(stream).then_some(prompt)
}

/// The DSH plugin's own value-taking selectors and the launcher's control
/// spellings, refused before any provider work rather than resolved last-wins.
const DSH_VALUE_SELECTORS: [&str; 11] = [
    "-o",
    "--output-format",
    "-s",
    "--session",
    "--session-id",
    "--permission-mode",
    "--approval-policy",
    "--add-dir",
    "-w",
    "--workdir",
    "--json-schema",
];
const DSH_BARE_SELECTORS: [&str; 12] = [
    "-n",
    "--new",
    "-r",
    "--resume",
    "-l",
    "--list",
    "-h",
    "--help",
    "--json",
    "--profile",
    "--dump-config",
    "--dump-default-config",
];

/// The `dsh` driver implementing [`HarnessDriver`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DshDriver;

/// Validated DSH launch plan and final checked command ready for execution.
pub(crate) struct DshPlan {
    pub(crate) launch: DshLaunch,
    pub(crate) command: Vec<String>,
}

impl HarnessDriver for DshDriver {
    type Plan = DshPlan;

    fn binary_override(&self) -> Override {
        Override::DshBin
    }

    fn driver_name(&self) -> String {
        crate::adapter_data::AdapterKind::Dsh
            .capability_name()
            .to_owned()
    }

    fn provider_name(&self) -> &'static str {
        crate::adapter_data::AdapterKind::Dsh.command_name()
    }

    fn supports_resume(&self) -> bool {
        true
    }

    fn advertises_probe(&self) -> bool {
        true
    }

    fn transcript_kind(&self) -> TranscriptKind {
        TranscriptKind::DshSession
    }

    fn plan_launch(&self, ctx: &LaunchContext<'_>, probe: bool) -> Result<Self::Plan, DriverError> {
        let launch = dsh_launch_for_driver(ctx, probe)?;
        plan_dsh_command(launch, ctx)
    }

    fn version_probe_target<'a>(
        &self,
        plan: &'a Self::Plan,
        _ctx: &'a LaunchContext<'_>,
    ) -> Option<VersionProbeTarget<'a>> {
        Some(VersionProbeTarget::Inherited {
            bin: &plan.command[0],
            workdir: &plan.launch.workdir,
            env: dsh_child_env(&plan.launch),
            args: &[],
        })
    }

    fn classify_refusal(&self, event: &Row<'_>) -> Option<PreSessionRefusal> {
        dsh_refusal(event)
    }

    fn is_probe_answer(&self, event: &Row<'_>) -> bool {
        event.is("/type", "assistant/message")
    }

    fn execute(
        &self,
        plan: Self::Plan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        let wait = |child: &mut Spawned| child.try_wait().map(|status| status.map(lost::exit_code));
        let mut emit = |data: &crate::adapters::step::Emitted| (run.emit)(data);
        let stdin = dsh_stdin_prompt(plan.launch.stream_mode, ctx.prompt).map(str::to_owned);
        let invocation = invoke_dsh_launch_observed(
            plan.launch,
            DshCommand::new(plan.command, stdin),
            &ctx.secrets.current(),
            run.probe,
            &mut emit,
            wait,
            &mut |_| {},
        )
        .map_err(DriverError::LaunchComposition)?;
        Ok(name_the_pin_model(invocation, ctx.seat.model.as_deref()))
    }
}

/// The first residual argument in the seat's argv after the engine's own model,
/// effort, and single route overlay have been extracted, as a fixed category.
/// The returned category never echoes the token, its joined value, a model, an
/// ID, or a path (AS3; tasks 8.8(d)/8.10).
pub(crate) fn dsh_control_conflict(extra: &[String]) -> Option<&'static str> {
    let part = extra.first()?;
    let name = part.split_once('=').map_or(part.as_str(), |(name, _)| name);
    if DSH_VALUE_SELECTORS.contains(&name) || DSH_BARE_SELECTORS.contains(&name) {
        Some("a session or restriction control the engine owns")
    } else if name == "--from-default-profile" || name == "--verbose" {
        Some("an unverified launcher control")
    } else if part == "--" {
        Some("the option terminator")
    } else if part.starts_with('-') {
        Some("an unrecognized or joined option")
    } else {
        Some("extra positional text")
    }
}

/// Check original adjacency for DSH's three controls before slot extraction so
/// a control standing in another control's value slot is refused by the field
/// that owns the slot (AS3; tasks 8.8(d)/8.10).
pub(crate) fn dsh_input_boundaries(extra: &[String]) -> Result<(), String> {
    let mut parts = extra.iter();
    while let Some(part) = parts.next() {
        let refusal = match part.as_str() {
            "--model" => "dsh driver: --model needs a model id after it",
            "--patch" => "dsh driver: --patch needs an overlay path after it",
            "--effort" => "dsh driver: --effort needs a level after it",
            _ => continue,
        };
        if parts.next().is_some_and(|value| value.starts_with('-')) {
            return Err(refusal.to_string());
        }
    }
    Ok(())
}

/// Refuse malformed or duplicate `--model` / `--patch` tokens left in
/// `passthrough` by [`SeatArgv::parse_for`].
///
/// Two production guards are omitted because earlier invariants make them
/// unreachable under the exact-coverage gate (decision 0071 ruling 9):
/// - `dsh_input_boundaries` already refused any flag-shaped (`-...`) value
///   immediately following `--model` or `--patch` (bound by
///   `drivers::dsh::tests::dsh_boundaries_refuse_flag_shaped_values_before_residuals`);
/// - `SeatArgv::parse_for(AdapterKind::Dsh, ...)` always consumes the first
///   valid separate `--model <v>` and `--patch <v>`, so any non-empty pair
///   remaining in `passthrough` is necessarily a duplicate (bound by
///   `drivers::dsh::tests::seat_argv_consumes_first_valid_dsh_model_and_patch`).
fn refuse_dsh_slot(
    passthrough: &[String],
    flag: &str,
    missing_msg: &str,
    joined_msg: &str,
    twice_msg: &str,
) -> Result<(), String> {
    let mut parts = passthrough.iter();
    while let Some(part) = parts.next() {
        if part == flag {
            let value = parts.next().ok_or_else(|| missing_msg.to_string())?;
            if value.is_empty() {
                return Err(missing_msg.to_string());
            }
            return Err(twice_msg.to_string());
        } else if part.starts_with(flag) {
            return Err(joined_msg.to_string());
        }
    }
    Ok(())
}

/// The seat's argv as every DSH launch judges it, parsed once through
/// [`SeatArgv`] before any route is claimed, version probed, or overlay staged,
/// and as doctor's reading of a DSH command judges it ([`dsh_cold_command`]).
pub(crate) fn dsh_argv(extra: &[String], input: &Value, offered: bool) -> Result<DshArgv, String> {
    let (composed, web) = composed_launch_with_overlay("dsh", extra, input)?;
    let isolated = mcp::isolated("dsh", &mcp::Edge::new(input), &composed.extra, offered)
        .map_err(|refusal| refusal.at_launch())?;
    let extra = composed.extra.as_slice();
    dsh_input_boundaries(extra)?;
    let parsed = SeatArgv::parse_for(AdapterKind::Dsh, extra);
    refuse_dsh_slot(
        &parsed.passthrough,
        "--model",
        "dsh driver: --model needs a model id after it",
        "dsh driver: --model needs a model id after it",
        "dsh driver: --model given twice",
    )?;
    refuse_dsh_slot(
        &parsed.passthrough,
        "--patch",
        "dsh driver: --patch needs an overlay path after it",
        "dsh driver: only the one separate `--patch <overlay>` spelling is admitted",
        "dsh driver: --patch given twice",
    )?;
    if let Some(category) = dsh_control_conflict(&parsed.passthrough) {
        return Err(format!(
            "refusing to invoke the agent CLI: the seat's arguments carry {category}, which the \
             engine owns or does not recognize (proposed decision 0056 rulings 4 and 6); it is \
             refused before any provider work rather than resolved last-wins by the harness"
        ));
    }
    let pinned = parsed.model.as_deref().map(parse_dsh_model).transpose()?;
    if parsed.effort.is_some() && parsed.model.is_none() {
        return Err(
            "dsh driver: `--effort` needs a `--model` beside it: the level rides the seat's \
             default-model selection, which names its provider and model, and this driver does \
             not read the profile's default back to restate it"
                .to_string(),
        );
    }
    let served = isolated.dsh(pinned.map(|pinned| pinned.provider), parsed.patch.is_some());
    let isolation = served.map_err(|refusal| refusal.at_launch())?;
    Ok(DshArgv {
        model: parsed.model,
        effort: parsed.effort,
        route: parsed.patch,
        isolation,
        web: web.unwrap_or_default(),
    })
}

/// A DSH serving command up to its prompt: `<bin> --profile headless --patch
/// <overlay>`, followed by the qualified stream mode's exact flags:
/// - `LegacyPlugin`: `--output-format stream-json --new` (cold) or `--session <id>` (warm).
/// - `NativeJson(_)`: `--json [--session-id <id>] --approval-policy never`
///   (never injects `--permission-mode`, so inherited `DSH_PERMISSION_MODE` is
///   preserved consistently with `dsh_git_runner_scope` per decision 0054 ruling 2).
pub(crate) fn dsh_command(
    bin: &str,
    overlay: &str,
    stream: Option<DshStreamMode>,
    rejoining: Option<&str>,
) -> Vec<String> {
    let mut builder = ArgvBuilder::new(bin).args(["--profile", "headless", "--patch", overlay]);
    match stream {
        None => {}
        Some(DshStreamMode::LegacyPlugin) => {
            builder = builder.args(["--output-format", "stream-json"]);
            builder = match rejoining {
                Some(id) => builder.args(["--session", id]),
                None => builder.arg("--new"),
            };
        }
        Some(DshStreamMode::NativeJson(_)) => {
            builder = builder.arg("--json");
            if let Some(id) = rejoining {
                builder = builder.args(["--session-id", id]);
            }
            builder = builder.args(["--approval-policy", "never"]);
        }
    }
    builder.build()
}

fn plan_dsh_command(launch: DshLaunch, ctx: &LaunchContext<'_>) -> Result<DshPlan, DriverError> {
    let argv_prompt = dsh_argv_prompt(launch.stream_mode, ctx.prompt)?;
    let command = dsh_serving_checked(
        ctx.bin,
        &launch,
        ctx.seat.raw(),
        argv_prompt,
        ctx.workdir,
        ctx.input,
    )
    .map_err(DriverError::ServingCheck)?;
    Ok(DshPlan { launch, command })
}

/// The command one DSH launch spawns: its command, then the final prompt
/// positional (`"-"` on stdin-fed routes, or the positional prompt on
/// `LegacyPlugin`), and only what the final check returns (rebuild units 14
/// and 15; #1674).
fn dsh_serving_checked(
    bin: &str,
    launch: &DshLaunch,
    handed: &[String],
    argv_prompt: &str,
    workdir: &str,
    input: &Value,
) -> Result<Vec<String>, String> {
    let overlay = launch.overlay.path().to_string_lossy();
    DshServing {
        command: launch.command.clone(),
        overlay: &overlay,
        stream: launch.stream_mode,
        session: launch.rejoining.as_deref(),
    }
    .served(bin, handed, argv_prompt, workdir, input)
}

#[cfg(test)]
pub(crate) fn dsh_launch_command(
    bin: &str,
    launch: &DshLaunch,
    handed: &[String],
    prompt: &str,
    workdir: &str,
    input: &Value,
) -> Result<Vec<String>, String> {
    let argv_prompt = dsh_argv_prompt(launch.stream_mode, prompt).map_err(|err| err.to_string())?;
    dsh_serving_checked(bin, launch, handed, argv_prompt, workdir, input)
}

struct DshServing<'a> {
    command: Vec<String>,
    overlay: &'a str,
    stream: Option<DshStreamMode>,
    session: Option<&'a str>,
}

impl DshServing<'_> {
    fn served(
        self,
        bin: &str,
        handed: &[String],
        prompt: &str,
        workdir: &str,
        input: &Value,
    ) -> Result<Vec<String>, String> {
        let mut command = self.command;
        command.push(prompt.to_string());
        let chosen = crate::native_controls::Serving {
            program: bin,
            workdir,
            session: self.session,
            overlay: Some(self.overlay),
            stream: self.stream,
            prompt: Some(prompt),
            ..Default::default()
        };
        served("dsh", command, handed, &mcp::Edge::new(input), chosen)
    }
}

/// The same reading of a cold DSH launch as `codex_command` and
/// `claude_command` give of theirs (operator ruling of 2026-09-30, unit
/// 22-fix-b): the seat's argv judged by [`dsh_argv`], then [`dsh_command`]
/// ended by `prompt` and checked through [`served`].
pub fn dsh_cold_command(
    bin: &str,
    extra: &[String],
    workdir: &str,
    overlay: &str,
    _prompt: &str,
    input: &Value,
) -> Result<Vec<String>, String> {
    dsh_argv(extra, input, false)?;
    DshServing {
        command: dsh_command(bin, overlay, None, None),
        overlay,
        stream: None,
        session: None,
    }
    .served(bin, extra, DSH_STDIN_PROMPT, workdir, input)
}

#[cfg(test)]
mod tests;
