//! `ProjectionStore` and `CoordinationStore` trait impls for [`SqlitePorts`].

use brokkr_core::envelope::EventEnvelope;
use serde_json::Value;

use super::super::sqlite_coord_ops::{
    delegate_sqlite_coordination_common, SqliteCoordOps, SqliteCoordTarget,
};
use super::super::{parse_clock, CoordinationStore, EventLog, ProjectionStore, RebuildCheck};
use super::{
    apply_envelopes_cached, rebuild_from_cached, rebuild_from_cached_checked, SqlitePorts,
};
use crate::{Cooldown, QueueEntry, Store, StoreError};

impl ProjectionStore for SqlitePorts<'_> {
    fn apply_envelopes(
        &self,
        run_id: &str,
        manifest: Option<&Value>,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        apply_envelopes_cached(self.store(), &self.0.carried, run_id, manifest, envelopes)
    }

    fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
        self.store().list_runs()
    }

    fn rebuild_from(&self, log: &dyn EventLog) -> Result<u64, StoreError> {
        rebuild_from_cached(self.store(), &self.0.carried, log)
    }

    fn rebuild_from_checked(
        &self,
        log: &dyn EventLog,
        check: RebuildCheck<'_>,
    ) -> Result<u64, StoreError> {
        rebuild_from_cached_checked(self.store(), &self.0.carried, log, check)
    }
}

impl SqlitePorts<'_> {
    fn coord_ops(&self) -> SqliteCoordOps<'_> {
        let store = self.store();
        SqliteCoordOps {
            target: SqliteCoordTarget::Journal(&store.conn),
            patience: store.patience,
            path: &store.path,
        }
    }
}

impl CoordinationStore for SqlitePorts<'_> {
    fn list_queue(&self) -> Result<Vec<QueueEntry>, StoreError> {
        Store::queue_list(self.store())
    }

    fn active_cooldowns(&self, now: &str) -> Result<Vec<Cooldown>, StoreError> {
        let parsed = parse_clock(now)?;
        self.store().cooldowns_in_force(parsed)
    }

    delegate_sqlite_coordination_common!(coord_ops);
}
