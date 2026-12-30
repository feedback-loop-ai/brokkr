//! Storage-port facade ([`EngineStore`]) and optimistic head-fence state
//! ([`JournalFence`]) for [`super::Engine`] (`#1455` Slice 2B + `#288`,
//! decision 0135).
//!
//! [`EngineStore`] decouples [`super::Engine`] from concrete monolithic SQLite
//! [`Store`] lock-in: default monolithic SQLite (`sqlite:<path>` / `--db`)
//! routes ordinary appends through [`Journal::append_if_head`] /
//! [`Journal::append_event`] over [`OwnedSqlitePorts`] (O(1) bounded
//! `Journal::append_checked` + persistent incremental `CarriedCache`), while
//! local-split (`fs:<dir>`), PostgreSQL (`postgres://`), and test ports run
//! over [`DynJournal`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_core::summary::Account;
use brokkr_core::Held;
use brokkr_store::ports::{
    has_wait_event, ClaimLease, CooldownPorts, CooldownStore, CoordinationStore, DynJournal,
    EventLog, Journal, NewEvent, OwnedSqlitePorts, ProbeHolds, ProjectionStore, ProviderLifts,
};
use brokkr_store::{
    claim_stands, Chain, Claim, Cooldown, CooldownAggregate, CooldownAppend, CooldownRound,
    Cooling, EffectLifts, EntryId, Generation, HeldProbe, Landed, LiftGrant, ProbeHold,
    RoundAppend, Rows, Store, StoreError,
};
use serde_json::Value;
use time::OffsetDateTime;

/// Causal chain and optimistic head fence owned by [`super::Engine`]
/// (decision 0029; `#288`).
#[derive(Debug, Default)]
pub(super) struct JournalFence {
    /// The `event_id` every append chains to as `causation_id`, refreshed to
    /// the journal head each drive turn and to each appended event.
    pub(super) current_cause: Option<String>,
    /// The `(seq, event_hash)` head the next fenced append must still find;
    /// `None` while an attempt is in flight.
    pub(super) head: Option<(u64, String)>,
}

impl JournalFence {
    /// Arm the causal link and optimistic head fence from the folded stream tip.
    pub(super) fn arm_from(&mut self, events: &[EventEnvelope]) {
        (self.current_cause, self.head) = super::fence::tip_of(events);
    }

    /// Advance the causal link to `envelope` and update the fence (disarming
    /// on `effect/started` for the duration of the in-flight attempt).
    pub(super) fn advance(&mut self, envelope: &EventEnvelope, event_type: EventType) {
        self.current_cause = Some(envelope.event_id.clone());
        self.head = self
            .head
            .take()
            .filter(|_| event_type != EventType::EffectStarted)
            .map(|_| (envelope.seq, envelope.event_hash.clone()));
    }
}

/// Backend-agnostic journal handle held by [`super::Engine`].
pub struct EngineStore {
    inner: Backend,
}

enum Backend {
    Sqlite(Box<OwnedSqlitePorts>),
    Ports {
        journal: DynJournal,
        local_path: Option<PathBuf>,
    },
}

pub(crate) fn now_rfc3339() -> String {
    format_rfc3339(OffsetDateTime::now_utc())
}

fn format_rfc3339(at: OffsetDateTime) -> String {
    at.format(&time::format_description::well_known::Rfc3339)
        .expect("UTC clock formats as RFC 3339")
}

/// Parameters for one checked port append (decision 0071 ruling 10).
pub(crate) struct AppendAsk<'a> {
    pub(crate) run_id: &'a str,
    pub(crate) expected_head: Option<(u64, &'a str)>,
    pub(crate) event_type: EventType,
    pub(crate) payload: Value,
    pub(crate) causation_id: Option<&'a str>,
    pub(crate) attempt_id: Option<&'a str>,
}

/// Queue-claim fence carried into [`EngineStore::start_run`].
pub(crate) enum StartClaim<'a> {
    Sqlite(Claim, Generation, &'a str),
    Port {
        entry: EntryId,
        worker: &'a str,
        generation: Generation,
    },
}

/// Parameters for one fenced engine append with optional cooldown start-clear
/// check or post-attempt cooldown rows (decision 0071 ruling 10).
pub(crate) struct FencedAppendAsk<'a> {
    pub(crate) run_id: &'a str,
    pub(crate) expected_head: Option<(u64, &'a str)>,
    pub(crate) event_type: EventType,
    pub(crate) payload: &'a Value,
    pub(crate) causation_id: Option<&'a str>,
    pub(crate) attempt_id: Option<&'a str>,
    pub(crate) clear_at: Option<OffsetDateTime>,
    pub(crate) routes: &'a [(&'a str, &'a str)],
    pub(crate) cooling: &'a [Cooling],
}

fn append_via_journal<E: EventLog, P: ProjectionStore, C: CoordinationStore>(
    journal: &Journal<E, P, C>,
    ask: AppendAsk<'_>,
    ts: &str,
) -> Result<EventEnvelope, StoreError> {
    let event = NewEvent {
        event_type: ask.event_type,
        payload: ask.payload,
        causation_id: ask.causation_id,
        attempt_id: ask.attempt_id,
        ts,
    };
    match ask.expected_head {
        Some(head) => journal.append_if_head(ask.run_id, head, event),
        None => journal.append_event(ask.run_id, event),
    }
}

impl EngineStore {
    /// Wrap a monolithic SQLite [`Store`] in an [`EngineStore`] backed by
    /// [`OwnedSqlitePorts`].
    pub(crate) fn sqlite(store: Store) -> Self {
        Self {
            inner: Backend::Sqlite(Box::new(OwnedSqlitePorts::new(store))),
        }
    }

    /// Wrap a decoupled [`DynJournal`] (`fs:<dir>`, `postgres://`, or test
    /// ports) with an optional local filesystem root for run locks and `ship`
    /// context.
    pub(crate) fn ports(journal: DynJournal, local_path: Option<PathBuf>) -> Self {
        Self {
            inner: Backend::Ports {
                journal,
                local_path,
            },
        }
    }

    pub(crate) fn ports_journal(&self) -> Option<&DynJournal> {
        match &self.inner {
            Backend::Sqlite(_) => None,
            Backend::Ports { journal, .. } => Some(journal),
        }
    }

    /// Load and verify `run_id`'s full event stream from sequence 1.
    pub fn load(&self, run_id: &str) -> Result<Vec<EventEnvelope>, StoreError> {
        match &self.inner {
            Backend::Sqlite(owned) => owned.journal().load_verified(run_id),
            Backend::Ports { journal, .. } => journal.load_verified(run_id),
        }
    }

    /// Load and verify only the events appended after `(seq, hash)`.
    pub fn load_after(
        &self,
        run_id: &str,
        seq: u64,
        hash: &str,
    ) -> Result<Vec<EventEnvelope>, StoreError> {
        match &self.inner {
            Backend::Sqlite(owned) => owned.store().load_after(run_id, seq, hash),
            Backend::Ports { journal, .. } => journal.load_after(run_id, seq, hash),
        }
    }

    /// Read the immutable manifest recorded for `run_id`.
    pub fn manifest(&self, run_id: &str) -> Result<Value, StoreError> {
        match &self.inner {
            Backend::Sqlite(owned) => owned.journal().manifest(run_id),
            Backend::Ports { journal, .. } => journal.manifest(run_id),
        }
    }

    /// Return the current `(seq, event_hash)` head of `run_id`.
    pub(crate) fn head(&self, run_id: &str) -> Result<(u64, String), StoreError> {
        match &self.inner {
            Backend::Sqlite(owned) => owned.journal().head(run_id),
            Backend::Ports { journal, .. } => journal.head(run_id),
        }
    }

    /// List known runs from projections as `(run_id, feature, created_at)`.
    pub fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
        match &self.inner {
            Backend::Sqlite(owned) => owned.journal().list_runs(),
            Backend::Ports { journal, .. } => journal.list_runs(),
        }
    }

    /// Export `run_id`'s verified event stream as canonical NDJSON.
    pub fn export_ndjson(&self, run_id: &str) -> Result<String, StoreError> {
        match &self.inner {
            Backend::Sqlite(owned) => owned.journal().export_ndjson(run_id),
            Backend::Ports { journal, .. } => journal.export_ndjson(run_id),
        }
    }

    /// Create `run_id` and append its initial `run/started` event, running
    /// SQLite's local-origin and queue-claim fence when backed by SQLite and
    /// enforcing the port claim lease fence before atomic [`Journal::start_run`]
    /// on decoupled ports.
    pub(crate) fn start_run(
        &mut self,
        run_id: &str,
        feature: &str,
        recipe: &str,
        manifest: &Value,
        started: Value,
        claim: Option<StartClaim<'_>>,
    ) -> Result<(), StoreError> {
        match &mut self.inner {
            Backend::Sqlite(owned) => {
                let mut fence = match claim {
                    Some(StartClaim::Sqlite(c, g, digest)) => Some(claim_stands(c, g, digest)),
                    _ => None,
                };
                let fence = fence.as_mut().map(|f| f as _);
                owned
                    .store_mut()
                    .start_run(run_id, feature, recipe, manifest, started, fence)
                    .map(drop)
            }
            Backend::Ports { journal, .. } => {
                let ts = now_rfc3339();
                let event = NewEvent {
                    event_type: EventType::RunStarted,
                    payload: started,
                    causation_id: None,
                    attempt_id: None,
                    ts: &ts,
                };
                match claim {
                    Some(StartClaim::Port {
                        entry,
                        worker,
                        generation,
                    }) => journal
                        .start_run_fenced(
                            run_id,
                            manifest,
                            event,
                            ClaimLease {
                                entry,
                                worker,
                                generation,
                            },
                        )
                        .map(drop),
                    _ => journal.start_run(run_id, manifest, event).map(drop),
                }
            }
        }
    }

    /// Seal and append one event: single-transaction atomic on monolithic SQLite
    /// (decision 0089 ruling 3) and bounded O(1) [`Journal::append_if_head`] /
    /// [`Journal::append_event`] on decoupled ports.
    pub(crate) fn append_checked(
        &mut self,
        ask: AppendAsk<'_>,
    ) -> Result<EventEnvelope, StoreError> {
        let ts = now_rfc3339();
        match &mut self.inner {
            Backend::Sqlite(owned) => {
                let cause = ask.causation_id.map(str::to_owned);
                let attempt = ask.attempt_id.map(str::to_owned);
                match ask.expected_head {
                    Some((seq, hash)) => owned.store_mut().append_next_if_head(
                        ask.run_id,
                        seq,
                        hash,
                        ask.event_type,
                        ask.payload,
                        cause,
                        attempt,
                    ),
                    None => owned.store_mut().append_next(
                        ask.run_id,
                        ask.event_type,
                        ask.payload,
                        cause,
                        attempt,
                    ),
                }
            }
            Backend::Ports { journal, .. } => append_via_journal(journal, ask, &ts),
        }
    }

    /// Append one fenced or unfenced engine event: single-transaction atomic on
    /// monolithic SQLite (event + summary projection + cooldowns, decision 0089
    /// ruling 3), and route-cooldown fenced via `CoordinationStore::append_clear_fenced`
    /// on decoupled ports. Post-append port cooldowns are applied separately by
    /// `Journal::apply_cooldowns` so contention retries never duplicate a
    /// committed terminal event.
    pub(crate) fn append_fenced(
        &mut self,
        ask: &FencedAppendAsk<'_>,
    ) -> Result<Landed, StoreError> {
        let ts = now_rfc3339();
        match &mut self.inner {
            Backend::Sqlite(owned) => {
                if let Some(now) = ask.clear_at {
                    return owned.store_mut().append_clear(
                        sqlite_cooldown_append(ask),
                        ask.routes,
                        now,
                    );
                }
                owned
                    .store_mut()
                    .append_with_cooldowns(sqlite_cooldown_append(ask), ask.cooling)
            }
            Backend::Ports { journal, .. } => {
                let prev = match ask.expected_head {
                    Some((seq, hash)) => (seq, hash.to_string()),
                    None => journal.head(ask.run_id)?,
                };
                let appended = if let Some(now) = ask.clear_at {
                    journal.append_clear_fenced(ask.run_id, ask.routes, now, &mut || {
                        append_via_journal(journal, checked_ask(ask), &ts)
                    })
                } else {
                    append_via_journal(journal, checked_ask(ask), &ts)
                };
                match appended {
                    Ok(envelope) => Ok(Landed {
                        envelope,
                        held_rows: 0,
                    }),
                    Err(lag @ StoreError::ProjectionLag { .. }) => {
                        recover_lagged_cooldowns(journal, ask, prev);
                        Err(lag)
                    }
                    Err(err) => Err(err),
                }
            }
        }
    }

    /// Idempotently recover any pending cooldown rows from already-committed
    /// port events (handles a crash between event-log commit and
    /// `apply_cooldowns`).
    pub(crate) fn sync_run_cooldowns(
        &self,
        run_id: &str,
        events: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        match &self.inner {
            Backend::Sqlite(_) => Ok(()),
            Backend::Ports { journal, .. } => {
                if !has_wait_event(events) {
                    return Ok(());
                }
                journal.apply_cooldowns(run_id, events)?;
                let through = events.last().map_or(0, |e| e.seq);
                journal
                    .coordination()
                    .clear_cooldown_pending(run_id, through)
            }
        }
    }

    /// Append a batch of checkpoints (`effect/checkpointed`), preserving
    /// SQLite's non-waiting / partial-chain semantics on monolith SQLite and
    /// routing through [`Journal::append_event`] on decoupled ports.
    pub(crate) fn append_chain_mode<T>(
        &mut self,
        wait: bool,
        run_id: &str,
        event_type: EventType,
        rows: Rows<'_, T>,
        causation_id: Option<String>,
        attempt_id: Option<String>,
    ) -> Result<Chain, StoreError> {
        match &mut self.inner {
            Backend::Sqlite(owned) => {
                if wait {
                    owned.store_mut().append_chain(
                        run_id,
                        event_type,
                        rows,
                        causation_id,
                        attempt_id,
                    )
                } else {
                    owned.store_mut().append_chain_without_waiting(
                        run_id,
                        event_type,
                        rows,
                        causation_id,
                        attempt_id,
                    )
                }
            }
            Backend::Ports { journal, .. } => {
                let mut landed = Vec::with_capacity(rows.rows.len());
                let mut cause = causation_id;
                let mut refused = None;
                for item in rows.rows {
                    let payload = (rows.payload)(item);
                    let ts = now_rfc3339();
                    let ask = AppendAsk {
                        run_id,
                        expected_head: None,
                        event_type,
                        payload,
                        causation_id: cause.as_deref(),
                        attempt_id: attempt_id.as_deref(),
                    };
                    match append_via_journal(journal, ask, &ts) {
                        Ok(env) => {
                            cause = Some(env.event_id.clone());
                            landed.push(env);
                        }
                        Err(StoreError::SeatRecord(err)) => {
                            refused = Some(err);
                            break;
                        }
                        Err(err) => return Err(err),
                    }
                }
                Ok(Chain {
                    appended: landed,
                    refused,
                })
            }
        }
    }

    /// Commit the member command and its disposition at the same head.
    pub(super) fn append_member_retry(
        &mut self,
        run_id: &str,
        expected_head: (u64, &str),
        pair: &[EventEnvelope; 2],
    ) -> Result<(), StoreError> {
        match &mut self.inner {
            Backend::Sqlite(owned) => owned.append_pair_if_head(run_id, expected_head, pair),
            Backend::Ports { journal, .. } => {
                journal.append_envelopes_if_head(run_id, expected_head, pair)
            }
        }
    }

    /// Atomically append a batch of events of `event_type` fenced on
    /// `expected_head` (decision 0029, decision 0147).
    pub(crate) fn append_envelopes_if_head(
        &mut self,
        run_id: &str,
        expected_head: Option<(u64, &str)>,
        (event_type, payloads): (EventType, &[Value]),
        causation_id: Option<String>,
    ) -> Result<Vec<EventEnvelope>, StoreError> {
        match &mut self.inner {
            Backend::Sqlite(owned) => owned.store_mut().append_envelopes_if_head(
                run_id,
                expected_head,
                event_type,
                payloads,
                causation_id,
            ),
            Backend::Ports { journal, .. } => {
                let (mut seq, mut prev_hash) = match expected_head {
                    Some((seq, hash)) => (seq, hash.to_string()),
                    None => journal.event_log().head(run_id)?,
                };
                let (head_seq, head_hash) = (seq, prev_hash.clone());
                let ts = now_rfc3339();
                let mut cause = causation_id;
                let mut envelopes = Vec::with_capacity(payloads.len());
                for payload in payloads {
                    seq += 1;
                    let env = NewEvent {
                        event_type,
                        payload: payload.clone(),
                        causation_id: cause.as_deref(),
                        attempt_id: None,
                        ts: &ts,
                    }
                    .seal(
                        run_id,
                        seq,
                        uuid::Uuid::new_v4().to_string(),
                        &prev_hash,
                    );
                    prev_hash = env.event_hash.clone();
                    cause = Some(env.event_id.clone());
                    envelopes.push(env);
                }
                journal.append_envelopes_if_head(run_id, (head_seq, &head_hash), &envelopes)?;
                Ok(envelopes)
            }
        }
    }

    /// Seed the incremental projection cache from a folded [`Account`].
    pub(crate) fn carry(&mut self, account: Account) {
        if let Backend::Sqlite(owned) = &mut self.inner {
            owned.carry(account);
        }
    }

    /// Optional local filesystem path for this backend (`Some(db)` for SQLite,
    /// `Some(dir)` for `fs:<dir>`, `None` for remote backends like PostgreSQL).
    pub(crate) fn local_path(&self) -> Option<&Path> {
        match &self.inner {
            Backend::Sqlite(owned) => Some(owned.store().path()),
            Backend::Ports { local_path, .. } => local_path.as_deref(),
        }
    }

    /// Optional host fingerprint recorded in run locks on SQLite.
    pub(crate) fn host_fingerprint(&self) -> Option<String> {
        match &self.inner {
            Backend::Sqlite(owned) => owned.store().host_fingerprint(),
            Backend::Ports { .. } => None,
        }
    }

    /// Whether `run_id` records this machine and account as where it is
    /// driven from (decision 0030 ruling 4), on every backend (decision 0183
    /// ruling 2). A run with no recorded origin, a recorded origin that is
    /// not this host's, and a backend that keeps none all answer `false`.
    pub(crate) fn started_here(&self, run_id: &str) -> Result<bool, StoreError> {
        match &self.inner {
            Backend::Sqlite(owned) => owned.store().started_here(run_id),
            Backend::Ports { journal, .. } => journal.started_here(run_id),
        }
    }

    /// Record an unboxed seat scratch tree root (decision 0104).
    pub(crate) fn record_seat_tree(
        &mut self,
        run_id: &str,
        effect_id: &str,
        attempt_id: &str,
        root: &Path,
    ) -> Result<(), StoreError> {
        match &mut self.inner {
            Backend::Sqlite(owned) => owned
                .store_mut()
                .record_seat_tree(run_id, effect_id, attempt_id, root)
                .map(drop),
            Backend::Ports { .. } => Ok(()),
        }
    }

    /// Monotonic journal change watermark used by cooldown waits.
    pub(crate) fn high_water(&self, run_id: &str) -> Result<i64, StoreError> {
        match &self.inner {
            Backend::Sqlite(owned) => owned.store().high_water(),
            Backend::Ports { journal, .. } => Ok(journal.head(run_id)?.0 as i64),
        }
    }

    /// Cooldown-lift watermark on SQLite and decoupled coordination stores.
    pub(crate) fn lift_high_water(&self) -> Option<i64> {
        match &self.inner {
            Backend::Sqlite(owned) => owned.store().lift_high_water().ok(),
            Backend::Ports { journal, .. } => CooldownPorts::new(journal.coordination())
                .lift_high_water()
                .ok()
                .flatten(),
        }
    }

    /// Active cooldown aggregate for `(provider, route)` at `now`, computed
    /// from `CooldownStore::active_cooldowns` on decoupled ports so
    /// cooldown enforcement never fails open.
    pub(crate) fn cooldown(
        &self,
        provider: &str,
        route: &str,
        now: OffsetDateTime,
    ) -> Result<Option<CooldownAggregate>, StoreError> {
        match &self.inner {
            Backend::Sqlite(owned) => owned.store().cooldown(provider, route, now),
            Backend::Ports { journal, .. } => {
                let _ = journal.sync_pending_cooldowns()?;
                port_cooldown_aggregate(
                    &CooldownPorts::new(journal.coordination()),
                    provider,
                    route,
                    now,
                )
            }
        }
    }

    /// Cooldown probe rounds recorded for `(run_id, event_seq, site)`.
    pub(crate) fn cooldown_rounds(
        &self,
        run_id: &str,
        event_seq: u64,
        site: &str,
    ) -> Result<Vec<Cooldown>, StoreError> {
        match &self.inner {
            Backend::Sqlite(owned) => owned.store().cooldown_rounds(run_id, event_seq, site),
            Backend::Ports { journal, .. } => {
                CooldownPorts::new(journal.coordination()).cooldown_rounds(run_id, event_seq, site)
            }
        }
    }

    /// Held cooldown round kinds recorded for `(run_id, event_seq, site)`.
    pub(crate) fn cooldown_held_rounds(
        &self,
        run_id: &str,
        event_seq: u64,
        site: &str,
    ) -> Result<BTreeMap<u64, Held>, StoreError> {
        match &self.inner {
            Backend::Sqlite(owned) => owned.store().cooldown_held_rounds(run_id, event_seq, site),
            Backend::Ports { journal, .. } => CooldownPorts::new(journal.coordination())
                .cooldown_held_rounds(run_id, event_seq, site),
        }
    }

    /// Unconsumed and answered operator cooldown-lift grants for `(run_id, effect_id)`.
    pub(crate) fn effect_lifts(
        &self,
        run_id: &str,
        effect_id: &str,
    ) -> Result<EffectLifts, StoreError> {
        match &self.inner {
            Backend::Sqlite(owned) => owned.store().effect_lifts(run_id, effect_id),
            Backend::Ports { journal, .. } => {
                CooldownPorts::new(journal.coordination()).effect_lifts(run_id, effect_id)
            }
        }
    }

    /// Persist a cooldown probe round (plain or held) across SQLite and
    /// decoupled coordination stores (failing closed with [`RoundAppend::NoTable`]
    /// where a backend cannot persist rounds).
    pub(crate) fn append_round(
        &mut self,
        row: CooldownRound<'_>,
        held: Option<Held>,
    ) -> Result<RoundAppend, StoreError> {
        match &mut self.inner {
            Backend::Sqlite(owned) => match held {
                Some(kind) => owned.store_mut().append_held_round(row, kind),
                None => owned.store_mut().append_cooldown_round(row),
            },
            Backend::Ports { journal, .. } => {
                CooldownPorts::new(journal.coordination()).append_round(row, held)
            }
        }
    }

    /// Acquire a durable probe hold across SQLite and decoupled coordination
    /// stores (never silently skipping holds).
    pub(crate) fn hold_probe_mode(
        &mut self,
        hold: &ProbeHold<'_>,
        grant: Option<&LiftGrant>,
        now: OffsetDateTime,
    ) -> Result<HeldProbe, StoreError> {
        match &mut self.inner {
            Backend::Sqlite(owned) => match grant {
                Some(grant) => owned.store_mut().hold_lifted_probe(hold, grant, now),
                None => owned.store_mut().hold_probe(hold, now),
            },
            Backend::Ports { journal, .. } => {
                CooldownPorts::new(journal.coordination()).hold_probe(hold, grant, now)
            }
        }
    }

    /// Answer or end a held cooldown probe.
    pub(crate) fn end_probe(
        &mut self,
        held: Option<HeldProbe>,
        answered: bool,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        match &mut self.inner {
            Backend::Sqlite(owned) => match (held, answered) {
                (Some(held), true) => owned.store_mut().answer_probe_hold(held, now).map(drop),
                (held, _) => owned
                    .store_mut()
                    .end_probe_hold(held.map(|h| h.hold()), now),
            },
            Backend::Ports { journal, .. } => {
                CooldownPorts::new(journal.coordination()).end_probe(held, answered, now)
            }
        }
    }

    /// Reap through the same coordination backend that acquired the hold.
    pub(in crate::engine) fn probe_holds(&self) -> impl ProbeHolds + '_ {
        match &self.inner {
            Backend::Sqlite(owned) => CooldownPorts::new(owned.as_ref()),
            Backend::Ports { journal, .. } => CooldownPorts::new(journal.coordination()),
        }
    }

    /// Borrow the underlying monolithic SQLite [`Store`], if this engine runs
    /// on SQLite.
    pub(crate) fn as_sqlite(&self) -> Option<&Store> {
        match &self.inner {
            Backend::Sqlite(owned) => Some(owned.store()),
            Backend::Ports { .. } => None,
        }
    }

    /// Mutably borrow the underlying monolithic SQLite [`Store`], if this engine
    /// runs on SQLite. Retained for compatibility with callers of SQLite-only
    /// verbs. New engine operations should use the journal facade (#1813).
    pub fn as_sqlite_mut(&mut self) -> Option<&mut Store> {
        match &mut self.inner {
            Backend::Sqlite(owned) => Some(owned.store_mut()),
            Backend::Ports { .. } => None,
        }
    }

    /// Unwrap the underlying monolithic SQLite [`Store`], if this engine runs
    /// on SQLite.
    #[cfg(test)]
    pub(crate) fn into_sqlite(self) -> Option<Store> {
        match self.inner {
            Backend::Sqlite(owned) => Some(owned.into_store()),
            Backend::Ports { .. } => None,
        }
    }
}

fn sqlite_cooldown_append<'a>(ask: &'a FencedAppendAsk<'a>) -> CooldownAppend<'a> {
    CooldownAppend {
        run_id: ask.run_id,
        fenced: ask.expected_head,
        event_type: ask.event_type,
        payload: ask.payload.clone(),
        causation_id: ask.causation_id.map(str::to_owned),
        attempt_id: ask.attempt_id.map(str::to_owned),
    }
}

fn recover_lagged_cooldowns(journal: &DynJournal, ask: &FencedAppendAsk<'_>, prev: (u64, String)) {
    if ask.cooling.is_empty() {
        return;
    }
    if let Ok(committed) = journal.load_after(ask.run_id, prev.0, &prev.1) {
        if journal.apply_cooldowns(ask.run_id, &committed).is_ok() {
            if let Some(last) = committed.last() {
                let _ = journal
                    .coordination()
                    .clear_cooldown_pending(ask.run_id, last.seq);
            }
        }
    }
}

fn checked_ask<'a>(ask: &'a FencedAppendAsk<'a>) -> AppendAsk<'a> {
    AppendAsk {
        run_id: ask.run_id,
        expected_head: ask.expected_head,
        event_type: ask.event_type,
        payload: ask.payload.clone(),
        causation_id: ask.causation_id,
        attempt_id: ask.attempt_id,
    }
}

#[cfg(test)]
impl std::ops::Deref for EngineStore {
    type Target = Store;

    fn deref(&self) -> &Self::Target {
        self.as_sqlite()
            .expect("SQLite test helper called on non-SQLite EngineStore")
    }
}

#[cfg(test)]
impl std::ops::DerefMut for EngineStore {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.as_sqlite_mut()
            .expect("SQLite test helper called on non-SQLite EngineStore")
    }
}

#[cfg(test)]
mod tests;

/// Compute the active [`CooldownAggregate`] for `(provider, route)` at `now`
/// over a cooldown store (shared by `EngineStore::cooldown` and port lift
/// planning; decision 0071 ruling 5).
pub(crate) fn port_cooldown_aggregate(
    cooldowns: &dyn CooldownStore,
    provider: &str,
    route: &str,
    now: OffsetDateTime,
) -> Result<Option<CooldownAggregate>, StoreError> {
    let active = cooldowns.active_cooldowns(&format_rfc3339(now))?;
    Ok(active
        .iter()
        .filter(|row| row.provider == provider && row.route == route)
        .fold(None, |held, row| Some(CooldownAggregate::joined(held, row))))
}
