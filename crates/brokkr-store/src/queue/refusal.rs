//! Why the queue refused, typed and with the operator's text. Nothing was
//! written when one is returned.

use thiserror::Error;

use super::claim::{Claim, Generation};
use super::entry::Latch;
use super::storage::QUEUE_SCHEMA;
use super::{EntryId, Wait};

/// The key of a duplicated cool-down row (decision 0103, slice 4d1): the
/// run, event seq, site and round a lost unique index no longer holds
/// apart, boxed so the refusal stays small as the store's callers carry it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CooldownDuplicate {
    pub run_id: String,
    pub event_seq: i64,
    pub site: String,
    pub rounds: i64,
}

/// The run, event seq, site and rounds of a probe round that is not the
/// next one for its site (decision 0103 ruling 2(a), slice 4d2b), boxed so
/// the store's error stays small as its callers carry it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CooldownRoundMismatch {
    pub run_id: String,
    pub event_seq: u64,
    pub site: String,
    pub rounds: u64,
    pub standing: u64,
}

/// The cool-down row a [`QueueRefusal::CooldownRowUnwritten`] names: the
/// run, event seq, site and round of a terminal's row the table did not
/// write (fix round 0106b1r6, D3), boxed so the store's error stays small.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnwrittenRow {
    pub run_id: String,
    pub event_seq: u64,
    pub site: String,
    pub rounds: u64,
}

/// The probe hold a [`QueueRefusal::ProbeHoldUnwritten`] names: the run
/// whose probe asked, and the provider and route it would have held (fix
/// round 0106b1r6, D2), boxed so the store's error stays small.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnwrittenHold {
    pub run_id: String,
    pub provider: String,
    pub route: String,
}

/// The probe hold a [`QueueRefusal::ProbeHoldUnsettled`] names: the run and
/// the settled attempt whose hold the table kept standing, boxed so the
/// store's error stays small.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsettledHold {
    pub run_id: String,
    pub attempt_id: String,
}

/// The `(probe, site, rounds)` key a [`QueueRefusal::ProbeAlreadyStarted`]
/// names (decision 0106 ruling 3, slice 0106c1), boxed so the store's error
/// stays small.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartedProbeKey {
    pub probe: String,
    pub site: String,
    pub rounds: u64,
}

/// The lift grant and probe target a [`QueueRefusal::LiftGrantMismatch`]
/// names (decision 0106 ruling 3, slice 0106c1), boxed so the store's error
/// stays small.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiftGrantTarget {
    pub lift: i64,
    pub run_id: String,
    pub effect_id: String,
    pub site: String,
    pub rounds: u64,
}

/// The event run and mismatched grant run a
/// [`QueueRefusal::LiftGrantRunMismatch`] names (decision 0106 ruling 3, slice
/// 0106c1), boxed so the store's error stays small.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiftGrantRun {
    pub event_run: String,
    pub grant_run: String,
}

/// The first reason a probe hold and `'start'` row passed to
/// [`crate::Store::answer_probe_hold`] do not pair to one probe (decision 0106
/// ruling 3, slice 0106c2, fix round 0106c2r1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbePairMismatch {
    Hold,
    Start,
    RunId,
    Site,
    Provider,
    Route,
    Lift,
    Attempt,
}

impl ProbePairMismatch {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Hold => "hold row missing",
            Self::Start => "start row missing or not a start",
            Self::RunId => "run_id differs",
            Self::Site => "site differs",
            Self::Provider => "provider differs",
            Self::Route => "route differs",
            Self::Lift => "lift is set",
            Self::Attempt => "attempt_id differs from start probe",
        }
    }
}

impl std::fmt::Display for ProbePairMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

pub use super::schema_refusal::{
    ForeignKeyParent, NotNullColumn, QueueSchemaDrift, SchemaCheck, SchemaDriftKind,
    SchemaObjectKind, TableConstraint, TableConstraintViolation,
};

/// Why the queue refused, with the operator's text. Nothing was written.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum QueueRefusal {
    #[error("invalid realm name '{0}'")]
    InvalidRealmName(String),
    #[error("queue entry {0} does not exist")]
    UnknownEntry(EntryId),
    #[error("a new queue entry cannot wait for entry {0}, which does not exist")]
    UnknownWait(EntryId),
    #[error("a new queue entry names entry {0} to wait for twice")]
    DuplicateWait(EntryId),
    #[error("a new queue entry cannot wait on {0}: its condition is not one a wait may name")]
    NotACondition(Wait),
    #[error(
        "queue entry {entry} cannot move to place {to}: the places of its realm's queue run 1 to \
         {last}"
    )]
    PastTheEnds { entry: EntryId, to: u32, last: u32 },
    #[error("queue entry {0} is already held")]
    AlreadyHeld(EntryId),
    #[error("queue entry {0} is not held")]
    NotHeld(EntryId),
    #[error("queue entry {0} is held; release it first")]
    Held(EntryId),
    #[error("queue entry {entry} is claimed by run '{run}'")]
    Claimed { entry: EntryId, run: String },
    #[error("queue entry {0} was dropped")]
    Dropped(EntryId),
    /// A `merged` record of an entry still queued or held: no run of it
    /// exists whose work could have merged (#1192).
    #[error("queue entry {0} has started no run, so no merge of its work can be recorded")]
    Unstarted(EntryId),
    #[error("run '{run}' already started queue entry {entry}")]
    RunTaken { run: String, entry: EntryId },
    #[error("queue storage {found} unsupported (want {QUEUE_SCHEMA})")]
    SchemaMismatch { found: u32 },
    /// A re-pin over a latch that no longer stands: a peer latched again,
    /// or re-pinned, after the caller read it. `standing` is the latch
    /// that stands now, read in the transaction that refused.
    #[error("queue entry {entry}'s latched hold is not the one the re-pin was shown")]
    LatchMoved {
        entry: EntryId,
        standing: Option<Latch>,
    },
    /// A re-pin over a pin that no longer stands: a peer re-pinned after
    /// the caller read it.
    #[error("queue entry {entry} was re-pinned after the re-pin was shown")]
    PinMoved { entry: EntryId },
    /// A latch measured against a pin or a latch that no longer stands: a
    /// peer re-pinned or latched after the caller read the entry.
    #[error(
        "queue entry {entry} was re-pinned or latched after its finding was measured, and the \
         finding was not latched"
    )]
    Unmeasured { entry: EntryId },
    /// A journal that records its queue, and has lost one of its tables.
    #[error(
        "the journal records a queue but its {table} table is gone; what the queue held cannot \
         be read, and it is never recreated empty"
    )]
    TableLost { table: &'static str },
    /// A cool-down row whose stored instant this reader cannot spell, named
    /// by its row (decision 0103 ruling 2(a), slice 4d1): a whole number of
    /// seconds outside `time`'s range is never read as a wait.
    #[error("the journal's provider cool-down {seq} records a time it cannot read")]
    CooldownTime { seq: i64 },
    /// A `provider_cooldowns` row whose stored column does not match its
    /// storage class or CHECK constraint, named by its `seq` (decision 0103
    /// ruling 2 as amended, slice 0106c1).
    #[error("the journal's provider cool-down {seq} records a field it cannot read")]
    CooldownRow { seq: i64 },
    /// A lost unique cool-down index over duplicated rows (0103, slice 4d1):
    /// the run, event seq, site and round of the duplicate, boxed so the
    /// error stays small as the store's callers carry it.
    #[error("the journal's provider cool-downs hold run '{}' event {} site '{}' round {} more than once; the lost unique index is not rebuilt over them", .0.run_id, .0.event_seq, .0.site, .0.rounds)]
    CooldownDuplicate(Box<CooldownDuplicate>),
    /// A probe round for an event that is absent or is not the terminal
    /// effect event whose `waits` an episode appends to (decision 0103
    /// ruling 2(a), slice 4d2b). Nothing was written.
    #[error(
        "the journal's event '{run_id}' {event_seq} is not a terminal effect event a probe round \
         can append to"
    )]
    CooldownRoundEvent { run_id: String, event_seq: u64 },
    /// A probe round for a site the terminal event carries no readable
    /// `waits` entry for (decision 0103 ruling 2(a), slice 4d2b). Nothing
    /// was written.
    #[error(
        "the journal's event '{run_id}' {event_seq} carries no readable wait for site '{site}', \
         so it has no probe round"
    )]
    CooldownRoundWait {
        run_id: String,
        event_seq: u64,
        site: String,
    },
    /// A probe round that is not the next one for its site (decision 0103
    /// ruling 2(a), slice 4d2b): a gap or a duplicate would be written, so
    /// nothing was.
    #[error(
        "the journal's provider cool-downs for run '{}' event {} site '{}' stand at round {}; \
         round {} is not the next one",
        .0.run_id, .0.event_seq, .0.site, .0.standing, .0.rounds
    )]
    CooldownRoundNotNext(Box<CooldownRoundMismatch>),
    /// A probe round the table took without writing its row, as a trigger
    /// that ignores the insert leaves it (fix round 0106b1r5, H3): the
    /// probe's hold is not ended over a row that was never written, and
    /// nothing was. It carries the round and the round its site stood at,
    /// boxed as [`QueueRefusal::CooldownRoundNotNext`]'s are.
    #[error(
        "the journal's provider cool-downs wrote no row for run '{}' event {} site '{}' round \
         {}, so the probe's hold on its route stands and nothing was written",
        .0.run_id, .0.event_seq, .0.site, .0.rounds
    )]
    CooldownRoundUnwritten(Box<CooldownRoundMismatch>),
    /// A terminal event's cool-down row, held or cooling, the table took
    /// without writing, as a trigger that ignores the insert leaves it (fix
    /// round 0106b1r6, D3): the event is rolled back with it, so no wait is
    /// journaled that the store does not hold, and nothing was written.
    #[error(
        "the journal's provider cool-downs wrote no row for run '{}' event {} site '{}' round \
         {}, so the event that records its wait was not written either",
        .0.run_id, .0.event_seq, .0.site, .0.rounds
    )]
    CooldownRowUnwritten(Box<UnwrittenRow>),
    /// A probe's hold on its route the table took without writing its row,
    /// as a trigger that ignores the insert leaves it (fix round 0106b1r6,
    /// D2): no hold stands, so the probe is not dispatched, and nothing
    /// was written.
    #[error(
        "the journal's probe holds wrote no row for run '{}' on {}/{}, so no probe runs on it \
         and nothing was written",
        .0.run_id, .0.provider, .0.route
    )]
    ProbeHoldUnwritten(Box<UnwrittenHold>),
    /// A probe's hold whose end cannot be shown strictly after its probe's
    /// deadline, because the first whole second after it is past the last
    /// one the journal can spell (fix round 0106b1r9, E2): a hold clamped
    /// to that second would show an end before the deadline, so none is
    /// written and the probe is not dispatched.
    #[error(
        "the journal's probe holds cannot show run '{}''s hold on {}/{} ending after its \
         deadline: the first whole second after it is past 9999-12-31T23:59:59Z, the last the \
         journal can spell, so no probe runs on it and nothing was written",
        .0.run_id, .0.provider, .0.route
    )]
    ProbeHoldUnending(Box<UnwrittenHold>),
    /// A probe's hold on a queue whose storage holds no table this binary
    /// may write, an older version's or a newer binary's (fix round
    /// 0106b1r9, E3): no hold can be written, so the probe is not
    /// dispatched, and nothing was.
    #[error(
        "the journal's queue storage is not one this binary writes, so it takes no probe hold \
         for run '{}' on {}/{}, no probe runs on it, and nothing was written",
        .0.run_id, .0.provider, .0.route
    )]
    ProbeHoldUnstorable(Box<UnwrittenHold>),
    /// A probe's hold on a route another probe's standing hold, or an
    /// unexpired cool-down, already holds, read in the transaction that
    /// would have written it (fix round 0106b1r13, H2): no second hold is
    /// written while one stands, so the probe is not dispatched, and its
    /// run waits on the route again.
    #[error(
        "the journal's probe holds took no hold for run '{}' on {}/{}: another probe's hold or a \
         cool-down already holds the route, so no probe runs on it and nothing was written",
        .0.run_id, .0.provider, .0.route
    )]
    ProbeHoldContended(Box<UnwrittenHold>),
    /// A retry's start over a route a standing probe hold, or an unexpired
    /// cool-down, holds, read with every other route the start is admitted
    /// over in the transaction that would have journaled it (fix round
    /// 0106b1r14, R1): the retry is not started, its run waits on the
    /// route again, and nothing was written.
    #[error(
        "the journal's cool-downs hold {}/{} as run '{}''s retry would start, so the retry does \
         not start, its run waits on the route again, and nothing was written",
        .0.provider, .0.route, .0.run_id
    )]
    StartHeld(Box<UnwrittenHold>),
    /// A settlement's end of a probe's hold the table took without writing
    /// it, as a trigger that ignores the update leaves it (the return of fix
    /// round 0106b1r12): the hold still stands, so the settlement is not
    /// reported as written, and none of its ends was.
    #[error(
        "the journal's probe holds kept run '{}''s hold for attempt '{}' standing through its \
         settlement, so its route stays held and none of the settlement's ends was written",
        .0.run_id, .0.attempt_id
    )]
    ProbeHoldUnsettled(Box<UnsettledHold>),
    /// The end of one probe's hold, by its answer or inside its renewed
    /// round's transaction, that the table took without writing it, as a
    /// trigger that ignores the update leaves it (fix round 0106b1r13, M2):
    /// the hold still stands, so the end is not reported as written, and
    /// nothing of its transaction was.
    #[error(
        "the journal's probe holds kept run '{}''s hold for attempt '{}' standing through its \
         end, so its route stays held and nothing of that end was written",
        .0.run_id, .0.attempt_id
    )]
    ProbeHoldUnended(Box<UnsettledHold>),
    /// A lift grant or probe write on a queue whose storage version this
    /// binary does not write (decision 0106 ruling 3, slice 0106c1). Nothing
    /// was written.
    #[error(
        "the journal's queue storage is not one this binary writes, so it takes no lift or probe \
         record and nothing was written"
    )]
    LiftUnstorable,
    /// A second probe start for the same `(probe, site, rounds)` key
    /// (decision 0106 ruling 3, slice 0106c1). Nothing was written.
    #[error(
        "the journal's provider lift probes already recorded a start for probe '{}' site '{}' \
         round {}; nothing was written",
        .0.probe, .0.site, .0.rounds
    )]
    ProbeAlreadyStarted(Box<StartedProbeKey>),
    /// A second probe start consuming the same lift grant `lift` (decision
    /// 0106 ruling 3, slice 0106c1). Nothing was written.
    #[error(
        "the journal's provider lift grant {lift} was already consumed by a probe; nothing was \
         written"
    )]
    LiftAlreadyConsumed { lift: i64 },
    /// A probe start naming a lift grant that does not exist or whose run,
    /// effect, site, round, probe, provider or route differs from the start
    /// (decision 0106 ruling 3, slice 0106c1). Nothing was written.
    #[error(
        "the journal's provider lift grant {} does not authorize run '{}' effect '{}' site '{}' \
         round {}; nothing was written",
        .0.lift, .0.run_id, .0.effect_id, .0.site, .0.rounds
    )]
    LiftGrantMismatch(Box<LiftGrantTarget>),
    /// A probe answer naming a row that does not exist or is not a `'start'`
    /// row (decision 0106 ruling 3, slice 0106c1). Nothing was written.
    #[error(
        "the journal's provider lift probe {seq} is not a probe start, so no answer was written"
    )]
    ProbeNotAStart { seq: i64 },
    /// A second probe answer naming the same start row (decision 0106 ruling
    /// 3, slice 0106c1). Nothing was written.
    #[error(
        "the journal's provider lift probe start {start_seq} was already answered; nothing was \
         written"
    )]
    ProbeAlreadyAnswered { start_seq: i64 },
    /// A probe hold and `'start'` row passed to
    /// [`crate::Store::answer_probe_hold`] that do not belong to the same
    /// probe (decision 0106 ruling 3, slice 0106c2, fix round 0106c2r1): a
    /// missing hold or start row, a row of the wrong kind, a lifted start, or
    /// any differing identity field. Nothing was written, and the hold stands.
    #[error(
        "the journal's probe hold {hold_seq} and probe start {start_seq} do not pair to one \
         probe ({mismatch}); no answer was written and the hold stands"
    )]
    ProbeStartUnpaired {
        hold_seq: i64,
        start_seq: i64,
        mismatch: ProbePairMismatch,
    },
    /// A `provider_lifts` row whose stored instant this reader cannot spell,
    /// named by its `seq` (decision 0106 ruling 3, slice 0106c1).
    #[error("the journal's provider lift {seq} records a time it cannot read")]
    LiftTime { seq: i64 },
    /// A `provider_lifts` row whose stored column does not match its storage
    /// class or CHECK constraint, named by its `seq` (decision 0106 ruling 3,
    /// slice 0106c1).
    #[error("the journal's provider lift {seq} records a field it cannot read")]
    LiftRow { seq: i64 },
    /// A `provider_lift_probes` row whose stored instant this reader cannot
    /// spell, named by its `seq` (decision 0106 ruling 3, slice 0106c1).
    #[error("the journal's provider lift probe {seq} records a time it cannot read")]
    LiftProbeTime { seq: i64 },
    /// A `provider_lift_probes` `'start'` row whose `cleared_through_seq` is
    /// not a whole number between `0` and the highest `provider_cooldowns.seq`
    /// the queue has issued, named by its `seq` (decision 0106 ruling 3, slice
    /// 0106c1).
    #[error("the journal's provider lift probe {seq} records a snapshot it cannot read")]
    LiftProbeSnapshot { seq: i64 },
    /// A `provider_lift_probes` row whose stored columns do not match its
    /// kind's storage class, CHECK constraint or NULL shape, named by its
    /// `seq` (decision 0106 ruling 3, slice 0106c1).
    #[error("the journal's provider lift probe {seq} records a row it cannot read")]
    LiftProbeRow { seq: i64 },
    /// A `provider_lift_probes` `'answer'` row whose `start_seq` does not name
    /// a `'start'` row with a lower `seq`, named by its `seq` (decision 0106
    /// ruling 3, slice 0106c1).
    #[error("the journal's provider lift probe answer {seq} does not follow an earlier start")]
    LiftProbeAnswerOrder { seq: i64 },
    /// A `provider_lift_probes` `'start'` row whose consumed `lift` grant is
    /// missing or does not authorize that start's run, effect, site, round,
    /// token, provider and route, named by the start's `seq` and the grant's
    /// `lift` (decision 0106 ruling 3, slice 0106c1).
    #[error(
        "the journal's provider lift probe {seq} consumes lift grant {lift} which does not authorize it"
    )]
    LiftProbeGrant { seq: i64, lift: i64 },
    /// A per-run lift append (`append_with_lifts`) without a head fence
    /// (decision 0106 ruling 3, slice 0106c1). Nothing was written.
    #[error(
        "the journal's per-run lift append for run '{run_id}' requires a head fence; nothing was \
         written"
    )]
    LiftAppendUnfenced { run_id: String },
    /// A per-run lift append (`append_with_lifts`) carrying a grant whose
    /// `run_id` differs from the event's own run (decision 0106 ruling 3,
    /// slice 0106c1). Nothing was written.
    #[error(
        "the journal's per-run lift append for run '{}' cannot write a grant for run '{}'; \
         nothing was written",
        .0.event_run, .0.grant_run
    )]
    LiftGrantRunMismatch(Box<LiftGrantRun>),
    /// A lost unique index `provider_lift_probes_start_once` over duplicated
    /// start rows (decision 0106 ruling 3, slice 0106c1): the `(probe, site,
    /// rounds)` key, boxed so the error stays small.
    #[error(
        "the journal's provider lift probes hold probe '{}' site '{}' round {} more than once; \
         the lost unique index is not rebuilt over them",
        .0.probe, .0.site, .0.rounds
    )]
    LiftProbeStartDuplicate(Box<StartedProbeKey>),
    /// A lost unique index `provider_lift_probes_lift_once` over duplicated
    /// grant consumptions (decision 0106 ruling 3, slice 0106c1).
    #[error(
        "the journal's provider lift probes consume lift grant {lift} more than once; the lost \
         unique index is not rebuilt over them"
    )]
    LiftProbeConsumedDuplicate { lift: i64 },
    /// A lost unique index `provider_lift_probes_answer_once` over duplicated
    /// answer rows (decision 0106 ruling 3, slice 0106c1).
    #[error(
        "the journal's provider lift probes answer start {start_seq} more than once; the lost \
         unique index is not rebuilt over them"
    )]
    LiftProbeAnswerDuplicate { start_seq: i64 },
    /// Two `provider_lifts` rows sharing one probe token (decision 0106
    /// ruling 3, slice 0106c1), named by the later row's `seq`.
    #[error("the journal's provider lift {seq} duplicates a probe token")]
    LiftTokenDuplicate { seq: i64 },
    /// Two `provider_lifts` rows sharing one `(command_id, run_id, effect_id,
    /// site, rounds)` key (decision 0106 ruling 3, slice 0106c1), named by the
    /// later row's `seq`.
    #[error("the journal's provider lift {seq} duplicates a command grant key")]
    LiftGrantDuplicate { seq: i64 },
    /// A judged queue table's stored `sqlite_schema` is missing a canonical
    /// object, carries altered DDL, or holds an extra object (decision 0106
    /// slice 0106c1, #1035).
    #[error("{}", .0)]
    TableSchema(Box<QueueSchemaDrift>),
    /// A row of a judged queue table violates one of its SQLite `NOT NULL`,
    /// `CHECK`, or `FOREIGN KEY` constraints (decision 0106 slice 0106c1,
    /// #1035).
    #[error("{}", .0)]
    TableConstraint(Box<TableConstraintViolation>),
    /// A command on an entry the dispatcher has claimed and not yet
    /// linked, returned or held (decision 0095 ruling 1).
    #[error("queue entry {0} is launching; the dispatcher links, returns or holds it first")]
    Launching(EntryId),
    /// A claim while this other entry stands launching: one entry is
    /// claimed at a time (decision 0095 ruling 7).
    #[error(
        "queue entry {0} is launching, and no other entry is claimed until it is linked, \
         returned or held"
    )]
    InFlight(EntryId),
    /// A port claim whose worker names nobody (decision 0130 ruling 2).
    #[error("a queue claim needs a worker name; none was given")]
    BlankWorker,
    /// A call a claim's judge made back into the store that is claiming,
    /// which holds its connection until the judge returns (decision 0130
    /// ruling 1). The call read and wrote nothing.
    #[error(
        "a queue claim's judge called back into the store that is claiming; the call read and \
         wrote nothing"
    )]
    Reentered,
    /// A claim of an entry re-pinned or latched since the pass that
    /// admitted it read it (decision 0095 ruling 7).
    #[error(
        "queue entry {0} was re-pinned or latched after the pass that admitted it read it, and \
         it was not claimed"
    )]
    Unseen(EntryId),
    /// A dispatcher's step under a claim that does not stand for it: the
    /// entry was claimed again, returned, held or linked since, or the
    /// step was taken already (decision 0095 ruling 1).
    #[error(
        "queue entry {}'s claim {} does not stand for this step",
        .0.entry,
        .0.seq
    )]
    Stale(Claim),
    /// A dispatcher's step under a claim another generation took (decision
    /// 0095 ruling 1).
    #[error(
        "queue entry {}'s claim {} was not taken by generation {}",
        .0.entry,
        .0.seq,
        .1.0
    )]
    OtherGeneration(Claim, Generation),
    /// A dispatcher's step under a generation that is not the journal's
    /// latest holder: a newer dispatcher fenced it out (decision 0095 ruling 2).
    #[error("dispatcher generation {} is not the journal's latest holder; it writes nothing", .0.0)]
    Superseded(Generation),
    /// A start under a claim whose bundle is not the one the pass measured:
    /// the manifest digest the claim recorded, then the one the start
    /// compiled (decision 0095 ruling 7), so its disposal names both
    /// without compiling again (decision 0110 ruling 2). Boxed, so the
    /// store's error stays the size it was.
    #[error(
        "queue entry {}'s claim {} admitted the bundle of manifest digest {}, and this start \
         compiled {}; no run was written",
        .0.entry,
        .0.seq,
        .1.0,
        .1.1
    )]
    BundleMoved(Claim, Box<(String, String)>),
    /// Runs whose manifests carry one claim, more than one, which no
    /// dispatcher writes (decision 0095 ruling 3): none is adopted.
    #[error(
        "queue entry {}'s claim {} is carried by runs '{}', and a claim starts one run; none is \
         adopted",
        .0.entry,
        .0.seq,
        .1.join("', '")
    )]
    Carried(Claim, Vec<String>),
}

impl QueueRefusal {
    /// A route is still cooling at the time of a fenced append.
    pub fn start_held(run_id: &str, provider: &str, route: &str) -> Self {
        Self::StartHeld(Box::new(UnwrittenHold {
            run_id: run_id.to_owned(),
            provider: provider.to_owned(),
            route: route.to_owned(),
        }))
    }
}
