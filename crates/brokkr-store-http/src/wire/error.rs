//! [`StoreError`] across the wire (decision 0156 ruling 3).
//!
//! The refusals a caller branches on travel as their own typed variants
//! and are rebuilt as the same [`StoreError`] on the client, so
//! `is_contention`, `HeadMoved` and the queue's refusals keep their
//! meaning over HTTP. A refusal with no wire form here (an I/O, SQLite or
//! schema fault, which no remote caller acts on but by failing) travels
//! as its own text in [`WireError::Other`] and is rebuilt as
//! [`HttpStoreError::Remote`]: still an error, never a success.

use std::os::unix::ffi::{OsStrExt, OsStringExt};

use brokkr_core::envelope::{ChainError, EventEnvelope, EventType};
use brokkr_core::fold::Status;
use brokkr_store::ports::LockProofLost;
use brokkr_store::{ManifestRefusal, SeatRecordError, SeatRecordVersion, StoreError};
use serde::{Deserialize, Serialize};

use crate::HttpStoreError;

mod queue;
pub(crate) use queue::{WireClaimRefusal, WireEntryRefusal};

/// A store refusal on the wire, serialized flat across its three sub-groups so
/// every refusal keeps its stable top-level `snake_case` tag without nesting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub(crate) enum WireError {
    Core(WireCoreRefusal),
    Journal(WireJournalRefusal),
    Http(WireHttpRefusal),
}

/// Core store and queue refusals serialized flat as top-level [`WireError`] tags.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum WireCoreRefusal {
    RunNotFound(String),
    Json(String),
    UnattestedFeature,
    Log(WireLogRefusal),
    Entry(WireEntryRefusal),
    Claim(WireClaimRefusal),
    ProbeHoldUnserved,
    LockLost,
    SplitSessionUnsupported,
    RunLockHeld,
    MultipleRunSessions,
    CommitIndeterminate(String),
    Other { message: String },
}

/// Run-stream and journal refusals serialized flat as top-level [`WireError`] tags.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum WireJournalRefusal {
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
    JournalIdentityChanged(Vec<u8>),
    Damaged {
        journal: Vec<u8>,
        damage: brokkr_store::Damage,
    },
}

/// HTTP-layer refusals serialized flat as top-level [`WireError`] tags.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum WireHttpRefusal {
    Port(PortRefusal),
    BodyTooLarge {
        bytes: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body_max: Option<u64>,
    },
    PartialSync {
        committed: u64,
        chunks: u64,
        source: Box<WireError>,
    },
}

struct TagProbe<'a> {
    tag: &'a str,
    matched: &'a mut bool,
}

impl<'de> serde::de::MapAccess<'de> for TagProbe<'_> {
    type Error = serde::de::value::Error;

    fn next_key_seed<K: serde::de::DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        seed.deserialize(serde::de::value::StrDeserializer::new(self.tag))
            .map(Some)
    }

    fn next_value_seed<V: serde::de::DeserializeSeed<'de>>(
        &mut self,
        _seed: V,
    ) -> Result<V::Value, Self::Error> {
        *self.matched = true;
        Err(serde::de::Error::custom("tag probe matched"))
    }
}

/// Ask `T`'s derived `Deserialize` whether `tag` is one of its externally-tagged
/// variants without restating the variant list a second time (decision 0071 ruling 5).
fn accepts_tag<T: serde::de::DeserializeOwned>(tag: &str) -> bool {
    let mut matched = false;
    let probe = TagProbe {
        tag,
        matched: &mut matched,
    };
    let _ = T::deserialize(serde::de::value::MapAccessDeserializer::new(probe));
    matched
}

struct SingleTagMapAccess<A> {
    tag: String,
    map: A,
}

impl<'de, A: serde::de::MapAccess<'de>> serde::de::MapAccess<'de> for SingleTagMapAccess<A> {
    type Error = A::Error;

    fn next_key_seed<K: serde::de::DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        let tag = std::mem::take(&mut self.tag);
        seed.deserialize(serde::de::value::StringDeserializer::new(tag))
            .map(Some)
    }

    fn next_value_seed<V: serde::de::DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        self.map.next_value_seed(seed)
    }
}

struct WireErrorVisitor;

impl<'de> serde::de::Visitor<'de> for WireErrorVisitor {
    type Value = WireError;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a wire store refusal")
    }

    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
        let de = serde::de::value::StrDeserializer::new(value);
        WireCoreRefusal::deserialize(de).map(WireError::Core)
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let Some(tag) = map.next_key::<String>()? else {
            return Err(serde::de::Error::invalid_length(0, &self));
        };
        let is_journal = accepts_tag::<WireJournalRefusal>(&tag);
        let is_http = accepts_tag::<WireHttpRefusal>(&tag);
        let de = serde::de::value::MapAccessDeserializer::new(SingleTagMapAccess { tag, map });
        if is_journal {
            WireJournalRefusal::deserialize(de).map(WireError::Journal)
        } else if is_http {
            WireHttpRefusal::deserialize(de).map(WireError::Http)
        } else {
            WireCoreRefusal::deserialize(de).map(WireError::Core)
        }
    }
}

impl<'de> Deserialize<'de> for WireError {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(WireErrorVisitor)
    }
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
    Unparsed {
        run_id: String,
        seq: i64,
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
    Unattested,
}

impl From<StoreError> for WireError {
    fn from(err: StoreError) -> Self {
        match err {
            StoreError::RunNotFound(run_id) => Self::Core(WireCoreRefusal::RunNotFound(run_id)),
            StoreError::Json(error) => Self::Core(WireCoreRefusal::Json(error.to_string())),
            StoreError::Import(error)
                if matches!(
                    *error,
                    brokkr_store::ImportError::Unattested { field: "feature" }
                ) =>
            {
                Self::Core(WireCoreRefusal::UnattestedFeature)
            }
            StoreError::Queue(refusal) => queue::wire_of(refusal),
            StoreError::LockLost => Self::lock_lost(),
            StoreError::SplitSessionUnsupported => {
                Self::Core(WireCoreRefusal::SplitSessionUnsupported)
            }
            StoreError::RunLockHeld => Self::Core(WireCoreRefusal::RunLockHeld),
            StoreError::MultipleRunSessions => Self::Core(WireCoreRefusal::MultipleRunSessions),
            StoreError::CommitIndeterminate(msg) => {
                Self::Core(WireCoreRefusal::CommitIndeterminate(msg))
            }
            other => journal_of(other),
        }
    }
}

fn journal_of(err: StoreError) -> WireError {
    let refusal = match err {
        StoreError::RunExists(run_id) => WireJournalRefusal::RunExists(run_id),
        StoreError::HeadMoved {
            expected_seq,
            found_seq,
        } => WireJournalRefusal::HeadMoved {
            expected_seq,
            found_seq,
        },
        StoreError::AfterTerminal {
            run_id,
            status,
            event_type,
        } => WireJournalRefusal::AfterTerminal {
            run_id,
            status: status.into(),
            event_type,
        },
        StoreError::Contended { waited_ms, .. } => WireJournalRefusal::Contended { waited_ms },
        StoreError::Clock { now } => WireJournalRefusal::Clock { now },
        StoreError::ProjectionLag { run_id, source, .. } => WireJournalRefusal::ProjectionLag {
            run_id,
            source: Box::new(WireError::from(*source)),
        },
        StoreError::FencedAppendRolledBack { run_id, source } => {
            WireJournalRefusal::FencedAppendRolledBack {
                run_id,
                source: Box::new(WireError::from(*source)),
            }
        }
        StoreError::FencedAppendLanded { envelope, source } => {
            WireJournalRefusal::FencedAppendLanded {
                envelope: WireEnvelope(envelope),
                source: Box::new(WireError::from(*source)),
            }
        }
        StoreError::UnsupportedTopology(reason) => {
            WireJournalRefusal::UnsupportedTopology(reason.into())
        }
        StoreError::Damaged { journal, damage } => WireJournalRefusal::Damaged {
            journal: journal.into_os_string().into_vec(),
            damage,
        },
        StoreError::JournalIdentityChanged(path) => {
            WireJournalRefusal::JournalIdentityChanged(path.as_os_str().as_bytes().to_vec())
        }
        other => return log_of(other),
    };
    WireError::Journal(refusal)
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
        StoreError::Unparsed { run_id, seq } => WireLogRefusal::Unparsed { run_id, seq },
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
        other => return other_of(other),
    };
    WireError::Core(WireCoreRefusal::Log(refusal))
}

fn other_of(err: StoreError) -> WireError {
    let message = err.to_string();
    let StoreError::Io(io) = err else {
        return WireError::Core(WireCoreRefusal::Other { message });
    };
    let Some(inner) = io.into_inner() else {
        return WireError::Core(WireCoreRefusal::Other { message });
    };
    if inner.is::<LockProofLost>() {
        return WireError::lock_lost();
    }
    let inner = match inner.downcast::<PortRefusal>() {
        Ok(port) => return WireError::Http(WireHttpRefusal::Port(*port)),
        Err(inner) => inner,
    };
    match inner.downcast::<HttpStoreError>() {
        Ok(http) => http_of(*http, message),
        Err(_) => WireError::Core(WireCoreRefusal::Other { message }),
    }
}

fn http_of(err: HttpStoreError, message: String) -> WireError {
    match err {
        HttpStoreError::BodyTooLarge {
            bytes, body_max, ..
        } => WireError::Http(WireHttpRefusal::BodyTooLarge {
            bytes: bytes as u64,
            body_max: body_max.map(|limit| limit as u64),
        }),
        HttpStoreError::PartialSync {
            committed,
            chunks,
            source,
        } => WireError::Http(WireHttpRefusal::PartialSync {
            committed,
            chunks: chunks as u64,
            source: Box::new(WireError::from(*source)),
        }),
        HttpStoreError::LockLost(_) => WireError::lock_lost(),
        HttpStoreError::ProbeHoldUnserved => WireError::Core(WireCoreRefusal::ProbeHoldUnserved),
        _ => WireError::Core(WireCoreRefusal::Other { message }),
    }
}

impl WireError {
    /// The typed lock-lost wire refusal.
    pub(crate) fn lock_lost() -> Self {
        Self::Core(WireCoreRefusal::LockLost)
    }

    /// The store error this refusal was, as `op`'s client reads it.
    pub(crate) fn into_store(self, op: &'static str) -> StoreError {
        match self {
            Self::Core(refusal) => refusal.into_store(op),
            Self::Journal(refusal) => refusal.into_store(op),
            Self::Http(refusal) => refusal.into_store(op),
        }
    }
}

impl WireCoreRefusal {
    fn into_store(self, op: &'static str) -> StoreError {
        match self {
            Self::RunNotFound(run_id) => StoreError::RunNotFound(run_id),
            Self::Json(message) => StoreError::Json(serde::de::Error::custom(message)),
            Self::UnattestedFeature => {
                StoreError::Import(Box::new(brokkr_store::ImportError::Unattested {
                    field: "feature",
                }))
            }
            Self::Log(refusal) => refusal.into(),
            Self::Entry(refusal) => StoreError::Queue(refusal.into()),
            Self::Claim(refusal) => StoreError::Queue(refusal.into()),
            Self::LockLost => HttpStoreError::LockLost(op).into(),
            Self::SplitSessionUnsupported => StoreError::SplitSessionUnsupported,
            Self::RunLockHeld => StoreError::RunLockHeld,
            Self::MultipleRunSessions => StoreError::MultipleRunSessions,
            Self::CommitIndeterminate(msg) => StoreError::CommitIndeterminate(msg),
            Self::ProbeHoldUnserved => HttpStoreError::ProbeHoldUnserved.into(),
            Self::Other { message } => HttpStoreError::Remote { op, message }.into(),
        }
    }
}

impl WireJournalRefusal {
    fn into_store(self, op: &'static str) -> StoreError {
        match self {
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
                committed_head: None,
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
            Self::Damaged { journal, damage } => StoreError::Damaged {
                journal: std::ffi::OsString::from_vec(journal).into(),
                damage,
            },
            Self::JournalIdentityChanged(path) => {
                StoreError::JournalIdentityChanged(std::ffi::OsString::from_vec(path).into())
            }
        }
    }
}

impl WireHttpRefusal {
    fn into_store(self, op: &'static str) -> StoreError {
        match self {
            Self::Port(refusal) => refusal.into_store(),
            Self::BodyTooLarge { bytes, body_max } => HttpStoreError::BodyTooLarge {
                op,
                bytes: usize::try_from(bytes).unwrap_or(usize::MAX),
                body_max: body_max.map(|limit| usize::try_from(limit).unwrap_or(usize::MAX)),
            }
            .into(),
            Self::PartialSync {
                committed,
                chunks,
                source,
            } => HttpStoreError::PartialSync {
                committed,
                chunks: usize::try_from(chunks).unwrap_or(usize::MAX),
                source: Box::new(source.into_store(op)),
            }
            .into(),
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
            WireLogRefusal::Unparsed { run_id, seq } => StoreError::Unparsed { run_id, seq },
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
            ManifestRefusal::Unattested => Self::Unattested,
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
            WireManifestRefusal::Unattested => Self::Unattested,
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
