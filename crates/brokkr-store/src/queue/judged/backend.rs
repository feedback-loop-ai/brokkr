//! Storage backend witness for judged cool-down and lift reads (decision 0106
//! addendum, 2026-11-29, #1035; decision 0128).
//!
//! Which closed-list duties apply is decided solely by these types, never by a
//! `bool` and never by probing `sqlite_schema`, a pragma, or a missing table:
//! - [`Backend::JOURNAL`] is scoped to `crate::queue` for the monolith journal
//!   (`Store`), which holds `runs` and `events` and enforces all four
//!   closed-list duties including both journal foreign keys and answered-probe
//!   clearing.
//! - [`BoundBackend::coordination`] takes a live
//!   [`crate::ports::SqliteCoordinationStore`] (`queue.db`) and binds the
//!   coordination duties to that store's own SQLite connection, so no caller
//!   can pair coordination duties with an arbitrary or monolith connection.
//!
//! No `pub` constructor exists, and no constructor produces a detached
//! coordination [`Backend`].

use rusqlite::Connection;

use crate::queue::storage::Stored;

/// Monolith journal backend witness passed by `crate::queue` readers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::queue) struct Backend(BackendKind);

/// Storage backend bound to the SQLite connection it reads.
///
/// A coordination read can only be built via [`BoundBackend::coordination`],
/// which derives its `&Connection` directly from the live
/// [`crate::ports::SqliteCoordinationStore`].
#[derive(Clone, Copy)]
pub(in crate::queue) struct BoundBackend<'a> {
    conn: &'a Connection,
    kind: BackendKind,
}

/// Exhaustive closed set of storage backends for judged cool-down reads
/// (decision 0071 ruling 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BackendKind {
    Journal,
    Coordination,
}

impl Backend {
    /// Monolith journal backend (`Store`), accessible only inside
    /// `crate::queue`.
    pub(in crate::queue) const JOURNAL: Self = Self(BackendKind::Journal);
}

impl<'a> BoundBackend<'a> {
    /// Pair a monolith journal connection with [`Backend::JOURNAL`].
    pub(in crate::queue) const fn journal(conn: &'a Connection, backend: Backend) -> Self {
        Self {
            conn,
            kind: backend.0,
        }
    }

    /// Bind coordination duties to `store`'s own connection.
    pub(in crate::queue) fn coordination(store: &'a crate::ports::SqliteCoordinationStore) -> Self {
        Self {
            conn: store.conn(),
            kind: BackendKind::Coordination,
        }
    }

    /// Bind coordination duties to a read-only transaction opened by
    /// [`crate::ports::SqliteCoordinationStore`].
    pub(in crate::queue) fn coordination_tx(tx: &'a rusqlite::Transaction<'_>) -> Self {
        Self {
            conn: tx,
            kind: BackendKind::Coordination,
        }
    }

    pub(in crate::queue) const fn conn(self) -> &'a Connection {
        self.conn
    }

    pub(super) const fn kind(self) -> BackendKind {
        self.kind
    }

    pub(in crate::queue) const fn is_journal(self) -> bool {
        matches!(self.kind, BackendKind::Journal)
    }
}

/// Whether a judged read inspects and clears `provider_lifts` and
/// `provider_lift_probes` (decision 0071 ruling 5; decision 0106 addendum,
/// 2026-11-29).
///
/// Decided once by [`lift_duty`] and consulted by schema discovery, schema
/// judgement, and candidate clearing so they can never disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LiftDuty {
    JudgeAndClear,
    Skip,
}

/// The single decision for whether `(kind, stored)` judges and clears the lift
/// tables: only the monolith journal at v8 or v9 does today; older journals hold no
/// lift tables and the split coordination store (`queue.db`) clears nothing
/// until a later 0106 slice gives it its own probes.
pub(super) const fn lift_duty(kind: BackendKind, stored: Stored) -> LiftDuty {
    match (kind, stored) {
        (BackendKind::Journal, Stored::V8 | Stored::V9) => LiftDuty::JudgeAndClear,
        (
            BackendKind::Journal,
            Stored::V1
            | Stored::V2
            | Stored::V3
            | Stored::V4
            | Stored::V5
            | Stored::V6
            | Stored::V7,
        )
        | (
            BackendKind::Coordination,
            Stored::V1
            | Stored::V2
            | Stored::V3
            | Stored::V4
            | Stored::V5
            | Stored::V6
            | Stored::V7
            | Stored::V8
            | Stored::V9,
        ) => LiftDuty::Skip,
    }
}
