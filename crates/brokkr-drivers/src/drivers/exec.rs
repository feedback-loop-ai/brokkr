//! The `exec` harness driver implementing [`HarnessDriver`]: no model turn,
//! no provider, and no tool target (proposed decision 0133).

use std::io::Write;

use serde_json::{json, Map, Value};

use super::{ArgvBuilder, DriverError, DriverRun, HarnessDriver, LaunchContext};
use crate::adapter_data::TranscriptKind;
use crate::adapters::row::Row;
use crate::adapters::step::{Emitted, Step};
use crate::adapters::{
    lost, run_cli, stderr_tail_start, Invocation, LaunchTerminal, EFFORT_NOT_APPLICABLE,
    MODEL_NOT_APPLICABLE,
};
use crate::overrides::{self, Override};
use crate::secret;
use crate::transcript::Transcript;
use crate::PreSessionRefusal;

/// The deterministic `exec` driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExecDriver;

/// Validated command template built by [`ExecDriver::plan_launch`] before any
/// checkpoint is emitted or any prompt file is staged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExecPlan {
    program: String,
    args: Vec<String>,
    pub(crate) needs_prompt_file: bool,
    pub(crate) state_argv: Option<Vec<String>>,
}

impl ExecPlan {
    /// Resolve `{workdir}`, `{prompt_file}`, and `{{secret:NAME}}` across the
    /// validated template into the outgoing argv through [`ArgvBuilder`].
    pub(crate) fn resolve_command(
        &self,
        workdir: &str,
        prompt_path: &str,
        bindings: &[secret::BoundSecret],
    ) -> Vec<String> {
        let resolve = |part: &str| resolve_exec_part(part, workdir, prompt_path, bindings);
        ArgvBuilder::new(resolve(&self.program))
            .args(self.args.iter().map(|part| resolve(part)))
            .build()
    }
}

impl HarnessDriver for ExecDriver {
    type Plan = ExecPlan;

    fn binary_override(&self) -> Override {
        Override::ExecName
    }

    fn driver_name(&self) -> String {
        // A name the reader refuses labels the driver `exec`, and `run_seat`
        // refuses every start on it by that name.
        overrides::read(self.binary_override())
            .unwrap_or_else(|_| self.binary_override().fallback().to_string())
    }

    fn provider_name(&self) -> &'static str {
        "exec"
    }

    fn supports_resume(&self) -> bool {
        false
    }

    fn advertises_probe(&self) -> bool {
        false
    }

    fn transcript_kind(&self) -> TranscriptKind {
        TranscriptKind::None
    }

    fn default_sentinels(&self) -> (&'static str, &'static str) {
        (MODEL_NOT_APPLICABLE, EFFORT_NOT_APPLICABLE)
    }

    fn plan_launch(
        &self,
        ctx: &LaunchContext<'_>,
        _probe: bool,
    ) -> Result<Self::Plan, DriverError> {
        let template = &ctx.seat.passthrough;
        let Some((program, rest)) = template.split_first() else {
            return Err(DriverError::EmptyExecTemplate);
        };
        let needs_prompt_file = template.iter().any(|part| part.contains("{prompt_file}"));
        let state_argv = ctx
            .input
            .pointer("/dialect_exec/state")
            .and_then(Value::as_array)
            .filter(|argv| !argv.is_empty())
            .map(|argv| {
                argv.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            });
        Ok(ExecPlan {
            program: program.clone(),
            args: rest.to_vec(),
            needs_prompt_file,
            state_argv,
        })
    }

    fn classify_refusal(&self, _event: &Row<'_>) -> Option<PreSessionRefusal> {
        // Decision 0053: exec has no model turn and no provider to refuse it.
        // Its failures are the script's own, and an inline exec site carries
        // an empty chain anyway, so there is no fallback for a refusal to
        // reach.
        None
    }

    fn is_probe_answer(&self, _event: &Row<'_>) -> bool {
        false
    }

    fn execute(
        &self,
        plan: Self::Plan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        // Exec has no model turn and therefore no tool target in the seat
        // record. Its unresolved command remains pinned in the bundle
        // manifest; no command-shaped prose enters a checkpoint.
        let mut session_meta = Map::new();
        Transcript::resolve(self.transcript_kind())?
            .finish(&mut session_meta, &mut |data| (run.emit)(data));
        (run.emit)(&Emitted::new(Step::ExecStarted, json!({})));
        let prompt_file = if plan.needs_prompt_file {
            Some((run.stage)(ctx.prompt)?)
        } else {
            None
        };
        let prompt_path = prompt_file
            .as_ref()
            .map(|file| file.path().to_string_lossy().into_owned())
            .unwrap_or_default();
        let command = plan.resolve_command(ctx.workdir, &prompt_path, ctx.bindings);
        let stdin = prompt_file.is_none().then_some(ctx.prompt);
        let out = run_cli(&command, stdin, ctx.workdir, ctx.bindings)
            .map_err(DriverError::ExecCommand)?;
        // Known-plaintext masking choke point (decision 0012, layer 5), on
        // RAW captured bytes before any string conversion. stdout becomes a
        // dialect check's notes; stderr is named there by evidence over those
        // same masked bytes, re-emitted by run_seat, and its tail told to the
        // engine's own log on failure (the journal names it by evidence alone,
        // #1199) — the path that fires when a credentialed command prints it.
        let stderr = secret::mask_bytes(&out.stderr, ctx.bindings);
        let notes = dialect_notes(&secret::mask_bytes(&out.stdout, ctx.bindings), &stderr);
        let stderr_text = String::from_utf8_lossy(&stderr);
        let state = read_dialect_state(
            plan.state_argv.as_deref(),
            ctx.workdir,
            ctx.bindings,
            &stderr,
            &stderr_text,
        )?;
        Ok(Invocation {
            answer: None,
            exit_code: lost::exit_code(out.status),
            session_meta,
            notes,
            stderr: stderr_text.into_owned(),
            state,
            // Decision 0053: exec has no model turn and no provider to refuse
            // it. Its failures are the script's own, and an inline exec site
            // carries an empty chain anyway, so there is no fallback for a
            // refusal to reach.
            refusal: None,
            launch: LaunchTerminal::Cold,
            result_exists: None,
        })
    }
}

fn read_dialect_state(
    state_argv: Option<&[String]>,
    workdir: &str,
    bindings: &[secret::BoundSecret],
    stderr: &[u8],
    stderr_text: &str,
) -> Result<Option<String>, DriverError> {
    let Some(argv) = state_argv else {
        return Ok(None);
    };
    let result = run_cli(argv, None, workdir, bindings).map(|output| {
        let bytes = secret::mask_bytes(&output.stdout, bindings);
        String::from_utf8_lossy(&bytes).into_owned()
    });
    match result {
        Ok(state) => Ok(Some(state)),
        Err(mut error) => {
            let start = stderr_tail_start(stderr_text);
            let _ = std::io::stderr().write_all(&stderr_text.as_bytes()[start..]);
            if let Some(evidence) = validator_evidence(stderr) {
                error.push('\n');
                error.push_str(&evidence);
            }
            Err(DriverError::ExecCommand(error))
        }
    }
}

/// Resolve one exec template part: `{workdir}`, `{prompt_file}`, and each
/// declared `{{secret:NAME}}` → the literal shell env reference `$NAME` —
/// never the value (decision 0012). `$NAME` expands only when the template
/// itself invokes a shell (`bash -c '…'`); env injection is the mechanism that
/// always works, and no `sh -c` wrapping is added (it would change quoting
/// semantics for every existing exec bundle).
pub(crate) fn resolve_exec_part(
    part: &str,
    workdir: &str,
    prompt_path: &str,
    bindings: &[secret::BoundSecret],
) -> String {
    let mut part = part
        .replace("{workdir}", workdir)
        .replace("{prompt_file}", prompt_path);
    for binding in bindings {
        part = part.replace(
            &format!("{{{{secret:{}}}}}", binding.name()),
            &format!("${}", binding.name()),
        );
    }
    part
}

/// A dialect check's notes: its validator's trimmed stdout, then, where its
/// stderr is not empty, one line naming that stderr by content-free evidence
/// (#1199, decision 0012). The notes reach the journal as a step checkpoint or
/// as the attempt's result, and a validator can print a value the seat binds
/// nowhere, so no byte of its stderr is copied here: a realm that wants its
/// validator's diagnostics in the notes redirects them to stdout inside its
/// own command. The evidence counts and digests the captured masked bytes
/// themselves, never a lossy reading of them.
pub(crate) fn dialect_notes(stdout: &[u8], stderr: &[u8]) -> String {
    let mut notes = String::from_utf8_lossy(stdout).trim().to_string();
    if let Some(evidence) = validator_evidence(stderr) {
        if !notes.is_empty() {
            notes.push('\n');
        }
        notes.push_str(&evidence);
    }
    notes
}

fn validator_evidence(stderr: &[u8]) -> Option<String> {
    if stderr.is_empty() {
        return None;
    }
    let evidence = crate::process::Evidence::of(stderr);
    Some(format!("validator stderr: {evidence}"))
}

#[cfg(test)]
mod tests;
