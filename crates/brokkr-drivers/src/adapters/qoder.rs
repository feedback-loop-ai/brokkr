//! `brokkr driver qoder`: Qoder CLI as a provisional harness (#1178;
//! decision 0075). Every model it serves is provisional, and the facts
//! below come from the controller's hand measurements of Qoder CLI 1.1.92
//! and 1.1.95 (`docs/evidence/adapters/qoder-cli-1-1.md`) and of 1.2.1
//! (`docs/evidence/adapters/qoder-cli-1-2.md`). It is unboxed at level 1,
//! and boxed where the engine's set serves the box's hands (#1235): the
//! one value that decides which, and what a boxed turn must show, are in
//! [`hands`].
//!
//! Qoder's stream is Claude Code's shape, so its rows go through the one
//! Claude fold (decision 0071 ruling 5). Two things are read here first,
//! because Qoder's turn differs from Claude's in them:
//!
//! - the served model is init's `model` and nothing else: Qoder falls back
//!   to `Auto` for a model it cannot serve and exits 0, and its assistant
//!   rows name an internal code (`fast`, `qmodel_latest`), so a stream
//!   confirms its model by exactly one init row naming the pinned id, and
//!   a seat whose stream does not is refused before any row of it counts;
//! - its kept session is persisted under the engine-owned `--config-dir`
//!   (`--session-id` cold, `--resume` warm), confirmed by `system/init`'s
//!   `session_id` and served model, and recorded as the `qoder-session`
//!   transcript; a level-1 launch without a kept root keeps
//!   `--no-session-persistence` and records `none`.
//!
//! Decision 0075's 2026-11-21 addendum also rules that an unmeasured
//! stdout line refuses the seat, a provider refusal is named by its
//! class alone, and a fallback notice wins every stop. Decision 0114
//! reads structure through [`Row`] and masks each text projection.
//!
//! The pin is a plain model id ([`ModelPin`]).
//! Its cost is credits, read in [`billing`], and every dollar and token
//! figure it reports is 0, which the fold already reads as not reported. An
//! exhausted allowance is named in [`quota`] (decision 0179). Qoder's two system
//! subtypes Claude Code does not write, `artifacts_update` and
//! `hook_diagnostics`, are rows the fold passes over as it passes over any
//! row it does not read.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::claude_fold::{fold_stream_event_with, ClaudeFold, Source};
use super::mcp;
use super::row::{Pin, Row};
use super::stderr::StderrEnd;
#[cfg(test)]
use super::stream_turn::STOPPED_AT_REFUSAL;
use super::stream_turn::{plain, Observed};
#[cfg(test)]
use super::LaunchTerminal;
use super::{model_token, secret, Emitted, Invocation};
use crate::drivers::durable_home::DurableHome;
use crate::drivers::qoder::QoderDriver;
use crate::drivers::{ArgvBuilder, HarnessDriver};
use crate::native_controls::mcp::qoder::isolation;
#[cfg(test)]
use crate::transcript::Kind as TranscriptKind;
use crate::transcript::Transcript;
use crate::{DeclaredTranscriptKind, PreSessionRefusal, RefusalClass};

mod billing;
mod config;
mod hands;
mod kept;
mod launch;
mod quota;
mod turn;
mod wire;
use billing::Billing;
pub use config::auth_bindings;
pub(crate) use config::operator_dir;
pub(crate) use hands::Hands;
use hands::{Breach, Shown};
pub(crate) use kept::{publish_decline, KeptError, KeptTurn, Mode, REJOIN};
pub(crate) use launch::LaunchError;
pub(crate) use quota::exhausted;
pub(crate) use turn::{invoke, invoke_kept};
#[cfg(test)]
pub(crate) use turn::{invoke_on, TurnError};
pub(crate) use wire::LateKind;
use wire::{has_assistant_work, UniqueKeysObject};

/// What every qoder seat runs before its permission mode, its own pin,
/// effort and grants: a print-mode stream turn that keeps no session.
const HEAD: [&str; 4] = [
    "-p",
    "--output-format",
    "stream-json",
    "--no-session-persistence",
];

/// The print-mode stream head for a kept session: the session flags follow
/// it in place of `--no-session-persistence`.
const STREAM_HEAD: [&str; 3] = ["-p", "--output-format", "stream-json"];

/// What the engine's MCP set gives one launch: the file the engine wrote
/// its document to, and the hands that set makes the seat's ([`Hands::of`]).
#[derive(Debug, Clone, Copy)]
struct Engine<'a> {
    file: &'a str,
    hands: &'a Hands,
}

/// The three controls a seat's argv may carry, each once and each with one
/// value: the adapter's model flag, its effort flag and its tool
/// permissions flag (`adapters/qoder.json`).
const CONTROLS: [&str; 3] = ["-m", "--reasoning-effort", "--allowed-tools"];

/// The stderr line Qoder writes when it serves another model than the one
/// asked for (the record's unknown-model turn).
const FALLBACK: &str = "is not available right now; using";

/// What a signed-out Qoder writes to stderr, and what its crash on an
/// option it refuses writes (the record's two refusals).
const SIGNED_OUT: &str = "Not logged in";
const CRASHED: &str = "unexpected critical error";

/// A qoder seat's `-m` value, built once at launch and only from a
/// [`plain`] id (Z1), compared in [`Row::pin`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelPin(String);

impl ModelPin {
    pub(crate) fn parse(value: &str) -> Option<ModelPin> {
        plain(value).then(|| ModelPin(value.to_string()))
    }

    pub(super) fn as_str(&self) -> &str {
        &self.0
    }

    fn reported(&self, bindings: &[secret::BoundSecret]) -> Option<String> {
        model_token(&secret::mask_text(self.0.as_bytes(), bindings))
    }
}

impl std::fmt::Display for ModelPin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// One qoder launch: the command spawned, the id it pins, and the hands
/// its turn is checked by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Launch {
    pub(crate) command: Vec<String>,
    pub(crate) pin: ModelPin,
    hands: Hands,
}

/// The launch for `extra`, the arguments behind the driver's `--`, served
/// `engine`'s set: the head, the permission mode its hands rule, the seat's
/// own controls in the order it wrote them, the engine's grants as the one
/// `--allowed-tools` value of a boxed seat, the MCP isolation in its one
/// home, and the tool lists last. Nothing else in `extra` is launched: a
/// token this driver does not admit, and a boxed seat's own grant, refuse
/// before any provider work.
#[derive(Debug, Clone, Copy)]
enum SessionArgs<'a> {
    Unretained,
    Kept {
        config_dir: &'a str,
        id: &'a str,
        resume: bool,
    },
}

fn launch(bin: &str, extra: &[String], engine: Engine<'_>) -> Result<Launch, LaunchError> {
    launch_with(bin, extra, engine, SessionArgs::Unretained)
}

fn launch_with(
    bin: &str,
    extra: &[String],
    engine: Engine<'_>,
    session: SessionArgs<'_>,
) -> Result<Launch, LaunchError> {
    let mut pin = None;
    let mut seen: Vec<&'static str> = Vec::new();
    let mut parts = extra.iter();
    while let Some(part) = parts.next() {
        let Some(control) = CONTROLS.iter().copied().find(|control| control == part) else {
            if part.starts_with('-') {
                return Err(LaunchError::Unadmitted(part.clone()));
            }
            return Err(LaunchError::Positional);
        };
        if control == CONTROLS[2] && !engine.hands.admits_seat_grant() {
            return Err(LaunchError::BoxedGrant);
        }
        if seen.contains(&control) {
            return Err(LaunchError::Doubled(control));
        }
        seen.push(control);
        let value = parts
            .next()
            .filter(|value| !value.is_empty() && !value.starts_with('-'))
            .ok_or(LaunchError::Valueless(control))?;
        if control == CONTROLS[0] {
            pin = Some(ModelPin::parse(value).ok_or(LaunchError::Unplain)?);
        }
    }
    let pin = pin.ok_or(LaunchError::Unpinned)?;
    let hands = engine.hands;
    let head = match session {
        SessionArgs::Unretained => ArgvBuilder::new(bin).args(HEAD),
        SessionArgs::Kept {
            config_dir,
            id,
            resume,
        } => ArgvBuilder::new(bin)
            .args(STREAM_HEAD)
            .args(["--config-dir", config_dir])
            .args([if resume { "--resume" } else { "--session-id" }, id]),
    };
    let command = head
        .args(hands.mode())
        .args(extra.iter().cloned())
        .args(hands.granted())
        .args(isolation(engine.file))
        .args(hands.tools())
        .build();
    Ok(Launch {
        command,
        pin,
        hands: hands.clone(),
    })
}

/// One planned qoder launch: the launch argv, the kept session plan when the
/// seat has an engine-owned config root, and the cold replacement argv an
/// unqualified warm offer falls back to.
pub(crate) struct Planned {
    pub(crate) launch: Launch,
    pub(crate) kept: Option<KeptTurn>,
    pub(crate) fallback: Option<Launch>,
    pub(crate) auth_secrets: Vec<(&'static str, Vec<u8>)>,
}

/// Plan one qoder launch before any provider work: compose native controls,
/// admit MCP isolation, stage the private MCP file and the engine-owned kept
/// config root, and construct the launch argv.
pub(crate) fn plan_turn(
    bin: &str,
    extra: &[String],
    session: Option<&str>,
    probe: bool,
    input: &Value,
    operator: Option<&Path>,
) -> Result<(tempfile::TempDir, Planned), String> {
    let composed = super::composed_launch("qoder", extra, input)?;
    let workdir = input.get("workdir").and_then(Value::as_str).unwrap_or("");
    prepared(
        bin,
        &composed.extra,
        session,
        probe,
        input,
        workdir,
        operator,
    )
    .map_err(|error| error.to_string())
}

/// One qoder seat, start to end, for the L1 tests: its composed arguments,
/// the launch [`prepared`] from them, and its turn.
#[cfg(test)]
pub(super) fn drive(
    bin: &str,
    extra: &[String],
    _offered: bool,
    prompt: &str,
    input: &Value,
    bindings: &[secret::BoundSecret],
    emit: &mut impl FnMut(&Emitted),
) -> Result<Invocation, String> {
    // The seat before its one mask: its errors rendered, not masked.
    let mut driven = || {
        // The file lives until the turn ends.
        let (_staged, planned) = plan_turn(bin, extra, None, false, input, None)?;
        invoke(&planned.launch, prompt, input, bindings, emit)
    };
    match driven() {
        Ok(invocation) => Ok(words_masked(invocation, bindings)),
        Err(error) => Err(secret::mask_projected(&error, bindings)),
    }
}

/// `invocation` with its refusal's words masked by `bindings`, as
/// [`drive`]'s errors are: once, last (Z4).
pub(crate) fn words_masked(
    mut invocation: Invocation,
    bindings: &[secret::BoundSecret],
) -> Invocation {
    invocation.refusal = invocation.refusal.map(|refusal| {
        let words = secret::mask_projected(refusal.words(), bindings);
        refusal.with_words(words)
    });
    invocation
}

/// The launch of `extra` before any provider work: SI2's one admission
/// ([`mcp::isolated`]), as every built-in harness is admitted, then the
/// engine's set read from the intent it checked ([`mcp::qoder_set`]), its
/// document written to a private file under `root` that the launch names,
/// the seat's hands made from that set, once ([`Hands::of`]), and the
/// launch. No launch is offered a rejoin, so the cold assessment is the
/// one admitted.
fn prepared(
    bin: &str,
    extra: &[String],
    session: Option<&str>,
    probe: bool,
    input: &Value,
    workdir: &str,
    operator: Option<&Path>,
) -> Result<(tempfile::TempDir, Planned), LaunchError> {
    let edge = mcp::Edge::new(input);
    let isolated = mcp::isolated("qoder", &edge, extra, session.is_some())?;
    let served = mcp::qoder_set(&edge, &isolated, workdir)?;
    let hands = Hands::of(served.grants);
    if requests_boxed(input, &isolated) && !matches!(hands, Hands::Boxed(_)) {
        return Err(LaunchError::Mcp(mcp::McpRefusal::Unboxed {
            provider: "qoder",
        }));
    }
    let root = mcp::host_config_root(workdir, input).map_err(LaunchError::Unstaged)?;
    let staged = staged(&served.document, &root)?;
    let file = staged.path().join(MCP_FILE);
    let engine = Engine {
        file: file.to_str().ok_or(LaunchError::Unnamed)?,
        hands: &hands,
    };
    let durable = open_durable_home(input, probe)?;
    let (launch, kept, fallback, auth_secrets) = match durable {
        Some((home, config_dir, label_text)) => {
            let shape_ok = REJOIN
                .shape_for(input)
                .is_none_or(|shape| isolated.resumes_sealed("qoder", shape));
            let (launch, kept, fallback, secrets) = plan_kept(KeptPlan {
                bin,
                extra: &isolated.argv,
                engine,
                session,
                input,
                workdir,
                operator,
                home,
                config_dir,
                label: label_text,
                shape_ok,
            })?;
            (launch, Some(kept), fallback, secrets)
        }
        None if session.is_some() => return Err(LaunchError::ResumeRoot),
        None => (launch(bin, &isolated.argv, engine)?, None, None, Vec::new()),
    };
    Ok((
        staged,
        Planned {
            launch,
            kept,
            fallback,
            auth_secrets,
        },
    ))
}

fn open_durable_home(
    input: &Value,
    probe: bool,
) -> Result<Option<(DurableHome, PathBuf, String)>, LaunchError> {
    let declared = DeclaredTranscriptKind::read_from(input)
        .map_err(|_| LaunchError::Declaration)?
        == Some(REJOIN.kind);
    let Some(value) = input
        .get(brokkr_protocol::adapter_data::KEPT_SESSION_HOME)
        .filter(|_| declared && !probe)
    else {
        return Ok(None);
    };
    let path = Path::new(value.as_str().ok_or(LaunchError::Target)?);
    let home = DurableHome::open_for_launch(path, LaunchError::Target)?;
    home.check_site_for_launch(LaunchError::KeptSite)?;
    Ok(Some((
        home,
        PathBuf::from(path),
        path.to_string_lossy().into_owned(),
    )))
}

struct KeptPlan<'a> {
    bin: &'a str,
    extra: &'a [String],
    engine: Engine<'a>,
    session: Option<&'a str>,
    input: &'a Value,
    workdir: &'a str,
    operator: Option<&'a Path>,
    home: DurableHome,
    config_dir: PathBuf,
    label: String,
    shape_ok: bool,
}

type KeptOutcome = (
    Launch,
    KeptTurn,
    Option<Launch>,
    Vec<(&'static str, Vec<u8>)>,
);

fn plan_kept(plan: KeptPlan<'_>) -> Result<KeptOutcome, LaunchError> {
    let KeptPlan {
        bin,
        extra,
        engine,
        session,
        input,
        workdir,
        operator,
        home,
        config_dir,
        label,
        shape_ok,
    } = plan;
    let label = label.as_str();
    let assessment = REJOIN
        .assess(input, true, shape_ok, Some(&home))
        .map_err(|_| LaunchError::Declaration)?;
    let qualify = assessment.is_ok();
    let cold_id = uuid::Uuid::new_v4().to_string();
    let mut mode = Mode::Cold;
    let mut decline = None;
    let mut id = cold_id.clone();
    if let Some(offered) = session {
        if brokkr_core::seat::is_qoder_session_id(offered) {
            match REJOIN.offer(input, assessment) {
                Ok(_) => {
                    mode = Mode::Warm;
                    id = offered.to_string();
                }
                Err(reason) => decline = Some(reason.token()),
            }
        } else {
            decline = Some(
                crate::drivers::kept_rejoin::Decline::instance_changed(std::io::Error::other(
                    "qoder offered session id is not a UUID",
                ))
                .token(),
            );
        }
    }
    let kept = KeptTurn {
        config_dir: config_dir.clone(),
        workdir: workdir.to_string(),
        id: id.clone(),
        cold_id: cold_id.clone(),
        mode,
        decline,
        qualify,
        version: None,
    };
    let auth_secrets = config::stage_auth(&kept.config_dir, operator).map_err(LaunchError::Auth)?;
    let resume = kept.is_warm();
    let launch = launch_with(
        bin,
        extra,
        engine,
        SessionArgs::Kept {
            config_dir: label,
            id: &kept.id,
            resume,
        },
    )?;
    let fallback = resume
        .then(|| {
            launch_with(
                bin,
                extra,
                engine,
                SessionArgs::Kept {
                    config_dir: label,
                    id: &cold_id,
                    resume: false,
                },
            )
        })
        .transpose()?;
    Ok((launch, kept, fallback, auth_secrets))
}

/// The name of the engine's MCP document in its private directory.
const MCP_FILE: &str = "mcp.json";

/// `document` written as [`MCP_FILE`] in a private directory of its own
/// under `root`, which goes with the value.
fn staged(document: &Value, root: &Path) -> Result<tempfile::TempDir, LaunchError> {
    let written = mcp::private_config_dir(root, "brokkr-qoder-mcp-")
        .and_then(|dir| mcp::written(&dir.path().join(MCP_FILE), document).map(|()| dir));
    written.map_err(LaunchError::Unstaged)
}

/// Qoder's pin admission, before the shared fold reads each row.
pub(crate) struct QoderFold {
    pin: ModelPin,
    /// Every measured stream carries exactly one init (Y1).
    initialised: bool,
    confirmed: Option<ConfirmedPin>,
    /// A kept session's expected provider id, and whether this launch
    /// rejoins an offered one. Init must name exactly this id.
    expected: Option<ExpectedSession>,
    /// The launch's hands, which decide whether each row is read as a
    /// boxed turn's ([`Hands::check`]), and what a boxed stream has shown.
    hands: Hands,
    shown: Shown,
    claude: ClaudeFold,
    billing: Billing,
    /// Whether a row said the account's allowance is exhausted.
    exhausted: bool,
}

struct ExpectedSession {
    id: String,
    warm: bool,
}

struct ConfirmedPin {
    /// A bound pin still confirms the launch and has no reportable label.
    model: Option<String>,
}

/// Why the fold stopped a stream at a row.
pub(crate) enum Stop {
    /// The row itself is refused: a line that is no JSON object, a second
    /// init, or an init naming another model than the pin.
    Refused(LateKind, PreSessionRefusal),
    /// A turn arrived that no init confirmed. What it is refused as waits
    /// on the stderr captured by then ([`QoderFold::ended`], Y3).
    Unconfirmed,
    /// A boxed turn's row shows the box does not hold (C5).
    Breached(Breach),
}

impl QoderFold {
    pub(crate) fn new(pin: &ModelPin, hands: &Hands) -> QoderFold {
        QoderFold {
            pin: pin.clone(),
            initialised: false,
            confirmed: None,
            expected: None,
            hands: hands.clone(),
            shown: Shown::default(),
            claude: ClaudeFold::default(),
            billing: Billing::default(),
            exhausted: false,
        }
    }

    pub(crate) fn new_kept(pin: &ModelPin, hands: &Hands, id: &str, warm: bool) -> QoderFold {
        QoderFold {
            expected: Some(ExpectedSession {
                id: id.to_string(),
                warm,
            }),
            billing: Billing::of(warm),
            ..QoderFold::new(pin, hands)
        }
    }

    /// Whether a row has been folded as a turn of the seat's.
    fn worked(&self) -> bool {
        self.claude.turns > 0
    }

    /// Whether stdout observed a work turn or settled `result` row.
    fn observed_work_or_result(&self) -> bool {
        self.claude.observed_work_or_result()
    }

    /// Decide Qoder's admission before folding the row. A provider
    /// refusal is named by its class alone (H1 and H2).
    fn read(
        &mut self,
        line: &[u8],
        bindings: &[secret::BoundSecret],
        session_meta: &mut Map<String, Value>,
        transcript: &mut Transcript,
        emit: &mut impl FnMut(&Emitted),
    ) -> Result<Option<PreSessionRefusal>, Stop> {
        let Ok(UniqueKeysObject(object)) = serde_json::from_slice::<UniqueKeysObject>(line) else {
            return Err(Stop::Refused(LateKind::Other, unmeasured_line()));
        };
        let event = Value::Object(object);
        let row = Row::new(&event, bindings);
        let raw = event.as_object().expect("an object");
        let exhausted = quota::exhausted(&row);
        self.exhausted |= exhausted.is_some();
        // An account refused before init has no model to confirm, and the
        // allowance is the reason to give.
        if self.confirmed.is_none() && exhausted.is_some() {
            return Ok(exhausted);
        }
        self.confirm(&row, raw, bindings, session_meta)?;
        let mut charge = self.billing.read(&row);
        let driver = QoderDriver;
        let classify = |row: &Row<'_>| driver.classify_refusal(row);
        if row.is("/type", "assistant") && !has_assistant_work(raw) {
            let refused = (self.claude.turns == 0).then(|| classify(&row)).flatten();
            self.billing.write(session_meta);
            return Ok(refused);
        }
        // Only an assistant row is charged, and it folds to turns alone.
        let mut charged = |told: &Emitted| {
            if charge.is_empty() {
                return emit(told);
            }
            let mut turn = told.row.clone();
            for (key, figure) in std::mem::take(&mut charge) {
                turn[key.as_str()] = figure;
            }
            emit(&Emitted::new(told.step, turn));
        };
        let model = self.confirmed.as_ref().and_then(|pin| pin.model.as_deref());
        let classified = fold_stream_event_with(
            &row,
            Source::Qoder { model },
            &mut self.claude,
            session_meta,
            transcript,
            &mut charged,
            classify,
        );
        self.billing.write(session_meta);
        Ok(classified)
    }

    /// A second init, a different model or work before confirmation stops
    /// the stream (Y1). An init that names no model confirms nothing. Then,
    /// for a boxed seat, for what its hands must show: a row that shows the
    /// box does not hold stops the stream before any of it counts (C5),
    /// read from the one parse of the row the driver already made.
    fn confirm(
        &mut self,
        row: &Row<'_>,
        raw: &Map<String, Value>,
        bindings: &[secret::BoundSecret],
        meta: &mut Map<String, Value>,
    ) -> Result<(), Stop> {
        if row.is_init() {
            self.confirm_init(row, bindings, meta)?;
        } else {
            let work = &[("assistant", ()), ("user", ()), ("result", ())];
            if self.confirmed.is_none() && row.kind("/type", work).is_some() {
                return Err(Stop::Unconfirmed);
            }
            if row.is("/type", "result") {
                self.confirm_result(row, raw)?;
            }
        }
        self.hands
            .check(raw, &mut self.shown)
            .map_err(Stop::Breached)
    }

    fn confirm_result(&self, row: &Row<'_>, raw: &Map<String, Value>) -> Result<(), Stop> {
        if let Some(expected) = &self.expected {
            if raw.get("session_id").is_some_and(|value| !value.is_null()) {
                match row.ident("/session_id") {
                    Some(id) if id.is_offered(&expected.id) => {}
                    _ => {
                        return Err(Stop::Refused(
                            LateKind::ResultSessionMismatch,
                            result_session_mismatch(),
                        ))
                    }
                }
            }
        }
        if raw.get("model").is_some_and(|value| !value.is_null()) {
            match row.pin("/model", &self.pin) {
                Pin::Pinned => {}
                Pin::Other { plain } => return Err(self.refuse_pin(row, plain)),
                Pin::Absent => return Err(self.refuse_pin(row, false)),
            }
        }
        Ok(())
    }

    fn refuse_pin(&self, row: &Row<'_>, plain: bool) -> Stop {
        let served = if plain {
            Substitution::Plain(row.text("/model").unwrap_or_default())
        } else {
            Substitution::Unplain
        };
        Stop::Refused(LateKind::ModelMismatch, substituted(&self.pin, served))
    }

    fn confirm_init(
        &mut self,
        row: &Row<'_>,
        bindings: &[secret::BoundSecret],
        meta: &mut Map<String, Value>,
    ) -> Result<(), Stop> {
        if std::mem::replace(&mut self.initialised, true) {
            return Err(Stop::Refused(LateKind::Other, second_init()));
        }
        if let Some(expected) = &self.expected {
            match row.ident("/session_id") {
                Some(id) if id.is_offered(&expected.id) => {}
                Some(_) => {
                    return Err(Stop::Refused(
                        LateKind::InitSessionMismatch,
                        session_mismatch(),
                    ))
                }
                None => return Err(Stop::Refused(LateKind::Other, session_unconfirmed())),
            }
        }
        match row.pin("/model", &self.pin) {
            Pin::Pinned => {
                let model = self.pin.reported(bindings);
                if let Some(label) = &model {
                    meta.insert("model".into(), Value::String(label.clone()));
                }
                self.confirmed = Some(ConfirmedPin { model });
                Ok(())
            }
            Pin::Other { plain } => Err(self.refuse_pin(row, plain)),
            Pin::Absent => Ok(()),
        }
    }

    /// The refusal the turn ends with, decided once (H5): where Qoder's
    /// fallback line is on the stderr `observed` by then, every stop and
    /// every end refuses as substituted, in the reported-on-stderr words;
    /// otherwise a stop keeps its own words, a clean exit no init row
    /// confirmed is unconfirmed (Y1, Y3), and a boxed one with no result
    /// row is unfinished (D1; decision 0115).
    ///
    /// `observed` is Qoder's stderr NOT masked, so no binding can erase a
    /// marker it overlaps (U2). It is only matched here: no byte of it
    /// enters the refusal's words.
    #[cfg(test)]
    fn ended(
        &self,
        stop: Option<Stop>,
        observed: &Observed,
        exit_code: i32,
    ) -> Option<PreSessionRefusal> {
        self.ended_reading(stop, false, observed, &StderrEnd::Eof, exit_code)
            .map(|(_, refusal)| refusal)
    }

    pub(crate) fn ended_reading(
        &self,
        stop: Option<Stop>,
        unread: bool,
        observed: &Observed,
        stderr_end: &StderrEnd,
        exit_code: i32,
    ) -> Option<(LateKind, PreSessionRefusal)> {
        if observed.fell_back() {
            return Some((
                LateKind::ModelMismatch,
                substituted(&self.pin, Substitution::Stderr),
            ));
        }
        match stop {
            Some(Stop::Refused(kind, refused)) => Some((kind, refused)),
            Some(Stop::Unconfirmed) => Some((LateKind::Other, unconfirmed(&self.pin))),
            Some(Stop::Breached(breach)) => Some((LateKind::Other, breach.refusal())),
            None if unread => Some((LateKind::Other, unmeasured_line())),
            None if exit_code == 42 && self.expected.is_some() => {
                Some((LateKind::Exit42, exit_42()))
            }
            None if exit_code == 0 => self.ended_clean(stderr_end),
            None => None,
        }
    }

    fn ended_clean(&self, stderr_end: &StderrEnd) -> Option<(LateKind, PreSessionRefusal)> {
        if self.confirmed.is_none() {
            return Some((LateKind::Other, unconfirmed(&self.pin)));
        }
        if self.expected.as_ref().is_some_and(|session| session.warm) && !self.worked() {
            return Some((LateKind::Other, work_unconfirmed()));
        }
        match stderr_end {
            StderrEnd::Eof => self
                .hands
                .unfinished(&self.shown)
                .map(|breach| (LateKind::Other, breach.refusal())),
            StderrEnd::Unreadable(_) => {
                Some((LateKind::Other, stderr_unverified(&self.pin, "failed")))
            }
            StderrEnd::Incomplete => Some((
                LateKind::Other,
                stderr_unverified(&self.pin, "ended incomplete"),
            )),
        }
    }

    /// Whether a CLI that exited non-zero did so on an exhausted allowance,
    /// by its rows or its stderr.
    fn quota_ended(&self, observed: &Observed, exit_code: i32) -> bool {
        exit_code != 0 && (self.exhausted || quota::reported(observed))
    }

    /// The refusal a CLI that exited non-zero states on stderr: signed out,
    /// its allowance exhausted, or crashed on an option it refuses. `observed` is read as in
    /// [`QoderFold::ended`], and only matched: the words are fixed.
    fn failed(observed: &Observed, exit_code: i32) -> Option<PreSessionRefusal> {
        let said = |marker: &str| observed.said(marker);
        match (exit_code, said(SIGNED_OUT), said(CRASHED)) {
            (0, _, _) => None,
            (_, true, _) => Some(own(
                "not_logged_in",
                "Qoder CLI is signed out: run `qodercli login`, or set \
                 QODER_PERSONAL_ACCESS_TOKEN under a private QODER_CONFIG_DIR"
                    .to_string(),
            )),
            (_, false, _) if quota::reported(observed) => Some(quota::refusal(None)),
            (code, false, true) => Some(own(
                "launch_refused",
                format!("Qoder exited {code} on an option it refuses"),
            )),
            (_, false, false) => None,
        }
    }
}

enum Substitution {
    Plain(String),
    Unplain,
    Stderr,
}

/// Name the substituted model only when init reported a plain id.
/// Row has already masked that id whole (decision 0114).
fn substituted(pin: &ModelPin, served: Substitution) -> PreSessionRefusal {
    let words = match served {
        Substitution::Plain(served) => {
            format!("the seat pinned '{pin}' and Qoder served '{served}'")
        }
        Substitution::Unplain => {
            format!("the seat pinned '{pin}' and Qoder served a model that is not a plain id")
        }
        Substitution::Stderr => format!(
            "the seat pinned '{pin}' and Qoder reported on stderr that it fell back to another \
             model"
        ),
    };
    own("model_substituted", words)
}

/// The refusal of a stdout line that is not UTF-8 or not a JSON object
/// (Z3). No measured stream carries one, an empty line included.
fn unmeasured_line() -> PreSessionRefusal {
    own(
        "stream_unmeasured",
        "Qoder wrote a stdout line that is not a JSON object, which no measured Qoder stream \
         carries"
            .to_string(),
    )
}

/// The refusal of a stream that sent a second init row (Y1).
fn second_init() -> PreSessionRefusal {
    own(
        "model_unconfirmed",
        "Qoder sent a second init row, which no measured Qoder stream carries".to_string(),
    )
}

/// The refusal of a seat no init row confirmed the model of.
fn unconfirmed(pin: &ModelPin) -> PreSessionRefusal {
    own(
        "model_unconfirmed",
        format!("the seat pinned '{pin}' and no init row named the model Qoder served"),
    )
}

/// Fail closed when Qoder exited 0 after a confirmed init but stderr capture
/// did not reach EOF: a queued model-fallback notice on stderr cannot be ruled
/// out. Fixed words only, never echoing raw stderr bytes (U2).
fn stderr_unverified(pin: &ModelPin, reason: &str) -> PreSessionRefusal {
    own(
        "model_unconfirmed",
        format!(
            "the seat pinned '{pin}' and Qoder's stderr capture {reason} before EOF, so a model \
             fallback notice cannot be ruled out"
        ),
    )
}

fn session_mismatch() -> PreSessionRefusal {
    own(
        "session_mismatch",
        "Qoder's init did not name the session this launch was for".to_string(),
    )
}

fn result_session_mismatch() -> PreSessionRefusal {
    own(
        "session_mismatch",
        "Qoder's result did not name the session this launch was for".to_string(),
    )
}

fn session_unconfirmed() -> PreSessionRefusal {
    own(
        "session_unconfirmed",
        "Qoder's init named no session_id, so the session this launch was for is unconfirmed"
            .to_string(),
    )
}

fn exit_42() -> PreSessionRefusal {
    own(
        "resume_refused",
        "Qoder exited 42: the session was missing or its session id was already persisted"
            .to_string(),
    )
}

fn work_unconfirmed() -> PreSessionRefusal {
    own(
        "work_unconfirmed",
        "Qoder confirmed the offered session but did no fresh work in this turn".to_string(),
    )
}

/// One refusal in the driver's own words, `token: words`, built directly:
/// no clipping step reads them, so a plain id they name is named whole
/// (H2). Every one is of the class `other`.
fn own(token: &str, words: String) -> PreSessionRefusal {
    PreSessionRefusal::from_parts(RefusalClass::Other, format!("{token}: {words}"), None, None)
}

/// A refusal the Claude fold classified, named by its class alone in fixed
/// words (H2): none of the provider's text, no excerpt and no other value
/// of the row reaches them. The HTTP status and the retry-after it parsed
/// stay as the refusal's fields (decision 0103).
pub(crate) fn provider_refused(classified: PreSessionRefusal) -> PreSessionRefusal {
    let words = match classified.class() {
        RefusalClass::RateLimit => {
            "rate_limit: Qoder's provider refused the turn at its rate limit"
        }
        RefusalClass::Other => "api_error: Qoder's provider refused the turn",
    };
    let (status, retry_after) = (classified.status(), classified.retry_after_seconds());
    PreSessionRefusal::from_parts(classified.class(), words.to_string(), status, retry_after)
}

impl Observed {
    /// Whether Qoder reported it fell back to another model: the one scan
    /// of the fallback marker, whose answer every identity check reads (Z7).
    fn fell_back(&self) -> bool {
        self.said(FALLBACK)
    }
}

#[cfg(test)]
pub(crate) mod tests;

fn is_boxed_shape(shape: &str) -> bool {
    brokkr_protocol::adapter_data::AdapterKind::Qoder
        .kept_rejoin_standings()
        .iter()
        .any(|&((_, hands), standing_shape)| hands == "boxed" && standing_shape == shape)
}

fn requests_boxed(input: &Value, isolated: &mcp::Isolated) -> bool {
    if input.get("hands").and_then(Value::as_str) == Some("boxed") {
        return true;
    }
    let assessment_boxed = input
        .get("resume_context")
        .and_then(|ctx| ctx.get("assessment"))
        .and_then(Value::as_object)
        .is_some_and(|assessment| {
            !assessment.is_empty() && assessment.keys().all(|shape| is_boxed_shape(shape))
        });
    assessment_boxed || isolated.resumes_only_matching(is_boxed_shape)
}
