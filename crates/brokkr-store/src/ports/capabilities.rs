//! Coordination capabilities and the one-way bridge from the original coordination port.

use super::{
    Attribution, BTreeMap, ClaimCheck, ClaimOutcome, ClaimRequest, Cooldown, CooldownApply,
    CooldownRound, CoordinationStore, Disposal, EffectLifts, EntryId, EntryPin, EventEnvelope,
    Generation, Held, HeldProbe, Judge, LiftGrant, LiftId, NewEntry, NewLiftGrant, NonZeroU32,
    OffsetDateTime, PendingEvents, PortLockOutcome, ProbeHold, QueueEntry, RoundAppend, Seen,
    StartRefusal, StoreError,
};

/// Borrow all four queue capabilities from a single coordination backend.
/// A journal checks store identities before lending its coordination port.
pub struct QueuePorts<'a> {
    store: &'a dyn CoordinationStore,
}

impl<'a> QueuePorts<'a> {
    /// Project the capabilities of this backend for the duration of the borrow.
    pub fn new(store: &'a dyn CoordinationStore) -> Self {
        Self { store }
    }
}

/// Borrow cooldowns, probe holds and operator lifts from one coordination backend.
/// The journal retains the writer markers, lock proofs and route fence (decision 0187).
pub struct CooldownPorts<'a> {
    store: &'a dyn CoordinationStore,
}

impl<'a> CooldownPorts<'a> {
    /// Project the capabilities of this backend for the duration of the borrow.
    pub fn new(store: &'a dyn CoordinationStore) -> Self {
        Self { store }
    }
}

// Keep the original implementor contract and the narrow traits in sync.
// In particular, forward checked claims as one call, including both callbacks.
macro_rules! queue_capabilities {
    ($emit:ident) => {
        $emit! {
            /// Read dispatch order and claim history from one queue backend.
            pub trait QueueRead {
                /// List queue entries in dispatch order.
                fn list_queue(&self) -> Result<Vec<QueueEntry>, StoreError>;

                /// List waiting, launching and unspawned claimed entries in dispatch order.
                fn list_active_queue(&self) -> Result<Vec<QueueEntry>, StoreError> {
                    let mut active = Vec::new();
                    for entry in self.list_queue()? {
                        match entry.state {
                            crate::EntryState::Queued
                            | crate::EntryState::Held
                            | crate::EntryState::Launching => active.push(entry),
                            crate::EntryState::Claimed { .. }
                                if !self.queue_entry_spawned(entry.id)? =>
                            {
                                active.push(entry)
                            }
                            crate::EntryState::Claimed { .. } | crate::EntryState::Dropped => {}
                        }
                    }
                    Ok(active)
                }

                /// Read one queue entry by id, failing with [`crate::QueueRefusal::UnknownEntry`]
                /// when absent.
                fn queue_entry(&self, id: EntryId) -> Result<QueueEntry, StoreError>;

                /// Return the latest recorded claim generation for `entry`, if any.
                fn queue_entry_claim_generation(
                    &self,
                    entry: EntryId,
                ) -> Result<Option<Generation>, StoreError>;

                /// Return the latest recorded `(lease_text, generation)` for `entry`, if any.
                fn queue_entry_claim_lease(
                    &self,
                    entry: EntryId,
                ) -> Result<Option<(String, Generation)>, StoreError>;

                /// Return whether `entry`'s latest claim already has a recorded `spawn`
                /// fact (decision 0095 ruling 3).
                fn queue_entry_spawned(&self, entry: EntryId) -> Result<bool, StoreError>;
            }
        }
        $emit! {
            /// Mutate one queue backend, keeping entry pins and lease fences with their writes.
            pub trait QueueWrite {
                /// Enqueue a new work entry at the given RFC 3339 timestamp `now`.
                fn enqueue(&self, entry: &NewEntry<'_>, now: &str) -> Result<EntryId, StoreError>;

                /// Link a port-claimed `launching` entry to `run_id`, fenced by
                /// `(worker, generation)`.
                fn queue_link_port(
                    &self,
                    entry: EntryId,
                    worker: &str,
                    generation: Generation,
                    run_id: &str,
                    reason: &str,
                ) -> Result<(), StoreError>;

                /// Return a port-claimed `launching` entry to pending/queued, fenced by
                /// `(worker, generation)`.
                fn queue_reclaim_port(
                    &self,
                    entry: EntryId,
                    worker: &str,
                    generation: Generation,
                    reason: &str,
                ) -> Result<(), StoreError>;

                /// Adopt and link a stranded `launching` entry from an older/dead
                /// generation during dispatch reconciliation (decision 0095 ruling 3).
                fn queue_reconcile_link(
                    &self,
                    entry: EntryId,
                    worker: &str,
                    generation: Generation,
                    run_id: &str,
                    reason: &str,
                ) -> Result<(), StoreError>;

                /// Uncounted reclaim of a stranded `launching` entry from an older/dead
                /// generation during dispatch reconciliation (decision 0095 ruling 3).
                fn queue_reconcile_reclaim(
                    &self,
                    entry: EntryId,
                    worker: &str,
                    generation: Generation,
                    reason: &str,
                ) -> Result<(), StoreError>;

                /// Count a failed start against a port-claimed `launching` entry, holding
                /// it once counted refusals reach `bound`.
                fn queue_fail_port(
                    &self,
                    entry: EntryId,
                    worker: &str,
                    generation: Generation,
                    refused: Option<StartRefusal>,
                    bound: NonZeroU32,
                    reason: &str,
                ) -> Result<Disposal, StoreError>;

                /// Durably latch a realm-drift finding on waiting `entry` over `seen`
                /// (decision 0068; `#430`).
                fn queue_latch(
                    &self,
                    entry: EntryId,
                    finding: &str,
                    seen: Seen,
                    by: Attribution<'_>,
                ) -> Result<(), StoreError>;

                /// Release `entry`'s standing realm-drift latch by writing its repinned
                /// `payload` over `seen` (decision 0068; decision 0131 R2; decision 0148).
                fn queue_repin(
                    &self,
                    entry: EntryId,
                    payload: &str,
                    seen: Seen,
                    by: Attribution<'_>,
                ) -> Result<(), StoreError>;

                /// Atomically transfer an unspawned `Claimed` entry's active claim lease
                /// from `expected_lease` to `(worker, generation)` during post-link
                /// reconciliation so the adopting dispatcher can spawn and stamp it
                /// (decision 0095 ruling 3; decision 0148).
                fn queue_adopt_port(
                    &self,
                    entry: EntryId,
                    worker: &str,
                    generation: Generation,
                    expected_lease: &str,
                    reason: &str,
                ) -> Result<(), StoreError> {
                    self.queue_adopt_port_pinned(
                        entry, worker, generation, expected_lease, reason, None,
                    )
                }

                /// [`Self::queue_adopt_port`], pinning the pre-resolved queue-entry state
                /// inside the committing transaction when supplied (decision 0156 ruling 4).
                fn queue_adopt_port_pinned(
                    &self,
                    entry: EntryId,
                    worker: &str,
                    generation: Generation,
                    expected_lease: &str,
                    reason: &str,
                    pin: Option<&EntryPin>,
                ) -> Result<(), StoreError>;

                /// Record that a driver has been spawned for linked `entry` under
                /// `(worker, generation)` so standing reconciliation never respawns it
                /// (decision 0095 ruling 3; decision 0148).
                fn queue_spawn_port(
                    &self,
                    entry: EntryId,
                    worker: &str,
                    generation: Generation,
                    reason: &str,
                ) -> Result<(), StoreError> {
                    self.queue_spawn_port_pinned(entry, worker, generation, reason, None)
                }

                /// [`Self::queue_spawn_port`], pinning the pre-resolved queue-entry state
                /// inside the committing transaction when supplied (decision 0156 ruling 4).
                fn queue_spawn_port_pinned(
                    &self,
                    entry: EntryId,
                    worker: &str,
                    generation: Generation,
                    reason: &str,
                    pin: Option<&EntryPin>,
                ) -> Result<(), StoreError>;
            }
        }
        $emit! {
            /// Screen, check and commit claims against one backend and its lease records.
            pub trait QueueClaims {
                /// Claim the first pending entry, in dispatch order, that `judge`
                /// admits (decision 0130 rulings 1 and 2).
                ///
                /// SQLite and PostgreSQL offer each pending entry to `judge` with
                /// facts read in the claim transaction. The HTTP client judges the
                /// offer locally and the server rechecks it in the claim transaction.
                /// Only an admitted entry is claimed: it stands
                /// `launching` under `ask.worker` and `ask.generation`. A blank worker
                /// is refused with [`crate::QueueRefusal::BlankWorker`] and a malformed
                /// instant with [`StoreError::Clock`], both before any write. A
                /// SQLite journal also refuses a claim whose generation is not its
                /// latest holder ([`crate::QueueRefusal::Superseded`]) and, while one
                /// entry stands launching, any other claim
                /// ([`crate::QueueRefusal::InFlight`]). A PostgreSQL store lets many
                /// workers claim at once and refuses only a second claim by the same
                /// lease, skipping rows another worker's claim has locked.
                ///
                /// `judge` must not re-enter the same store. SQLite and PostgreSQL
                /// hold the claim's connection until `judge` returns.
                /// PostgreSQL refuses a queue or cool-down call made back on the claiming
                /// thread with [`crate::QueueRefusal::Reentered`]; one made on another
                /// thread the judge waits for never returns.
                fn claim_next(
                    &self,
                    ask: &ClaimRequest<'_>,
                    judge: Judge<'_>,
                ) -> Result<ClaimOutcome, StoreError>;

                /// Like [`Self::claim_next`], with a final `check` on the screened queue.
                /// A refusal from `check` writes nothing.
                ///
                /// SQLite and PostgreSQL run both callbacks in the claim transaction.
                /// The HTTP client runs `judge` and `check` locally before requesting
                /// a claim. The server rechecks the judged offer in the transaction
                /// that commits the lease (decision 0186 ruling 3).
                fn claim_next_checked(
                    &self,
                    _ask: &ClaimRequest<'_>,
                    _judge: Judge<'_>,
                    _check: ClaimCheck<'_>,
                ) -> Result<ClaimOutcome, StoreError> {
                    Err(std::io::Error::from(std::io::ErrorKind::Unsupported).into())
                }

                /// Check whether `(entry, worker, generation)` still stands as an unlinked
                /// `launching` claim under the backend's current fence.
                fn claim_lease_stands(
                    &self,
                    entry: EntryId,
                    worker: &str,
                    generation: Generation,
                ) -> Result<bool, StoreError>;
            }
        }
        $emit! {
            /// Coordinate driver and dispatcher exclusion with the holder generation on one backend.
            pub trait CoordinationLocks {
                /// Record `pid` as the active dispatcher holder and return its generation.
                fn dispatch_hold(&self, pid: u32) -> Result<Generation, StoreError>;

                /// Return the latest recorded dispatcher holder `(generation, pid, started_at)`,
                /// if the backend tracks a holder row.
                fn dispatch_holder(&self) -> Result<Option<(Generation, u32, String)>, StoreError>;

                /// Acquire a backend-level per-run driver lock or report local filesystem locking.
                fn try_lock_run(&self, run_id: &str) -> Result<PortLockOutcome, StoreError>;

                /// Acquire a backend-level per-store dispatch lock or report local filesystem locking.
                fn try_lock_dispatch(&self) -> Result<PortLockOutcome, StoreError>;
            }
        }
    };
}

macro_rules! define_queue_capability {
    ($(#[$doc:meta])* pub trait $name:ident { $($methods:tt)* }) => {
        $(#[$doc])*
        pub trait $name {
            $($methods)*
        }

        impl $name for QueuePorts<'_> {
            forward_methods!($($methods)*);
        }
    };
}

macro_rules! forward_methods {
    ($(
        $(#[$doc:meta])*
        fn $name:ident(&$this:ident $(, $arg:ident: $ty:ty)* $(,)?) -> $result:ty
        $($default:block)? $(;)?
    )*) => {
        $(
            fn $name(&$this $(, $arg: $ty)*) -> $result {
                $this.store.$name($($arg),*)
            }
        )*
    };
}

queue_capabilities!(define_queue_capability);

macro_rules! cooldown_capabilities {
    ($emit:ident) => {
        $emit! {
            /// Reconcile waits and probe rounds across the coordination service boundary.
            pub trait CooldownStore {
                /// Return all provider cooldowns still in force at the RFC 3339 instant
                /// `now`.
                fn active_cooldowns(&self, now: &str) -> Result<Vec<Cooldown>, StoreError>;

                /// Derive and idempotently persist provider cooldowns from committed
                /// `envelopes` belonging to `run_id`, returning newly inserted row count.
                fn apply_cooldowns(&self, run_id: &str, envelopes: &[EventEnvelope])
                    -> Result<u64, StoreError>;

                /// Cooldown probe rounds recorded for `(run_id, event_seq, site)`.
                fn cooldown_rounds(
                    &self,
                    run_id: &str,
                    event_seq: u64,
                    site: &str,
                ) -> Result<Vec<Cooldown>, StoreError>;

                /// Held cooldown round kinds recorded for `(run_id, event_seq, site)`.
                fn cooldown_held_rounds(
                    &self,
                    run_id: &str,
                    event_seq: u64,
                    site: &str,
                ) -> Result<BTreeMap<u64, Held>, StoreError>;

                /// Persist a cooldown probe round (plain or held), or return [`RoundAppend::NoTable`].
                fn append_round(
                    &self,
                    row: CooldownRound<'_>,
                    held: Option<Held>,
                ) -> Result<RoundAppend, StoreError>;

                /// Idempotently persist cooldowns derived from `envelopes`, returning exact
                /// inserted and active-held row counts.
                fn apply_cooldowns_counted(
                    &self,
                    run_id: &str,
                    envelopes: &[EventEnvelope],
                ) -> Result<CooldownApply, StoreError>;

                /// Reconcile pending writers and return the number of cooldowns inserted.
                fn sync_pending_cooldowns(&self, load_pending: PendingEvents<'_>) -> Result<u64, StoreError> {
                    self.sync_pending_cooldowns_for(None, load_pending)
                }

                /// Reconcile pending writers for the verified run subjects, or all runs
                /// when no subject check was needed.
                fn sync_pending_cooldowns_for(
                    &self,
                    runs: Option<&[String]>,
                    load_pending: PendingEvents<'_>,
                ) -> Result<u64, StoreError> {
                    let mut inserted = 0;
                    for (run_id, target_seq) in self.pending_cooldown_runs()? {
                        if runs.is_some_and(|runs| !runs.contains(&run_id)) {
                            continue;
                        }
                        let events = load_pending(&run_id, None)?;
                        inserted += self.apply_cooldowns(&run_id, &events)?;
                        let head_seq = events.last().map_or(0, |e| e.seq);
                        if head_seq >= target_seq {
                            self.clear_cooldown_pending(&run_id, head_seq)?;
                        }
                    }
                    Ok(inserted)
                }
            }
        }
        $emit! {
            /// Acquire, check and settle durable probe holds on one coordination service.
            pub trait ProbeHolds {
                /// Acquire a durable cooldown probe hold, failing closed when contended or unsupported.
                fn hold_probe(
                    &self,
                    hold: &ProbeHold<'_>,
                    grant: Option<&LiftGrant>,
                    now: OffsetDateTime,
                ) -> Result<HeldProbe, StoreError>;

                /// Answer or end a held cooldown probe.
                fn end_probe(
                    &self,
                    held: Option<HeldProbe>,
                    answered: bool,
                    now: OffsetDateTime,
                ) -> Result<(), StoreError>;

                /// Refuse if any of the named attempts still holds a probe, without
                /// ending it. Backends unable to check refuse instead of clearing a hold.
                fn check_probe_holds(&self, _run_id: &str, settled: &[String]) -> Result<(), StoreError> {
                    if settled.is_empty() {
                        Ok(())
                    } else {
                        Err(std::io::Error::from(std::io::ErrorKind::Unsupported).into())
                    }
                }

                /// Reap standing probe holds for settled attempts of `run_id`.
                fn settle_probe_holds(
                    &self,
                    run_id: &str,
                    settled: &[String],
                    now: OffsetDateTime,
                ) -> Result<(), StoreError>;
            }
        }
        $emit! {
            /// Read and persist operator grants and command receipts on one coordination service.
            pub trait ProviderLifts {
                /// Unconsumed and answered operator cooldown-lift grants for `(run_id, effect_id)`.
                fn effect_lifts(&self, run_id: &str, effect_id: &str) -> Result<EffectLifts, StoreError>;

                /// Highest cooldown-lift sequence watermark, if the backend tracks lifts.
                fn lift_high_water(&self) -> Result<Option<i64>, StoreError>;

                /// Persist operator cool-down lift grants, or fail closed with
                /// [`crate::QueueRefusal::LiftUnstorable`] when lift tables are absent.
                fn grant_lifts(
                    &self,
                    grants: &[NewLiftGrant<'_>],
                    now: OffsetDateTime,
                ) -> Result<Vec<LiftId>, StoreError>;

                /// Durably record that accepted lift `command_id` for `run_id` has been
                /// satisfied (including when zero new grant rows were planned because an
                /// existing grant already covered every held site), preventing later
                /// re-syncs from minting fresh grants for an already-handled command.
                fn mark_lift_handled(&self, run_id: &str, command_id: &str) -> Result<(), StoreError>;

                /// Return whether accepted lift `command_id` for `run_id` has already been
                /// handled (either by a `provider_lifts` grant row or a durable
                /// zero-row satisfaction marker).
                fn is_lift_handled(&self, run_id: &str, command_id: &str) -> Result<bool, StoreError>;
            }
        }
    };
}

// The original sync default uses marker operations private to the backend
// contract. Narrow implementors supply the operations directly, and the
// adapter always calls the backend override, including for scoped sync.
macro_rules! define_cooldown_capability {
    ($(#[$doc:meta])* pub trait $name:ident {
        $(
            $(#[$method_doc:meta])*
            fn $method:ident($($args:tt)*) -> $result:ty $($default:block)? $(;)?
        )*
    }) => {
        $(#[$doc])*
        pub trait $name {
            $(
                $(#[$method_doc])*
                fn $method($($args)*) -> $result;
            )*
        }

        impl $name for CooldownPorts<'_> {
            forward_methods!($(fn $method($($args)*) -> $result;)*);
        }
    };
}

cooldown_capabilities!(define_cooldown_capability);

macro_rules! legacy_methods {
    ($(#[$doc:meta])* pub trait $name:ident { $($methods:tt)* }) => {
        $($methods)*
    };
}

pub(super) use {cooldown_capabilities, legacy_methods, queue_capabilities};
