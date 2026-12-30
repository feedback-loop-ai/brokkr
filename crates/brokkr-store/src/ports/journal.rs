//! Backend-agnostic [`Journal`] domain facade (decision 0128 ruling 2).
//!
//! Owns hash-chain continuity, optimistic `expected_head` fencing,
//! post-terminal refusal, `seat_record` schema validation, canonical NDJSON
//! export/import, and projection reindexing once across every storage backend.

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::{
    verify_chain_after, ChainError, EventEnvelope, EventType, EVENT_SCHEMA_VERSION,
};
use serde_json::Value;

use crate::{import, origin, seat_record, ImportError, StoreError, VerifyError};

use super::{
    append_ops::AppendState, catch_up_runs, has_wait_event, keeping::Keeping, ClaimLease,
    ClearAppend, CooldownApply, CooldownLockCheck, CooldownPorts, CooldownStore, CoordinationStore,
    EventLog, PortLock, ProjectionStore, QueueClaims, QueuePorts, RunStarter,
};

struct PendingWaitAppend {
    _lock: Option<PortLock>,
    writer_id: String,
    target_seq: u64,
}

/// Owned, `Send` type-erased [`Journal`] composing boxed persistence seams so
/// runtime callers (`Engine`, `launch`, `dispatch`) can accept any storage
/// backend (`sqlite:`, `fs:`, `postgres://`, or test ports) without coupling
/// to concrete backend crates (decision 0128 ruling 1, decision 0131 R5–R6).
pub type DynJournal = Journal<
    Box<dyn EventLog + Send>,
    Box<dyn ProjectionStore + Send>,
    Box<dyn CoordinationStore + Send>,
>;

/// Event fields sealed by [`Journal::append_event`] and
/// [`Journal::append_if_head`].
pub struct NewEvent<'a> {
    pub event_type: EventType,
    pub payload: Value,
    pub causation_id: Option<&'a str>,
    pub attempt_id: Option<&'a str>,
    pub ts: &'a str,
}

impl NewEvent<'_> {
    /// Seal this event into a hash-chained [`EventEnvelope`].
    pub fn seal(
        self,
        run_id: &str,
        seq: u64,
        event_id: String,
        previous_hash: &str,
    ) -> EventEnvelope {
        EventEnvelope {
            run_id: run_id.to_string(),
            seq,
            event_id,
            event_schema_version: EVENT_SCHEMA_VERSION,
            event_type: self.event_type,
            payload: self.payload,
            causation_id: self.causation_id.map(str::to_owned),
            correlation_id: run_id.to_string(),
            attempt_id: self.attempt_id.map(str::to_owned),
            recorded_at: self.ts.to_string(),
            previous_hash: previous_hash.to_string(),
            event_hash: String::new(),
        }
        .sealed()
    }
}

/// Backend-agnostic journal facade composing an [`EventLog`], a
/// [`ProjectionStore`], and a [`CoordinationStore`] (decision 0128 ruling 2).
pub struct Journal<E, P, C> {
    event_log: E,
    projections: P,
    coordination: C,
    keeping: Keeping,
}

impl<E, P, C> Journal<E, P, C> {
    /// Borrow the underlying event-log port.
    pub fn event_log(&self) -> &E {
        &self.event_log
    }

    /// Borrow the underlying projection-store port.
    pub fn projections(&self) -> &P {
        &self.projections
    }

    /// Borrow the underlying coordination-store port.
    pub fn coordination(&self) -> &C {
        &self.coordination
    }
}

impl<E: EventLog, P: ProjectionStore, C: CoordinationStore> Journal<E, P, C> {
    /// Compose a journal facade over concrete storage port implementations,
    /// refusing mixed PostgreSQL store handles with
    /// [`crate::TopologyRefusal::MixedStoreHandles`].
    pub fn new(event_log: E, projections: P, coordination: C) -> Result<Self, StoreError> {
        super::PortStoreIdentity::check_composition(
            event_log.store_identity(),
            projections.store_identity(),
            coordination.store_identity(),
        )?;
        Ok(Self {
            event_log,
            projections,
            coordination,
            keeping: Keeping::default(),
        })
    }
    /// Admit a new run id, validate its manifest shape, and persist it in the
    /// event log.
    pub fn create_run(&self, run_id: &str, manifest: &Value) -> Result<(), StoreError> {
        import::recordable(run_id)?;
        super::validate_manifest(run_id, manifest)?;
        self.event_log.create_run(run_id, manifest)
    }

    /// Atomically create `run_id` with `manifest` and persist its sealed
    /// initial `run/started` envelope at `(0, ZERO_HASH)`, then project it so
    /// a crash cannot leave an unstarted zero-event run blocking retry. The
    /// caller drives the run, so this process's fingerprint is recorded as
    /// its origin (decision 0183 ruling 1).
    pub fn start_run(
        &self,
        run_id: &str,
        manifest: &Value,
        started: NewEvent<'_>,
    ) -> Result<EventEnvelope, StoreError> {
        import::recordable(run_id)?;
        super::validate_manifest(run_id, manifest)?;
        let envelope = started.seal(run_id, 1, uuid::Uuid::new_v4().to_string(), ZERO_HASH);
        let batch = std::slice::from_ref(&envelope);
        self.create_started(run_id, manifest, batch, None)?;
        self.apply_appended_batch(run_id, manifest, batch)?;
        Ok(envelope)
    }

    /// Create `run_id` in the event log as this process starts it: under
    /// `lease` when the queue handed one, and from this machine and account
    /// (decision 0183 ruling 1). The fingerprint is asked before the
    /// backend's unit of work, never inside it (#354).
    fn create_started(
        &self,
        run_id: &str,
        manifest: &Value,
        batch: &[EventEnvelope],
        lease: Option<ClaimLease<'_>>,
    ) -> Result<(), StoreError> {
        let origin = origin::local_host();
        let starter = RunStarter {
            lease,
            origin: origin.as_deref(),
        };
        self.event_log
            .create_run_from(run_id, manifest, batch, starter)
    }

    /// Is `run_id` still being driven from where it started: the same
    /// machine, the same account (decision 0030 ruling 4)? The one answer
    /// for every port backend (decision 0183 ruling 2): the origin this
    /// journal's event log recorded when [`Journal::start_run`] or
    /// [`Journal::start_run_fenced`] created the run, against this
    /// process's own fingerprint. `false` for a run with no recorded
    /// origin and for an installation that cannot place itself, exactly as
    /// [`crate::Store::started_here`] answers on monolithic SQLite.
    pub fn started_here(&self, run_id: &str) -> Result<bool, StoreError> {
        self.started_under(run_id, origin::local_host())
    }

    /// [`Journal::started_here`] against a given fingerprint, so a test on
    /// a machine that knows who it is reaches the answer of one that does
    /// not.
    pub(super) fn started_under(
        &self,
        run_id: &str,
        local: Option<String>,
    ) -> Result<bool, StoreError> {
        let recorded = self.event_log.run_origin_host(run_id)?;
        Ok(origin::same_origin(recorded.as_deref(), local.as_deref()))
    }

    /// Atomically create `run_id` with `manifest` and its initial `run/started`
    /// envelope while fencing against queue claim `lease` (single-transaction
    /// `SELECT ... FOR UPDATE` on PostgreSQL; lease check + atomic creation on
    /// decoupled stores; decision 0148).
    pub fn start_run_fenced(
        &self,
        run_id: &str,
        manifest: &Value,
        started: NewEvent<'_>,
        lease: ClaimLease<'_>,
    ) -> Result<EventEnvelope, StoreError> {
        import::recordable(run_id)?;
        super::validate_manifest(run_id, manifest)?;
        if !QueuePorts::new(&self.coordination).claim_lease_stands(
            lease.entry,
            lease.worker,
            lease.generation,
        )? {
            return Err(crate::QueueRefusal::Superseded(lease.generation).into());
        }
        let envelope = started.seal(run_id, 1, uuid::Uuid::new_v4().to_string(), ZERO_HASH);
        let batch = std::slice::from_ref(&envelope);
        self.create_started(run_id, manifest, batch, Some(lease))?;
        self.apply_appended_batch(run_id, manifest, batch)?;
        Ok(envelope)
    }

    /// Read the current head of `run_id`, seal a hash-chained event onto it,
    /// enforce post-terminal and seat-record gates, append under the head
    /// fence, and update projections.
    pub fn append_event(
        &self,
        run_id: &str,
        event: NewEvent<'_>,
    ) -> Result<EventEnvelope, StoreError> {
        let (seq, hash) = self.event_log.head(run_id)?;
        self.append_checked(run_id, (seq, &hash), event)
    }

    /// Seal and append an event onto `run_id` only while its head matches
    /// `expected_head`, refusing a moved head with [`StoreError::HeadMoved`].
    pub fn append_if_head(
        &self,
        run_id: &str,
        expected_head: (u64, &str),
        event: NewEvent<'_>,
    ) -> Result<EventEnvelope, StoreError> {
        self.append_checked(run_id, expected_head, event)
    }

    /// Atomically append a pre-sealed batch of envelopes onto `run_id` only
    /// while its head matches `expected_head`, and update projections.
    pub fn append_envelopes_if_head(
        &self,
        run_id: &str,
        expected_head: (u64, &str),
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        let manifest = self.event_log.manifest(run_id)?;
        self.append_batch_with_cooldown_fence(run_id, expected_head, envelopes)?;
        if !envelopes.is_empty() {
            self.apply_appended_batch(run_id, &manifest, envelopes)?;
        }
        Ok(())
    }

    /// Load `run_id`'s full event stream from sequence 1 and verify hash-chain
    /// and run-id integrity.
    pub fn load_verified(&self, run_id: &str) -> Result<Vec<EventEnvelope>, StoreError> {
        let events = self.event_log.read_stream(run_id, 1)?;
        verify_chain_after(run_id, 0, ZERO_HASH, &events)?;
        Ok(events)
    }

    /// Load and verify only the events appended after `(after_seq, after_hash)`,
    /// refusing an unknown or mismatched head with [`StoreError::UnknownHead`].
    pub fn load_after(
        &self,
        run_id: &str,
        after_seq: u64,
        after_hash: &str,
    ) -> Result<Vec<EventEnvelope>, StoreError> {
        let from_seq = after_seq
            .checked_add(1)
            .ok_or(StoreError::UnknownHead { seq: after_seq })?;
        let suffix = self.event_log.read_stream(run_id, from_seq)?;
        if suffix.is_empty() {
            let (head_seq, head_hash) = self.event_log.head(run_id)?;
            if head_seq != after_seq || head_hash != after_hash {
                return Err(StoreError::UnknownHead { seq: after_seq });
            }
            return Ok(suffix);
        }
        verify_chain_after(run_id, after_seq, after_hash, &suffix)?;
        Ok(suffix)
    }

    /// Return the current `(seq, event_hash)` head of `run_id`.
    pub fn head(&self, run_id: &str) -> Result<(u64, String), StoreError> {
        self.event_log.head(run_id)
    }

    /// Read the immutable manifest recorded when `run_id` was created.
    pub fn manifest(&self, run_id: &str) -> Result<Value, StoreError> {
        self.event_log.manifest(run_id)
    }

    /// List known runs from projections as `(run_id, feature, created_at)`.
    pub fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
        self.projections.list_runs()
    }

    /// Derive and idempotently persist provider cooldowns from committed
    /// `envelopes` belonging to `run_id`.
    pub fn apply_cooldowns(
        &self,
        run_id: &str,
        envelopes: &[EventEnvelope],
    ) -> Result<u64, StoreError> {
        CooldownPorts::new(&self.coordination).apply_cooldowns(run_id, envelopes)
    }

    /// Derive and idempotently persist provider cooldowns from committed
    /// `envelopes`, returning newly inserted and active-held row counts.
    pub fn apply_cooldowns_counted(
        &self,
        run_id: &str,
        envelopes: &[EventEnvelope],
    ) -> Result<CooldownApply, StoreError> {
        CooldownPorts::new(&self.coordination).apply_cooldowns_counted(run_id, envelopes)
    }

    /// Catch up provider cooldowns and resolve pending writer markers.
    pub fn sync_pending_cooldowns(&self) -> Result<u64, StoreError> {
        CooldownPorts::new(&self.coordination)
            .sync_pending_cooldowns(&mut |peer, abandoned| self.load_pending(peer, abandoned))
    }

    /// Process only markers whose run subjects were checked by the caller.
    pub fn sync_pending_cooldowns_for(&self, runs: &[String]) -> Result<u64, StoreError> {
        CooldownPorts::new(&self.coordination)
            .sync_pending_cooldowns_for(Some(runs), &mut |peer, abandoned| {
                self.load_pending(peer, abandoned)
            })
    }

    fn load_pending(
        &self,
        run_id: &str,
        abandoned_target: Option<u64>,
    ) -> Result<Vec<EventEnvelope>, StoreError> {
        let events = self
            .event_log
            .read_pending_cooldown_stream(run_id, abandoned_target)?;
        verify_chain_after(run_id, 0, ZERO_HASH, &events)?;
        Ok(events)
    }

    /// Atomically re-sync pending peer cooldown markers inside the coordination
    /// fence, verify `routes` are clear at `now`, and invoke `append`.
    pub fn append_clear_fenced(
        &self,
        run_id: &str,
        routes: &[(&str, &str)],
        now: time::OffsetDateTime,
        append: ClearAppend<'_>,
    ) -> Result<EventEnvelope, StoreError> {
        self.coordination.append_fenced_checked(
            &self.event_log,
            (run_id, routes, now),
            &mut |peer, abandoned| self.load_pending(peer, abandoned),
            CooldownLockCheck::Available,
            append,
        )
    }

    /// Export `run_id`'s verified stream as canonical NDJSON after validating
    /// every seat record.
    pub fn export_ndjson(&self, run_id: &str) -> Result<String, StoreError> {
        let events = self.load_verified(run_id)?;
        seat_record::validate_events(&events)?;
        super::format_canonical_ndjson(&events)
    }

    /// Verify and adopt an exported NDJSON stream under all adoption gates,
    /// persist the run and its verified envelopes atomically using the
    /// hash-attested manifest from `run/started`, and apply them to
    /// projections. Returns the number of imported events.
    ///
    /// If the [`EventLog`] commits the verified import and updating projections
    /// then fails, this returns `ImportError::Store(StoreError::ProjectionLag { .. })`.
    /// That error means the import is already durable in the [`EventLog`];
    /// recover with [`Journal::reindex`] rather than retrying `import_ndjson`
    /// (a retry would be refused with [`ImportError::Collision`]).
    pub fn import_ndjson(
        &self,
        run_id: &str,
        manifest: &Value,
        ndjson: &str,
    ) -> Result<u64, ImportError> {
        import::admit_run_id(run_id)?;
        if is_redacted(manifest) {
            return Err(ImportError::Redacted(run_id.to_string()));
        }
        let (events, state) = import::verified_events(ndjson)?;
        if events[0].run_id != run_id {
            return Err(ImportError::Verify(VerifyError::Chain(
                ChainError::ForeignRun { seq: 1 },
            )));
        }
        self.import_verified(run_id, &events, state, None)?;
        Ok(events.len() as u64)
    }

    /// Adopt a single export, deriving its id from the verified stream.
    /// The event log persists the arrival alongside the verified stream.
    pub fn import_run(
        &self,
        ndjson: &str,
        manifest: &crate::ImportSidecar,
        origin: &std::path::Path,
    ) -> Result<crate::Adoption, ImportError> {
        let (events, state, adoption) = import::incoming(ndjson, manifest, origin)?;
        import::admit_run_id(&adoption.run_id)?;
        self.import_verified(&adoption.run_id, &events, state, Some(&adoption.arrival))?;
        Ok(adoption)
    }

    fn import_verified(
        &self,
        run_id: &str,
        events: &[EventEnvelope],
        state: brokkr_core::RunState,
        arrival: Option<&crate::Arrival>,
    ) -> Result<(), ImportError> {
        let attested = events[0]
            .payload
            .get("manifest")
            .ok_or(ImportError::Unattested { field: "manifest" })?;
        if is_redacted(attested) {
            return Err(ImportError::Redacted(run_id.to_string()));
        }
        super::validate_manifest(run_id, attested)?;
        match arrival {
            Some(receipt) => {
                super::attest_feature(events)?;
                let manifest = super::AdoptionManifest(attested.clone());
                self.event_log
                    .adopt_run_stream(run_id, &manifest, events, receipt)
            }
            None => {
                state
                    .feature
                    .as_deref()
                    .or_else(|| attested.get("feature").and_then(Value::as_str))
                    .ok_or(ImportError::Unattested { field: "feature" })?;
                self.event_log.import_run_stream(run_id, attested, events)
            }
        }
        .map_err(|error| match error {
            StoreError::RunExists(id) => ImportError::Collision(id),
            other => ImportError::Store(other),
        })?;
        self.apply_projections(run_id, attested, events)?;
        self.keep_row(run_id, events);
        Ok(())
    }

    /// Rebuild all read-model projections from the underlying [`EventLog`],
    /// and keep the page row of every run that has none at its head.
    pub fn reindex(&self) -> Result<u64, StoreError> {
        let projected = self.projections.rebuild_from(&self.event_log)?;
        if self.projections.keeps_runs() {
            catch_up_runs(&self.event_log, &self.projections, &|| false)?;
        }
        Ok(projected)
    }

    fn append_checked(
        &self,
        run_id: &str,
        expected_head: (u64, &str),
        event: NewEvent<'_>,
    ) -> Result<EventEnvelope, StoreError> {
        let seq = expected_head
            .0
            .checked_add(1)
            .ok_or(ChainError::SeqOverflow {
                after: expected_head.0,
            })?;
        let manifest = self.event_log.manifest(run_id)?;
        let envelope = event.seal(
            run_id,
            seq,
            uuid::Uuid::new_v4().to_string(),
            expected_head.1,
        );
        let batch = std::slice::from_ref(&envelope);
        self.append_batch_with_cooldown_fence(run_id, expected_head, batch)?;
        self.apply_appended_batch(run_id, &manifest, batch)?;
        Ok(envelope)
    }

    fn append_batch_with_cooldown_fence(
        &self,
        run_id: &str,
        expected_head: (u64, &str),
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        let pending = self.mark_if_waits(run_id, envelopes)?;
        let result = self
            .event_log
            .append_envelopes(run_id, expected_head, envelopes);
        if let (Err(err), Some(marker)) = (&result, pending) {
            // Append errors can arrive after the write. Keep the marker
            // whenever the stream reached the target or cannot be read.
            if !matches!(err, StoreError::ProjectionLag { .. })
                && self
                    .event_log
                    .head(run_id)
                    .is_ok_and(|(head, _)| head < marker.target_seq)
            {
                let _ = self
                    .coordination
                    .clear_cooldown_pending_writer(run_id, &marker.writer_id);
            }
        }
        result
    }

    fn mark_if_waits(
        &self,
        run_id: &str,
        envelopes: &[EventEnvelope],
    ) -> Result<Option<PendingWaitAppend>, StoreError> {
        let Some(target_seq) = envelopes
            .last()
            .map(|e| e.seq)
            .filter(|_| has_wait_event(envelopes))
        else {
            return Ok(None);
        };
        let lock = self.coordination.lock_cooldown_append()?;
        let writer_id = uuid::Uuid::new_v4().to_string();
        self.coordination
            .mark_cooldown_pending_writer(run_id, target_seq, &writer_id)?;
        Ok(Some(PendingWaitAppend {
            _lock: lock,
            writer_id,
            target_seq,
        }))
    }

    fn keep_row(&self, run_id: &str, appended: &[EventEnvelope]) {
        let (log, projections) = (&self.event_log, &self.projections);
        self.keeping.follow(log, projections, run_id, appended);
    }

    fn apply_appended_batch(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        self.project_appended(run_id, manifest, envelopes)?;
        self.keep_row(run_id, envelopes);
        Ok(())
    }

    fn project_appended(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        let head = envelopes
            .last()
            .expect("only nonempty batches are projected");
        let last_seq = head.seq;
        let first_try = self
            .projections
            .apply_envelopes(run_id, Some(manifest), envelopes);
        let state = AppendState::of(&self.event_log, run_id);
        let after_suffix = match first_try {
            Ok(()) => return Ok(()),
            Err(StoreError::Chain(ChainError::SeqGap { expected, .. }))
                if matches!(state, AppendState::Committed)
                    && expected >= 1
                    && expected < last_seq =>
            {
                self.catchup_projection(run_id, manifest, expected, last_seq)
            }
            Err(other) => Err(other),
        };
        state.finish_projection(head, after_suffix, || {
            let full = self.load_verified(run_id)?;
            self.projections
                .apply_envelopes(run_id, Some(manifest), &full)
        })
    }

    fn catchup_projection(
        &self,
        run_id: &str,
        manifest: &Value,
        expected: u64,
        last_seq: u64,
    ) -> Result<(), StoreError> {
        let events = if expected == 1 {
            self.load_verified(run_id)?
        } else {
            let mut suffix = self.event_log.read_stream(run_id, expected)?;
            suffix.retain(|event| event.seq <= last_seq);
            suffix
        };
        self.projections
            .apply_envelopes(run_id, Some(manifest), &events)
    }

    fn apply_projections(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        self.projections
            .apply_envelopes(run_id, Some(manifest), envelopes)
            .map_err(|error| {
                StoreError::projection_lag(
                    envelopes
                        .last()
                        .expect("verified import contains run/started"),
                    error,
                )
            })
    }
}

fn is_redacted(manifest: &Value) -> bool {
    manifest.get("redacted") == Some(&Value::Bool(true))
}
