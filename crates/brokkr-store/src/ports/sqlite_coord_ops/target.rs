//! The two SQLite queue layouts, each reached through its own binding.

use rusqlite::Connection;

use crate::ports::{ClaimCheck, ClaimOutcome, ClaimRequest, Judge, SqliteCoordinationStore};
use crate::{queue, StoreError};

pub(in crate::ports) enum SqliteCoordTarget<'a> {
    Journal(&'a Connection),
    Coordination(&'a SqliteCoordinationStore),
}

impl<'a> SqliteCoordTarget<'a> {
    pub(super) fn conn(&self) -> &'a Connection {
        match *self {
            Self::Journal(conn) => conn,
            Self::Coordination(store) => store.conn(),
        }
    }

    pub(super) fn claim_next(
        &self,
        ask: &ClaimRequest<'_>,
        judge: Judge<'_>,
        check: ClaimCheck<'_>,
    ) -> Result<ClaimOutcome, StoreError> {
        match *self {
            Self::Journal(conn) => queue::claim_next_at_journal(conn, ask, judge, check),
            Self::Coordination(store) => {
                queue::claim_next_at_coordination(store, ask, judge, check)
            }
        }
    }
}
