//! Per-harness drivers behind the [`HarnessDriver`] process-boundary trait,
//! dispatched statically through [`AdapterKind`] (decision 0071 rulings 2 and
//! 10; decision 0133).
//!
//! The built-in harnesses implement [`HarnessDriver`] under this module and
//! dispatch statically through [`Driver::of`] with zero wildcards (#347).

use std::io::BufRead;

use serde_json::{Map, Value};

use crate::adapter_data::{AdapterKind, TranscriptKind};
use crate::adapters::mcp::McpRefusal;
use crate::adapters::probe::{self, ProbeAnswer};
use crate::adapters::row::Row;
use crate::adapters::spawn::{
    spawn_fed_in, ConcludeError, FedChild, FoldDisposition, Unstarted, VersionCacheGuard,
};
use crate::adapters::step::Emitted;
use crate::adapters::stream_turn::Unconcluded;
use crate::adapters::{lost, Invocation, LaunchHold, LaunchPlan, LaunchTerminal};
use crate::overrides::Override;
use crate::secret;
use crate::PreSessionRefusal;

pub(crate) mod agy;
pub(crate) mod claude;
pub(crate) mod codex;
pub(crate) mod dsh;
pub(crate) mod durable_home;
pub(crate) mod exec;
pub(crate) mod grok;
pub(crate) mod kept_rejoin;
pub(crate) mod muse;
pub(crate) mod opencode;
pub(crate) mod pi;
pub(crate) mod qoder;
pub(crate) mod seat_argv;
pub(crate) mod secret_mask;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod ultra_json;
pub(crate) mod version_check;
pub(crate) mod vibe;

pub(crate) use seat_argv::{ArgvBuilder, SeatArgv};

pub(crate) fn binary(
    kind: AdapterKind,
    extra: &[String],
) -> Result<String, crate::overrides::OverrideError> {
    match kind {
        AdapterKind::Muse => muse::binary(extra),
        AdapterKind::Claude
        | AdapterKind::Lanetally
        | AdapterKind::Codex
        | AdapterKind::Dsh
        | AdapterKind::Qoder
        | AdapterKind::Opencode
        | AdapterKind::Agy
        | AdapterKind::Exec
        | AdapterKind::Pi
        | AdapterKind::Grok
        | AdapterKind::Vibe => crate::overrides::read(Override::of_driver(kind)),
    }
}
pub(crate) use version_check::VersionProbeTarget;

/// A turn that completed with no notes, state or pre-session refusal, shared
/// by the harness drivers whose successful invocation has that one shape.
pub(crate) fn success_invocation(
    session_meta: Map<String, Value>,
    stderr: String,
    answer: Option<Value>,
) -> Invocation {
    Invocation {
        exit_code: 0,
        session_meta,
        notes: String::new(),
        failure_diagnostic: String::new(),
        stderr,
        state: None,
        refusal: None,
        refusal_after_start: None,
        answer,
        launch: LaunchTerminal::Cold,
        result_exists: None,
    }
}

/// Failure while staging a prompt file for an `exec` command template
/// (decision 0071 ruling 8, #353).
#[derive(Debug, thiserror::Error)]
pub(crate) enum PromptStageError {
    /// Creating the temporary prompt file failed.
    #[error("could not stage the prompt: {0}")]
    Create(std::io::Error),
    /// Writing the rendered prompt to the staged file failed.
    #[error("could not stage the prompt: {0}")]
    Write(std::io::Error),
}

/// Typed failure returned by [`HarnessDriver`] planning and execution
/// (decision 0071 ruling 8; decision 0133).
///
/// Every failure category carries its own variant and preserves the exact
/// operator-facing text pinned by the refusal and conformance suites.
#[derive(Debug, thiserror::Error)]
pub(crate) enum DriverError {
    #[error("exec driver needs a command template after '--'")]
    EmptyExecTemplate,
    #[error("exec command names `{{idempotency_key}}` but start carried no idempotency_key")]
    MissingIdempotencyKey,
    #[error(
        "refusing to invoke the agent CLI: the seat's arguments carry '{selector}', which \
         selects, copies or relocates a conversation. The engine decides which session an \
         attempt rejoins (proposed decision 0056 ruling 4); an argument that decides it \
         instead is refused before any provider work rather than dropped in silence"
    )]
    ClaudeSessionSelector { selector: &'static str },
    #[error(
        "refusing to invoke the agent CLI: the seat's arguments carry '{control}' more than \
         once, and the CLI resolves a duplicate last-wins against the current restriction \
         plan the engine composed (proposed decision 0056 ruling 6)"
    )]
    ClaudeDuplicateRestriction { control: &'static str },
    #[error(
        "refusing to invoke the agent CLI: the seat's arguments carry '{control}' with no \
         value, which the measured grammar requires"
    )]
    ClaudeValuelessRestriction { control: &'static str },
    #[error(transparent)]
    Transcript(#[from] crate::transcript::TranscriptRefusal),
    #[error("{}", .0.at_launch())]
    Mcp(#[from] McpRefusal),
    #[error("seat refused to start: this driver does not advertise the one-turn probe")]
    ProbeUnsupported,
    #[error(transparent)]
    Unstarted(#[from] Unstarted),
    #[error(transparent)]
    Unconcluded(#[from] Unconcluded),
    #[error("the rejoin was stopped and its session will not be offered again: {0}")]
    ResumeRestrictions(#[from] claude::RestrictionDrift),
    #[error("could not read agent CLI output: {0}")]
    StdoutRead(std::io::Error),
    #[error(transparent)]
    PromptStage(#[from] PromptStageError),
    #[error("{0}")]
    LaunchComposition(String),
    #[error("{0}")]
    ServingCheck(String),
    #[error(transparent)]
    DshPromptTooLarge(#[from] dsh::DshPromptTooLarge),
    #[error("{0}")]
    ExecCommand(String),
    #[error(transparent)]
    CodexLaunch(#[from] crate::adapters::codex::Unlaunched),
    #[error("{0}")]
    MaskedAgy(String),
    #[error("{0}")]
    MaskedQoder(String),
    #[error("{}", crate::adapters::opencode::TurnError::ConfigWarning)]
    OpencodeConfigWarning,
    #[error("{}", brokkr_protocol::adapter_data::OPENCODE_ULTRA_BOXING)]
    OpencodeUltraUnboxed,
    #[error(transparent)]
    OpencodeUltraCredential(#[from] crate::drivers::opencode::auth::StageError),
    #[error(transparent)]
    OpencodeStagedRefresh(#[from] crate::drivers::secret_mask::StagedRefreshError),
    #[error("opencode version probe's stderr could not be read to EOF")]
    OpencodeVersionStderr,
    #[error("could not capture opencode version probe stderr: {0}")]
    OpencodeVersionStderrCapture(#[source] std::io::Error),
    #[error("opencode version probe halted before exiting: {0}")]
    OpencodeVersionProbeHalted(#[source] crate::adapters::spawn::VersionProbeHalt),
    #[error("{0}")]
    MaskedOpencode(String),
    #[error(transparent)]
    PiLaunch(#[from] pi::LaunchError),
    #[error("{0}")]
    PiTurn(PreSessionRefusal),
    #[error("{0}")]
    MaskedGrok(String),
    #[error("{0}")]
    MaskedMuse(String),
    #[error("{0}")]
    MaskedVibe(String),
    #[error(
        "refusing to invoke the agent CLI: installed {harness} version {observed} differs from \
         measured {measured} (different major version is not compatible); re-measure the harness \
         and update the adapter before launching"
    )]
    IncompatibleHarnessVersion {
        harness: &'static str,
        observed: String,
        measured: String,
    },
}

impl From<ConcludeError> for DriverError {
    fn from(error: ConcludeError) -> Self {
        match error {
            ConcludeError::Unconcluded(err) => Self::Unconcluded(err),
            ConcludeError::Unstarted(err) => Self::Unstarted(err),
        }
    }
}

/// Parameter object passed to a [`HarnessDriver`] during launch planning and
/// execution (decision 0071 ruling 10; decision 0133).
#[derive(Clone)]
pub(crate) struct LaunchContext<'a> {
    pub(crate) bin: &'a str,
    pub(crate) seat: &'a SeatArgv,
    pub(crate) prompt: &'a str,
    pub(crate) workdir: &'a str,
    pub(crate) input: &'a Value,
    pub(crate) session: Option<&'a str>,
    pub(crate) secrets: secret_mask::AttemptSecrets,
    pub(crate) idempotency_key: Option<&'a str>,
}

/// Mutable execution hooks passed into [`HarnessDriver::execute`] and
/// [`Driver::invoke`] (decision 0071 ruling 10; decision 0133).
pub(crate) struct DriverRun<'a> {
    pub(crate) probe: &'a mut ProbeAnswer,
    pub(crate) observed_version: Option<String>,
    pub(crate) emit: &'a mut dyn FnMut(&Emitted),
    pub(crate) stage: &'a mut dyn FnMut(&str) -> Result<tempfile::NamedTempFile, PromptStageError>,
}

impl<'a> DriverRun<'a> {
    pub(crate) fn new(
        probe: &'a mut ProbeAnswer,
        emit: &'a mut dyn FnMut(&Emitted),
        stage: &'a mut dyn FnMut(&str) -> Result<tempfile::NamedTempFile, PromptStageError>,
    ) -> Self {
        Self {
            probe,
            observed_version: None,
            emit,
            stage,
        }
    }
}

/// The launch plan and harness label handed to [`run_held`] (decision 0071
/// ruling 10).
pub(crate) struct HeldLaunch {
    pub(crate) harness: &'static str,
    pub(crate) plan: LaunchPlan,
}

/// Per-row refusal classifier callback supplied by [`run_held_on`] from the
/// active [`HarnessDriver::classify_refusal`].
pub(crate) type RefusalClassifier<'a> = &'a dyn Fn(&Row<'_>) -> Option<PreSessionRefusal>;

/// What folding one stream row observed for lifecycle settlement: an optional
/// pre-session refusal and whether the row represents a concluded result.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct RowOutcome {
    pub(crate) refusal: Option<PreSessionRefusal>,
    pub(crate) produced_result: bool,
    /// A resumed session that does not show the launch's restrictions. It
    /// ends the harness at this row, where a refusal keeps reading.
    pub(crate) drift: Option<claude::RestrictionDrift>,
}

/// Per-row folding function supplied by a held model driver.
pub(crate) type HeldRowFold<S> = fn(
    &Row<'_>,
    RefusalClassifier<'_>,
    &mut S,
    &mut Map<String, Value>,
    &mut dyn FnMut(&Emitted),
) -> RowOutcome;

/// Post-exit settlement function supplied by a held model driver.
pub(crate) type HeldFinish<S> = fn(S, &mut Map<String, Value>, &mut dyn FnMut(&Emitted));

/// Per-harness stream-folding state and settlement callbacks passed to
/// [`run_held`] and [`run_held_on`] (decision 0071 rulings 2 and 10).
pub(crate) struct HeldFold<S> {
    pub(crate) state: S,
    pub(crate) fold_row: HeldRowFold<S>,
    pub(crate) finish: HeldFinish<S>,
}

/// The per-harness driver seam across the OS child-process boundary (decision
/// 0071 ruling 2; decision 0133).
///
/// Every built-in harness CLI is reached across an OS process boundary over
/// stdin, stdout, and stderr, and one harness module must keep its binary
/// override resolution, capabilities metadata, launch planning and outgoing
/// argv construction, stream folding and tokenomics extraction, probe-answer
/// recognition, and pre-session refusal classification mutually consistent.
/// Each migrated harness implements this trait in its own module under
/// `crate::drivers::*` and is dispatched statically through [`Driver::of`]
/// (decision 0071 ruling 10).
pub(crate) trait HarnessDriver {
    /// The validated launch plan built before any child process spawns.
    type Plan;

    /// The `BROKKR_*` environment override that selects this harness's binary
    /// or label.
    fn binary_override(&self) -> Override;

    /// The `capabilities.driver` name reported after `hello`.
    fn driver_name(&self) -> String;

    /// The provider identifier attached to attributed pre-session refusals.
    fn provider_name(&self) -> &'static str;

    /// Whether `capabilities.supports` includes `"resume"`.
    fn supports_resume(&self) -> bool {
        false
    }

    /// Whether `capabilities.probe` advertises the one-turn probe (decision
    /// 0103 ruling 4(a)).
    fn advertises_probe(&self) -> bool {
        false
    }

    /// The transcript kind this driver resolves by default.
    fn transcript_kind(&self) -> TranscriptKind {
        TranscriptKind::None
    }

    /// The fallback `(model, effort)` sentinels written onto checkpoints when
    /// the harness reported neither.
    fn default_sentinels(&self) -> (&'static str, &'static str) {
        (
            crate::adapters::MODEL_NOT_REPORTED,
            crate::adapters::EFFORT_NOT_REPORTED,
        )
    }

    /// Validate seat inputs and construct the outgoing launch plan before
    /// emitting checkpoints, staging files, or spawning any process.
    fn plan_launch(&self, ctx: &LaunchContext<'_>, probe: bool) -> Result<Self::Plan, DriverError>;

    /// Authoritative post-probe check of any staged credential, mapped to
    /// the driver's own typed refusal. Drivers without staged credentials
    /// accept without reading anything.
    fn verify_staged(&self, _ctx: &LaunchContext<'_>) -> Result<(), DriverError> {
        Ok(())
    }

    /// Pre-spawn refusals that run after planning and before spawning any
    /// harness child (including `--version`), so no harness process starts for
    /// a launch main refuses without one (#1240 H2).
    fn pre_spawn_check(
        &self,
        _plan: &Self::Plan,
        _ctx: &LaunchContext<'_>,
    ) -> Result<(), DriverError> {
        Ok(())
    }

    /// The executable, working directory and environment for the pre-launch
    /// major-version `--version` check (#1240 H1), matching the session
    /// process exactly, or `None` for harnesses that run no versioned agent
    /// CLI (`exec`).
    fn version_probe_target<'a>(
        &self,
        _plan: &'a Self::Plan,
        _ctx: &'a LaunchContext<'_>,
    ) -> Option<VersionProbeTarget<'a>> {
        None
    }

    /// Whether this launch uses an observed version to qualify a kept root,
    /// even when the serving plan seals no measured versions.
    fn qualifies_rejoin(&self, _plan: &Self::Plan) -> bool {
        false
    }

    /// Classify a pre-session provider refusal on one stream row (decisions
    /// 0053 and 0103).
    fn classify_refusal(&self, _event: &Row<'_>) -> Option<PreSessionRefusal> {
        None
    }

    /// Whether `event` is this driver's model-output answer to a one-turn
    /// probe (decision 0103 ruling 4(a)).
    fn is_probe_answer(&self, _event: &Row<'_>) -> bool {
        false
    }

    /// Execute a planned launch and return its settled [`Invocation`].
    fn execute(
        &self,
        plan: Self::Plan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError>;
}

/// Total static dispatch over [`AdapterKind`] mapping every built-in harness
/// to its [`HarnessDriver`] implementation without wildcards or a trait-object
/// registry (decision 0071 rulings 2 and 10; decision 0133).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Driver {
    Claude(claude::ClaudeDriver),
    Exec(exec::ExecDriver),
    Codex(codex::CodexDriver),
    Dsh(dsh::DshDriver),
    Qoder(qoder::QoderDriver),
    Opencode(opencode::OpencodeDriver),
    Pi(pi::PiDriver),
    Grok(grok::GrokDriver),
    Muse(muse::MuseDriver),
    Vibe(vibe::VibeDriver),
    Agy(agy::AgyDriver),
}

impl Driver {
    pub(crate) const fn of(kind: AdapterKind) -> Self {
        match kind {
            AdapterKind::Claude => Self::Claude(claude::ClaudeDriver::plain()),
            AdapterKind::Lanetally => Self::Claude(claude::ClaudeDriver::lanetally()),
            AdapterKind::Exec => Self::Exec(exec::ExecDriver),
            AdapterKind::Codex => Self::Codex(codex::CodexDriver),
            AdapterKind::Dsh => Self::Dsh(dsh::DshDriver),
            AdapterKind::Qoder => Self::Qoder(qoder::QoderDriver),
            AdapterKind::Opencode => Self::Opencode(opencode::OpencodeDriver),
            AdapterKind::Pi => Self::Pi(pi::PiDriver),
            AdapterKind::Grok => Self::Grok(grok::GrokDriver),
            AdapterKind::Muse => Self::Muse(muse::MuseDriver),
            AdapterKind::Vibe => Self::Vibe(vibe::VibeDriver),
            AdapterKind::Agy => Self::Agy(agy::AgyDriver),
        }
    }

    pub(crate) fn binary_override(self) -> Override {
        match self {
            Self::Claude(driver) => driver.binary_override(),
            Self::Exec(driver) => driver.binary_override(),
            Self::Codex(driver) => driver.binary_override(),
            Self::Dsh(driver) => driver.binary_override(),
            Self::Qoder(driver) => driver.binary_override(),
            Self::Opencode(driver) => driver.binary_override(),
            Self::Pi(driver) => driver.binary_override(),
            Self::Grok(driver) => driver.binary_override(),
            Self::Muse(driver) => driver.binary_override(),
            Self::Vibe(driver) => driver.binary_override(),
            Self::Agy(driver) => driver.binary_override(),
        }
    }

    pub(crate) fn driver_name(self) -> String {
        match self {
            Self::Claude(driver) => driver.driver_name(),
            Self::Exec(driver) => driver.driver_name(),
            Self::Codex(driver) => driver.driver_name(),
            Self::Dsh(driver) => driver.driver_name(),
            Self::Qoder(driver) => driver.driver_name(),
            Self::Opencode(driver) => driver.driver_name(),
            Self::Pi(driver) => driver.driver_name(),
            Self::Grok(driver) => driver.driver_name(),
            Self::Muse(driver) => driver.driver_name(),
            Self::Vibe(driver) => driver.driver_name(),
            Self::Agy(driver) => driver.driver_name(),
        }
    }

    pub(crate) fn provider_name(self) -> &'static str {
        match self {
            Self::Claude(driver) => driver.provider_name(),
            Self::Exec(driver) => driver.provider_name(),
            Self::Codex(driver) => driver.provider_name(),
            Self::Dsh(driver) => driver.provider_name(),
            Self::Qoder(driver) => driver.provider_name(),
            Self::Opencode(driver) => driver.provider_name(),
            Self::Pi(driver) => driver.provider_name(),
            Self::Grok(driver) => driver.provider_name(),
            Self::Muse(driver) => driver.provider_name(),
            Self::Vibe(driver) => driver.provider_name(),
            Self::Agy(driver) => driver.provider_name(),
        }
    }

    pub(crate) fn supports_resume(self) -> bool {
        match self {
            Self::Claude(driver) => driver.supports_resume(),
            Self::Exec(driver) => driver.supports_resume(),
            Self::Codex(driver) => driver.supports_resume(),
            Self::Dsh(driver) => driver.supports_resume(),
            Self::Qoder(driver) => driver.supports_resume(),
            Self::Opencode(driver) => driver.supports_resume(),
            Self::Pi(driver) => driver.supports_resume(),
            Self::Grok(driver) => driver.supports_resume(),
            Self::Muse(driver) => driver.supports_resume(),
            Self::Vibe(driver) => driver.supports_resume(),
            Self::Agy(driver) => driver.supports_resume(),
        }
    }

    pub(crate) fn advertises_probe(self) -> bool {
        match self {
            Self::Claude(driver) => driver.advertises_probe(),
            Self::Exec(driver) => driver.advertises_probe(),
            Self::Codex(driver) => driver.advertises_probe(),
            Self::Dsh(driver) => driver.advertises_probe(),
            Self::Qoder(driver) => driver.advertises_probe(),
            Self::Opencode(driver) => driver.advertises_probe(),
            Self::Pi(driver) => driver.advertises_probe(),
            Self::Grok(driver) => driver.advertises_probe(),
            Self::Muse(driver) => driver.advertises_probe(),
            Self::Vibe(driver) => driver.advertises_probe(),
            Self::Agy(driver) => driver.advertises_probe(),
        }
    }

    pub(crate) fn default_sentinels(self) -> (&'static str, &'static str) {
        match self {
            Self::Claude(driver) => driver.default_sentinels(),
            Self::Exec(driver) => driver.default_sentinels(),
            Self::Codex(driver) => driver.default_sentinels(),
            Self::Dsh(driver) => driver.default_sentinels(),
            Self::Qoder(driver) => driver.default_sentinels(),
            Self::Opencode(driver) => driver.default_sentinels(),
            Self::Pi(driver) => driver.default_sentinels(),
            Self::Grok(driver) => driver.default_sentinels(),
            Self::Muse(driver) => driver.default_sentinels(),
            Self::Vibe(driver) => driver.default_sentinels(),
            Self::Agy(driver) => driver.default_sentinels(),
        }
    }

    pub(crate) fn classify_refusal(self, event: &Row<'_>) -> Option<PreSessionRefusal> {
        match self {
            Self::Claude(driver) => driver.classify_refusal(event),
            Self::Exec(driver) => driver.classify_refusal(event),
            Self::Codex(driver) => driver.classify_refusal(event),
            Self::Dsh(driver) => driver.classify_refusal(event),
            Self::Qoder(driver) => driver.classify_refusal(event),
            Self::Opencode(driver) => driver.classify_refusal(event),
            Self::Pi(driver) => driver.classify_refusal(event),
            Self::Grok(driver) => driver.classify_refusal(event),
            Self::Muse(driver) => driver.classify_refusal(event),
            Self::Vibe(driver) => driver.classify_refusal(event),
            Self::Agy(driver) => driver.classify_refusal(event),
        }
    }

    pub(crate) fn is_probe_answer(self, event: &Row<'_>) -> bool {
        match self {
            Self::Claude(driver) => driver.is_probe_answer(event),
            Self::Exec(driver) => driver.is_probe_answer(event),
            Self::Codex(driver) => driver.is_probe_answer(event),
            Self::Dsh(driver) => driver.is_probe_answer(event),
            Self::Qoder(driver) => driver.is_probe_answer(event),
            Self::Opencode(driver) => driver.is_probe_answer(event),
            Self::Pi(driver) => driver.is_probe_answer(event),
            Self::Grok(driver) => driver.is_probe_answer(event),
            Self::Muse(driver) => driver.is_probe_answer(event),
            Self::Vibe(driver) => driver.is_probe_answer(event),
            Self::Agy(driver) => driver.is_probe_answer(event),
        }
    }

    pub(crate) fn invoke(
        self,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        match self {
            Self::Claude(driver) => invoke_driver(&driver, ctx, run),
            Self::Exec(driver) => invoke_driver(&driver, ctx, run),
            Self::Codex(driver) => invoke_driver(&driver, ctx, run),
            Self::Dsh(driver) => invoke_driver(&driver, ctx, run),
            Self::Qoder(driver) => invoke_driver(&driver, ctx, run),
            Self::Opencode(driver) => invoke_driver(&driver, ctx, run),
            Self::Pi(driver) => invoke_driver(&driver, ctx, run),
            Self::Grok(driver) => invoke_driver(&driver, ctx, run),
            Self::Muse(driver) => invoke_driver(&driver, ctx, run),
            Self::Vibe(driver) => invoke_driver(&driver, ctx, run),
            Self::Agy(driver) => invoke_driver(&driver, ctx, run),
        }
    }
}

fn invoke_driver<D: HarnessDriver>(
    driver: &D,
    ctx: &LaunchContext<'_>,
    run: &mut DriverRun<'_>,
) -> Result<Invocation, DriverError> {
    let _version_cache = VersionCacheGuard::enter();
    let plan = driver.plan_launch(ctx, run.probe.requested())?;
    invoke_planned(driver, plan, ctx, run)
}

fn invoke_planned<D: HarnessDriver>(
    driver: &D,
    plan: D::Plan,
    ctx: &LaunchContext<'_>,
    run: &mut DriverRun<'_>,
) -> Result<Invocation, DriverError> {
    invoke_planned_with(
        driver,
        plan,
        ctx,
        run,
        crate::adapters::spawn::observed_version_clean,
    )
}

pub(crate) fn invoke_planned_with<D: HarnessDriver>(
    driver: &D,
    plan: D::Plan,
    ctx: &LaunchContext<'_>,
    run: &mut DriverRun<'_>,
    probe_clean: crate::adapters::spawn::CleanVersionProbeFn,
) -> Result<Invocation, DriverError> {
    driver.pre_spawn_check(&plan, ctx)?;
    let target = driver.version_probe_target(&plan, ctx);
    let observed = version_check::check_launch_version_with_secrets(
        driver.provider_name(),
        target.as_ref(),
        ctx.input,
        run.probe.requested(),
        &ctx.secrets,
        driver.qualifies_rejoin(&plan),
        probe_clean,
    );
    driver.verify_staged(ctx)?;
    run.observed_version = observed?;
    driver.execute(plan, ctx, run)
}

/// Run one held model-harness launch through the shared stream-folding driver
/// loop (decision 0133): opens [`LaunchHold`], runs [`run_held_on`],
/// finishes the hold, and stamps `invocation.launch = hold.terminal()`.
pub(crate) fn run_held<D: HarnessDriver, S>(
    driver: &D,
    held: HeldLaunch,
    ctx: &LaunchContext<'_>,
    probe: &mut ProbeAnswer,
    emit: &mut dyn FnMut(&Emitted),
    fold: HeldFold<S>,
) -> Result<Invocation, DriverError> {
    let mut hold = LaunchHold::new(held.harness, held.plan);
    let mut invocation = run_held_on(driver, &mut hold, ctx, probe, emit, fold)?;
    hold.finish(&mut |data| emit(data));
    invocation.launch = hold.terminal();
    Ok(invocation)
}

/// Borrowing execution targets for [`drive_fed`] (decision 0071 ruling 10).
struct FedTarget<'a> {
    hold: &'a mut LaunchHold,
    bindings: &'a [secret::BoundSecret],
    probe: &'a mut ProbeAnswer,
    emit: &'a mut dyn FnMut(&Emitted),
}

/// Outcome of folding a harness's stdout stream to EOF or a probe answer.
#[derive(Debug, PartialEq)]
struct StreamOutcome {
    refusal: Option<PreSessionRefusal>,
    produced_result: bool,
    stopped: bool,
}

/// Execute one stream-folding harness turn against an existing [`LaunchHold`]
/// (decision 0133).
///
/// Four invariants, each load-bearing:
/// - stdout is folded LIVE line-by-line (checkpoints are streamed telemetry —
///   converging on `wait_with_output` buffering is a rejected design);
/// - stdin is written concurrently on a dedicated thread inside [`FedChild`]
///   while stderr drains on its own thread and stdout folds live, closing stdin
///   on completion so large prompts cannot deadlock against chatty stdout or
///   stderr;
/// - unparseable stream lines (non-JSON or invalid UTF-8) are noise, never
///   repaired (decision 0001), while a genuine stdout `io::Error` is surfaced
///   as [`DriverError::StdoutRead`] rather than treated as silent EOF;
/// - the stdout reader is dropped before waiting/stopping the child, and every
///   post-spawn error path kills/reaps the child and bounded-settles both
///   background threads cleanly.
///
/// `fold.finish` runs immediately after child conclusion/exit and BEFORE
/// `stderr_thread.take(stopped)`, so closing transcript rows are emitted before
/// joining the stderr reader thread.
pub(crate) fn run_held_on<D: HarnessDriver, S>(
    driver: &D,
    hold: &mut LaunchHold,
    ctx: &LaunchContext<'_>,
    probe: &mut ProbeAnswer,
    emit: &mut dyn FnMut(&Emitted),
    fold: HeldFold<S>,
) -> Result<Invocation, DriverError> {
    let bindings = ctx.secrets.current();
    let mut fed = spawn_fed_in(
        &hold.plan.command,
        ctx.prompt,
        (ctx.workdir, &[]),
        &bindings,
    )?;
    let stdout = std::io::BufReader::new(fed.take_stdout());
    drive_fed(
        driver,
        FedTarget {
            hold,
            bindings: &bindings,
            probe,
            emit,
        },
        fold,
        fed,
        stdout,
    )
}

fn drive_fed<D: HarnessDriver, S, R: BufRead>(
    driver: &D,
    target: FedTarget<'_>,
    mut fold: HeldFold<S>,
    fed: FedChild,
    mut stdout: R,
) -> Result<Invocation, DriverError> {
    let FedTarget {
        hold,
        bindings,
        probe,
        emit,
    } = target;
    let mut session_meta = Map::new();
    let (outcome, status, stderr_thread) = {
        let mut watch = |data: &Emitted| hold.observe(data, &mut |item| emit(item));
        let mut sink = StreamSink {
            bindings,
            probe,
            state: &mut fold.state,
            session_meta: &mut session_meta,
            fold_row: fold.fold_row,
        };
        let read_result = read_stream_rows(driver, &mut stdout, &mut sink, &mut watch);
        // Drop the stdout reader BEFORE waiting/stopping the child so a child
        // still writing after early loop exit receives EPIPE instead of
        // blocking until timeout.
        drop(stdout);
        let outcome = match read_result {
            Ok(outcome) => outcome,
            Err(err) => {
                fed.abort();
                if matches!(err, DriverError::ResumeRestrictions(_)) {
                    hold.retract_offer(emit);
                }
                return Err(err);
            }
        };
        let disposition = FoldDisposition::of(
            outcome.stopped,
            outcome.refusal.is_some() || outcome.produced_result,
        );
        let (status, stderr_thread) = fed.conclude(disposition)?;
        (fold.finish)(fold.state, &mut session_meta, &mut watch);
        (outcome, status, stderr_thread)
    };
    let captured = stderr_thread.take(outcome.stopped);
    let stderr = captured.evidence(|raw| secret::mask_text(raw, bindings));
    Ok(Invocation {
        exit_code: lost::exit_code(status),
        session_meta,
        notes: String::new(),
        failure_diagnostic: String::new(),
        stderr,
        state: None,
        refusal: outcome.refusal,
        refusal_after_start: None,
        answer: probe.take(),
        launch: crate::adapters::LaunchTerminal::Cold,
        result_exists: None,
    })
}

/// Mutable folding targets for [`read_stream_rows`] (decision 0071 ruling 10).
struct StreamSink<'a, S> {
    bindings: &'a [secret::BoundSecret],
    probe: &'a mut ProbeAnswer,
    state: &'a mut S,
    session_meta: &'a mut Map<String, Value>,
    fold_row: HeldRowFold<S>,
}

/// Fold JSONL rows from `reader` through `driver` and `sink` until EOF, a
/// genuine I/O error, or the first probe answer. Unparseable stream lines —
/// including invalid UTF-8 bytes — are noise and never repaired (decision
/// 0001); they are skipped so later rows and probe answers still fold, while
/// genuine `io::Error`s from `reader` are returned to the caller. A resumed
/// session whose restrictions drifted is an error at the row that shows it.
fn read_stream_rows<D: HarnessDriver, S, R: BufRead>(
    driver: &D,
    reader: &mut R,
    sink: &mut StreamSink<'_, S>,
    watch: &mut dyn FnMut(&Emitted),
) -> Result<StreamOutcome, DriverError> {
    // Decision 0053: the FIRST pre-turn refusal is the one reported, and the
    // fold keeps reading the whole stream after it. A latched refusal is not a
    // decision to stop listening: a harness that retried and then worked emits
    // turns behind it, and those turns are the seat's served model, usage, cost
    // and resumable session id (decision 0030). Whether the refusal ends the
    // attempt is settled by whether any work began — `run_seat` reads that from
    // the checkpoints, not from where the classifier stopped.
    let mut refusal: Option<PreSessionRefusal> = None;
    let mut produced_result = false;
    let classify = |row: &Row<'_>| driver.classify_refusal(row);
    let mut raw = Vec::new();
    loop {
        raw.clear();
        match reader.read_until(b'\n', &mut raw) {
            Ok(0) => break,
            Ok(_) => {}
            Err(err) => return Err(DriverError::StdoutRead(err)),
        }
        // Unparseable stream lines (invalid UTF-8 or non-JSON) are noise,
        // never repaired (decision 0001).
        let Ok(line) = std::str::from_utf8(&raw) else {
            continue;
        };
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let row = Row::with_raw_line(&event, line, sink.bindings);
        let answer = sink.probe.requested() && driver.is_probe_answer(&row);
        let mut forward = |data: &Emitted| watch(data);
        let folded = probe::fold_capturing(sink.probe, answer, &mut forward, |emit| {
            (sink.fold_row)(
                &row,
                &classify,
                sink.state,
                sink.session_meta,
                &mut |data| emit(data),
            )
        });
        if let Some(drift) = folded.drift {
            return Err(drift.into());
        }
        refusal = refusal.or(folded.refusal);
        produced_result |= folded.produced_result;
        // The answer is the probe's whole report: stop the harness here
        // instead of folding to EOF and waiting out a hang.
        if sink.probe.answered() {
            return Ok(StreamOutcome {
                refusal,
                produced_result,
                stopped: true,
            });
        }
    }
    Ok(StreamOutcome {
        refusal,
        produced_result,
        stopped: false,
    })
}
