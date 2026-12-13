//! Whether a seat may start (#372, #355): the refusals that come before any
//! launch, and so before an `accepted` could be sent.

use brokkr_protocol::seat_input::SiteInput;
use serde::Deserialize;
use serde_json::{json, Value};

use super::probe::{self, ProbeRequest};
use super::{render_prompt, AdapterKind, OfferState, PendingOffer, StartRefusal, OFFER_LIMIT};
use crate::native_controls::{SealedServers, SealedServing, SERVING_INPUTS};
use crate::overrides::OverrideError;

/// What the driver's process takes on itself before it spawns a harness the
/// engine brokers MCP for: `no_new_privs` on Linux (U9b1b's ruling F1), set
/// by the verb, as this crate's rustix does not carry the call.
pub(super) type Confine = fn() -> std::io::Result<()>;

/// Why a start launches nothing, past its correlation.
#[derive(Debug, thiserror::Error)]
pub(super) enum Refused {
    #[error("resume exchange refused: {0}")]
    Resume(&'static str),
    #[error(
        "seat refused to start: its driver could not set no_new_privs before a harness the engine \
         brokers MCP for: {0}"
    )]
    Confinement(std::io::Error),
}

/// The session the start `message` rejoins ([`session`]), with its driver
/// confined first where the engine sealed brokers for the launch (MB3 reads
/// the harness and its parent as managed writers). Sealed inputs that do not
/// decode are no brokered launch here, as every launch reading them refuses
/// before any spawn. A launch with no brokered MCP leaves the driver as it was.
pub(super) fn admitted(
    message: &Value,
    confine: Confine,
    offered: OfferState,
    effect_id: &str,
    attempt_id: &str,
) -> Result<Option<String>, Refused> {
    let rejoined = session(offered, effect_id, attempt_id).map_err(Refused::Resume)?;
    let inputs = message
        .get("input")
        .and_then(|input| input.get(SERVING_INPUTS));
    let sealed = inputs.map(|inputs| SealedServing::decode(Some(inputs)));
    if let Some(Ok(sealed)) = sealed {
        if matches!(sealed.isolation.servers, SealedServers::Brokered(_)) {
            confine().map_err(Refused::Confinement)?;
        }
    }
    Ok(rejoined)
}

/// The exchange's offer once a `resume` envelope arrives with `correlation`
/// (its effect and attempt) and `handle` (decision 0030): the first
/// well-formed offer after negotiation waits for the next start, while a
/// second offer, one before capabilities were negotiated, one to a `kind`
/// whose `supports` declares no `resume`, or a malformed envelope poisons
/// the exchange, which stays poisoned.
pub(super) fn reoffered(
    kind: AdapterKind,
    offer: &OfferState,
    negotiated: bool,
    correlation: (String, String),
    handle: Option<&str>,
) -> OfferState {
    match offer {
        // A second offer before one start is ambiguous: two handles claim
        // the same attempt and nothing on the wire says which the engine
        // meant. Neither is used.
        OfferState::Pending(_) => OfferState::Poisoned("duplicate resume offer"),
        OfferState::Poisoned(reason) => OfferState::Poisoned(reason),
        OfferState::None if !negotiated => {
            OfferState::Poisoned("resume before capabilities were negotiated")
        }
        // The engine never sends one; this is the driver's own second line (decision 0030).
        OfferState::None
            if !super::supports(kind)
                .iter()
                .any(|feature| feature == "resume") =>
        {
            OfferState::Poisoned("resume offered to a driver that declares no resume")
        }
        OfferState::None => {
            let (effect_id, attempt_id) = correlation;
            match handle {
                Some(handle)
                    if !effect_id.is_empty()
                        && !attempt_id.is_empty()
                        && !handle.is_empty()
                        && handle.len() <= OFFER_LIMIT =>
                {
                    OfferState::Pending(PendingOffer {
                        effect_id,
                        attempt_id,
                        handle: handle.to_string(),
                    })
                }
                _ => OfferState::Poisoned("malformed resume envelope"),
            }
        }
    }
}

/// One `start`, read once before anything launches (#346): the attempt it
/// correlates, whether it is a probe, the key an exec driver echoes, and
/// its input, typed where the run loop reads it.
pub(super) struct SeatStart {
    pub(super) effect_id: String,
    pub(super) attempt_id: String,
    pub(super) probe: bool,
    pub(super) idempotency_key: Option<String>,
    /// The input as the engine sent it: the prompt, the bindings and each
    /// launch read it through their own types.
    pub(super) input: Value,
    pub(super) site: SiteInput,
}

/// A `start`'s fields as they arrive, each optional so that a missing one
/// is refused by name rather than read as empty.
#[derive(Deserialize)]
struct Named {
    #[serde(default)]
    effect_id: Option<String>,
    #[serde(default)]
    attempt_id: Option<String>,
    #[serde(default)]
    idempotency_key: Option<String>,
    #[serde(default)]
    input: Option<Value>,
}

/// Why a start was not read.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum Unread {
    #[error(transparent)]
    Probe(#[from] ProbeRequest),
    #[error(transparent)]
    Start(#[from] StartRefusal),
}

/// A start that launches nothing, and the ids its refusal is reported
/// under: each as the start named it, empty where it named none, since a
/// result's ids are text on the frozen wire.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Unstarted {
    pub(super) effect_id: String,
    pub(super) attempt_id: String,
    pub(super) refusal: Unread,
}

impl SeatStart {
    /// A synthetic invocation with the same site parsing as a wire start.
    #[cfg(test)]
    pub(super) fn for_invocation(input: &Value, probe: bool) -> Self {
        let mut start = json!({"effect_id": "effect", "attempt_id": "attempt", "input": input});
        if probe {
            start["probe"] = json!(true);
        }
        Self::read(&start).unwrap()
    }

    /// The start `message` names, or why it launches nothing, in the order
    /// the refusals have always been met: a malformed probe marker (decision
    /// 0103 ruling 4(a)), a missing correlation (#372), then an input whose
    /// typed fields are not text. An absent input is an empty one.
    pub(super) fn read(message: &Value) -> Result<SeatStart, Unstarted> {
        let Named {
            effect_id,
            attempt_id,
            idempotency_key,
            input,
        } = Named::deserialize(message).map_err(|_| Unstarted {
            effect_id: String::new(),
            attempt_id: String::new(),
            refusal: StartRefusal::Malformed("start").into(),
        })?;
        let refuse = |refusal: Unread| Unstarted {
            effect_id: effect_id.clone().unwrap_or_default(),
            attempt_id: attempt_id.clone().unwrap_or_default(),
            refusal,
        };
        let probe = probe::requested(message).map_err(|probe| refuse(probe.into()))?;
        let named_id = |id: &Option<String>, field| match id.as_deref() {
            Some(id) if !id.is_empty() => Ok(id.to_string()),
            _ => Err(refuse(StartRefusal::MissingCorrelation(field).into())),
        };
        let effect = named_id(&effect_id, "effect_id")?;
        let attempt = named_id(&attempt_id, "attempt_id")?;
        let input = input.unwrap_or_else(|| json!({}));
        let site = SiteInput::deserialize(&input)
            .map_err(|_| refuse(StartRefusal::Malformed("input").into()))?;
        Ok(SeatStart {
            effect_id: effect,
            attempt_id: attempt,
            probe,
            idempotency_key,
            input,
            site,
        })
    }
}

impl Unstarted {
    /// Report the refusal: `result: failed`, with no `accepted` and no
    /// checkpoint, decision 0053's failure to start.
    pub(super) fn refused(self, send: &mut impl FnMut(crate::Body)) {
        let error = self.refusal.to_string();
        probe::refused_start(send, self.effect_id, self.attempt_id, error);
    }
}

/// The prompt a seat starts on, or why it launches nothing: an override
/// that cannot be read (#355), or a model seat whose charter cannot be
/// read.
pub(super) fn start_prompt(
    gate: Result<(), OverrideError>,
    input: &Value,
    kind: AdapterKind,
) -> Result<String, StartRefusal> {
    gate.map_err(StartRefusal::Override)?;
    render_prompt(input, kind)
}

/// [`super::serve_with`] for the suites' starts that seal no broker.
#[cfg(test)]
pub(crate) fn serve_io(
    kind: AdapterKind,
    extra: &[String],
    input: impl std::io::BufRead,
    output: impl std::io::Write,
) -> std::io::Result<()> {
    super::serve_with(kind, extra, input, output, super::tests::unconfined)
}

/// [`super::run_seat_with`] over a start not yet read, as the suites drive it.
#[cfg(test)]
pub(super) fn run_seat_with(
    kind: AdapterKind,
    gate: Result<(), OverrideError>,
    start: &Value,
    send: &mut impl FnMut(crate::Body),
    invoke: impl FnOnce(
        &str,
        &SeatStart,
        &[crate::secret::BoundSecret],
        &mut dyn FnMut(&super::Emitted),
    ) -> Result<super::Invocation, String>,
) {
    match SeatStart::read(start) {
        Ok(start) => {
            super::run_seat_with(kind, gate, start, send, |prompt, start, secrets, emit| {
                invoke(prompt, start, &secrets.current(), emit)
            })
        }
        Err(unstarted) => unstarted.refused(send),
    }
}

/// [`super::run_seat`] over a start not yet read, as the suites drive it.
#[cfg(test)]
pub(crate) fn run_seat_unread(
    kind: AdapterKind,
    extra: &[String],
    start: &Value,
    session: Option<&str>,
    send: &mut impl FnMut(crate::Body),
) -> bool {
    match SeatStart::read(start) {
        Ok(start) => super::run_seat(kind, extra, start, session, send),
        Err(unstarted) => {
            unstarted.refused(send);
            true
        }
    }
}

/// The `hello` and the `start` of `effect`/`attempt` on seat `work` that
/// the suites' wires open with, `input` the start's.
#[cfg(test)]
pub(crate) fn hello_and_start(input: Value) -> (String, String) {
    let line = |message: crate::EngineMessage| {
        serde_json::to_string(&crate::Message::new(message.into())).unwrap()
    };
    let hello = line(crate::EngineMessage::Hello {
        engine_version: "test".into(),
    });
    let start = line(crate::EngineMessage::Start {
        probe: None,
        effect_id: "effect".into(),
        attempt_id: "attempt".into(),
        seat: "work".into(),
        input,
        idempotency_key: None,
    });
    (hello, start)
}

/// The session a start rejoins: the offer made for its own effect and
/// attempt, none when nothing was offered, and a refusal for a poisoned
/// exchange or an offer that named another start (decision 0030).
fn session(
    offered: OfferState,
    effect_id: &str,
    attempt_id: &str,
) -> Result<Option<String>, &'static str> {
    match offered {
        OfferState::None => Ok(None),
        OfferState::Poisoned(reason) => Err(reason),
        OfferState::Pending(pending) => {
            if pending.effect_id == effect_id && pending.attempt_id == attempt_id {
                Ok(Some(pending.handle))
            } else {
                Err("resume offer named a different effect or attempt")
            }
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(super) fn invoke_with_secrets(
    kind: AdapterKind,
    extra: &[String],
    prompt: &str,
    input: &Value,
    (session, probe): (Option<&str>, bool),
    secrets: crate::drivers::secret_mask::AttemptSecrets,
    emit: &mut impl FnMut(&Value),
) -> Result<super::Invocation, String> {
    let binary = crate::overrides::read(crate::overrides::Override::of_driver(kind)).unwrap();
    let pinned = super::Pinned::of(&binary, extra);
    super::invoke_with_stager(
        kind,
        pinned,
        prompt,
        &SeatStart::for_invocation(input, probe),
        session,
        secrets,
        &mut |row| emit(&row.row),
        super::stage_prompt,
    )
}

#[cfg(test)]
impl<'a> super::Pinned<'a> {
    pub(super) fn of(binary: &'a str, extra: &'a [String]) -> Self {
        Self {
            binary,
            extra,
            idempotency_key: None,
        }
    }
}
