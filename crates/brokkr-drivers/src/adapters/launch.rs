use super::*;

// ---------------------------------------------------------------------
// The launch lifecycle (proposed decision 0056 rulings 5, 6, 7 and 8).
//
//   plan -> child spawned -> exact root confirmed -> current work -> end
//
// A launch fact is published at the third arrow and nowhere else. A
// resume flag, a preassigned id, a known old handle, surviving edits,
// replayed transcript rows and an exit status of zero are none of them
// evidence that a rejoin happened, and this is the code that refuses to
// treat them as such.
// ---------------------------------------------------------------------

/// The provider-confirmed root a launch stood on, in seat-record v5's
/// closed vocabulary. Constructed only from an observation of the
/// harness naming its own session, never from what we asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RootSession {
    pub(super) kind: &'static str,
    pub(super) id: String,
    pub(super) harness_version: String,
    pub(super) wrapper_digest: Option<String>,
    pub(super) persistent: bool,
}

impl RootSession {
    pub(crate) fn new(
        kind: &'static str,
        id: String,
        harness_version: String,
        persistent: bool,
    ) -> Self {
        Self {
            kind,
            id,
            harness_version,
            wrapper_digest: None,
            persistent,
        }
    }

    pub(crate) fn retract(&mut self) -> Emitted {
        self.persistent = false;
        Emitted::new(Step::RootRetracted, json!({"root_session": self.value()}))
    }

    pub(super) fn value(&self) -> Value {
        let mut root = Map::new();
        root.insert("kind".into(), Value::String(self.kind.to_string()));
        root.insert("id".into(), Value::String(self.id.clone()));
        root.insert(
            "harness_version".into(),
            Value::String(self.harness_version.clone()),
        );
        if let Some(digest) = &self.wrapper_digest {
            root.insert("wrapper_digest".into(), Value::String(digest.clone()));
        }
        root.insert("persistent".into(), Value::Bool(self.persistent));
        Value::Object(root)
    }
}

pub(super) use crate::adapter_data::{parse_observed_version, recordable_version};

/// One invocation's launch plan, settled before the child spawns: the
/// argv, the root this launch intends to rejoin (`None` is a fresh
/// session), why an offer could not be taken, and the facts a confirmed
/// root will be recorded with.
pub(crate) struct LaunchPlan {
    pub(crate) command: Vec<String>,
    /// The exact root this launch was built to rejoin. A confirmation
    /// that names anything else is a mismatch, not a rename.
    pub(crate) rejoining: Option<String>,
    pub(crate) refusal: Option<&'static str>,
    /// Codex's re-imposed sandbox class, in v4's three-word vocabulary.
    pub(crate) sandbox: Option<String>,
    pub(crate) kind: &'static str,
    /// The version OBSERVED by this invocation's probe. `None` where no
    /// probe ran — an unmeasured or unsupported shape — under which no
    /// root is recorded and the next retry gets no offer.
    pub(crate) harness_version: Option<String>,
    pub(crate) wrapper_digest: Option<String>,
    /// Whether the shape this launch used persists its root at all.
    pub(crate) persistent: bool,
    /// Whether this harness's transcript locator IS its provider session
    /// identifier. True for claude and codex, which announce an id;
    /// false for dsh, whose locator is a retained directory — and a
    /// directory is not a provider handle without measured equivalence
    /// (proposed decision 0056 ruling 3).
    pub(crate) confirms_from_locator: bool,
    /// The applied effort this harness's launch row states, where the
    /// launch itself knows it. dsh seeds `not applicable` for a seat on
    /// an effortless route, so the row reads the standing from the first
    /// checkpoint (decision 0035 addendum 2026-09-11); the harnesses
    /// whose rows take it from the fold leave this `None`.
    pub(crate) effort: Option<String>,
    /// The versions this rejoin stands on where semver admits it and no
    /// measurement does; `None` for a measured version or a cold launch.
    pub(crate) unmeasured: Option<UnmeasuredResume>,
}

impl LaunchPlan {
    fn record_resume(&self, row: &mut Map<String, Value>, resumed: bool) {
        // Only a rejoin stands on a version, and the operator can tell one
        // that stands on semver alone from the row itself (decision 0056
        // addendum of 2026-12-23).
        if let Some(versions) = self.unmeasured.as_ref().filter(|_| resumed) {
            let note = refusal::bounded_wire_line(&versions.to_string(), refusal::STEP_NAME_LIMIT);
            row.insert("step_name".into(), Value::String(note));
        }
        // A refusal reason names a declined OFFER, so it appears exactly
        // beside the cold launch that decline produced. No offer, no
        // reason; a resumed launch, no reason.
        if !resumed {
            if let Some(refusal) = self.refusal {
                row.insert("resume_refusal".into(), Value::String(refusal.into()));
            }
        }
    }

    /// A cold plan carrying only what a cold launch can honestly say.
    /// Its version is deliberately absent: this constructor serves
    /// ruling 8's replacement, and the child it replaces was refused
    /// before it named anything, so there is nothing observed to record.
    pub(crate) fn cold(
        command: Vec<String>,
        kind: &'static str,
        refusal: Option<&'static str>,
    ) -> LaunchPlan {
        LaunchPlan {
            command,
            rejoining: None,
            refusal,
            sandbox: None,
            kind,
            harness_version: None,
            wrapper_digest: None,
            persistent: true,
            confirms_from_locator: true,
            effort: None,
            unmeasured: None,
        }
    }
}

/// What an observed root did to a launch that was waiting for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Confirmation {
    /// The provider named the exact root we offered: this is a rejoin.
    Resumed,
    /// A fresh session opened and named itself. Cold — even when the
    /// engine or adapter chose its identifier — and offerable next time.
    Fresh,
    /// The provider named a DIFFERENT root than the one we offered. No
    /// launch fact is published and no replacement is authorized: this
    /// attempt's outcome is whatever the invocation reports, and a
    /// different root is never relabelled as the requested session.
    Mismatch,
}

/// How an invocation ended with respect to the session it was meant to
/// rejoin. This is the fact `run_seat` needs and `Invocation` did not
/// carry: a rejoin that never confirmed — or that confirmed a DIFFERENT
/// root — must not be accepted as a successful seat merely because the
/// process exited clean and wrote a result file. The result came from a
/// session the engine did not offer, and D7 says a missing required
/// exact-root confirmation makes the attempt failed/indeterminate, never
/// a successful guessed rejoin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LaunchTerminal {
    /// No rejoin was attempted: an ordinary cold launch, including one
    /// whose fresh root the provider confirmed.
    Cold,
    /// A rejoin was attempted and provider evidence confirmed the exact
    /// offered root before first work.
    Resumed,
    /// A rejoin was attempted and the provider never named the offered
    /// root at all. The invocation's session is unknown.
    Unconfirmed,
    /// A rejoin was attempted and the provider named a different root.
    /// That root is never relabelled as the requested session.
    Mismatch,
}

impl LaunchTerminal {
    /// Whether the invocation's session is uncertain enough that no
    /// successful seat may be accepted from it.
    pub(super) fn is_unsettled(self) -> bool {
        matches!(self, LaunchTerminal::Unconfirmed | LaunchTerminal::Mismatch)
    }
}

/// Holds a launch's candidate facts until the provider confirms a root,
/// and publishes exactly one launch row per executing model site.
///
/// The hold is the point of the whole type. Decision 0053 already
/// buffers the pre-session rows inside `run_seat`; this holds one level
/// further in, so that a row saying `resumed` never reaches that buffer
/// before the harness has said which session it is in.
pub(crate) struct LaunchHold {
    pub(super) harness: &'static str,
    pub(crate) plan: LaunchPlan,
    pub(super) published: bool,
    /// The root the provider actually named, once it has.
    pub(super) confirmed: Option<RootSession>,
    /// The transcript address the confirmed root was opened at, for the
    /// launch row itself. A provider whose session identifier IS its
    /// locator (claude, codex) needs none: the root already carries the
    /// whole address. DSH needs both coordinates, so it supplies one.
    pub(super) address: Option<Value>,
    pub(super) outcome: Option<Confirmation>,
    /// Whether any row this invocation emitted proved the harness began
    /// work (decision 0053's own predicate). Ruling 8's replacement is
    /// only ever spent on an invocation for which this is false.
    pub(crate) began_work: bool,
}

impl LaunchHold {
    pub(crate) fn new(harness: &'static str, plan: LaunchPlan) -> LaunchHold {
        LaunchHold {
            harness,
            plan,
            published: false,
            confirmed: None,
            address: None,
            outcome: None,
            began_work: false,
        }
    }

    /// The address a root confirmed by this launch can be rejoined at:
    /// the exact transcript object the invocation admitted and recorded,
    /// handed over rather than composed a second time here.
    ///
    /// Design D6 wants the association ATOMIC. The engine reads a
    /// two-coordinate offer — the provider id, the persistence locator
    /// and the persistence home — off ONE checkpoint and never one field
    /// per row (`engine::resume::eligible_offer`), because two rows are
    /// two facts and a locator borrowed from a neighbour addresses a
    /// session nobody established. So the launch row that publishes
    /// `root_session` publishes the address beside it, and a launch that
    /// confirms nothing publishes neither.
    pub(super) fn address(&mut self, transcript: Value) {
        self.address = Some(transcript);
    }

    /// Latch the session identity confirmation once without publishing yet.
    /// Shared by [`Self::confirm`] and drivers whose `persistent` flag and
    /// transcript address are only settled after the turn finishes keeping
    /// its files (`agy`, #1227).
    pub(crate) fn confirm_deferred(&mut self, id: &Ident) -> Confirmation {
        if let Some(outcome) = self.outcome {
            // The root is latched: a later, different root is a
            // delegated child or a second session, never a correction of
            // the first. Last-write-wins on a session identity is how a
            // subagent's id ends up offered as a seat's own.
            return outcome;
        }
        let outcome = match &self.plan.rejoining {
            Some(offered) if id.is_offered(offered) => Confirmation::Resumed,
            Some(_) => Confirmation::Mismatch,
            None => Confirmation::Fresh,
        };
        self.outcome = Some(outcome);
        outcome
    }

    pub(super) fn rejoining(&self) -> Option<&str> {
        self.plan.rejoining.as_deref()
    }

    pub(super) fn harness_version(&self) -> Option<&str> {
        self.plan.harness_version.as_deref()
    }

    pub(super) fn has_refusal(&self) -> bool {
        self.plan.refusal.is_some()
    }

    /// Settle a launch whose `root_session` and `transcript` address were
    /// determined after the turn finished keeping its state (`agy`, #1227),
    /// recording them on the hold and building the `harness-started` row once
    /// so callers check and emit that very value.
    pub(crate) fn settle(&mut self, root: Option<RootSession>, address: Option<Value>) -> Emitted {
        self.confirmed = root;
        self.address = address;
        self.published = true;
        self.build_launch_row(
            self.outcome == Some(Confirmation::Resumed),
            self.confirmed.as_ref(),
            self.address.as_ref(),
        )
    }

    /// The harness named its session. This is the ONLY door through
    /// which a launch fact is published.
    pub(super) fn confirm(
        &mut self,
        id: &Ident,
        display: &str,
        emit: &mut impl FnMut(&Emitted),
    ) -> Confirmation {
        let outcome = self.confirm_deferred(id);
        if self.published || outcome == Confirmation::Mismatch {
            // Nothing is published: either already latched and published, or
            // we do not know which session this invocation is in, and a guess
            // is what ruling 7 forbids.
            return outcome;
        }
        // A root is recorded only when every field v5 requires is a fact
        // this invocation actually observed. A missing or unrecordable
        // version leaves the root absent — the launch is still reported,
        // and the next retry simply gets no offer.
        self.confirmed = match (&self.plan.harness_version, plain_dsh_session_id(display)) {
            (Some(version), true) if recordable_version(version) => Some(RootSession {
                kind: self.plan.kind,
                id: display.to_string(),
                harness_version: version.clone(),
                wrapper_digest: self.plan.wrapper_digest.clone(),
                persistent: self.plan.persistent,
            }),
            _ => None,
        };
        self.publish(outcome == Confirmation::Resumed, emit);
        outcome
    }

    /// The invocation is ending and no root was ever named. A known
    /// fresh path still reports `cold` — that is a fact about what this
    /// adapter did, not a claim about the provider — and supplies no
    /// resumable root. A rejoin that was never confirmed publishes
    /// NOTHING: an unconfirmed resume is uncertain, and neither `cold`
    /// nor `resumed` would be true of it.
    pub(crate) fn finish(&mut self, emit: &mut impl FnMut(&Emitted)) {
        // Every rejoin has already said what it had to say: a confirmed
        // one published on confirmation, and one that was never
        // confirmed — or that named a different root — publishes
        // nothing, because neither word would be true of it. A cold plan
        // falls through, and `publish`'s own once-guard is what keeps a
        // cold launch that already confirmed its fresh root from
        // reporting itself twice.
        if self.plan.rejoining.is_some() {
            return;
        }
        self.publish(false, emit);
    }

    /// Build the exact `harness-started` row [`Self::publish`] emits, shared
    /// with preflight masking checks so the check judges the same row that is
    /// published (decision 0071 ruling 5).
    pub(crate) fn build_launch_row(
        &self,
        resumed: bool,
        root: Option<&RootSession>,
        address: Option<&Value>,
    ) -> Emitted {
        let mut row = Map::new();
        row.insert("harness".into(), Value::String(self.harness.to_string()));
        row.insert(
            "launch".into(),
            Value::String(if resumed { "resumed" } else { "cold" }.into()),
        );
        if let Some(sandbox) = &self.plan.sandbox {
            row.insert("sandbox".into(), Value::String(sandbox.clone()));
        }
        // The pin travels in the manifest, not here: `model` on a seat's
        // checkpoints means what SERVED (decision 0031). `effort` states
        // the applied configuration where the launch already knows it.
        if let Some(effort) = &self.plan.effort {
            row.insert("effort".into(), Value::String(effort.clone()));
        }
        if let Some(root) = root {
            row.insert("root_session".into(), root.value());
            // The address travels with the root it addresses, on this
            // row, or not at all: a confirmed launch whose locator and
            // home sit on a neighbouring row offers a planner that needs
            // all three coordinates nothing it may use, and the next
            // attempt declines an offer this one earned (design D6).
            if let Some(address) = address {
                row.insert("transcript".into(), address.clone());
            }
        }
        self.plan.record_resume(&mut row, resumed);
        Emitted::new(Step::HarnessStarted, Value::Object(row))
    }

    pub(super) fn publish(&mut self, resumed: bool, emit: &mut impl FnMut(&Emitted)) {
        if self.published {
            return;
        }
        self.published = true;
        let emitted =
            self.build_launch_row(resumed, self.confirmed.as_ref(), self.address.as_ref());
        emit(&emitted);
    }

    /// Retract the root this launch was offered, so no later attempt is
    /// offered it again. The rejoin stopped before it could be trusted, so
    /// the retraction is its only record.
    pub(crate) fn retract_offer(&self, emit: &mut dyn FnMut(&Emitted)) {
        if let (Some(id), Some(version)) = (self.rejoining(), self.harness_version()) {
            emit(&RootSession::new(self.plan.kind, id.into(), version.into(), true).retract());
        }
    }

    /// Retract a published root using the existing non-persistent root record.
    /// The newest owner then prevents a later offer from using the launch row.
    pub(crate) fn invalidate_rejoin(&mut self, emit: &mut impl FnMut(&Emitted)) {
        self.outcome = Some(Confirmation::Mismatch);
        if let Some(root) = &mut self.confirmed {
            emit(&root.retract());
        }
    }

    /// Whether this launch tried to rejoin and never got its
    /// confirmation — the one shape that may spend ruling 8's single
    /// pre-work cold replacement, and only on top of the separate
    /// machine evidence that no session opened.
    pub(crate) fn unconfirmed_rejoin(&self) -> bool {
        self.plan.rejoining.is_some() && self.outcome.is_none()
    }

    /// The invocation's session outcome once the child has ended. A
    /// rejoin with no outcome and a rejoin that named a different root
    /// are both unsettled; only an exact match is a confirmed resume.
    pub(crate) fn terminal(&self) -> LaunchTerminal {
        if self.plan.rejoining.is_none() {
            return LaunchTerminal::Cold;
        }
        match self.outcome {
            Some(Confirmation::Resumed) => LaunchTerminal::Resumed,
            Some(Confirmation::Mismatch) => LaunchTerminal::Mismatch,
            // `Fresh` is unreachable for a rejoining plan (a fresh root is
            // only ever observed beside `rejoining: None`); treating it as
            // unconfirmed is the fail-closed reading if that ever changes.
            Some(Confirmation::Fresh) | None => LaunchTerminal::Unconfirmed,
        }
    }
}

/// Whether this attempt's seat actually delivered a result file.
///
/// The fourth term of ruling 8's replacement predicate, and the one that
/// keeps decision 0053 ruling 7's precedence: where a harness's machine
/// fields and the seat's own delivery disagree, the delivered work wins.
/// A session that exited clean with its result written is never
/// discarded and re-run because something else about the invocation
/// looked like a refusal.
pub(crate) fn delivered_result(input: &Value) -> bool {
    lost::ResultFile::observe(input).delivered()
}

/// The harness version the offered root was opened under, as the engine
/// read it back off the row the offer came from.
pub(crate) fn originating_harness_version(input: &Value) -> Option<&str> {
    input
        .pointer("/resume_context/originating_harness_version")
        .and_then(Value::as_str)
}

/// The composite digest the offered root was opened under, as the engine
/// read it back off the same row the offer came from. A DSH root recorded
/// without one can never be re-offered (task 8.8(d)).
pub(super) fn originating_wrapper_digest(input: &Value) -> Option<&str> {
    input
        .pointer("/resume_context/originating_wrapper_digest")
        .and_then(Value::as_str)
}

pub(super) fn originating_boundary(input: &Value) -> Option<crate::adapter_data::ResumeBoundary> {
    input
        .pointer("/resume_context/originating_boundary")
        .and_then(Value::as_str)
        .and_then(crate::adapter_data::ResumeBoundary::from_recorded)
}

/// A declared composite digest in seat-record v5's grammar: exactly 64
/// lowercase hexadecimal characters. A `supported` DSH shape that declares
/// anything else is refused by the loader, and this is the same check at
/// the point of use.
pub(super) fn recordable_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
