//! The `/v1` request and reply bodies, one closed form per shape of
//! arguments (decision 0156 ruling 2). Client and server both read them,
//! so each body is written once.

use std::num::NonZeroU32;

use brokkr_core::envelope::EventEnvelope;
use brokkr_store::ports::{ClaimRequest, RunMetadata};
use brokkr_store::{EntryId, Generation};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;

use crate::wire::{
    instant, Text, WireCandidate, WireClaimOutcome, WireEntryPin, WireHeld, WireJudgement,
    WireSeen, WireStartRefusal, WireWait,
};

/// A held connection issues its lock proof in this response header.
pub(crate) const LOCK_HEADER: &str = "x-brokkr-lock";

/// What a held lock guards, carried with its proof in the request body
/// (decision 0156 ruling 4.4).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum LockSubject {
    Run(String),
    Dispatch,
    CooldownAppend,
}

/// One held lock proof carried in a request body.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LockProof {
    pub(crate) subject: LockSubject,
    pub(crate) proof: Text<uuid::Uuid>,
}

/// The closed JSON envelope of every `/v1` request body.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RequestBody<Q> {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) locks: Vec<LockProof>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) expected_log_id: Option<Text<uuid::Uuid>>,
    pub(crate) body: Q,
}

/// The largest request body the server reads, in bytes, advertised on
/// authenticated answers so clients can chunk or refuse
/// oversized payloads against the server's exact bound (decision 0156 ruling 5).
pub(crate) const BODY_MAX_HEADER: &str = "x-brokkr-body-max";

/// No arguments.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Empty {}

/// The local lease shared by claims made in one dispatcher generation.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ClaimLeaseLookup {
    pub(crate) lease: String,
}

/// The original empty request lists every run. Only the bounded
/// form asks for a count alongside its ids.
#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum RunIdsReq {
    After { after: String, limit: NonZeroU32 },
    All {},
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum RunIdsReply {
    Batch((Vec<String>, u64)),
    All(Vec<String>),
}

/// One run.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RunReq {
    pub(crate) run_id: String,
}

/// A run and its manifest.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManifestReq {
    pub(crate) run_id: String,
    pub(crate) manifest: Value,
}

/// A run, its manifest and its whole stream.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StreamReq<M = Value> {
    pub(crate) run_id: String,
    pub(crate) manifest: M,
    pub(crate) envelopes: Vec<EventEnvelope>,
}

/// A single export with its destination receipt. Older servers refuse
/// the separate operation before they can import without the receipt.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AdoptionReq {
    pub(crate) stream: StreamReq<brokkr_store::ports::AdoptionManifest>,
    pub(crate) arrival: brokkr_store::Arrival,
}

/// A queue claim's lease.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LeaseReq {
    pub(crate) entry: i64,
    pub(crate) worker: String,
    pub(crate) generation: i64,
}

impl LeaseReq {
    pub(crate) fn entry(&self) -> EntryId {
        EntryId(self.entry)
    }

    pub(crate) fn generation(&self) -> Generation {
        Generation(self.generation)
    }
}

/// A run created under a standing claim lease.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FencedCreateReq {
    pub(crate) stream: StreamReq,
    pub(crate) lease: LeaseReq,
}

/// A run created with where it is driven from (decision 0183 ruling 4):
/// `create` is the body the same creation takes with no origin stated, and
/// `origin_host` the caller's own fingerprint, never the server's.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FromReq<Q> {
    pub(crate) create: Q,
    pub(crate) origin_host: String,
}

/// The route fence a fenced append is written under: its routes must
/// stand clear at `now` while the server appends (decision 0156 ruling 4).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FenceReq {
    pub(crate) routes: Vec<(String, String)>,
    #[serde(with = "instant")]
    pub(crate) now: OffsetDateTime,
}

/// Envelopes appended over an expected head, fenced or not.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AppendReq {
    pub(crate) run_id: String,
    pub(crate) head_seq: u64,
    pub(crate) head_hash: String,
    pub(crate) envelopes: Vec<EventEnvelope>,
    pub(crate) fence: Option<FenceReq>,
}

/// A stream read from a sequence number.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReadReq {
    pub(crate) run_id: String,
    pub(crate) from_seq: u64,
}

/// A peer's stream read for cool-down sync.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PendingReadReq {
    pub(crate) run_id: String,
    pub(crate) abandoned_target: Option<u64>,
}

/// Envelopes projected, with the manifest when known.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ApplyReq {
    pub(crate) run_id: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) manifest: Option<Value>,
    pub(crate) envelopes: Vec<EventEnvelope>,
}

/// Decode present fields as their own type, leaving absence to the field default.
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

/// One verified run of the log a projection is rebuilt from.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShippedRun {
    pub(crate) run_id: String,
    pub(crate) manifest: Value,
    pub(crate) metadata: Option<RunMetadata>,
    pub(crate) events: Vec<EventEnvelope>,
}

/// The source of a rebuild: a serving instance, or another log's verified runs.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum RebuildReq {
    Served { id: Text<uuid::Uuid> },
    Shipped { runs: Vec<ShippedRun> },
}

/// A claim's worker, lease generation and instant.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AskReq {
    pub(crate) worker: String,
    pub(crate) generation: i64,
    pub(crate) now: String,
}

impl AskReq {
    pub(crate) fn of(ask: &ClaimRequest<'_>) -> AskReq {
        AskReq {
            worker: ask.worker.to_string(),
            generation: ask.generation.0,
            now: ask.now.to_string(),
        }
    }

    pub(crate) fn ask(&self) -> ClaimRequest<'_> {
        ClaimRequest {
            worker: &self.worker,
            generation: Generation(self.generation),
            now: &self.now,
        }
    }
}

/// A judged claim: the candidates the client judged, in the order the
/// server offered them, each with its judgement.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ClaimReq {
    pub(crate) ask: AskReq,
    pub(crate) judged: Vec<(WireCandidate, WireJudgement)>,
}

/// A judged claim's outcome, and whether the queue the server offered
/// was the one the client judged.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ClaimReply {
    pub(crate) outcome: WireClaimOutcome,
    pub(crate) settled: bool,
}

/// A dispatcher's process id.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PidReq {
    pub(crate) pid: u32,
}

/// A step on a claimed entry under its lease, with its reason.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StepReq {
    pub(crate) lease: LeaseReq,
    pub(crate) reason: String,
}

/// A claimed entry linked to its run.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LinkReq {
    pub(crate) step: StepReq,
    pub(crate) run_id: String,
}

/// A failed start counted against its entry.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FailReq {
    pub(crate) step: StepReq,
    pub(crate) refused: Option<WireStartRefusal>,
    pub(crate) bound: NonZeroU32,
}

/// A claim adopted from the lease it stood under, with an optional entry pin
/// forwarded by an outer server.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AdoptReq {
    pub(crate) step: StepReq,
    pub(crate) expected_lease: String,
    pub(crate) pin: Option<WireEntryPin>,
}

/// A claimed entry marked spawned under its lease, with an optional entry pin
/// forwarded by an outer server.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SpawnReq {
    pub(crate) step: StepReq,
    pub(crate) pin: Option<WireEntryPin>,
}

/// Which pending cool-down runs a sync request covers: every pending run or an
/// explicit checked run set forwarded upstream (decision 0156 ruling 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum SyncPendingScope {
    All,
    Runs(Vec<String>),
    /// Preflight lock-proof verification for a chunked `Runs` sync without
    /// reconciling any marker.
    #[serde(rename = "lock")]
    CheckLocks(Vec<String>),
}

/// Pending cool-down sync request carrying its explicit scope so an older empty
/// body (`{}`) is refused rather than read as all runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SyncPendingReq {
    pub(crate) scope: SyncPendingScope,
}

/// A new queue entry.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EnqueueReq {
    pub(crate) payload: String,
    pub(crate) priority: i64,
    pub(crate) waits: Vec<WireWait>,
    pub(crate) now: String,
}

/// One queue entry.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EntryReq {
    pub(crate) entry: i64,
}

/// A write beside a waiting entry, over the revision its writer read.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BesideReq {
    pub(crate) entry: i64,
    pub(crate) text: String,
    pub(crate) seen: WireSeen,
    pub(crate) operator: String,
    pub(crate) reason: String,
}

/// An instant cool-downs are read at.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NowReq {
    pub(crate) now: String,
}

/// A run's committed envelopes.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EnvelopesReq {
    pub(crate) run_id: String,
    pub(crate) envelopes: Vec<EventEnvelope>,
}

/// One terminal event's site.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SiteReq {
    pub(crate) run_id: String,
    pub(crate) event_seq: u64,
    pub(crate) site: String,
}

/// A cool-down probe round, which ends no probe hold over HTTP.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RoundReq {
    pub(crate) site: SiteReq,
    pub(crate) provider: String,
    pub(crate) route: String,
    #[serde(with = "instant")]
    pub(crate) until_at: OffsetDateTime,
    pub(crate) reason: String,
    pub(crate) retry_after_seconds: Option<u64>,
    pub(crate) rounds: u64,
    pub(crate) seconds: u64,
    pub(crate) held: Option<WireHeld>,
}

/// A probe end that names no hold.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EndProbeReq {
    pub(crate) answered: bool,
    #[serde(with = "instant")]
    pub(crate) now: OffsetDateTime,
}

/// A run's settled attempts.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SettleReq {
    pub(crate) run_id: String,
    pub(crate) settled: Vec<String>,
    #[serde(with = "instant")]
    pub(crate) now: OffsetDateTime,
}

/// A run's pending-cool-down marker at a sequence number.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MarkReq {
    pub(crate) run_id: String,
    pub(crate) seq: u64,
}

/// A writer's own pending-cool-down marker at a sequence number.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WriterMarkReq {
    pub(crate) mark: MarkReq,
    pub(crate) writer_id: String,
}

/// A writer's own pending-cool-down marker.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WriterReq {
    pub(crate) run_id: String,
    pub(crate) writer_id: String,
}

/// A waiting effect of a run.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EffectReq {
    pub(crate) run_id: String,
    pub(crate) effect_id: String,
}

/// An accepted lift command of a run.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CommandReq {
    pub(crate) run_id: String,
    pub(crate) command_id: String,
}

/// One lift grant to write.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewGrantReq {
    pub(crate) command_id: String,
    pub(crate) run_id: String,
    pub(crate) effect_id: String,
    pub(crate) site: String,
    pub(crate) rounds: u64,
    pub(crate) probe: String,
    pub(crate) provider: String,
    pub(crate) route: String,
    #[serde(with = "instant")]
    pub(crate) until_at: OffsetDateTime,
    pub(crate) operator: String,
    pub(crate) reason: String,
}

/// Lift grants written at one instant.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GrantReq {
    pub(crate) grants: Vec<NewGrantReq>,
    #[serde(with = "instant")]
    pub(crate) now: OffsetDateTime,
}

/// What a lock request came to, the first line of its held answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LockReply {
    /// Held until the connection closes.
    Acquired,
    /// Another holder has it.
    Contended,
    /// The backend asks for no lock.
    Unneeded,
}

/// A refusal outside the store, by its text.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Refusal {
    pub(crate) refusal: String,
}
