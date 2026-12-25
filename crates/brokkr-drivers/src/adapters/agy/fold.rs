//! Agy's stream folded (#1200, G9). The stream is agy's own shape, not
//! Claude Code's (the record's Facts): one `init`, `step_update` rows, and
//! one `result` per turn. Each line is read as agy wrote its bytes, and a
//! known row is typed once, straight from its text, before any mask; nothing
//! of it is carried past this module as JSON. The pin, the status, the
//! denial, the response and the signed-out words are each read from that
//! one typed row (J2, K1).
//!
//! - One launch is one turn (J3): a second `init`, a second `result`, a
//!   known row behind the `result`, a known row that does not type, one that
//!   repeats a key the fold reads or writes an array in the place of an
//!   object, and a line that is not UTF-8 each fail the turn. A line that is not JSON, and one whose `event` the fold does
//!   not know, are passed over and change nothing the verdict reads (K6).
//!   Once a fault is seen, no later row changes the verdict.
//! - The served model is init's `model`, which repeats the slug as asked; a
//!   seat whose init names another is refused before any row counts.
//! - A turn agy stopped at a denial is a success by every outer sign: the
//!   only sign is the result's `denied_actions`. A denied step's own
//!   `state` is not reliable (`ERROR` in `denied-command-default`, `DONE`
//!   in `denied-command-accept-edits`), so it is never read for one.
//! - The verdict is read in one order ([`AgyFold::verdict`], K2); failures
//!   and refusals behind a typed result name its status first (K5, L5).
//! - Every agy word the driver names is masked whole first, then escaped and
//!   bounded (K3). The answer is a `SUCCESS` result's non-empty `response` (J7).
//! - Cold turn: `result.usage` is the invocation's own (tokens, no price or
//!   cache-write); `step_update.usage` is ignored. Confirmed rejoin: tokens
//!   come solely from `step_update.usage` (typed under K1) and `num_turns` is
//!   omitted. Cache read adds back into inclusive input; thinking is reasoning.

use std::fmt;

use brokkr_protocol::adapter_data::Observation;
use serde_json::{Map, Value};
use thiserror::Error;

use super::super::capability_calls::{onto_row, read_agy};
use super::super::refusal::refusal_reason;
use super::super::row::Ident;
use super::super::stream_turn::Line;
use super::super::{
    add_usage, secret, Confirmation, Emitted, LaunchHold, Step as DriverStep, EFFORT_NOT_REPORTED,
};
use crate::PreSessionRefusal;

pub(super) mod quota;
mod wire;

use quota::{QuotaRefusal, ResultQuota};
pub(super) use wire::{read_conversation_id, Conversation, Event};
use wire::{Ending, Init, Row, Status, Step, StepState, StepType, Tags, Usage};

/// The words agy writes when it is signed out, in a result's `error` and on
/// stderr (the record's `signed-out` turn). Only matched, on the text as agy
/// wrote it.
pub(super) const SIGNED_OUT: &str = "authentication failed or timed out";

/// The most characters of a word of agy's the driver's words name.
const NAMED: usize = 40;

/// A turn that ended with no answer, in the driver's own words: no byte of
/// agy's but a word [`named`] built.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(super) enum Failure {
    #[error(
        "agy stopped the turn at a denial of {}: a turn agy stopped at a denial is not an answer \
         (#1200)",
        .0.join(", ")
    )]
    Denied(Vec<String>),
    /// A `SUCCESS` with an empty response, which the failure's [`Seen`]
    /// names (M4).
    #[error("agy's response was empty, which is not an answer (#1200)")]
    Empty,
    /// A status that is not `SUCCESS`, which the failure's [`Seen`] names.
    #[error("agy's turn ended with a status that is not SUCCESS, which is not an answer (#1200)")]
    Unsuccessful,
    #[error("agy's turn ended with no result, so it gave no answer (#1200)")]
    Unended,
    #[error("agy exited {0}, so the turn gave no answer (#1200)")]
    Exited(i32),
    #[error("agy wrote a second init row, and one launch is one turn (#1200)")]
    Reinitialized,
    #[error("agy wrote {} behind the turn's result, and one launch is one turn (#1200)", .0.row())]
    Behind(Event),
    #[error("agy wrote {} the driver cannot read, so the turn gave no answer (#1200)", .0.row())]
    Unread(Event),
    #[error("agy wrote a line that is not UTF-8, so the turn gave no answer (#1200)")]
    NotText,
    /// A stdout that failed to read before its end (L3).
    #[error("agy's stdout could not be read to its end, so the turn gave no answer (#1200)")]
    Unreadable,
}

/// What the turn's result and exit add to the words of a verdict that is
/// no answer: the first result's status where one came, named before the
/// verdict's own words (K5, L5), and the print timeout where a fault agy
/// ended its turn behind outranked it, named after them (K2, L4).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Seen {
    pub(super) status: Option<String>,
    pub(super) timed_out: bool,
}

impl Seen {
    /// `words` with what was seen around them: the status first, so no
    /// bound applied behind it cuts it, and the timeout last.
    fn around(&self, words: impl fmt::Display) -> String {
        let status = (self.status.as_ref())
            .map(|status| format!("agy's result had status {status}; "))
            .unwrap_or_default();
        let timed_out = match self.timed_out {
            true => "; agy then exited 3 at its own print timeout",
            false => "",
        };
        format!("{status}{words}{timed_out}")
    }
}

/// A failure, with what the turn's result and exit add to its words.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{}", .seen.around(&self.failure))]
pub(crate) struct Failed {
    pub(super) failure: Failure,
    pub(super) seen: Seen,
}

/// How a turn ended, read from its stream and exit: the answer it gave, a
/// refusal, or a failure.
#[derive(Debug, PartialEq)]
pub(super) enum Verdict {
    Answer(String),
    Refused(PreSessionRefusal),
    Failed(Failed),
}

/// What the turn's init said of the model agy served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Served {
    /// No init row has arrived.
    Awaited,
    /// The init named no model.
    Unnamed,
    /// The init named the pin.
    Pinned,
}

/// The first fault a turn showed, which no later row changes: a failure,
/// or the refusal the harness was stopped at.
enum Fault {
    Failed(Failure),
    Refused(PreSessionRefusal),
}

/// Agy's rows read for the model they served and the turn's end.
pub(super) struct AgyFold<'a> {
    pin: String,
    effort: Option<String>,
    /// The tool names the turn's gate hook admitted, computed once at launch
    /// preparation (`gate::listed`).
    admitted: &'a [&'static str],
    /// What every word of agy's the driver names is masked through first.
    bindings: &'a [secret::BoundSecret],
    served: Served,
    /// Conversation id from the turn's first `init` row (#1227 U5).
    conversation: Conversation,
    /// The model responses folded as turns.
    turns: u64,
    /// Whether any `seat-turn` row (an answer's or a tool call's) has been emitted.
    worked: bool,
    /// Sum of `usage` members carried by this invocation's `step_update` rows.
    step_usage: Usage,
    /// Whether any known row arrived.
    rows: bool,
    /// Whether the first typed result's error said agy is signed out.
    signed_out: bool,
    /// Quota and reset facts from the first typed result's error.
    quota: ResultQuota,
    /// The first typed result's status, [`named`], fault or none (L5).
    status: Option<String>,
    ending: Option<Ending>,
    fault: Option<Fault>,
}

impl<'a> AgyFold<'a> {
    pub(super) fn new(
        pin: &str,
        effort: Option<&str>,
        admitted: &'a [&'static str],
        bindings: &'a [secret::BoundSecret],
    ) -> AgyFold<'a> {
        AgyFold {
            pin: pin.to_string(),
            effort: effort.map(str::to_string),
            admitted,
            bindings,
            served: Served::Awaited,
            conversation: Conversation::None,
            turns: 0,
            worked: false,
            step_usage: Usage::default(),
            rows: false,
            signed_out: false,
            quota: ResultQuota::None,
            status: None,
            ending: None,
            fault: None,
        }
    }

    /// Whether any `seat-turn` row (an answer's or a tool call's) has been
    /// emitted for the seat (decision 0155 ruling 2).
    pub(super) fn worked(&self) -> bool {
        self.worked
    }

    /// Whether stdout observed a `seat-turn` row (an answer or a tool call) or
    /// a typed `result` row (including refusal/error results), used to absorb
    /// prompt `BrokenPipe` uniformly with every other stdin-fed model harness
    /// (decision 0133 ruling 4).
    pub(super) fn observed_outcome(&self) -> bool {
        self.worked() || self.status.is_some()
    }

    /// Take what the turn's `init` row named as its conversation id.
    pub(super) fn take_conversation(&mut self) -> Conversation {
        std::mem::replace(&mut self.conversation, Conversation::None)
    }

    /// Whether init named the pin.
    pub(super) fn pinned(&self) -> bool {
        self.served == Served::Pinned
    }

    /// Whether a result said agy is signed out, read as agy wrote it.
    pub(super) fn signed_out(&self) -> bool {
        self.signed_out
    }

    /// `text`, a word of agy's, as the driver's words name it.
    fn named(&self, text: &str) -> String {
        named(text, self.bindings)
    }

    /// One line of agy's stdout, as its bytes. On an unconfirmed rejoin, the
    /// confirming `init` is the only stdout line read; any other first line
    /// leaves the launch unsettled (`Line::Unsettled`) and stops agy at once.
    /// Otherwise, `Line::Stopped` is the seat's refusal, which stops the
    /// harness: init named another model than the pin, or a step arrived
    /// before init named one. A line that is not UTF-8, a known row out of
    /// its turn's order and one that does not type are the turn's fault; once
    /// one is seen, the first typed result still gives its status and its
    /// signed-out words, and nothing else is read.
    pub(super) fn read(
        &mut self,
        line: &[u8],
        session_meta: &mut Map<String, Value>,
        hold: &mut LaunchHold,
        emit: &mut impl FnMut(&Emitted),
    ) -> Line {
        if hold.unconfirmed_rejoin() {
            return self.confirm_rejoin(line, session_meta, hold);
        }
        let Ok(text) = std::str::from_utf8(line) else {
            self.fault.get_or_insert(Fault::Failed(Failure::NotText));
            return Line::Read;
        };
        let Ok(Tags {
            known: Some(event),
            named,
        }) = serde_json::from_str::<Tags>(text)
        else {
            return Line::Read;
        };
        self.rows = true;
        let Some(row) = event
            .typed(text, hold.rejoining().is_some())
            .filter(|_| named == 1)
        else {
            self.fault
                .get_or_insert(Fault::Failed(Failure::Unread(event)));
            return Line::Read;
        };
        if let (Row::Result(result), None) = (&row, &self.status) {
            self.signed_out = result.signed_out();
            self.quota = quota::from_result(result, self.bindings);
            self.status = Some(self.named(result.status.word()));
        }
        match (&self.fault, &self.ending) {
            (Some(_), _) => Line::Read,
            (None, Some(_)) => {
                self.fault = Some(Fault::Failed(Failure::Behind(event)));
                Line::Read
            }
            (None, None) => self.fold(row, text, session_meta, hold, emit),
        }
    }

    /// First stdout line on a rejoin: only a well-typed `init` naming the
    /// offered UUID confirms the launch; any other line leaves it unsettled.
    fn confirm_rejoin(
        &mut self,
        line: &[u8],
        session_meta: &mut Map<String, Value>,
        hold: &mut LaunchHold,
    ) -> Line {
        let Ok(text) = std::str::from_utf8(line) else {
            return Line::Unsettled;
        };
        let Ok(Tags {
            known: Some(Event::Init),
            named: 1,
        }) = serde_json::from_str::<Tags>(text)
        else {
            return Line::Unsettled;
        };
        let Some(init) = Event::typed_init(text) else {
            return Line::Unsettled;
        };
        self.rows = true;
        self.initialized(init, text, session_meta, hold)
    }

    /// A row in its turn's order.
    fn fold(
        &mut self,
        row: Row,
        text: &str,
        session_meta: &mut Map<String, Value>,
        hold: &mut LaunchHold,
        emit: &mut impl FnMut(&Emitted),
    ) -> Line {
        match row {
            Row::Init(_) if self.served != Served::Awaited => {
                self.fault = Some(Fault::Failed(Failure::Reinitialized))
            }
            Row::Init(init) => return self.initialized(init, text, session_meta, hold),
            Row::Step(_) if !self.pinned() => {
                let refused = unconfirmed(&self.pin, self.bindings, &Seen::default());
                return Line::Stopped(self.stopped(refused));
            }
            Row::Step(step) => self.step(&step, emit),
            Row::Result(result) => self.ended(result, session_meta, hold.rejoining().is_some()),
        }
        Line::Read
    }

    /// `refused` as the fault the harness is stopped at.
    fn stopped(&mut self, refused: PreSessionRefusal) -> PreSessionRefusal {
        self.fault = Some(Fault::Refused(refused.clone()));
        refused
    }

    /// The one init: record the conversation id first, confirm a rejoin against
    /// `hold` before any model work (stopping a stray conversation at once),
    /// then confirm or refuse the model pin.
    fn initialized(
        &mut self,
        init: Init,
        text: &str,
        session_meta: &mut Map<String, Value>,
        hold: &mut LaunchHold,
    ) -> Line {
        self.served = Served::Unnamed;
        self.conversation = read_conversation_id(text);
        if hold.rejoining().is_some() {
            let confirmed = match &self.conversation {
                Conversation::Named(id) => hold.confirm_deferred(&Ident::from_offered(id)),
                Conversation::Invalid | Conversation::None => return Line::Unsettled,
            };
            if confirmed != Confirmation::Resumed {
                return Line::Unsettled;
            }
        } else if let Conversation::Named(id) = &self.conversation {
            hold.confirm_deferred(&Ident::from_offered(id));
        }
        match init.model {
            Some(model) if model == self.pin => {
                self.served = Served::Pinned;
                session_meta.insert("model".into(), Value::String(model));
            }
            Some(model) => {
                let refused = substituted(&self.pin, &self.named(&model), self.bindings);
                return Line::Stopped(self.stopped(refused));
            }
            None => {}
        }
        Line::Read
    }

    /// A model response that is done is one turn, journaled on the pin; a tool
    /// step that ran (or failed after the gate admitted it) is one tool row;
    /// any `usage` carried on a step row accumulates into this invocation's own
    /// sum.
    fn step(&mut self, step: &Step, emit: &mut impl FnMut(&Emitted)) {
        self.step_usage.add(&step.usage);
        match step.step_type {
            StepType::AgentResponse if step.state == StepState::Done => {
                self.turns += 1;
                self.emit_seat_turn(self.turns, None, emit);
            }
            StepType::Tool => self.tool_step(step, emit),
            StepType::AgentResponse | StepType::Other => {}
        }
    }

    /// Build the shared `seat-turn` row skeleton (`turn`, `model`, `effort`),
    /// attach `observation` when present, record that work began on the seat,
    /// and emit the row.
    fn emit_seat_turn(
        &mut self,
        turn: u64,
        observation: Option<Observation>,
        emit: &mut impl FnMut(&Emitted),
    ) {
        self.worked = true;
        let mut row = Map::new();
        row.insert("turn".into(), Value::from(turn));
        row.insert("model".into(), Value::String(self.pin.clone()));
        row.insert("effort".into(), Value::String(EFFORT_NOT_REPORTED.into()));
        let row = match observation {
            Some(observation) => onto_row(observation, Value::Object(row)),
            None => Value::Object(row),
        };
        emit(&Emitted::new(DriverStep::SeatTurn, row));
    }

    /// Emit one `seat-turn` row carrying an `Observation` for a native tool
    /// call that ran (`DONE`) or failed after the turn's gate admitted it
    /// (`ERROR`). `ACTIVE` emits no row of its own because agy emits `ACTIVE`
    /// before the pre-tool gate hook's denial is applied (and emitting on
    /// `ACTIVE` would either refuse denied calls or emit a second row beside
    /// the terminal one). `call_mcp_tool` yields no observation because agy
    /// routes every MCP server call through that single built-in with the
    /// server and tool names only in its arguments, which this reader does not
    /// read, and CC1 forbids treating a generic call type as a tool name.
    fn tool_step(&mut self, step: &Step, emit: &mut impl FnMut(&Emitted)) {
        let Some(name) = step.tool_name.as_deref().filter(|name| !name.is_empty()) else {
            return;
        };
        if name == super::gate::MCP_TOOL {
            return;
        }
        let ran = match step.state {
            StepState::Done => true,
            StepState::Error => self.admitted.contains(&name),
            StepState::Other => false,
        };
        if !ran {
            return;
        }
        let observation = read_agy(step.conversation_id.as_deref(), step.step_index, name);
        self.emit_seat_turn(self.turns.max(1), Some(observation), emit);
    }

    /// The one result: its usage folded on a cold turn (or this invocation's
    /// step-row sum alone on a confirmed rejoin), and a denial the turn's fault.
    fn ended(&mut self, result: Ending, session_meta: &mut Map<String, Value>, rejoined: bool) {
        if rejoined {
            record_usage(&self.step_usage, session_meta);
        } else {
            record_usage(&result.usage, session_meta);
            if let Some(turns) = result.num_turns.filter(|t| *t > 0) {
                session_meta.insert("num_turns".into(), Value::from(turns));
            }
        }
        if !result.denied_actions.is_empty() {
            let actions = result.denied_actions.iter();
            let named = actions.map(|denied| self.named(&denied.action)).collect();
            self.fault = Some(Fault::Failed(Failure::Denied(named)));
        }
        self.ending = Some(result);
    }

    /// A stdout read to its end where `unread` is false; otherwise the
    /// turn's fault, behind any seen earlier (L3).
    pub(super) fn unreadable(&mut self, unread: bool) {
        if unread {
            self.fault.get_or_insert(Fault::Failed(Failure::Unreadable));
        }
    }

    /// The turn's verdict once agy exited `exit_code`, `signed_out_on_stderr`
    /// where its stderr held the signed-out words, and `quota_on_stderr` where
    /// a non-zero exit carried an `AGY_ERROR:` quota line: the first that
    /// applies (K2). A fault; agy signed out; a quota refusal; its print
    /// timeout; any other non-zero exit; a status that is not `SUCCESS`; no
    /// result; a pin no init confirmed; an empty response; and only then the
    /// answer. A refusal the driver stopped agy at reads no exit of agy's (L4).
    pub(super) fn verdict_with(
        &self,
        exit_code: i32,
        signed_out_on_stderr: bool,
        quota_on_stderr: Option<QuotaRefusal>,
    ) -> Verdict {
        let status = self.status.clone();
        let quota = quota::resolve(&self.quota, quota_on_stderr);
        if let Some(fault) = &self.fault {
            let timed_out = exit_code == 3 && quota.is_none();
            return match fault {
                Fault::Failed(failure) => failed(failure.clone(), Seen { status, timed_out }),
                Fault::Refused(refused) => Verdict::Refused(refused.clone()),
            };
        }
        let seen = Seen {
            status,
            timed_out: false,
        };
        if self.signed_out || signed_out_on_stderr {
            return Verdict::Refused(signed_out(&seen));
        }
        if let Some(quota) = quota {
            return Verdict::Refused(quota.into_refusal(&seen));
        }
        match exit_code {
            0 => {}
            3 => return Verdict::Refused(print_timeout(&seen)),
            code => return self.exited(code, seen),
        }
        let Some(ending) = &self.ending else {
            return self.unended();
        };
        match &ending.status {
            Status::Other(_) => failed(Failure::Unsuccessful, seen),
            Status::Success if !self.pinned() => {
                Verdict::Refused(unconfirmed(&self.pin, self.bindings, &seen))
            }
            Status::Success if ending.response.trim().is_empty() => failed(Failure::Empty, seen),
            Status::Success => Verdict::Answer(ending.response.clone()),
        }
    }

    #[cfg(test)]
    pub(super) fn verdict(&self, exit_code: i32, signed_out_on_stderr: bool) -> Verdict {
        self.verdict_with(exit_code, signed_out_on_stderr, None)
    }

    /// The verdict of a turn agy exited `code` from, neither 0 nor 3: before
    /// a confirmed init, exit 1 is a launch refusal, and exit 2 with no
    /// known row a refused option; otherwise a failure naming the exit.
    fn exited(&self, code: i32, seen: Seen) -> Verdict {
        match code {
            1 if !self.pinned() => Verdict::Refused(unserved(
                &self.pin,
                self.effort.as_deref(),
                self.bindings,
                &seen,
            )),
            2 if !self.rows => Verdict::Refused(launch_refused(
                "agy exited 2 on an option it does not define",
                &seen,
            )),
            _ => failed(Failure::Exited(code), seen),
        }
    }

    /// The verdict of a turn that exited 0 with no result.
    fn unended(&self) -> Verdict {
        match self.pinned() {
            false => Verdict::Refused(unconfirmed(&self.pin, self.bindings, &Seen::default())),
            true => failed(Failure::Unended, Seen::default()),
        }
    }
}

fn failed(failure: Failure, seen: Seen) -> Verdict {
    Verdict::Failed(Failed { failure, seen })
}

/// Usage counters folded into the seat's record (from `result.usage` on a
/// cold turn, or from this invocation's `step_update.usage` sum on a
/// confirmed rejoin), each figure reported above zero, the rest not
/// reported.
fn record_usage(u: &Usage, session_meta: &mut Map<String, Value>) {
    let input = u.input_tokens.saturating_add(u.cache_read_tokens);
    let figures = [
        ("input_tokens", input),
        ("output_tokens", u.output_tokens),
        ("reasoning_output_tokens", u.thinking_tokens),
        ("cache_read_tokens", u.cache_read_tokens),
    ];
    for (key, value) in figures.into_iter().filter(|(_, v)| *v > 0) {
        add_usage(session_meta, key, value);
    }
}

/// `text` masked whole through `bindings`, as written, and then escaped:
/// the order every value the driver's words hold is built in, before any
/// bound reads them, so no cut falls inside a value the mask has not
/// replaced (#1200 Z1). Only the first `limit` escaped characters are
/// built.
fn masked(text: &str, bindings: &[secret::BoundSecret], limit: usize) -> String {
    let masked = secret::mask_text(text.as_bytes(), bindings);
    masked.escape_debug().take(limit).collect()
}

/// `text`, a word of agy's, as the driver's words name it (K3): [`masked`],
/// and only then cut to its first [`NAMED`] characters. The one home of
/// such a word: every status, denied action, served model and quota reset
/// time the driver names is built here.
pub(super) fn named(text: &str, bindings: &[secret::BoundSecret]) -> String {
    masked(text, bindings, NAMED)
}

/// The refusal of a seat agy served another model than its `pin`, the pin
/// [`masked`] whole through `bindings` and the served model [`named`].
fn substituted(pin: &str, served: &str, bindings: &[secret::BoundSecret]) -> PreSessionRefusal {
    let pin = masked(pin, bindings, usize::MAX);
    let words = format!("the seat pinned \"{pin}\" and agy served \"{served}\"");
    refusal_reason("model_substituted", None, Some(&words))
}

/// A refusal under `token` in `words`, with what the turn's result added,
/// its status first, so the bound on a refusal's words never cuts it (L5).
fn refused(token: &str, words: &str, seen: &Seen) -> PreSessionRefusal {
    refusal_reason(token, None, Some(&seen.around(words)))
}

/// The refusal of a seat no init row confirmed the model of. This and the
/// three builders below are each a refusal built on what the result showed,
/// and the driver's tests call each with a long status (M5). The `pin` is
/// [`masked`] whole through `bindings` before the bound reads it (#1200 Z1).
pub(super) fn unconfirmed(
    pin: &str,
    bindings: &[secret::BoundSecret],
    seen: &Seen,
) -> PreSessionRefusal {
    let pin = masked(pin, bindings, usize::MAX);
    let words = format!("the seat pinned \"{pin}\" and no init row named the model agy served");
    refused("model_unconfirmed", &words, seen)
}

/// The signed-out refusal (decision 0171 ruling 2): short enough (81 chars)
/// that both filenames stay intact inside `REFUSAL_TEXT_LIMIT` (160) behind
/// any [`NAMED`] (40-char) status.
pub(super) fn signed_out(seen: &Seen) -> PreSessionRefusal {
    refused(
        "not_logged_in",
        "run `agy` and sign in; antigravity-oauth-token or antigravity-oauth-token-unified",
        seen,
    )
}

/// The refusal of a seat agy exited 1 before any turn for: names the pinned
/// model (and effort, when the seat named one), each [`masked`] whole through
/// `bindings` before `REFUSAL_TEXT_LIMIT` reads the refusal (#1563, #1200 Z1).
fn unserved(
    pin: &str,
    effort: Option<&str>,
    bindings: &[secret::BoundSecret],
    seen: &Seen,
) -> PreSessionRefusal {
    let pin = masked(pin, bindings, usize::MAX);
    let words = match effort {
        Some(effort) => {
            let effort = masked(effort, bindings, usize::MAX);
            format!(
                "agy exited 1 before any turn: it does not serve \"{pin}\" with effort \"{effort}\""
            )
        }
        None => format!("agy exited 1 before any turn: it does not serve \"{pin}\""),
    };
    launch_refused(&words, seen)
}

pub(super) fn launch_refused(words: &str, seen: &Seen) -> PreSessionRefusal {
    refused("launch_refused", words, seen)
}

pub(super) fn print_timeout(seen: &Seen) -> PreSessionRefusal {
    refused(
        "print_timeout",
        "agy exited 3 at its own print timeout, which this launch never asks for",
        seen,
    )
}
