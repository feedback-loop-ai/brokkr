//! The `claude` (and `lanetally` wrapper) harness driver implementing
//! [`HarnessDriver`] (decision 0133).

use serde_json::{Map, Value};

use super::{
    run_held, ArgvBuilder, DriverError, DriverRun, HarnessDriver, HeldFold, HeldLaunch,
    LaunchContext, RefusalClassifier, RowOutcome, SeatArgv, VersionProbeTarget,
};
use crate::adapter_data::{
    sealed_servers, AdapterKind, ClaudeRejoinStanding, TranscriptKind, CLAUDE_SELECTORS_BARE,
};
use crate::adapters::claude_fold::{fold_stream_event_with, ClaudeFold, Source};
use crate::adapters::mcp;
use crate::adapters::refusal::claude_refusal;
use crate::adapters::resume_gate::standing_markers;
use crate::adapters::row::Row;
use crate::adapters::step::Emitted;
use crate::adapters::{
    composed_launch, originating_harness_version, placed, qualify, resume_assessment, resume_gate,
    served, Invocation, LaunchPlan, ResumeGate,
};
use crate::native_controls::grammar::{Command, Effect};
use crate::native_controls::SealedServers;
use crate::overrides::Override;
use crate::transcript::Transcript;
use crate::PreSessionRefusal;

mod restrictions;
use restrictions::BoxedRestrictions;
pub(crate) use restrictions::RestrictionDrift;

#[cfg(test)]
pub(crate) const CLAUDE_SHAPE: &str = ClaudeRejoinStanding::BoxedNamespace.resume_shape();
#[cfg(test)]
pub(crate) const CLAUDE_WORK_SITE_SHAPE: &str = ClaudeRejoinStanding::Unboxed.resume_shape();
pub(crate) const LANETALLY_SHAPE: &str = "wrapper-work-site";

/// Every claude flag that selects, copies or relocates a conversation.
/// This list takes a value, [`CLAUDE_SELECTORS_BARE`] stands alone; both
/// are read from the installed CLI's own help (2.1.266).
///
/// This is a list of what may NOT appear rather than an allow-list,
/// because unlike `codex exec resume` — which takes a strict subset and
/// therefore fails loudly on anything else — `claude` accepts these
/// beside `--resume` and resolves the conflict itself. `--bg` with
/// `--resume` "starts a copy and says so when the session is already
/// running"; `--fork-session` creates a new id. A copy is not a rejoin,
/// and neither is a fork. The final check reads the bare list too, so a
/// switch the grammar types as `Switch` is a selector there as here
/// (rebuild unit 13, review F4).
pub(crate) const CLAUDE_SELECTORS_WITH_VALUE: [&str; 5] =
    ["-r", "--resume", "--session-id", "--from-pr", "--teleport"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClaudeFlavor {
    Plain,
    /// Same harness, same stream: LaneTally's wrapper is argv-compatible with
    /// claude (including stream-json), so the only differences ARE the binary
    /// and the shape it is measured under. No spawn-time fallback to plain
    /// `claude` when the wrapper is missing — that would silently un-capture
    /// sessions; doctor is the advisory surface, and substituting plain claude
    /// to make a resume work would be the same silent un-capture one ruling
    /// later (proposed decision 0056 ruling 5: a wrapper is qualified on its
    /// own wrapper).
    Lanetally,
}

/// The `claude` / `lanetally` driver implementing [`HarnessDriver`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ClaudeDriver {
    flavor: ClaudeFlavor,
}

impl ClaudeDriver {
    pub(crate) const fn plain() -> Self {
        Self {
            flavor: ClaudeFlavor::Plain,
        }
    }

    pub(crate) const fn lanetally() -> Self {
        Self {
            flavor: ClaudeFlavor::Lanetally,
        }
    }

    const fn kind(self) -> AdapterKind {
        match self.flavor {
            ClaudeFlavor::Plain => AdapterKind::Claude,
            ClaudeFlavor::Lanetally => AdapterKind::Lanetally,
        }
    }

    /// How claude — and LaneTally's wrapper over the same harness — is
    /// launched for this attempt.
    ///
    /// The resume path is exactly `--resume <owned-id>` appended to the cold
    /// argv, so the current restriction plan the engine composed is the plan
    /// that applies: the permission mode, the model and effort, `--tools ""`,
    /// the strict MCP config, the current MCP document and the allowed
    /// workspace tool where boxed all travel unchanged. Nothing is added on
    /// the resume path that the cold path does not also carry, which is what
    /// makes "the class is re-imposed, never inherited" checkable by reading
    /// one argv rather than reasoning about precedence.
    ///
    /// Deliberately NOT done here, each for a measured reason from the
    /// installed 2.1.266 help: no bare `-r`/`--resume` (the value is
    /// optional and omitting it opens an interactive picker); no
    /// `-c/--continue` (it picks by directory, not by identity); no
    /// `--fork-session` and no user `--session-id` beside a resume (both
    /// produce a different session); no background, cloud, teleport or
    /// worktree selector (`--bg` with `--resume` may start a COPY); and no
    /// reliance on new `--system-prompt` text overriding what the
    /// conversation recorded, because `--system-prompt-snapshot` defaults to
    /// `on` and says the recorded prompt is replayed verbatim on every
    /// resume. The current task and result instruction therefore stay on the
    /// current user-input path, which is stdin, exactly as on a cold launch.
    pub(crate) fn launch(
        self,
        bin: &str,
        seat: &SeatArgv,
        session: Option<&str>,
        input: &Value,
        bindings: &[crate::secret::BoundSecret],
        wrapper_digest: Option<String>,
    ) -> Result<LaunchPlan, DriverError> {
        // Decision 0065 rulings 4 and 5, as on the codex path: the engine's
        // plan or a refusal, and no authored list that admits a native tool
        // the realm did not grant. The held tools are then folded into the
        // seat's OWN lists, once, so the hands fragment's empty tool list
        // gains exactly what is held, `mcp__brokkr__workspace` stays allowed
        // and strict MCP configuration stays — and the duplicate and arity
        // refusals below judge the argv that will actually run. A list the
        // seat wrote as `--allowed-tools` or `--disallowedTools=…` is the same
        // list (design D6), found through the one alias reading this launch
        // already owns, so a local permission is kept rather than refused as
        // a duplicate of the engine's own flag.
        //
        // Decision 0066 ruling 3 (finding H3): EVERY representation the plan
        // carries is consumed here or the launch refuses — a managed list
        // argument such as `--disallowedTools WebSearch` joins the same deny
        // list a selection contributes to, and a restriction transport rides
        // verbatim. Consuming the selection alone recorded such an OFF and
        // never delivered it. LaneTally forwards claude's grammar, and is
        // composed under its own name so it inherits no floor but its own.
        let provider = self.provider_name();
        // The session and duplicate/arity refusals judge the argv the seat was
        // handed, BEFORE the plan is composed into it: the composition emits
        // each list flag exactly once, so a duplicate in the final command can
        // only have come from the seat, and naming it in the seat's own words
        // (proposed decision 0056 ruling 6) is more use than naming it in the
        // grammar's.
        let extra = seat.raw();
        if let Some(selector) = claude_selector_conflict_in(extra, seat.placed()) {
            return Err(DriverError::ClaudeSessionSelector { selector });
        }
        if let Some(conflict) = claude_restriction_conflict_in(extra, seat.placed()) {
            return Err(conflict);
        }
        let composed =
            composed_launch(provider, extra, input).map_err(DriverError::LaunchComposition)?;
        // The engine's isolated configuration, cold, replacing and on every
        // rejoin alike.
        let edge = mcp::Edge::new(input);
        let isolated = mcp::isolated(provider, &edge, &composed.extra, session.is_some())?;
        let (gate, resumes) = self.resolve_resume(input, &edge, &isolated);
        let workdir = input.get("workdir").and_then(Value::as_str).unwrap_or("");
        let inputs = ClaudePlanInputs {
            bin,
            provider,
            workdir,
            bindings,
            gate,
            transcript_kind: self.transcript_kind(),
            extra: isolated.argv.as_slice(),
            input,
            persistent: claude_is_persistent(provider, isolated.argv.as_slice()),
            resumes,
            wrapper_digest,
        };
        let mut launch = qualify_claude_plan(&inputs, session);
        // A launch serves only what the final check returns (rebuild units 14
        // and 15): a cold one with no session, a rejoin with the one it
        // rejoins.
        let chosen = crate::native_controls::Serving {
            program: bin,
            workdir,
            session: launch.rejoining.as_deref(),
            ..Default::default()
        };
        launch.command = served(inputs.provider, launch.command, extra, &edge, chosen)
            .map_err(DriverError::ServingCheck)?;
        Ok(launch)
    }

    /// Resolve the resume gate and MCP resume admission for this launch.
    ///
    /// For `ClaudeFlavor::Plain` (decision 0056 addendum; decision 0075 R6):
    /// absent or empty assessment declines `unsupported-resume`; a missing or
    /// unlisted `(boundary, hands)` standing declines `restrictions-unavailable`;
    /// a listed [`ClaudeRejoinStanding`]'s paired shape is checked through
    /// [`resume_gate`], bound to the launch's actual sealed standing
    /// ([`claude_launch_standing`]), and checked against
    /// `isolated.resumes_sealed(provider, shape)`.
    ///
    /// For `ClaudeFlavor::Lanetally`: unchanged (`LANETALLY_SHAPE`).
    fn resolve_resume(
        self,
        input: &Value,
        edge: &mcp::Edge<'_>,
        isolated: &mcp::Isolated,
    ) -> (ResumeGate, bool) {
        let provider = self.provider_name();
        match self.flavor {
            ClaudeFlavor::Lanetally => (
                resume_gate(input, LANETALLY_SHAPE),
                isolated.resumes(provider, LANETALLY_SHAPE),
            ),
            ClaudeFlavor::Plain => {
                if resume_assessment(input).is_none() {
                    return (ResumeGate::Disabled("unsupported-resume"), false);
                }
                let Some(standing) = claude_rejoin_standing(input) else {
                    return (ResumeGate::Disabled("restrictions-unavailable"), false);
                };
                let shape = standing.resume_shape();
                let gate = resume_gate(input, shape);
                if matches!(gate, ResumeGate::Disabled(_)) {
                    return (gate, false);
                }
                if claude_launch_standing(edge) != Some(standing) {
                    return (ResumeGate::Disabled("restrictions-unavailable"), false);
                }
                (gate, isolated.resumes_sealed(provider, shape))
            }
        }
    }
}

/// The [`ClaudeRejoinStanding`] a `claude` launch is actually running under,
/// derived from its sealed serving inputs: `Some(Boxed*)` when the engine
/// sealed typed hands under a boxing boundary, `Some(Unboxed)` when the engine
/// sealed an unboxed launch, and `None` when no sealed serving inputs are
/// present (so an unsealed hand-invoked launch never satisfies any rejoin
/// standing).
fn claude_launch_standing(edge: &mcp::Edge<'_>) -> Option<ClaudeRejoinStanding> {
    let Some(Ok(sealed)) = edge.sealed() else {
        return None;
    };
    match sealed_servers(sealed) {
        SealedServers::Hands => sealed.dialect.stands.and_then(ClaudeRejoinStanding::boxed),
        SealedServers::Empty | SealedServers::Brokered(_) | SealedServers::NoModelSurface => {
            Some(ClaudeRejoinStanding::Unboxed)
        }
    }
}

/// Parse the `(boundary, hands)` standing stated on `input` into a recognized
/// [`ClaudeRejoinStanding`], or `None` when either marker is absent or
/// unlisted.
fn claude_rejoin_standing(input: &Value) -> Option<ClaudeRejoinStanding> {
    let (boundary, hands) = standing_markers(input)?;
    ClaudeRejoinStanding::parse(boundary, hands)
}

struct ClaudeStream {
    transcript: Transcript,
    fold: ClaudeFold,
    /// The check a boxed rejoin on an unmeasured version is held to.
    restrictions: Option<BoxedRestrictions>,
}

impl HarnessDriver for ClaudeDriver {
    type Plan = LaunchPlan;

    fn binary_override(&self) -> Override {
        match self.flavor {
            ClaudeFlavor::Plain => Override::ClaudeBin,
            ClaudeFlavor::Lanetally => Override::LanetallyBin,
        }
    }

    fn driver_name(&self) -> String {
        self.kind().capability_name().to_owned()
    }

    fn provider_name(&self) -> &'static str {
        self.kind().command_name()
    }

    fn supports_resume(&self) -> bool {
        true
    }

    fn advertises_probe(&self) -> bool {
        true
    }

    fn transcript_kind(&self) -> TranscriptKind {
        TranscriptKind::ClaudeSession
    }

    fn plan_launch(
        &self,
        ctx: &LaunchContext<'_>,
        _probe: bool,
    ) -> Result<Self::Plan, DriverError> {
        self.launch(
            ctx.bin,
            ctx.seat,
            ctx.session,
            ctx.input,
            &ctx.secrets.current(),
            None,
        )
    }

    fn pre_spawn_check(
        &self,
        _plan: &Self::Plan,
        _ctx: &LaunchContext<'_>,
    ) -> Result<(), DriverError> {
        Transcript::resolve(self.transcript_kind())
            .map(|_| ())
            .map_err(DriverError::from)
    }

    fn version_probe_target<'a>(
        &self,
        plan: &'a Self::Plan,
        ctx: &'a LaunchContext<'_>,
    ) -> Option<VersionProbeTarget<'a>> {
        Some(VersionProbeTarget::in_workdir(
            &plan.command[0],
            ctx.workdir,
        ))
    }

    fn classify_refusal(&self, event: &Row<'_>) -> Option<PreSessionRefusal> {
        claude_refusal(event)
    }

    fn is_probe_answer(&self, event: &Row<'_>) -> bool {
        event.is("/type", "assistant") && self.classify_refusal(event).is_none()
    }

    fn execute(
        &self,
        plan: Self::Plan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        let mut state = open_claude_stream(self.transcript_kind(), plan.rejoining.as_deref())?;
        state.restrictions =
            BoxedRestrictions::of(self.provider_name(), &plan, &mcp::Edge::new(ctx.input));
        let held = HeldLaunch {
            harness: self.kind().checkpoint_harness(),
            plan,
        };
        run_held(
            self,
            held,
            ctx,
            run.probe,
            run.emit,
            claude_held_fold(state),
        )
    }
}

fn open_claude_stream(
    kind: TranscriptKind,
    rejoining: Option<&str>,
) -> Result<ClaudeStream, DriverError> {
    let transcript = Transcript::resolve(kind)?;
    // Read before the process can write to the transcript it resumes.
    let fold = ClaudeFold::rejoining(transcript.home(), rejoining);
    Ok(ClaudeStream {
        transcript,
        fold,
        restrictions: None,
    })
}

fn fold_claude_row(
    row: &Row<'_>,
    classify: RefusalClassifier<'_>,
    state: &mut ClaudeStream,
    session_meta: &mut Map<String, Value>,
    emit: &mut dyn FnMut(&Emitted),
) -> RowOutcome {
    if let Some(Err(drift)) = (state.restrictions.as_mut()).map(|held| held.check(row)) {
        return RowOutcome {
            drift: Some(drift),
            ..RowOutcome::default()
        };
    }
    let refusal = fold_stream_event_with(
        row,
        Source::Claude,
        &mut state.fold,
        session_meta,
        &mut state.transcript,
        &mut |data| emit(data),
        classify,
    );
    RowOutcome {
        refusal,
        produced_result: state.fold.observed_work_or_result(),
        drift: None,
    }
}

fn finish_claude_stream(
    mut state: ClaudeStream,
    session_meta: &mut Map<String, Value>,
    emit: &mut dyn FnMut(&Emitted),
) {
    state
        .transcript
        .finish(session_meta, &mut |data| emit(data));
}

fn claude_held_fold(state: ClaudeStream) -> HeldFold<ClaudeStream> {
    HeldFold {
        state,
        fold_row: fold_claude_row,
        finish: finish_claude_stream,
    }
}

/// The command a Claude launch spawns for this driver argv and input,
/// composed and checked exactly as a real launch composes it.
fn planned_command(
    driver: ClaudeDriver,
    bin: &str,
    extra: &[String],
    session: Option<&str>,
    input: &Value,
) -> Result<Vec<String>, String> {
    let seat = SeatArgv::parse_for(driver.kind(), extra);
    driver
        .launch(bin, &seat, session, input, &[], None)
        .map(|plan| plan.command)
        .map_err(|error| error.to_string())
}

pub fn claude_command(
    bin: &str,
    extra: &[String],
    session: Option<&str>,
    input: &Value,
) -> Result<Vec<String>, String> {
    planned_command(ClaudeDriver::plain(), bin, extra, session, input)
}

/// The same reading of a LaneTally launch: claude's, composed and checked
/// under the wrapper's own name and shape, as the launch runs it
/// (operator ruling of 2026-09-30, unit 22-fix-b).
pub fn lanetally_command(
    bin: &str,
    extra: &[String],
    session: Option<&str>,
    input: &Value,
) -> Result<Vec<String>, String> {
    planned_command(ClaudeDriver::lanetally(), bin, extra, session, input)
}

/// The NAME of the first part of the seat's argv that selects a
/// conversation, if there is one. The name alone: a joined spelling's
/// value is a session id, a PR number or a URL, and the refusal that
/// names it reaches `Result.error` and the journal, where no argv value
/// may be copied (AS3).
///
/// Checked on the COLD and gate paths as much as on the resume path
/// (proposed decision 0056 ruling 6): an ambient `--continue` left in a
/// seat's passthrough would silently rejoin whatever conversation the
/// working directory last held, which is worse on a cold path than on a
/// warm one — nothing chose it. A cold-inadmissible setting refuses
/// before any provider work rather than being dropped in silence.
///
/// Where the argv parses under the claude grammar, LaneTally's too, the
/// selector is a node whose effect is a session or whose canonical name is
/// listed, named in the spelling it was written in (rebuild unit 13); a
/// value is never read as one.
#[cfg(test)]
pub(crate) fn claude_selector_conflict(extra: &[String]) -> Option<&'static str> {
    claude_selector_conflict_in(extra, placed("claude", extra).as_ref())
}

fn claude_selector_conflict_in(extra: &[String], parsed: Option<&Command>) -> Option<&'static str> {
    if let Some(command) = parsed {
        return placed_selector_conflict(command);
    }
    extra.iter().find_map(|part| {
        let name = part.split_once('=').map_or(part.as_str(), |(name, _)| name);
        all_claude_selectors()
            .find(|selector| **selector == name)
            .copied()
    })
}

fn all_claude_selectors() -> impl Iterator<Item = &'static &'static str> {
    CLAUDE_SELECTORS_WITH_VALUE
        .iter()
        .chain(CLAUDE_SELECTORS_BARE.iter())
}

fn placed_selector_conflict(command: &Command) -> Option<&'static str> {
    command
        .nodes
        .iter()
        .find(|node| {
            node.spec.effect == Effect::Session
                || all_claude_selectors().any(|selector| *selector == node.name())
        })
        .map(|node| {
            all_claude_selectors()
                .find(|selector| **selector == node.spelling)
                .copied()
                .unwrap_or(node.name())
        })
}

/// One authoritative claude restriction control, canonicalized across
/// the spellings the installed 2.1.266 help gives it. The boolean says
/// whether the measured grammar requires a value: `--strict-mcp-config`
/// stands alone, while `--permission-mode`, `--model`, `--effort`,
/// `--tools`, `--mcp-config` and the allowed/disallowed tool lists each
/// take at least one. `--allowedTools`/`--allowed-tools` are ONE control
/// under two names, so a second spelling is a duplicate rather than a
/// companion.
pub(crate) fn claude_restriction_control(part: &str) -> Option<(&'static str, bool)> {
    let name = part.split_once('=').map_or(part, |(name, _)| name);
    Some(match name {
        "--permission-mode" => ("--permission-mode", true),
        "--tools" => ("--tools", true),
        "--strict-mcp-config" => ("--strict-mcp-config", false),
        "--mcp-config" => ("--mcp-config", true),
        "--allowedTools" | "--allowed-tools" => ("--allowedTools", true),
        "--disallowedTools" | "--disallowed-tools" => ("--disallowedTools", true),
        "--model" => ("--model", true),
        "--effort" => ("--effort", true),
        _ => return None,
    })
}

/// The first authoritative claude restriction that is duplicated or
/// malformed, if there is one (AS3; proposed decision 0056 ruling 6).
///
/// The controls are the ones the engine composes the current restriction
/// plan from. A last-wins CLI resolves a second copy in the seat's own
/// favour, which is how a permission mode, tool list, MCP document,
/// allowed-tools list, model or effort could silently replace the plan
/// the operator believes applies — so a duplicate is refused before any
/// provider work rather than appended and gambled on. The same walk
/// enforces the measured arity: a value-taking control with nothing after
/// it, or with the next flag where its value belongs, is malformed.
///
/// `false` for a control that stands alone, `true` for one that takes a
/// value. Only the flag's NAME decides; the value is never classified.
///
/// Where the argv parses, the controls are its nodes, each by canonical
/// name (rebuild unit 13): the grammar has already refused a missing value
/// and a duplicate of every control it admits once, so what is left is a
/// repeated `--mcp-config` and a split value that is the lone `-`.
#[cfg(test)]
pub(crate) fn claude_restriction_conflict(extra: &[String]) -> Option<DriverError> {
    claude_restriction_conflict_in(extra, placed("claude", extra).as_ref())
}

fn claude_restriction_conflict_in(
    extra: &[String],
    parsed: Option<&Command>,
) -> Option<DriverError> {
    match parsed {
        Some(command) => placed_restriction_conflict(command),
        None => scanned_restriction_conflict(extra),
    }
}

fn placed_restriction_conflict(command: &Command) -> Option<DriverError> {
    let mut seen: Vec<&'static str> = Vec::new();
    for node in &command.nodes {
        let Some((control, takes_value)) = claude_restriction_control(node.name()) else {
            continue;
        };
        if seen.contains(&control) {
            return Some(DriverError::ClaudeDuplicateRestriction { control });
        }
        seen.push(control);
        if takes_value && !node.joined && node.values[0].starts_with('-') {
            return Some(DriverError::ClaudeValuelessRestriction { control });
        }
    }
    None
}

fn scanned_restriction_conflict(extra: &[String]) -> Option<DriverError> {
    let mut seen: Vec<&'static str> = Vec::new();
    let mut index = 0;
    while index < extra.len() {
        let part = &extra[index];
        if let Some((control, takes_value)) = claude_restriction_control(part) {
            if seen.contains(&control) {
                return Some(DriverError::ClaudeDuplicateRestriction { control });
            }
            seen.push(control);
            if takes_value && !part.contains('=') {
                match extra.get(index + 1) {
                    // A value that starts with `-` is the next flag, not
                    // this control's value; the empty string `--tools ""`
                    // is the one admitted empty value and does not.
                    Some(value) if !value.starts_with('-') => index += 1,
                    _ => return Some(DriverError::ClaudeValuelessRestriction { control }),
                }
            }
        }
        index += 1;
    }
    None
}

/// The claude command a launch spawns: the print/stream-json cold argv
/// (the permission mode, model and effort, `--tools ""`, strict MCP config
/// and boxed workspace fragment), and for a rejoin exactly `--resume <id>`
/// after it. The ONE builder the launch and the final check's rebuild share
/// (rebuild unit 13-fix-c, R4; decision 0071 ruling 10).
pub(crate) fn claude_serving(bin: &str, extra: &[String], rejoining: Option<&str>) -> Vec<String> {
    ArgvBuilder::new(bin)
        .args(["-p", "--output-format", "stream-json", "--verbose"])
        .args(extra.iter().cloned())
        .flag_opt("--resume", rejoining)
        .build()
}

/// A claude session identifier as the CLI mints and takes one: the
/// installed help calls `--session-id` a UUID, and `--resume` takes that
/// same identifier. The id reaches argv as `--resume`'s value, so a
/// spelling that could be read as a flag — or as a picker search term,
/// which is what a bare `-r` opens — is refused rather than passed on.
pub(crate) fn plain_claude_session(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// `--no-session-persistence` is admitted — it is a legitimate thing for a
/// seat to want — and it makes the shape nonresumable, which is a fact the
/// launch row reports rather than a setting to strip. Read as the parsed
/// switch where the argv parses (rebuild unit 13).
fn claude_is_persistent(provider: &str, extra: &[String]) -> bool {
    let switch = "--no-session-persistence";
    match placed(provider, extra) {
        Some(command) => !command.nodes.iter().any(|node| node.name() == switch),
        None => !extra.iter().any(|part| part == switch),
    }
}

struct ClaudePlanInputs<'a> {
    bin: &'a str,
    provider: &'static str,
    workdir: &'a str,
    bindings: &'a [crate::secret::BoundSecret],
    gate: ResumeGate,
    transcript_kind: TranscriptKind,
    extra: &'a [String],
    input: &'a Value,
    persistent: bool,
    resumes: bool,
    wrapper_digest: Option<String>,
}

fn build_claude_plan(
    inputs: &ClaudePlanInputs<'_>,
    rejoining: Option<String>,
    refusal: Option<&'static str>,
    harness_version: Option<String>,
) -> LaunchPlan {
    LaunchPlan {
        command: claude_serving(inputs.bin, inputs.extra, rejoining.as_deref()),
        rejoining,
        refusal,
        sandbox: None,
        kind: inputs.transcript_kind.label(),
        harness_version,
        wrapper_digest: inputs.wrapper_digest.clone(),
        persistent: inputs.persistent,
        confirms_from_locator: true,
        effort: None,
        unmeasured: None,
    }
}

fn qualify_claude_plan(inputs: &ClaudePlanInputs<'_>, session: Option<&str>) -> LaunchPlan {
    let probe = ArgvBuilder::new(inputs.bin).arg("--version").build();
    let target = (inputs.workdir, inputs.bindings);
    let Some(session) = session else {
        let qualification = qualify(&inputs.gate, &probe, None, target);
        return build_claude_plan(inputs, None, None, qualification.observed);
    };
    // The gate first, as on the codex and dsh paths: a closed gate names its
    // own reason, whatever the offered id or the seat's argv looks like.
    if let ResumeGate::Disabled(reason) = &inputs.gate {
        return build_claude_plan(inputs, None, Some(reason), None);
    }
    if !inputs.resumes {
        return build_claude_plan(inputs, None, Some("restrictions-unavailable"), None);
    }
    if !plain_claude_session(session) {
        return build_claude_plan(inputs, None, Some("invalid-session-id"), None);
    }
    if !inputs.persistent {
        return build_claude_plan(inputs, None, Some("nonpersistent-session"), None);
    }
    let qualification = qualify(
        &inputs.gate,
        &probe,
        originating_harness_version(inputs.input),
        target,
    );
    match qualification.refusal {
        Some(refusal) => build_claude_plan(inputs, None, Some(refusal), qualification.observed),
        None => LaunchPlan {
            unmeasured: qualification.unmeasured,
            ..build_claude_plan(
                inputs,
                Some(session.to_string()),
                None,
                qualification.observed,
            )
        },
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::{
    assert_claude_measurement_does_not_enable_wrapper, claude_launch,
    compiled_claude_read_limit_plan, lifted_work_site_isolation, run_claude_on_hold,
    seal_claude_boxed_launch, seal_claude_unboxed_launch, seal_claude_work_site,
};
