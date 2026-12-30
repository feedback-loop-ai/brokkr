//! Standalone single-port PostgreSQL wrappers kept beside `store_ports.rs`.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::{Arc, Mutex};

use brokkr_core::envelope::EventEnvelope;
use brokkr_core::page::Kept;
use brokkr_core::worktree::{TreeKey, TreeState};
use brokkr_core::Held;
use brokkr_store::ports::{
    read_verified_log, ClaimCheck, ClaimOutcome, ClaimRequest, ClearAppend, CooldownApply,
    CooldownLockCheck, CoordinationStore, EventLog, Judge, KeptAsk, ListedRun, OffsetDateTime,
    PendingEvents, PortLockOutcome, PortStoreIdentity, ProjectionStore, RebuildCheck,
};
use brokkr_store::{
    Attribution, Cooldown, CooldownRound, Disposal, EffectLifts, EntryId, Generation, HeldProbe,
    LiftGrant, LiftId, NewEntry, NewLiftGrant, NewTreeRecord, ProbeHold, QueueEntry, QueueRefusal,
    RoundAppend, Seen, StartRefusal, StoreError, TreeRecord, UnwrittenHold,
};
use serde_json::Value;

use crate::claim::CoordinationClient;
use crate::config::PgConfig;
use crate::error::PgError;
use crate::fence::{OwnedEventLogLink, PgHandleIdentity};
use crate::wire::PgClient;
use crate::{
    connect_initialized, coordination, fence, kept_runs, locks, projection, schema, worktrees,
};

/// PostgreSQL [`ProjectionStore`] backend over `brokkr_projected_runs` and
/// `brokkr_projected_events`.
pub struct PgProjectionStore {
    client: Arc<Mutex<PgClient>>,
    identity: Arc<PgHandleIdentity>,
}

impl PgProjectionStore {
    /// Connect to PostgreSQL and initialize the projection tables idempotently.
    pub fn connect(config: &PgConfig) -> Result<Self, PgError> {
        let (client, identity) = connect_initialized(config, schema::SchemaKind::Projection)?;
        Ok(Self {
            client: Arc::new(client),
            identity,
        })
    }

    pub(crate) fn from_store(
        client: Arc<Mutex<PgClient>>,
        identity: Arc<PgHandleIdentity>,
    ) -> Self {
        Self { client, identity }
    }
}

impl_pg_projection_store!(PgProjectionStore, client, identity);

/// PostgreSQL [`CoordinationStore`] backend over `brokkr_queue_entries`,
/// `brokkr_queue_waits`, and `brokkr_provider_cooldowns`.
pub struct PgCoordinationStore {
    client: CoordinationClient,
    identity: Arc<PgHandleIdentity>,
    event_link: Option<OwnedEventLogLink>,
}

impl PgCoordinationStore {
    /// Connect to PostgreSQL and initialize the coordination tables idempotently.
    pub fn connect(config: &PgConfig) -> Result<Self, PgError> {
        let (client, identity) = connect_initialized(config, schema::SchemaKind::Coordination)?;
        Ok(Self {
            client: CoordinationClient::new(Arc::new(client), config.clone(), Default::default()),
            identity,
            event_link: None,
        })
    }
}

impl PgCoordinationStore {
    pub(crate) fn from_store(
        client: CoordinationClient,
        identity: Arc<PgHandleIdentity>,
        event_link: Option<OwnedEventLogLink>,
    ) -> Self {
        Self {
            client,
            identity,
            event_link,
        }
    }

    fn event_link(&self) -> Option<&OwnedEventLogLink> {
        self.event_link.as_ref()
    }
}

impl_pg_coordination_inherent!(PgCoordinationStore, client);
impl_pg_coordination_store!(PgCoordinationStore, client, identity);
