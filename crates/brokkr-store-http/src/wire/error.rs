//! [`StoreError`] across the wire (decision 0156 ruling 3).
//!
//! The refusals a caller branches on travel as their own typed variants
//! and are rebuilt as the same [`StoreError`] on the client, so
//! `is_contention`, `HeadMoved` and the queue's refusals keep their
//! meaning over HTTP. A refusal with no wire form here (an I/O, SQLite or
//! schema fault, which no remote caller acts on but by failing) travels
//! as its own text in [`WireError::Other`] and is rebuilt as
//! [`HttpStoreError::Remote`]: still an error, never a success.

use brokkr_core::envelope::{ChainError, EventEnvelope, EventType};
use brokkr_core::fold::Status;
use brokkr_store::ports::LockProofLost;
use brokkr_store::{ManifestRefusal, SeatRecordError, SeatRecordVersion, StoreError};
use serde::{Deserialize, Serialize};

use crate::HttpStoreError;

mod queue;
pub(crate) use queue::{WireClaimRefusal, WireEntryRefusal};

/// A store refusal on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum WireError {
    RunNotFound(String),
    RunExists(String),
    HeadMoved {
        expected_seq: u64,
        found_seq: u64,
    },
    AfterTerminal {
        run_id: String,
        status: WireStatus,
        event_type: EventType,
    },
    Contended {
        waited_ms: u128,
    },
    Clock {
        now: String,
    },
    ProjectionLag {
        run_id: String,
        source: Box<WireError>,
    },
    FencedAppendRolledBack {
        run_id: String,
        source: Box<WireError>,
    },
    FencedAppendLanded {
        envelope: WireEnvelope,
        source: Box<WireError>,
    },
    UnsupportedTopology(WireTopologyRefusal),
    Log(WireLogRefusal),
    Entry(WireEntryRefusal),
    Claim(WireClaimRefusal),
    ProbeHoldUnserved,
    LockLost,
    Port(PortRefusal),
    Other {
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum WireTopologyRefusal {
    MixedStoreHandles,
    NestedRouteFence,
    EventLogMismatch,
}

impl From<brokkr_store::TopologyRefusal> for WireTopologyRefusal {
    fn from(refusal: brokkr_store::TopologyRefusal) -> Self {
        match refusal {
            brokkr_store::TopologyRefusal::MixedStoreHandles => Self::MixedStoreHandles,
            brokkr_store::TopologyRefusal::NestedRouteFence => Self::NestedRouteFence,
            brokkr_store::TopologyRefusal::EventLogMismatch => Self::EventLogMismatch,
        }
    }
}

impl From<WireTopologyRefusal> for brokkr_store::TopologyRefusal {
    fn from(refusal: WireTopologyRefusal) -> Self {
        match refusal {
            WireTopologyRefusal::MixedStoreHandles => Self::MixedStoreHandles,
            WireTopologyRefusal::NestedRouteFence => Self::NestedRouteFence,
            WireTopologyRefusal::EventLogMismatch => Self::EventLogMismatch,
        }
    }
}

/// Refusals a server can return while composing the storage ports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PortRefusal {
    #[error("the queue changed since it was offered")]
    OfferMoved,
    #[error("the requested log belongs to another serving instance")]
    DifferentLog,
}

impl PortRefusal {
    pub(crate) fn matches(self, err: &StoreError) -> bool {
        Self::of(err) == Some(self)
    }

    fn of(err: &StoreError) -> Option<Self> {
        match err {
            StoreError::Io(io) => io.get_ref()?.downcast_ref::<Self>().copied(),
            _ => None,
        }
    }

    pub(crate) fn into_store(self) -> StoreError {
        std::io::Error::other(self).into()
    }
}

/// [`Status`] on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WireStatus {
    Running,
    AwaitingOperator,
    Completed,
    Stopped,
}

/// An event log's refusals on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum WireLogRefusal {
    Chain(WireChain),
    SeatRecord(WireSeatRecord),
    InvalidManifest {
        run_id: String,
        reason: WireManifestRefusal,
    },
    UnknownHead {
        seq: u64,
    },
    RowBeforeChain {
        run_id: String,
        seq: i64,
    },
    AppendConflict {
        seq: u64,
    },
    DivergentEventLog {
        run_id: String,
    },
    RunIdTooLong {
        length: u64,
    },
    RunIdUnnameable(String),
    UnsafeRunId(String),
    SchemaMismatch {
        found: u32,
    },
    AlreadyAcknowledged {
        run_id: String,
        seq: u64,
    },
}

/// The seat record refusal includes the exact tag a caller may retry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireSeatRecord {
    seq: u64,
    path: String,
    contract: WireSeatContract,
    settled_member: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(transparent)]
struct WireSeatContract(&'static str);

impl<'de> Deserialize<'de> for WireSeatContract {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let contract = String::deserialize(input)?;
        SeatRecordVersion::from_contract(&contract)
            .map(SeatRecordVersion::contract)
            .map(Self)
            .ok_or_else(|| serde::de::Error::custom("unknown seat record contract"))
    }
}

/// [`ChainError`] on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum WireChain {
    SeqGap { seq: u64, expected: u64 },
    BrokenChain { seq: u64, prev_seq: u64 },
    BadHash { seq: u64 },
    BadSchemaVersion { seq: u64, found: u32 },
    ForeignRun { seq: u64 },
    SeqOverflow { after: u64 },
}

/// [`ManifestRefusal`] on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WireManifestRefusal {
    NotAnObject,
    EngineNotString,
    FeatureNotString,
    BundleNameNotString,
}

impl From<StoreError> for WireError {
    fn from(err: StoreError) -> Self {
        match err {
            StoreError::RunNotFound(run_id) => Self::RunNotFound(run_id),
            StoreError::RunExists(run_id) => Self::RunExists(run_id),
            StoreError::HeadMoved {
                expected_seq,
                found_seq,
            } => Self::HeadMoved {
                expected_seq,
                found_seq,
            },
            StoreError::AfterTerminal {
                run_id,
                status,
                event_type,
            } => Self::AfterTerminal {
                run_id,
                status: status.into(),
                event_type,
            },
            StoreError::Contended { waited_ms, .. } => Self::Contended { waited_ms },
            StoreError::Clock { now } => Self::Clock { now },
            StoreError::ProjectionLag { run_id, source } => Self::ProjectionLag {
                run_id,
                source: Box::new(Self::from(*source)),
            },
            StoreError::FencedAppendRolledBack { run_id, source } => Self::FencedAppendRolledBack {
                run_id,
                source: Box::new(Self::from(*source)),
            },
            StoreError::FencedAppendLanded { envelope, source } => Self::FencedAppendLanded {
                envelope: WireEnvelope(envelope),
                source: Box::new(Self::from(*source)),
            },
            StoreError::UnsupportedTopology(refusal) => Self::UnsupportedTopology(refusal.into()),
            StoreError::Queue(refusal) => queue::wire_of(refusal),
            other => log_of(other),
        }
    }
}

/// The event log's refusals, and every other error as its text.
fn log_of(err: StoreError) -> WireError {
    let refusal = match err {
        StoreError::SeatRecord(record) => WireLogRefusal::SeatRecord(WireSeatRecord {
            seq: record.seq,
            path: record.path,
            contract: WireSeatContract(record.contract),
            settled_member: record.settled_member.map(|member| *member),
        }),
        StoreError::Chain(chain) => WireLogRefusal::Chain(chain.into()),
        StoreError::InvalidManifest { run_id, reason } => WireLogRefusal::InvalidManifest {
            run_id,
            reason: reason.into(),
        },
        StoreError::UnknownHead { seq } => WireLogRefusal::UnknownHead { seq },
        StoreError::RowBeforeChain { run_id, seq } => {
            WireLogRefusal::RowBeforeChain { run_id, seq }
        }
        StoreError::AppendConflict { seq } => WireLogRefusal::AppendConflict { seq },
        StoreError::DivergentEventLog { run_id } => WireLogRefusal::DivergentEventLog { run_id },
        StoreError::RunIdTooLong { length } => WireLogRefusal::RunIdTooLong {
            length: length as u64,
        },
        StoreError::RunIdUnnameable(run_id) => WireLogRefusal::RunIdUnnameable(run_id),
        StoreError::UnsafeRunId(run_id) => WireLogRefusal::UnsafeRunId(run_id),
        StoreError::SchemaMismatch { found } => WireLogRefusal::SchemaMismatch { found },
        StoreError::AlreadyAcknowledged { run_id, seq } => {
            WireLogRefusal::AlreadyAcknowledged { run_id, seq }
        }
        other => {
            return PortRefusal::of(&other)
                .map(WireError::Port)
                .or_else(|| http_wire(&other))
                .unwrap_or_else(|| WireError::Other {
                    message: other.to_string(),
                });
        }
    };
    WireError::Log(refusal)
}

fn http_wire(err: &StoreError) -> Option<WireError> {
    let StoreError::Io(io) = err else {
        return None;
    };
    let source = io.get_ref()?;
    if source.is::<LockProofLost>() {
        return Some(WireError::LockLost);
    }
    match source.downcast_ref::<HttpStoreError>() {
        Some(HttpStoreError::ProbeHoldUnserved) => Some(WireError::ProbeHoldUnserved),
        Some(HttpStoreError::LockLost(_)) => Some(WireError::LockLost),
        _ => None,
    }
}

impl WireError {
    /// The store error this refusal was, as `op`'s client reads it.
    pub(crate) fn into_store(self, op: &'static str) -> StoreError {
        match self {
            Self::RunNotFound(run_id) => StoreError::RunNotFound(run_id),
            Self::RunExists(run_id) => StoreError::RunExists(run_id),
            Self::HeadMoved {
                expected_seq,
                found_seq,
            } => StoreError::HeadMoved {
                expected_seq,
                found_seq,
            },
            Self::AfterTerminal {
                run_id,
                status,
                event_type,
            } => StoreError::AfterTerminal {
                run_id,
                status: status.into(),
                event_type,
            },
            Self::Contended { waited_ms } => StoreError::Contended {
                operation: op,
                waited_ms,
            },
            Self::Clock { now } => StoreError::Clock { now },
            Self::ProjectionLag { run_id, source } => StoreError::ProjectionLag {
                run_id,
                source: Box::new(source.into_store(op)),
            },
            Self::FencedAppendRolledBack { run_id, source } => StoreError::FencedAppendRolledBack {
                run_id,
                source: Box::new(source.into_store(op)),
            },
            Self::FencedAppendLanded { envelope, source } => StoreError::FencedAppendLanded {
                envelope: envelope.0,
                source: Box::new(source.into_store(op)),
            },
            Self::UnsupportedTopology(refusal) => StoreError::UnsupportedTopology(refusal.into()),
            Self::Log(refusal) => refusal.into(),
            Self::Entry(refusal) => StoreError::Queue(refusal.into()),
            Self::Claim(refusal) => StoreError::Queue(refusal.into()),
            Self::LockLost => HttpStoreError::LockLost(op).into(),
            Self::ProbeHoldUnserved => HttpStoreError::ProbeHoldUnserved.into(),
            Self::Port(refusal) => refusal.into_store(),
            Self::Other { message } => HttpStoreError::Remote { op, message }.into(),
        }
    }
}

impl From<WireLogRefusal> for StoreError {
    fn from(refusal: WireLogRefusal) -> Self {
        match refusal {
            WireLogRefusal::Chain(chain) => StoreError::Chain(chain.into()),
            WireLogRefusal::SeatRecord(record) => StoreError::SeatRecord(SeatRecordError {
                seq: record.seq,
                path: record.path,
                contract: record.contract.0,
                settled_member: record.settled_member.map(Box::new),
            }),
            WireLogRefusal::InvalidManifest { run_id, reason } => StoreError::InvalidManifest {
                run_id,
                reason: reason.into(),
            },
            WireLogRefusal::UnknownHead { seq } => StoreError::UnknownHead { seq },
            WireLogRefusal::RowBeforeChain { run_id, seq } => {
                StoreError::RowBeforeChain { run_id, seq }
            }
            WireLogRefusal::AppendConflict { seq } => StoreError::AppendConflict { seq },
            WireLogRefusal::DivergentEventLog { run_id } => {
                StoreError::DivergentEventLog { run_id }
            }
            WireLogRefusal::RunIdTooLong { length } => StoreError::RunIdTooLong {
                length: usize::try_from(length).unwrap_or(usize::MAX),
            },
            WireLogRefusal::RunIdUnnameable(run_id) => StoreError::RunIdUnnameable(run_id),
            WireLogRefusal::UnsafeRunId(run_id) => StoreError::UnsafeRunId(run_id),
            WireLogRefusal::SchemaMismatch { found } => StoreError::SchemaMismatch { found },
            WireLogRefusal::AlreadyAcknowledged { run_id, seq } => {
                StoreError::AlreadyAcknowledged { run_id, seq }
            }
        }
    }
}

impl From<Status> for WireStatus {
    fn from(status: Status) -> Self {
        match status {
            Status::Running => Self::Running,
            Status::AwaitingOperator => Self::AwaitingOperator,
            Status::Completed => Self::Completed,
            Status::Stopped => Self::Stopped,
        }
    }
}

impl From<WireStatus> for Status {
    fn from(status: WireStatus) -> Self {
        match status {
            WireStatus::Running => Self::Running,
            WireStatus::AwaitingOperator => Self::AwaitingOperator,
            WireStatus::Completed => Self::Completed,
            WireStatus::Stopped => Self::Stopped,
        }
    }
}

impl From<ChainError> for WireChain {
    fn from(chain: ChainError) -> Self {
        match chain {
            ChainError::SeqGap { seq, expected } => Self::SeqGap { seq, expected },
            ChainError::BrokenChain { seq, prev_seq } => Self::BrokenChain { seq, prev_seq },
            ChainError::BadHash { seq } => Self::BadHash { seq },
            ChainError::BadSchemaVersion { seq, found } => Self::BadSchemaVersion { seq, found },
            ChainError::ForeignRun { seq } => Self::ForeignRun { seq },
            ChainError::SeqOverflow { after } => Self::SeqOverflow { after },
        }
    }
}

impl From<WireChain> for ChainError {
    fn from(chain: WireChain) -> Self {
        match chain {
            WireChain::SeqGap { seq, expected } => Self::SeqGap { seq, expected },
            WireChain::BrokenChain { seq, prev_seq } => Self::BrokenChain { seq, prev_seq },
            WireChain::BadHash { seq } => Self::BadHash { seq },
            WireChain::BadSchemaVersion { seq, found } => Self::BadSchemaVersion { seq, found },
            WireChain::ForeignRun { seq } => Self::ForeignRun { seq },
            WireChain::SeqOverflow { after } => Self::SeqOverflow { after },
        }
    }
}

impl From<ManifestRefusal> for WireManifestRefusal {
    fn from(reason: ManifestRefusal) -> Self {
        match reason {
            ManifestRefusal::NotAnObject => Self::NotAnObject,
            ManifestRefusal::EngineNotString => Self::EngineNotString,
            ManifestRefusal::FeatureNotString => Self::FeatureNotString,
            ManifestRefusal::BundleNameNotString => Self::BundleNameNotString,
        }
    }
}

impl From<WireManifestRefusal> for ManifestRefusal {
    fn from(reason: WireManifestRefusal) -> Self {
        match reason {
            WireManifestRefusal::NotAnObject => Self::NotAnObject,
            WireManifestRefusal::EngineNotString => Self::EngineNotString,
            WireManifestRefusal::FeatureNotString => Self::FeatureNotString,
            WireManifestRefusal::BundleNameNotString => Self::BundleNameNotString,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct WireEnvelope(pub(crate) Box<EventEnvelope>);

type WireEnvelopeKey<'a> = (
    &'a str,
    u64,
    &'a str,
    u32,
    EventType,
    &'a serde_json::Value,
    Option<&'a str>,
    &'a str,
    Option<&'a str>,
    &'a str,
    &'a str,
    &'a str,
);

fn wire_envelope_key(env: &EventEnvelope) -> WireEnvelopeKey<'_> {
    (
        &env.run_id,
        env.seq,
        &env.event_id,
        env.event_schema_version,
        env.event_type,
        &env.payload,
        env.causation_id.as_deref(),
        &env.correlation_id,
        env.attempt_id.as_deref(),
        &env.recorded_at,
        &env.previous_hash,
        &env.event_hash,
    )
}

impl PartialEq for WireEnvelope {
    fn eq(&self, other: &Self) -> bool {
        wire_envelope_key(&self.0) == wire_envelope_key(&other.0)
    }
}

impl Eq for WireEnvelope {}
