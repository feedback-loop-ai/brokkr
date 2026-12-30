//! Owned co-located SQLite port adapter wrapping a [`Store`] together with a
//! persistent bounded projection [`CarriedCache`] so [`Journal`] appends stay
//! O(1) incremental across a run's lifetime (`#1455` Slice 2B).

use std::cell::RefCell;

use brokkr_core::envelope::EventEnvelope;
use brokkr_core::summary::Account;
use serde_json::Value;

use crate::{summary, Cooldown, QueueEntry, Store, StoreError};

use super::sqlite::{
    apply_envelopes_cached, matching_carried, rebuild_from_cached, rebuild_from_cached_checked,
    settle_cached,
};
use super::sqlite_coord_ops::{
    delegate_sqlite_coordination_common, SqliteCoordOps, SqliteCoordTarget,
};
use super::sqlite_probes::CarriedCache;
use super::{
    ClaimLease, CoordinationStore, EventLog, Journal, ProjectionStore, RebuildCheck, RunMetadata,
    RunStarter, SqlitePorts,
};

/// Owned SQLite port adapter implementing [`EventLog`], [`ProjectionStore`],
/// and [`CoordinationStore`] over an owned [`Store`] while keeping a
/// persistent carried-projection cache across appends.
pub struct OwnedSqlitePorts {
    store: Store,
    carried: RefCell<CarriedCache>,
}

impl OwnedSqlitePorts {
    /// Wrap an owned [`Store`] for port-backed journal execution.
    pub fn new(store: Store) -> Self {
        let mut carried = CarriedCache::new();
        if let Some(existing) = store.carried.borrow().clone() {
            carried.insert(existing.account.run_id().to_string(), existing);
        }
        Self {
            store,
            carried: RefCell::new(carried),
        }
    }

    /// Borrow a [`Journal`] facade over this SQLite adapter.
    pub fn journal(&self) -> Journal<&Self, &Self, &Self> {
        Journal::new(self, self, self).expect("SQLite ports share one topology")
    }

    /// Seed the incremental projection cache from a folded [`Account`].
    pub fn carry(&mut self, account: Account) {
        let run_id = account.run_id().to_string();
        let carried = account.carried();
        self.carried.borrow_mut().insert(
            run_id,
            summary::Carried {
                account: carried.clone(),
                listed: None,
            },
        );
        self.store.carry(carried);
    }

    /// Append a sealed command and its disposition at the deciding head.
    /// The carried summary and both events commit together (0089 ruling 3).
    pub fn append_pair_if_head(
        &mut self,
        run_id: &str,
        expected_head: (u64, &str),
        pair: &[EventEnvelope; 2],
    ) -> Result<(), StoreError> {
        let ports = SqlitePorts::new(&self.store);
        let settled = ports.append_with(run_id, expected_head, pair, |tx| {
            let cache = self.carried.borrow();
            let slot = self.store.carried.borrow();
            let carried = matching_carried(&cache, &slot, run_id, pair);
            summary::judge(tx, carried, expected_head, pair)
        })?;
        settle_cached(&self.store, &self.carried, run_id, settled);
        #[cfg(any(test, feature = "test-support"))]
        self.store.binding.appended(run_id, pair.len());
        Ok(())
    }

    /// Borrow the underlying monolithic SQLite [`Store`].
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Mutably borrow the underlying monolithic SQLite [`Store`].
    pub fn store_mut(&mut self) -> &mut Store {
        &mut self.store
    }

    /// Unwrap the underlying monolithic SQLite [`Store`].
    pub fn into_store(self) -> Store {
        self.store
    }
}

macro_rules! delegate_owned_event_log {
    ($( $name:ident ( $( $arg:ident : $ty:ty ),* $(,)? ) -> $ret:ty ),+ $(,)?) => {
        $(fn $name(&self, $( $arg: $ty ),*) -> Result<$ret, StoreError> {
            SqlitePorts::new(&self.store).$name($( $arg ),*)
        })+
    };
}

impl EventLog for OwnedSqlitePorts {
    fn subscriber(&self) -> Option<super::subscription::Subscribe> {
        SqlitePorts::new(&self.store).subscriber()
    }

    delegate_owned_event_log!(
        create_run(run_id: &str, manifest: &Value) -> (),
        create_run_with_events(run_id: &str, manifest: &Value, envelopes: &[EventEnvelope]) -> (),
        create_run_with_events_fenced(
            run_id: &str,
            manifest: &Value,
            envelopes: &[EventEnvelope],
            lease: ClaimLease<'_>,
        ) -> (),
        create_run_from(
            run_id: &str,
            manifest: &Value,
            envelopes: &[EventEnvelope],
            starter: RunStarter<'_>,
        ) -> (),
        run_origin_host(run_id: &str) -> Option<String>,
        append_envelopes(
            run_id: &str,
            expected_head: (u64, &str),
            envelopes: &[EventEnvelope],
        ) -> (),
        import_run_stream(run_id: &str, manifest: &Value, envelopes: &[EventEnvelope]) -> (),
        adopt_run_stream(
            run_id: &str,
            manifest: &crate::ports::AdoptionManifest,
            envelopes: &[EventEnvelope],
            arrival: &crate::Arrival,
        ) -> (),
        arrival(run_id: &str) -> Option<crate::Arrival>,
        head(run_id: &str) -> (u64, String),
        read_stream(run_id: &str, from_seq: u64) -> Vec<EventEnvelope>,
        manifest(run_id: &str) -> Value,
        run_metadata(run_id: &str) -> Option<RunMetadata>,
        run_claim_lease(run_id: &str) -> Option<String>,
        run_ids_after(after: &str, limit: std::num::NonZeroU32) -> (Vec<String>, u64),
        list_run_ids() -> Vec<String>,
    );
}

impl ProjectionStore for OwnedSqlitePorts {
    fn apply_envelopes(
        &self,
        run_id: &str,
        manifest: Option<&Value>,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        apply_envelopes_cached(&self.store, &self.carried, run_id, manifest, envelopes)
    }

    fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
        self.store.list_runs()
    }

    fn rebuild_from(&self, log: &dyn EventLog) -> Result<u64, StoreError> {
        rebuild_from_cached(&self.store, &self.carried, log)
    }

    fn rebuild_from_checked(
        &self,
        log: &dyn EventLog,
        check: RebuildCheck<'_>,
    ) -> Result<u64, StoreError> {
        rebuild_from_cached_checked(&self.store, &self.carried, log, check)
    }
}

impl OwnedSqlitePorts {
    fn coord_ops(&self) -> SqliteCoordOps<'_> {
        SqliteCoordOps {
            target: SqliteCoordTarget::Journal(&self.store.conn),
            patience: self.store.patience,
            path: &self.store.path,
        }
    }
}

impl CoordinationStore for OwnedSqlitePorts {
    fn list_queue(&self) -> Result<Vec<QueueEntry>, StoreError> {
        SqlitePorts::new(&self.store).list_queue()
    }

    fn active_cooldowns(&self, now: &str) -> Result<Vec<Cooldown>, StoreError> {
        SqlitePorts::new(&self.store).active_cooldowns(now)
    }

    delegate_sqlite_coordination_common!(coord_ops);
}
