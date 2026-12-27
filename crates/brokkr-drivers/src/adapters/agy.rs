//! `brokkr driver agy`: Antigravity CLI as a trusted harness at level 1
//! (#1200; decision 0075) and, where its site boxes its hands, at level 3
//! (#1224). The seat was never resumed at level 1; it rejoins its kept
//! conversation only at the measured standings, where the engine offers
//! one (#1227, #1492, rules R5 and R6). It runs under a HOME the engine owns, and it
//! never reads a turn agy stopped at a denial, or a model it did not pin, as
//! an answer. The facts come from the controller's hand measurement of
//! Antigravity CLI 1.5.13 (`docs/evidence/adapters/agy-cli-1-5.md`).
//!
//! - The prompt goes on stdin as one `stream-json` user line, which closing
//!   stdin ends (`stdin-stream-json`); `-p` would put it in argv and takes
//!   the next argument as its value (`p-takes-next-flag`).
//! - Permissions ride one `--settings` value of `permissions.allow` rules
//!   (`allow-list-*`), and `--mode accept-edits` runs a write in the
//!   workspace (`denied-command-accept-edits`).
//! - A boxed launch ([`Hands::Boxed`]) is left one tool, the engine's: no
//!   mode, the engine's rules alone, a gate that lists `call_mcp_tool`
//!   alone, and no `--allow` (the record's fourth measurement).
//! - The engine's HOME ([`home`]), its gate ([`gate`]) and the fold
//!   ([`fold`]) each have one home below.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};

use super::escapes::plain_evidence;
use super::mcp;
use super::spawn::spawn_fed_in;
use super::stream_turn::{streamed_lines, Turn};
use super::{secret, Emitted, Invocation, LaunchTerminal};
use crate::drivers::ArgvBuilder;

mod effort;
mod errors;
mod fold;
mod gate;
mod hands;
mod home;
mod keep;
mod rejoin;
mod restore;
mod roots;

#[cfg(test)]
use super::mcp::McpRefusal;
use super::stream_turn::{plain, Observed};
use super::LaunchHold;
#[cfg(test)]
use crate::native_controls::SealedBoundary;
use crate::PreSessionRefusal;
pub(crate) use errors::{Ended, LaunchError};
#[cfg(test)]
use fold::Failed;
use fold::{AgyFold, Verdict};
pub(super) use gate::{gate, gate_listed};
use hands::Hands;
use home::{Home, Homes, Written};

/// What every agy launch runs first: a stream turn read from stdin.
const HEAD: [&str; 4] = [
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
];

/// The three controls a seat's argv may carry, each once and each with one
/// value: the adapter's model flag, its effort flag and its tool
/// permissions flag (`docs/examples/adapters/agy.json`). `--allow` is the
/// driver's own word, turned into the launch's one `--settings` value.
const CONTROLS: [&str; 3] = ["--model", "--effort", "--allow"];

/// The one flag every launch's rules ride.
const SETTINGS: &str = "--settings";

/// The rule forms the driver writes: agy ignores a rule it cannot parse
/// without a word (`settings-unparsable-rule`), so no other is written.
const RULE_FORMS: [&str; 2] = ["command(", "mcp("];

/// The names of the child's environment the engine owns for an agy seat,
/// which no seat binds: its HOME (J1), its `PWD`, the resolved working
/// directory agy walks up from (L2), and the switch that keeps a turn from
/// starting agy's self-updater (`updater-default`, `updater-disabled-true`;
/// decision 0124).
const HOME: &str = "HOME";
const PWD: &str = "PWD";
const AUTO_UPDATE: &str = "AGY_CLI_DISABLE_AUTO_UPDATE";
const OWNED: [&str; 3] = [HOME, PWD, AUTO_UPDATE];

/// The one value of [`AUTO_UPDATE`] measured to stop the updater; `1` does
/// not (`updater-disabled`).
const NO_UPDATE: &str = "true";

/// The words the invocation's stderr holds in place of a signed-out agy's:
/// its sign-in block is a prompt to the operator holding a URL made for one
/// attempt, and is not evidence (J4).
const SIGN_IN_WITHHELD: &str =
    "agy wrote its sign-in request on stderr, which brokkr does not keep: it holds a link made \
     for one attempt (#1200)\n";

/// One agy launch: the command spawned, the model id it pins, and any effort
/// it passes with `--effort`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Launch {
    pub(crate) command: Vec<String>,
    pub(super) pin: String,
    pub(super) effort: Option<String>,
}

/// The value of each of [`CONTROLS`] `extra` writes, in their order. A
/// token that is none of them refuses by its name; a value is never named.
fn admitted(extra: &[String]) -> Result<[Option<&String>; 3], LaunchError> {
    let mut values: [Option<&String>; 3] = [None; 3];
    let mut parts = extra.iter();
    while let Some(part) = parts.next() {
        let Some(slot) = CONTROLS.iter().position(|control| control == part) else {
            let name = part.split('=').next().unwrap_or_default();
            return Err(match part.starts_with('-') {
                true => LaunchError::Unadmitted(name.to_string()),
                false => LaunchError::Positional,
            });
        };
        let control = CONTROLS[slot];
        if values[slot].is_some() {
            return Err(LaunchError::Doubled(control));
        }
        let value = parts
            .next()
            .filter(|value| !value.is_empty() && !value.starts_with('-'));
        values[slot] = Some(value.ok_or(LaunchError::Valueless(control))?);
    }
    Ok(values)
}

/// The launch for `extra`, the arguments behind the driver's `--`, with
/// `hands`: the head, the mode, the pin, the effort where the seat names
/// one, and the one `--settings` value, which holds the seat's grants on a
/// native launch and the engine's rules alone on a boxed one, where a
/// seat's `--allow` refuses.
fn launch(bin: &str, extra: &[String], hands: Hands<'_>) -> Result<Launch, LaunchError> {
    let [pin, effort, allow] = admitted(extra)?;
    let pin = pin.ok_or(LaunchError::Unpinned)?;
    if !plain(pin) {
        return Err(LaunchError::Unplain);
    }
    let allowed: Vec<&str> = match (hands, allow) {
        (Hands::Boxed(_, _), Some(_)) => return Err(LaunchError::BoxedGrant),
        (Hands::Boxed(_, rules), None) => rules.iter().map(String::as_str).collect(),
        (Hands::Native, allow) => allow.map_or_else(Vec::new, |allow| allow.split(',').collect()),
    };
    for rule in &allowed {
        targeted(target(rule).ok_or(LaunchError::Unruled)?)?;
    }
    let command = ArgvBuilder::new(bin)
        .args(HEAD)
        .args(hands.mode().iter().copied())
        .flag_opt(CONTROLS[0], Some(pin.as_str()))
        .flag_opt(CONTROLS[1], effort.map(String::as_str))
        .args([SETTINGS, &settings(&allowed)])
        .build();
    Ok(Launch {
        command,
        pin: pin.clone(),
        effort: effort.cloned(),
    })
}

/// The target of `rule` where it is one of [`RULE_FORMS`].
fn target(rule: &str) -> Option<&str> {
    RULE_FORMS.iter().find_map(|form| {
        rule.strip_prefix(form)
            .and_then(|rest| rest.strip_suffix(')'))
    })
}

/// A rule's target checked whole (J12): not empty and not blank, with no
/// blank at either end, no control character and no parenthesis. Several
/// words are a prefix of a command's (`rule-multi-word-prefix`).
fn targeted(target: &str) -> Result<(), LaunchError> {
    let odd = |c: char| c.is_control() || c == '(' || c == ')';
    let ends = [target.chars().next(), target.chars().last()];
    let blank_end = ends.iter().any(|end| end.is_none_or(char::is_whitespace));
    match blank_end || target.chars().any(odd) {
        true => Err(LaunchError::Untargeted),
        false => Ok(()),
    }
}

#[derive(Serialize)]
struct Settings<'a> {
    permissions: Permissions<'a>,
}

#[derive(Serialize)]
struct Permissions<'a> {
    allow: &'a [&'a str],
}

/// The launch's one `--settings` value: the session's allow rules. Its one
/// home, so no launch carries a second.
fn settings(allow: &[&str]) -> String {
    let permissions = Permissions { allow };
    serde_json::to_string(&Settings { permissions }).expect("the settings serialize")
}

#[derive(Serialize)]
struct UserLine<'a> {
    event: &'static str,
    message: Message<'a>,
}

#[derive(Serialize)]
struct Message<'a> {
    content: &'a str,
}

/// `prompt` as the one stdin line agy reads a turn from.
fn stdin_line(prompt: &str) -> String {
    let line = UserLine {
        event: "user",
        message: Message { content: prompt },
    };
    serde_json::to_string(&line).expect("a user line serializes") + "\n"
}

/// How the caller started this agy seat: any offered conversation id and
/// whether this is a one-turn probe whose checkpoints are discarded (#1227 U4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct StartMode<'a> {
    pub(crate) session: Option<&'a str>,
    pub(crate) probe: bool,
}

impl<'a> StartMode<'a> {
    /// The conversation id offered for rejoin, or `None` for a cold start
    /// (including every probe, which never rejoins a prior conversation).
    ///
    /// Single source of truth shared by `AgyDriver::plan_launch`,
    /// `restore::plan_launch_with`, and test helpers (decision 0071 ruling 5)
    /// so MCP isolation admission (`Cold` vs `Replacement`) and launch
    /// execution can never diverge.
    pub(crate) fn offered_session(self) -> Option<&'a str> {
        self.session.filter(|_| !self.probe)
    }

    /// Whether this start offers a conversation for rejoin (`Replacement` MCP
    /// isolation rather than `Cold`).
    pub(crate) fn is_offered(self) -> bool {
        self.offered_session().is_some()
    }
}

/// One agy seat, start to end. Every error the seat ends with, its launch's
/// and its turn's alike, is rendered here, once, and passes the seat's
/// bindings last: no shared path masks an error a driver returns.
#[cfg(test)]
pub(super) fn drive(
    pinned: super::Pinned<'_>,
    mode: StartMode<'_>,
    prompt: &str,
    input: &Value,
    bindings: &[secret::BoundSecret],
    emit: &mut impl FnMut(&Emitted),
) -> Result<Invocation, String> {
    turn(pinned, mode, (prompt, input, bindings), emit).map_err(|ended| rendered(&ended, bindings))
}

/// How a seat `ended`, in its words, masked once through `bindings`: the
/// one render [`drive`] gives every end.
pub(crate) fn rendered(ended: &Ended, bindings: &[secret::BoundSecret]) -> String {
    secret::mask_text(ended.to_string().as_bytes(), bindings)
}

/// The seat's composed arguments, the launch [`prepared`] from them under
/// the driver's own temporary root, HOME and executable, and its turn,
/// before the one mask. A seat binding a name of [`OWNED`] is refused before
/// anything else.
#[cfg(test)]
fn turn(
    pinned: super::Pinned<'_>,
    mode: StartMode<'_>,
    (prompt, input, bindings): (&str, &Value, &[secret::BoundSecret]),
    emit: &mut impl FnMut(&Emitted),
) -> Result<Invocation, Ended> {
    turn_with(
        pinned,
        mode,
        (prompt, input, bindings),
        emit,
        &mut rejoin::noop_hook,
    )
}

#[cfg(test)]
fn turn_with(
    pinned: super::Pinned<'_>,
    mode: StartMode<'_>,
    (prompt, input, bindings): (&str, &Value, &[secret::BoundSecret]),
    emit: &mut impl FnMut(&Emitted),
    on_restore: &mut dyn FnMut(rejoin::CopyPoint<'_>),
) -> Result<Invocation, Ended> {
    let prepared = plan_turn(
        pinned.binary,
        pinned.extra,
        input,
        mode.is_offered(),
        bindings,
    )?;
    invoke_with(&prepared, mode, input, prompt, bindings, emit, on_restore)
}

/// Validate bindings, compose native controls, settle the driver's roots,
/// and prepare the engine HOME before any kept conversation is touched
/// (#1227 L7, #1325).
pub(crate) fn plan_turn(
    bin: &str,
    extra: &[String],
    input: &Value,
    offered: bool,
    bindings: &[secret::BoundSecret],
) -> Result<Prepared, Ended> {
    let workdir = input.get("workdir").and_then(Value::as_str).unwrap_or("");
    let root = mcp::host_config_root(workdir, input).map_err(LaunchError::Unhomed)?;
    plan_turn_in(
        bin,
        extra,
        input,
        offered,
        bindings,
        (root, std::env::var_os(HOME)),
    )
}

/// [`plan_turn`] given raw `(temp_dir, HOME)` values so tests can drive root
/// settling through a launch without mutating the test process's `TMPDIR`
/// (#1325).
fn plan_turn_in(
    bin: &str,
    extra: &[String],
    input: &Value,
    offered: bool,
    bindings: &[secret::BoundSecret],
    (temp, operator): (PathBuf, Option<std::ffi::OsString>),
) -> Result<Prepared, Ended> {
    let bound = |name: &&str| bindings.iter().any(|binding| binding.name() == *name);
    if let Some(name) = OWNED.into_iter().find(bound) {
        return Err(LaunchError::Owned(name).into());
    }
    let (composed, controls) = super::composed_launch_with_controls("agy", extra, input)?;
    let settled = roots::SettledRoots::settle(temp, operator)?;
    let brokkr = mcp::engine_executable();
    Ok(prepared(
        bin,
        &composed.extra,
        input,
        offered,
        controls.as_ref(),
        settled.homes(),
        &brokkr,
    )?)
}

/// What one launch runs with: the engine's HOME, the launch, and the
/// resolved working directory, which the child runs in, its `PWD` names
/// (L2) and the workspace check reads directly before the spawn (M1).
pub(crate) struct Prepared {
    home: Home,
    operator_home: Option<PathBuf>,
    declared: bool,
    declared_root: bool,
    isolated_resumes: bool,
    admitted: Vec<&'static str>,
    pub(crate) launch: Launch,
    workdir: String,
}

impl Prepared {
    /// The resolved working directory the agy child and its `--version` probe
    /// run in.
    pub(crate) fn workdir(&self) -> &str {
        &self.workdir
    }

    /// The engine-owned environment (`HOME`, `PWD`, `AGY_CLI_DISABLE_AUTO_UPDATE`)
    /// passed to both the agy `--version` probe and the session child
    /// (decision 0071 ruling 5).
    pub(crate) fn owned_env(&self) -> [(&str, &str); 3] {
        [
            (HOME, self.home.path()),
            (PWD, self.workdir.as_str()),
            (AUTO_UPDATE, NO_UPDATE),
        ]
    }
}

fn prepared(
    bin: &str,
    extra: &[String],
    input: &Value,
    offered: bool,
    controls: Option<&crate::native_controls::Controls>,
    homes: Homes<'_>,
    brokkr: &Path,
) -> Result<Prepared, LaunchError> {
    prepared_with(
        bin,
        extra,
        input,
        offered,
        controls,
        (homes, brokkr),
        home::made,
    )
}

/// [`prepared`], the engine's HOME made by `made`.
fn prepared_with(
    bin: &str,
    extra: &[String],
    input: &Value,
    offered: bool,
    controls: Option<&crate::native_controls::Controls>,
    (homes, brokkr): (Homes<'_>, &Path),
    made: impl FnOnce(Homes<'_>, Written<'_>) -> Result<Home, LaunchError>,
) -> Result<Prepared, LaunchError> {
    let edge = mcp::Edge::new(input);
    let boxing = mcp::agy_boxing(&edge)?;
    let unserved = |refusal| match boxing {
        Some(boundary) => LaunchError::Unserved(boundary, refusal),
        None => LaunchError::Mcp(refusal),
    };
    let isolated = mcp::isolated("agy", &edge, extra, offered).map_err(unserved)?;
    let workdir = input.get("workdir").and_then(Value::as_str).unwrap_or("");
    let served = mcp::agy_set(&edge, &isolated, workdir).map_err(unserved)?;
    let hands = Hands::of(boxing, &served.rules)?;
    let isolated_resumes = restore::agy_rejoin_standing(input).is_some_and(|(standing, shape)| {
        hands.standing() == standing && mcp::agy_resumes(&edge, &isolated, shape)
    });
    let launch = launch(bin, &isolated.argv, hands)?;
    let workdir = home::resolved(workdir)?;
    let web_search = gate::web_search(controls)?;
    let admitted = gate::listed(hands, web_search);
    let hooks = gate::hooks(brokkr, &admitted)?;
    let written = Written {
        mcp: &served.document,
        hooks: &hooks,
    };
    let declared = crate::DeclaredTranscriptKind::read_from(input)
        .map_err(LaunchError::DeclaredTranscriptKind)?
        .is_some_and(|kind| kind.is_agy_conversation());
    let declared_root = crate::DeclaredTranscriptKind::read_root_session_from(input)
        .map_err(LaunchError::DeclaredRootSessionKind)?
        .is_some_and(|kind| kind.is_agy_conversation());
    let operator_home = homes.operator.map(Path::to_path_buf);
    let home = made(homes, written)?;
    Ok(Prepared {
        home,
        operator_home,
        declared,
        declared_root,
        isolated_resumes,
        admitted,
        launch,
        workdir,
    })
}

/// Refuse a configured workspace before any harness child (including
/// `--version`) spawns (#1240 H2).
pub(crate) fn check_workspace_unconfigured(prepared: &Prepared) -> Result<(), Ended> {
    home::unconfigured(&prepared.workdir)?;
    Ok(())
}

pub(crate) fn invoke_prepared(
    prepared: &Prepared,
    mode: StartMode<'_>,
    input: &Value,
    prompt: &str,
    bindings: &[secret::BoundSecret],
    emit: &mut impl FnMut(&Emitted),
) -> Result<Invocation, Ended> {
    invoke_with(
        prepared,
        mode,
        input,
        prompt,
        bindings,
        emit,
        &mut rejoin::noop_hook,
    )
}

#[cfg(test)]
use invoke_prepared as invoke;

fn invoke_with(
    prepared: &Prepared,
    mode: StartMode<'_>,
    input: &Value,
    prompt: &str,
    bindings: &[secret::BoundSecret],
    emit: &mut impl FnMut(&Emitted),
    on_restore: &mut dyn FnMut(rejoin::CopyPoint<'_>),
) -> Result<Invocation, Ended> {
    let owned = prepared.owned_env();
    let line = stdin_line(prompt);
    home::unconfigured(&prepared.workdir)?;
    let planned = restore::plan_launch_with(prepared, mode, input, &owned, bindings, on_restore);
    // Held across restore, turn and post-turn keep; puts `rejoin/` back only
    // when the rejoin is never confirmed, otherwise cleans up the set-aside
    // copy on drop while still holding the exclusive lock.
    let mut lease = planned.lock;
    let command = planned.plan.command.clone();
    let mut hold = LaunchHold::new("agy", planned.plan);
    let mut fold = AgyFold::new(
        &prepared.launch.pin,
        prepared.launch.effort.as_deref(),
        &prepared.admitted,
        bindings,
    );
    // Workspace admission is the last check before spawn, after restore.
    home::unconfigured(&prepared.workdir)?;
    let fed = spawn_fed_in(&command, &line, (&prepared.workdir, &owned), bindings)?;
    let mut session_meta = Map::new();
    let mut read = |fold: &mut AgyFold<'_>, line: &[u8]| {
        let step = fold.read(line, &mut session_meta, &mut hold, &mut *emit);
        if let Some(lease) = lease.as_mut() {
            if hold.terminal() == LaunchTerminal::Resumed {
                lease.confirm();
            }
        }
        step
    };
    let ended = streamed_lines(fed, &mut fold, &mut read, AgyFold::observed_outcome)?;
    let (conversation, pin_confirmed) = (fold.take_conversation(), fold.pinned());
    let launch_terminal = hold.terminal();
    let Concluded {
        mut outcome,
        began_work,
        result_exists,
    } = concluded(fold, ended, session_meta, input, bindings, launch_terminal);
    if let Some(notice) = planned.restore_notice {
        keep::report_notice(&mut outcome, &notice, bindings);
    }
    let refused_to_start = outcome.as_ref().is_ok_and(|inv| {
        super::lost::refusal_to_start(
            inv.refusal.clone(),
            began_work,
            || result_exists,
            inv.exit_code,
            inv.launch,
        )
        .is_some()
    });
    rejoin::publish_turn(
        rejoin::TurnKeep {
            declared: rejoin::DeclaredKinds {
                transcript: prepared.declared,
                root: prepared.declared_root,
            },
            probe: mode.probe,
            refused_to_start,
            pin_confirmed,
            conversation: &conversation,
            engine_home: Path::new(prepared.home.path()),
            operator_home: prepared.operator_home.as_deref(),
            bindings,
            base_model: &prepared.launch.pin,
            prior_transcript_rows: lease
                .as_ref()
                .map_or(0, restore::RejoinLease::prior_transcript_rows),
        },
        &mut hold,
        &mut outcome,
        emit,
    );
    outcome
}

struct Concluded {
    outcome: Result<Invocation, Ended>,
    began_work: bool,
    result_exists: bool,
}

fn concluded(
    mut fold: AgyFold<'_>,
    ended: Turn,
    session_meta: Map<String, Value>,
    input: &Value,
    bindings: &[secret::BoundSecret],
    launch: LaunchTerminal,
) -> Concluded {
    let Turn {
        exit_code,
        clean,
        captured,
        unread,
    } = ended;
    fold.unreadable(unread);
    let observed = Observed::of(captured.bytes());
    let signed_out = fold.signed_out() || observed.said(fold::SIGNED_OUT);
    let quota_on_stderr = (exit_code != 0)
        .then(|| fold::quota::from_stderr(&observed, bindings))
        .flatten();
    let result_file = super::lost::ResultFile::observe(input);
    let result_exists = result_file.exists();
    let began_work = fold.worked();
    let stderr = match signed_out {
        true => plain_evidence(SIGN_IN_WITHHELD.as_bytes(), bindings),
        false => captured.evidence(|raw| plain_evidence(raw, bindings)),
    };
    if launch.is_unsettled() {
        return Concluded {
            outcome: Ok(Invocation {
                exit_code,
                session_meta: Map::new(),
                notes: String::new(),
                failure_diagnostic: String::new(),
                stderr,
                state: None,
                refusal: None,
                refusal_after_start: None,
                answer: None,
                launch,
                result_exists: Some(result_exists),
            }),
            began_work: false,
            result_exists,
        };
    }
    let verdict = fold.verdict_with(exit_code, signed_out, quota_on_stderr);
    let delivered = clean && result_file.delivered();
    let (refusal, answer) = match judged(verdict, began_work || delivered, bindings) {
        Ok(judged) => judged,
        Err(ended) => {
            return Concluded {
                outcome: Err(ended),
                began_work,
                result_exists,
            };
        }
    };
    Concluded {
        outcome: Ok(Invocation {
            exit_code,
            session_meta,
            notes: String::new(),
            failure_diagnostic: String::new(),
            stderr,
            state: None,
            refusal,
            refusal_after_start: None,
            answer,
            launch,
            result_exists: Some(result_exists),
        }),
        began_work,
        result_exists,
    }
}

/// The turn's refusal and answer from its `verdict`, or how it ended with
/// neither: a failure, or a refusal behind work the seat already did. The
/// refusal is masked where the shared driver masks every adapter's
/// ([`super::masked_refusal`]); the answer, which no shared path reads,
/// passes `bindings` here, and rides as the claude and qoder folds' would,
/// where nothing journals it; the result file is the seat's result (J7).
fn judged(
    verdict: Verdict,
    worked: bool,
    bindings: &[secret::BoundSecret],
) -> Result<(Option<PreSessionRefusal>, Option<Value>), Ended> {
    match verdict {
        Verdict::Failed(failed) => Err(Ended::Failed(failed)),
        Verdict::Refused(late) if worked => Err(Ended::Late(late)),
        Verdict::Refused(refused) => Ok((Some(refused), None)),
        Verdict::Answer(response) => {
            let response = secret::mask_text(response.as_bytes(), bindings);
            Ok((None, Some(Value::String(response))))
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
