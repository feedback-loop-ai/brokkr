//! A run's summary, as the writer keeps it (decision 0089 rulings 2 and
//! 3): the fleet's whole account of one run, projected from its fold.
//!
//! The writer holds an [`Account`] of the run it appends to: the fold at
//! the run's head, or the fold's refusal there, and the residual findings
//! the journal carries with the operator's closing marks. Each append
//! carries it over what it sealed ([`Account::onto`]), and the summary
//! row is written from [`Summary::of`] the result. Both are pure, so the
//! writer, the backfill and every check of a row derive it one way: the
//! account carried over a journal's events is the account read whole.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::canonical::ZERO_HASH;
use crate::chain::StageIndex;
use crate::crew::{CrewLabel, CrewManifestRecord};
use crate::ending::{self, Closing};
use crate::envelope::{EventEnvelope, EventType};
use crate::fold::late::is_repair;
use crate::fold::{fold, fold_onto, FoldError, RunState, Status};
use crate::page::LateRange;
use crate::park::CauseRead;
use crate::policy::Severity;
use crate::residual::{
    note_closing, open_severity, residuals_with, Claim, Mark, Residual, ResidualPhase,
};
use crate::seat::row::{SeatRow, Seats};
use crate::stamp::parse_millis;

mod aggregate;
mod checkpoint;
mod park;
mod site;

use aggregate::Reading;
pub use aggregate::{aggregate, Aggregate, Finished, HardStop};
use checkpoint::Checking;
pub use checkpoint::{checkpoints, Checkpoint};
pub use park::{parks, Park};
use site::Siting;
pub use site::{sites, Site};

/// The bound of a name a run's data states: a phase, a rule id, the phase
/// that ruled, a seat (decision 0089 ruling 2).
pub const NAME_BYTES: usize = 64;

/// The bound of a model a seat's record names: the seat record's own
/// `maxLength` (`contracts/seat-record.v5.schema.json`).
pub const MODEL_BYTES: usize = 80;

/// The bound of a park's reason, which `ParkReason::Stated` leaves free.
pub const PARK_REASON_BYTES: usize = 256;

/// The bound of a refusal's words.
pub const REFUSAL_BYTES: usize = 512;

/// The bound of the feature's first line, the title's source.
pub const FEATURE_LINE_BYTES: usize = 1024;

/// The bound of a stamp: `created_at` and `last_recorded_at`.
pub const STAMP_BYTES: usize = 40;

/// The bound of each part of an ending's citation: the realm and run a
/// `superseded` run names, which a writer admits no longer than this, and
/// the ref a `delivered-elsewhere` run landed by, which no contract bounds
/// (decision 0064).
pub const CITATION_BYTES: usize = 128;

/// The acknowledgement's copy on the row is cut by characters, as
/// SQLite's `substr` counts them in text: its operator to this many,
pub const ACK_OPERATOR_CHARS: usize = 64;

/// its reason to this many,
pub const ACK_REASON_CHARS: usize = 256;

/// and its time to this many.
pub const ACK_AT_CHARS: usize = 40;

/// `text` cut at a character boundary to at most `bytes` bytes: the one
/// cut the writer and every readout that groups a key share (decision 0089
/// ruling 7).
pub fn cut(text: &str, bytes: usize) -> &str {
    if text.len() <= bytes {
        return text;
    }
    let mut end = bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The first line of `feature` that says anything, cut to at most 1,024
/// bytes (decision 0089 ruling 2): what the fleet's title is derived from, which
/// a title of at most 256 columns reads the same from as from the whole
/// feature, save a line made mostly of zero-width marks.
pub fn feature_line(feature: &str) -> &str {
    let first = feature
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    cut(first, FEATURE_LINE_BYTES)
}

/// The phase a `phase/entered` event names, where its payload names one as
/// text: the one field the parks' and checkpoints' walks and the writer's
/// phase lookup read of it (decision 0071 ruling 5).
pub fn entered_phase(event: &EventEnvelope) -> Option<&str> {
    crate::residual::text(&event.payload, "phase")
}

/// A value held within its column's bound, and the whole value when the
/// bound cut it: the column a page selects, and the one last in the row
/// that keeps the value lossless.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bounded {
    pub cut: String,
    pub whole: Option<String>,
}

impl Bounded {
    /// `text` within `bytes`.
    pub fn within(text: &str, bytes: usize) -> Bounded {
        let held = cut(text, bytes);
        Bounded {
            cut: held.to_string(),
            whole: (held.len() < text.len()).then(|| text.to_string()),
        }
    }
}

/// One residual finding of a run, owned so it outlives the events it was
/// read from, typed: the phase that ruled, the rule it names and its
/// claim, and the mark that closes it. The summary's `residuals` column
/// is written from it and read back into it, its phase and claim by name,
/// and a name no finding states refuses there (decision 0071 ruling 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stated {
    pub seq: u64,
    pub phase: ResidualPhase,
    pub rule_id: Option<String>,
    pub claim: Claim,
    pub superseded: Option<Mark>,
}

impl Stated {
    /// `residual` as a finding, closed by `superseded` where a mark
    /// closes it.
    pub fn of(residual: &Residual<'_>, superseded: Option<Mark>) -> Stated {
        Stated {
            seq: residual.ruling.seq,
            phase: residual.phase,
            rule_id: residual.rule_id().map(str::to_string),
            claim: residual.claim,
            superseded,
        }
    }
}

/// A finding as the `residuals` column words it: its phase, and its
/// claim's input and value, by name.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Words {
    seq: u64,
    phase: String,
    rule_id: Option<String>,
    input: String,
    value: String,
    superseded: Option<Mark>,
}

/// Why the `residuals` column states a finding no writer writes.
#[derive(Debug, Error, PartialEq, Eq)]
enum Unstated {
    #[error("phase '{0}' carries no residual finding")]
    Phase(String),
    #[error("'{0}: {1}' is no claim a finding states")]
    Claim(String, String),
}

impl Serialize for Stated {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Words {
            seq: self.seq,
            phase: self.phase.as_str().to_string(),
            rule_id: self.rule_id.clone(),
            input: self.claim.input().to_string(),
            value: self.claim.value().to_string(),
            superseded: self.superseded.clone(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Stated {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Stated, D::Error> {
        let words = Words::deserialize(deserializer)?;
        let phase = ResidualPhase::named(&words.phase).ok_or(Unstated::Phase(words.phase));
        let claim = Claim::named(&words.input, &words.value)
            .ok_or(Unstated::Claim(words.input, words.value));
        let refused = |unstated: Unstated| serde::de::Error::custom(unstated);
        Ok(Stated {
            seq: words.seq,
            phase: phase.map_err(refused)?,
            rule_id: words.rule_id,
            claim: claim.map_err(refused)?,
            superseded: words.superseded,
        })
    }
}

/// What carrying an account over a suffix came to (decision 0108 ruling
/// 4, L7). A repair in the suffix can name events the carried prefix has
/// already applied; those events are late, so the carried account's
/// figures are not the whole journal's, and the caller must refold whole.
#[derive(Debug)]
pub enum Carried {
    /// The suffix was carried onto the account. Boxed because the account
    /// is much larger than the signal beside it.
    Account(Box<Account>),
    /// A repair in the suffix names events the carried prefix already
    /// applied: refold the run's whole journal.
    Refold,
}

/// What a writer holds of a run: the run's head as it last judged it, the
/// fold there or the fold's refusal, and the residual findings and
/// closing marks the journal carries up to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    run_id: String,
    head: (u64, String),
    last_recorded_at: Option<String>,
    read: Result<RunState, FoldError>,
    /// Each as its ruling states it, unmarked: the marks are kept beside.
    findings: Vec<Stated>,
    marks: BTreeMap<u64, Mark>,
    /// Its seats' rows (decision 0089 ruling 1).
    seats: Seats,
    /// What the aggregate readouts read of it (ruling 7).
    reading: Reading,
    /// Its parks (ruling 7).
    parks: park::Parking,
    /// Its metered checkpoints (ruling 7).
    checkpoints: Checking,
    /// Its sites, as the seat rows and the analytics read them (ruling 7).
    sites: Siting,
    /// What its ending is read from (decision 0064, addendum choice 5).
    ending: ending::Reading,
    /// The bounded launch crew label from `run/started` (decision 0136 ruling 7).
    crew: Option<Box<CrewLabel>>,
    /// Typed chain stage-membership map from `run/started` (decision 0136).
    stages: StageIndex,
}

impl Account {
    /// A run with no event: its head is seq 0 and the zero hash, as the
    /// store reads such a run, and its fold refuses as `fold` refuses an
    /// empty journal.
    pub fn empty(run_id: &str) -> Account {
        Account {
            run_id: run_id.to_string(),
            head: (0, ZERO_HASH.to_string()),
            last_recorded_at: None,
            read: Err(FoldError::Empty),
            findings: Vec::new(),
            marks: BTreeMap::new(),
            seats: Seats::default(),
            reading: Reading::default(),
            parks: park::Parking::default(),
            checkpoints: Checking::default(),
            sites: Siting::default(),
            ending: ending::Reading::default(),
            crew: None,
            stages: StageIndex::default(),
        }
    }

    /// The account of a run's whole journal, `events` in order from seq 1.
    pub fn whole(run_id: &str, events: &[EventEnvelope]) -> Account {
        Account::empty(run_id).carry(events)
    }

    /// The account carried over `suffix`, the events after this head in
    /// order. A run with no event folds from its first; a fold carries on
    /// by [`fold_onto`]; a refusal stands, as a whole fold stops at the
    /// event it refuses. The caller verifies the suffix chains onto this
    /// head first; like [`fold`], this checks protocol shape only.
    ///
    /// When a repair in `suffix` names events this account already
    /// applied — its range reaches at or below this head — the account
    /// cannot carry: it answers [`Carried::Refold`] and the caller
    /// refolds the run's whole journal (decision 0108 ruling 4, L7). A
    /// carried refusal answers the same signal when the suffix carries a
    /// repair, because only the whole fold can tell whether that repair
    /// lifts the refusal. An append that neither breaks nor repairs
    /// carries, including every annotation after a tail this account
    /// already has.
    pub fn onto(self, suffix: &[EventEnvelope]) -> Carried {
        if suffix.is_empty() {
            return Carried::Account(Box::new(self));
        }
        let carried_head = self.head.0;
        let first = suffix[0].seq;
        let account = self.carry(suffix);
        // A repair read from THIS suffix that names a seq at or below the
        // carried head names an event this account has already applied.
        // Marking it late now cannot undo that, so the only honest answer
        // is a whole refold. A tail the carried account already holds is
        // not this suffix's repair: a later annotation carries, and the
        // account stays the one the whole journal reads. An empty account
        // has applied no prefix, so [`Account::whole`] never meets the
        // signal.
        let refold = match &account.read {
            // A carried refusal is only judged whole: a later repair in
            // the suffix may name the event the prefix refused at, which
            // only the whole fold can lift. A suffix with no repair leaves
            // the refusal standing, as a whole fold does. A non-empty
            // suffix never leaves the read empty: the carry folds it.
            Err(_) => suffix.iter().any(is_repair),
            Ok(state) => state
                .late_tail
                .as_ref()
                .is_some_and(|tail| tail.repaired_at >= first && tail.first_seq <= carried_head),
        };
        if refold {
            Carried::Refold
        } else {
            Carried::Account(Box::new(account))
        }
    }

    /// [`Account::onto`]'s body: this account with `suffix` applied, the
    /// events a repair names late never applied. The caller decides
    /// whether a suffix repair that named a carried event means the
    /// account may not be carried at all.
    fn carry(mut self, suffix: &[EventEnvelope]) -> Account {
        let Some(last) = suffix.last() else {
            return self;
        };
        self.read = match self.read {
            Err(FoldError::Empty) => fold(suffix),
            Err(refused) => Err(refused),
            Ok(state) => fold_onto(state, suffix),
        };
        // A late event is kept in the journal and shown as the tail, never
        // applied by any scan that derives a figure from it (decision 0108
        // ruling 4): a late classify moves no ending, a late supersede
        // closes no finding. The tail's own rule, [`crate::fold::LateTail::holds`], is
        // the one test; `RunState::applies` wraps it for a whole scan.
        let late = self
            .read
            .as_ref()
            .ok()
            .and_then(|state| state.late_tail.clone());
        let applies =
            |event: &EventEnvelope| late.as_ref().is_none_or(|tail| !tail.holds(event.seq));
        if self.head.0 == 0 {
            if let Some(first) = suffix
                .first()
                .filter(|event| event.event_type == EventType::RunStarted)
            {
                self.stages = StageIndex::of_started(&first.payload);
            }
        }
        self.findings.extend(
            residuals_with(suffix.iter().filter(|event| applies(event)), &self.stages)
                .iter()
                .map(|residual| Stated::of(residual, None)),
        );
        let mut begun = self.head.0 > 0;
        for event in suffix {
            if !applies(event) {
                continue;
            }
            if !begun {
                begun = true;
                if event.event_type == EventType::RunStarted {
                    self.crew = CrewManifestRecord::of_started(&event.payload)
                        .map(|record| CrewLabel::boxed(record.label()));
                }
            }
            note_closing(&mut self.marks, event);
            let replayed = self.seats.note(event);
            self.reading.note(event);
            self.parks.note(event);
            self.checkpoints.note(event);
            let checkpoint = self.checkpoints.checkpoint(event.seq).cloned();
            self.sites.note(event, checkpoint.as_ref());
            // The seat row's rule and key are the site's, read here once,
            // not the row's own turns and session record (decision 0089
            // ruling 7). A later session record moves the flag off an
            // earlier site, whose rule its row follows too.
            if let Some(at) = self.sites.cleared() {
                let start = self.sites.start_of(at);
                let (member, metering, model) = {
                    let site = &self.sites.sites()[at];
                    (site.member.clone(), site.metering, site.model.clone())
                };
                self.seats
                    .resited_start(start, member.as_deref(), metering, model.as_deref());
            }
            if let Some((attempt, member, site)) = self.sites.latest_of(event) {
                self.seats
                    .resited(attempt, member, site.metering, site.model.as_deref());
            }
            // A request opens the site rows of the starts it replays after
            // their records were read, so each new row takes its site's
            // facts as the reading stands at the request (decision 0089
            // ruling 7, one derivation).
            for start in replayed {
                for site in self.sites.opened_at(start) {
                    self.seats.resited_start(
                        start,
                        site.member.as_deref(),
                        site.metering,
                        site.model.as_deref(),
                    );
                }
            }
            self.ending.note(event);
        }
        self.head = (last.seq, last.event_hash.clone());
        self.last_recorded_at = Some(last.recorded_at.clone());
        self
    }

    /// The run this account is of.
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// The head it was judged at: the last event's seq and hash.
    pub fn head(&self) -> (u64, &str) {
        (self.head.0, &self.head.1)
    }

    /// The fold at the head, or the fold's refusal there.
    pub fn state(&self) -> Result<&RunState, &FoldError> {
        self.read.as_ref()
    }

    /// Its seats' rows, in the order they were opened, whatever the fold
    /// read: what [`facts`](crate::seat::row::facts) groups.
    pub fn seats(&self) -> &[SeatRow] {
        self.seats.rows()
    }

    /// Whether its seats' rows keep all the run view reads of them: not
    /// while a participant record landed before the first request that
    /// asked its effect, an order no kept row represents exactly, nor
    /// while the run's last start, unended, names no effect or one no
    /// request has asked for, whose live block no row holds. The writer
    /// keeps no seat head for such a run, so a reader reads it whole
    /// (decision 0089 ruling 8).
    pub fn seats_kept(&self) -> bool {
        self.seats.keep_live()
    }

    /// Its parks, in the order they opened, each with the operator's answer
    /// and the run's next move where they have happened (ruling 7).
    pub fn parks(&self) -> Vec<Park> {
        self.parks.parks()
    }

    /// The seq of every `run/parked` event of the run, in order, including
    /// one whose stamp did not parse and so opened no park: the writer
    /// records its row processed, with no dated facts.
    pub fn park_rows(&self) -> &[u64] {
        self.parks.rows()
    }

    /// The account a writer carries between appends: the fold, the seats,
    /// the parks, the run's phase, each site's facts and its last finishing
    /// session seq and metered usage stay, while the checkpoint facts and
    /// row seqs already read are dropped, so an append's clone of the
    /// carried account holds no earlier checkpoint (decision 0089 ruling
    /// 9). The events an append seals are read again by [`Account::onto`].
    pub fn carried(mut self) -> Account {
        self.checkpoints.carried();
        self
    }

    /// Its sites, in the order their provenance entries opened them, each
    /// the start, phase, provider, model and metering rule a seat row keeps
    /// (ruling 7). The writer's carried account keeps the facts and no
    /// earlier checkpoint, so an append carries no site's history.
    pub fn sites(&self) -> &[Site] {
        self.sites.sites()
    }

    /// The checkpoint at `seq`, where its facts could be read: the writer's
    /// append writes one row without reading the run's others.
    pub fn checkpoint(&self, seq: u64) -> Option<&Checkpoint> {
        self.checkpoints.checkpoint(seq)
    }

    /// The seq of every `effect/checkpointed` event of the run, in order,
    /// including one whose facts core could not read: the writer records its
    /// row processed, with no facts.
    pub fn checkpoint_rows(&self) -> &[u64] {
        self.checkpoints.rows()
    }
}

/// The events a derived scan may apply: every event, less a repaired run's
/// late tail, which is kept and shown and never applied (decision 0108
/// ruling 4). The range test itself is [`RunState::applies`], the one home
/// the fold, the account and every readout share.
pub(crate) fn live<'a>(
    events: &'a [EventEnvelope],
    state: Option<&'a RunState>,
) -> impl Iterator<Item = &'a EventEnvelope> + 'a {
    events
        .iter()
        .filter(move |event| state.is_none_or(|state| state.applies(event.seq)))
}

/// What the run's `runs` row states: its feature and when it was created.
#[derive(Debug, Clone, Copy)]
pub struct Listing<'a> {
    pub feature: &'a str,
    pub created_at: &'a str,
}

/// The last ruling as the fleet reads it: the rule that settled it, the
/// phase that ruled, and whether it routed on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ruled {
    pub rule_id: Option<Bounded>,
    pub from: Bounded,
    pub routes: bool,
}

/// The seat the fold's cursor has hired for the current effect, and how
/// many of its attempts have failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hired {
    pub seat: Bounded,
    pub failed_attempts: u64,
}

/// Why the fold refused, and the seq it refused at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refused {
    pub seq: u64,
    pub words: Bounded,
}

/// A run's summary row, every column the writer and the triggers keep
/// (decision 0089 ruling 2), as a fold states it. The acknowledgement's
/// copy is not here: it lives beside the chain and no fold reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub feature_line: String,
    pub created_at: Bounded,
    pub feature: String,
    pub status: Option<Status>,
    /// An operator stop accepted with no ending written, at the seq it
    /// was accepted: the run is stopping, not running. `None` otherwise.
    pub stop_accepted_seq: Option<u64>,
    pub phase: Option<Bounded>,
    /// The latest park's typed cause, while the run is parked. `None` reads
    /// `unknown`, never a guessed word (decision 0106 ruling 1).
    pub park_cause: Option<Box<CauseRead>>,
    pub park_reason: Option<Bounded>,
    pub ruled: Option<Ruled>,
    pub hired: Option<Hired>,
    pub residual_open: Option<Severity>,
    pub residual_count: u64,
    /// The residual findings with their closing marks, as JSON.
    pub residuals: String,
    pub refused: Option<Refused>,
    pub folded_seq: u64,
    pub folded_hash: String,
    /// The last event's stamp in milliseconds, or `created_at`'s while
    /// the run has none, by the one parse; `None` when it does not parse.
    pub last_at_ms: Option<i64>,
    pub head_seq: u64,
    pub head_hash: String,
    pub last_recorded_at: Option<Bounded>,
    /// What the aggregate readouts read of the run (ruling 7), whole.
    pub aggregate: Aggregate,
    /// Its ending, once its fold states it is over (decision 0064).
    pub closing: Option<Closing>,
    /// The late tail a repair named (decision 0108 ruling 4), so a summary
    /// row carries the sentence a whole read prints.
    pub late_tail: Option<LateRange>,
    /// The bounded launch crew summary label (decision 0136 ruling 7), when
    /// bound at start: a page fact kept beside `closing` and `late_tail`.
    pub crew: Option<Box<CrewLabel>>,
}

impl Account {
    /// The findings, each with the mark that closed it.
    pub(crate) fn stated(&self) -> Vec<Stated> {
        let marked = |finding: &Stated| Stated {
            superseded: self.marks.get(&finding.seq).cloned(),
            ..finding.clone()
        };
        self.findings.iter().map(marked).collect()
    }
}

impl Summary {
    /// The summary of `account`, for the run `listing` lists.
    pub fn of(account: &Account, listing: Listing<'_>) -> Summary {
        let state = account.read.as_ref().ok();
        let stamp = account.last_recorded_at.as_deref();
        let closing = state.and_then(|state| account.ending.closing(state));
        Summary {
            feature_line: feature_line(listing.feature).to_string(),
            created_at: Bounded::within(listing.created_at, STAMP_BYTES),
            feature: listing.feature.to_string(),
            status: state.map(|state| state.run.status()),
            stop_accepted_seq: state.and_then(RunState::stopping_seq),
            phase: state
                .and_then(|state| state.phase.as_deref())
                .map(|phase| Bounded::within(phase, NAME_BYTES)),
            park_cause: state
                .filter(|state| state.run.park_reason().is_some())
                // Already within the bytes the reason beside it is bounded
                // to: a writer and the reader both cut it ([`Park::new`],
                // [`ParkCause::read`]), so the row cuts nothing.
                .and_then(|_| account.parks.cause().cloned().map(Box::new)),
            park_reason: state
                .and_then(|state| state.run.park_reason())
                .map(|reason| Bounded::within(reason.as_str(), PARK_REASON_BYTES)),
            ruled: state.and_then(ruled),
            hired: state.and_then(hired),
            residual_open: open_severity(account.findings.iter().map(|finding| {
                (
                    finding.claim.severity(),
                    account.marks.contains_key(&finding.seq),
                )
            })),
            residual_count: account
                .findings
                .iter()
                .filter(|finding| !account.marks.contains_key(&finding.seq))
                .count() as u64,
            residuals: stated(account),
            refused: account.read.as_ref().err().map(|error| Refused {
                seq: error.seq(),
                words: Bounded::within(&error.to_string(), REFUSAL_BYTES),
            }),
            folded_seq: account.head.0,
            folded_hash: account.head.1.clone(),
            last_at_ms: parse_millis(stamp.unwrap_or(listing.created_at)),
            head_seq: account.head.0,
            head_hash: account.head.1.clone(),
            last_recorded_at: stamp.map(|stamp| Bounded::within(stamp, STAMP_BYTES)),
            aggregate: account.reading.of(state, closing.as_ref()),
            closing,
            late_tail: state
                .and_then(|state| state.late_tail.as_ref())
                .map(LateRange::of),
            crew: account.crew.clone(),
        }
    }
}

fn ruled(state: &RunState) -> Option<Ruled> {
    let decision = state.last_decision.as_ref()?;
    Some(Ruled {
        rule_id: decision
            .rule_id
            .present()
            .map(|rule| Bounded::within(rule, NAME_BYTES)),
        from: Bounded::within(&decision.from, NAME_BYTES),
        routes: decision.next.present().is_some(),
    })
}

fn hired(state: &RunState) -> Option<Hired> {
    let (seat, failed_attempts) = state.run.cursor()?.hire()?;
    Some(Hired {
        seat: Bounded::within(seat, NAME_BYTES),
        failed_attempts,
    })
}

/// The account's findings as the `residuals` column states them, as
/// canonical JSON.
fn stated(account: &Account) -> String {
    let findings = account.stated();
    // Through a value, so its keys sort: the canonical form (`canonical`).
    serde_json::to_value(&findings)
        .expect("a list of findings serializes")
        .to_string()
}

#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;
