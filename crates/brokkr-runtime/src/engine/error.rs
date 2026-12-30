//! Typed engine error hierarchy, built-boundary classification, and cleanup
//! indeterminacy records extracted from `engine.rs` (`#288`, decision 0135).

use std::collections::BTreeMap;

use brokkr_core::envelope::EventType;
use brokkr_core::fold::{OperatorCommand, Status};
use brokkr_core::realms::Boundary;
use brokkr_protocol::{AttemptReport, CleanupEvidence};
use brokkr_store::StoreError;
use serde::Serialize;
use serde_json::Value;
use thiserror::Error;

use super::operator::{ApprovalOpRefusal, CauseRefusal, ConcludeRefusal};
use crate::bundle::{charters_intact, Bundle};

/// What an `effect/indeterminate` carries of an attempt not proven over (#403), the fields
/// `contracts/effect-cleanup.v1.schema.json` publishes: nothing once proven over, so the event
/// keeps its v1 bytes; a seat's own evidence; or a panel's, by member. The member's own marker
/// is a closed seat record and carries none.
#[derive(Debug, Default, Serialize)]
#[serde(untagged)]
pub(super) enum Unproven {
    #[default]
    Proven,
    Seat(CleanupEvidence),
    Panel {
        unresolved_members: BTreeMap<String, CleanupEvidence>,
    },
}

impl Unproven {
    pub(super) fn seat(report: &AttemptReport) -> Self {
        report
            .cleanup_evidence()
            .map_or(Unproven::Proven, Unproven::Seat)
    }

    pub(super) fn panel(reports: &[(String, AttemptReport)]) -> Self {
        let unresolved_members: BTreeMap<String, CleanupEvidence> = reports
            .iter()
            .filter_map(|(name, report)| Some((name.clone(), report.cleanup_evidence()?)))
            .collect();
        if unresolved_members.is_empty() {
            Unproven::Proven
        } else {
            Unproven::Panel { unresolved_members }
        }
    }
}

/// An `effect/indeterminate` payload: its v1 fields, and beside them what
/// of the attempt is not proven over.
#[derive(Serialize)]
pub(super) struct Indeterminate<'a> {
    pub(super) effect_id: &'a str,
    pub(super) attempt_id: &'a str,
    pub(super) reason: String,
    #[serde(flatten)]
    pub(super) unproven: Unproven,
}

pub use super::boxed::Unrooted;
pub use super::broker::admission::{Conflict, Unadmitted, Unknown};
pub use super::broker::settlement::release::{Live, UnprovenWhy};
pub use super::broker::Unroutable;
pub use super::cooldown::HeldWait;
/// The typed refusal `settle` carries, defined where the verb is: the host's
/// answer, the unread reservation's typed refusal, and the run's own
/// pre-proof reasons (decision 0071 rulings 6 and 8; S8, R4). Its payloads
/// are public at the narrowest paths that name them, so a caller outside
/// this crate can match every arm.
pub use super::operator::SettleRefusal;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error(transparent)]
    Executor(#[from] brokkr_hands::turn::Unavailable),
    #[error(transparent)]
    Entry(#[from] crate::bundle::entry::EntryError),
    #[error(transparent)]
    EntryRecord(#[from] brokkr_core::entry::EntryRead),
    #[error(transparent)]
    Store(#[from] brokkr_store::StoreError),
    /// A driver could not take its run's lock: another process drives it,
    /// or the directory or file is not this user's own (decision 0108
    /// ruling 1).
    #[error(transparent)]
    RunLock(#[from] crate::run_lock::RunLockError),
    #[error("fold: {0}")]
    Fold(#[from] brokkr_core::FoldError),
    #[error("run '{run_id}' pins a different bundle: {detail}")]
    ManifestMismatch { run_id: String, detail: String },
    /// `conclude` refused the run, for a reason the operator can act on.
    #[error("{}", .why.text(.run_id))]
    ConcludeRefused {
        run_id: String,
        why: ConcludeRefusal,
    },
    /// An operator command that would dispose of itself on a concluded
    /// run is refused before its first append (#440): a `stop` or `retry`
    /// would otherwise journal `operator/commanded` and then an
    /// `operator/accepted` the fold refuses after terminal.
    #[error("{}", brokkr_core::fold::concluded_command_text(run_id, *status, *verb))]
    AlreadyConcluded {
        run_id: String,
        status: Status,
        verb: OperatorCommand,
    },
    /// A driver that was still working when its run was concluded beneath
    /// it met the store's terminal gate (#440). Nothing was written, and
    /// the conclusion already closed the attempt indeterminate, so the
    /// report it was carrying is lost to the journal. Every engine append
    /// path that can meet the gate ends here: the attempt's settlement,
    /// the checkpoint sink's flush and settle, and the broker calls it
    /// settles.
    #[error(
        "{}",
        concluded_beneath_text(run_id, *status, *event_type, attempt_id.as_deref())
    )]
    ConcludedBeneath {
        run_id: String,
        status: Status,
        event_type: EventType,
        attempt_id: Option<String>,
    },
    /// `supersede` refused a citation, and wrote nothing (decision 0047
    /// ruling 2). Unlike `retry` and `stop`, a refused supersede leaves
    /// no `operator/rejected` behind: there is no pending command to
    /// dispose of, so the refusal is the operator's to read at the
    /// terminal and the journal stays exactly as it was.
    #[error("supersede refused, nothing was written: {0}")]
    SupersedeRefused(String),
    /// `repair` refused the run or the tail it would name, and wrote
    /// nothing (decision 0108 ruling 4). Like a supersede there is no
    /// pending command to dispose of, so the refusal is the operator's to
    /// read and the journal stays exactly as it was.
    #[error("repair refused, nothing was written: {0}")]
    RepairRefused(String),
    /// `settle` refused the run or a fact it would prove, and wrote
    /// nothing (decision 0108 ruling 3). Like a repair there is no pending
    /// command to dispose of, so the refusal is the operator's to read and
    /// the journal stays exactly as it was. The payload is public with the
    /// types its arms carry, so a caller can name the fact it refused on
    /// (R4; decision 0071 rulings 6 and 8).
    #[error("settle refused, nothing was written: {0}")]
    SettleRefused(SettleRefusal),
    /// `approve` or `reject` refused an approval record, and wrote nothing (decision 0147).
    #[error("approval refused, nothing was written: {0}")]
    ApprovalRefused(ApprovalOpRefusal),
    /// Dispatch refused an invalid approval policy in the opening event.
    #[error("pinned approval policy refused: {0}")]
    PinnedApprovalPolicy(brokkr_core::approval::ApprovalRefusal),
    /// `classify` refused the run, its cause or its citation, and wrote
    /// nothing (decision 0064 rule 5). The annotation has no acceptance
    /// to carry a rejection, so the typed text is the whole record and
    /// the journal stays exactly as it was.
    #[error("classify refused, nothing was written: {0}")]
    ClassifyRefused(String),
    /// `stop`, `conclude` or `classify` refused the cause the operator
    /// named, and wrote nothing (decision 0064 ruling 4). Boxed, because a
    /// refusal that cites a journal carries that journal's error.
    #[error("{verb} refused, nothing was written: {0}", verb = .0.verb())]
    CauseRefused(Box<CauseRefusal>),
    /// Decision 0029: an event the engine decided on a fold met a head a
    /// peer had moved. Nothing was written, and the engine ends here
    /// rather than folding again: two writers believe they drive one run.
    #[error(
        "run '{run_id}': the journal moved beneath the fold this engine decided on (seq \
         {expected_seq}, now {found_seq}), so something else may be driving the run; nothing \
         was written — look with `brokkr runs` before resuming (decision 0029)"
    )]
    JournalMoved {
        run_id: String,
        expected_seq: u64,
        found_seq: u64,
    },
    /// A broken invariant of the engine or the fold, a defect and not a
    /// refusal: its name, and the words the operator has always read.
    #[error("engine: {1}")]
    Invariant(&'static str, String),
    /// A resume before a held wait's end (decision 0106 ruling 2).
    #[error(transparent)]
    HeldWait(Box<super::cooldown::HeldWait>),
    #[error("dispatch: {0}")]
    Dispatch(#[from] brokkr_core::dispatch::DispatchError),
    /// Decision 0065 slice two, U8a2a (D6, M1): an attempt's settlement
    /// could not be sealed where the fence rule asks it; its lease stands.
    #[error(transparent)]
    Unreleased(#[from] super::broker::settlement::Unreleased),
    /// Decision 0065 slice two, U9c2: a run path no seat's input can name.
    #[error(transparent)]
    Unspelled(#[from] super::input::Unspelled),
    #[error("realms: {0}")]
    World(#[from] crate::realms::WorldError),
    /// Decision 0046 ruling 1, at the engine's own door: the bundle was
    /// compiled under one word and the world the run is started with
    /// resolves another for the operated repository. Refused before
    /// `create_run`, so the pinned word and the world cannot disagree
    /// (design DD3).
    #[error(
        "the bundle was compiled under the `{compiled}` boundary but the realms map this run \
         is started with resolves `{world}` for the operated repository; a run stands under \
         one word (decision 0046 ruling 1)"
    )]
    BoundaryMismatch { compiled: Boundary, world: Boundary },
    /// Decision 0065 ruling 3 at the same door: a bundle holds what the
    /// realm it was COMPILED in grants, so it starts only in a world whose
    /// operated realm grants exactly that. A different grant context is a
    /// different authority, refused before any row is written.
    #[error(
        "this bundle was compiled under the capabilities realm '{compiled_realm}' grants \
         ({compiled}), and the world it is started with resolves realm '{world_realm}' \
         granting {world} for the operated repository; a seat holds only what the realm it \
         runs in grants, so recompile in this world (decision 0065 ruling 3)"
    )]
    CapabilityMismatch {
        compiled_realm: String,
        compiled: String,
        world_realm: String,
        world: String,
    },
    /// The same door, for the bytes behind the grants (design D7): the
    /// manifest pins every abstract definition and tool dialect the compile
    /// consulted, by relative source and digest, and a resume must be able
    /// to reproduce them. A run is not journaled against an input that has
    /// already moved.
    #[error(
        "this bundle's capabilities were compiled against '{input}', which {problem} in the \
         operator configuration this run is started with; a run pins the abstract definitions \
         and tool dialects its holdings came from, so recompile in this world (decision 0065 \
         ruling 8)"
    )]
    CapabilityInputMoved { input: String, problem: String },
    /// Rebuild unit 19 (design D7; decision 0066 ruling 5): a charter the
    /// bundle bound moved since its compile — its owner, its target or its
    /// bytes. Checked at start before `create_run` and at resume before the
    /// run is driven, by the same bound read as the dispatch door.
    #[error(
        "a charter of {owner} moved since the compile ({key}); a run is started or resumed only \
         over the charters the bundle's identity names, so restore it, or recompile and start a \
         new run (decision 0066 ruling 5)"
    )]
    CharterMoved { owner: String, key: String },
    /// Decision 0046 ruling 6: `seatbelt` and `container` are named, pinned
    /// and admitted at compile, and built by slices (ii) and (iii). This
    /// engine composes nothing for either, and never simulates a boundary,
    /// so a bundle with hands under one refuses before any row is written.
    #[error(
        "the `{boundary}` boundary is built by slice ({slice}) of decision 0046 ruling 6, \
         not by this engine; the seats {seats:?} declare hands and cannot run under it here \
         — a realm may declare `harness` today"
    )]
    UnbuiltBoundary {
        boundary: Boundary,
        slice: &'static str,
        seats: Vec<String>,
    },
}

/// Why local composition cannot build this boundary (design DD17).
/// A remote turn has its own probe before local composition is considered.
pub(crate) fn unbuilt_slice(boundary: Boundary) -> Option<&'static str> {
    built_boundary(boundary).err()
}

/// The mechanisms implemented by local composition. The entry fence
/// narrows the realm vocabulary before composition (DD2, DD17).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltBoundary {
    Namespace,
    Container,
    Harness,
    Open,
}

pub(crate) fn built_boundary(boundary: Boundary) -> Result<BuiltBoundary, &'static str> {
    match boundary {
        Boundary::Namespace => Ok(BuiltBoundary::Namespace),
        Boundary::Harness => Ok(BuiltBoundary::Harness),
        Boundary::Open => Ok(BuiltBoundary::Open),
        Boundary::Seatbelt => Err("ii"),
        Boundary::MicroVm => Err("remote turn only"),
        Boundary::Container => Ok(BuiltBoundary::Container),
    }
}

/// The unconfigured engine refuses remote execution even without hands.
/// A local boundary still needs to be built only for sites with hands.
pub(super) fn refuse_unbuilt(bundle: &Bundle) -> Result<(), EngineError> {
    refuse_unbuilt_with(bundle, None)
}

pub(super) fn refuse_unbuilt_with(
    bundle: &Bundle,
    executor: Option<&dyn brokkr_hands::turn::TurnExecutor>,
) -> Result<(), EngineError> {
    if bundle.boundary == Boundary::MicroVm {
        if bundle.seats.values().any(|seat| seat.body.contains_gate()) {
            return Err(EngineError::Invariant(
                "microvm",
                crate::bundle::MICROVM_GATE.into(),
            ));
        }
        brokkr_hands::turn::probe(executor)?;
        if bundle.manifest.get("turn_executor") != Some(&brokkr_protocol::turn::pin()) {
            return Err(EngineError::Invariant(
                "microvm",
                "turn executor pin mismatch".into(),
            ));
        }
        return Ok(());
    }
    match unbuilt_slice(bundle.boundary) {
        Some(slice) if !bundle.hands.is_empty() => Err(EngineError::UnbuiltBoundary {
            boundary: bundle.boundary,
            slice,
            seats: bundle.hands.keys().cloned().collect(),
        }),
        _ => Ok(()),
    }
}

/// Rebuild unit 19 (design D7): the start and resume doors' charter check.
/// Every binding the compile selected, library and layer alike, is read
/// again through its owner; a recompile is not what makes it pass. `Ok` is
/// the bindings checked, which a start records in its `run/started` event.
pub(super) fn refuse_moved_charter(bundle: &Bundle) -> Result<Value, EngineError> {
    charters_intact(bundle).map_err(charter_moved)
}

pub(super) fn charter_moved((owner, key): (String, String)) -> EngineError {
    EngineError::CharterMoved { owner, key }
}

/// The words [`EngineError::ConcludedBeneath`] says: the run, the
/// conclusion's status, the refused event and the attempt whose report is
/// lost, or the driver where the event names no attempt.
fn concluded_beneath_text(
    run_id: &str,
    status: Status,
    event_type: EventType,
    attempt: Option<&str>,
) -> String {
    let who = attempt.map_or_else(
        || "this driver".to_string(),
        |attempt| format!("attempt '{attempt}'"),
    );
    format!(
        "run '{run_id}' was concluded ({}) while {who} was still working, so its {} could not \
         be appended and nothing was written; the driver stops here, and the conclusion already \
         closed the attempt as effect/indeterminate — the report this driver was carrying is \
         lost to the journal",
        status.as_str(),
        event_type.as_str()
    )
}

impl EngineError {
    /// The store's terminal refusal as the driver's typed ending (#440):
    /// the run, the conclusion's status, the event refused and the attempt
    /// whose report is lost. Every engine append path that can meet the
    /// refusal ends here, so none reports the store's words as a bare
    /// storage error.
    pub(super) fn concluded_beneath(error: StoreError, attempt_id: Option<&str>) -> EngineError {
        match error {
            StoreError::AfterTerminal {
                run_id,
                status,
                event_type,
            } => EngineError::ConcludedBeneath {
                run_id,
                status,
                event_type,
                attempt_id: attempt_id.map(str::to_string),
            },
            error => EngineError::Store(error),
        }
    }

    /// The contention this error carries, if that is what it is.
    ///
    /// [`EngineError::Store`] is `transparent`, so the store error it
    /// holds is NOT a link in its `source()` chain — a caller walking an
    /// `anyhow` chain would step straight past it. This is the door
    /// through, and it asks the store's own predicate rather than
    /// reading error text.
    pub fn contention(&self) -> Option<&brokkr_store::StoreError> {
        match self {
            EngineError::Store(error) if error.is_contention() => Some(error),
            _ => None,
        }
    }
}
