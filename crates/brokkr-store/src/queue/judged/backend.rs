//! Storage backend witness for judged cool-down and lift reads (decision 0106
//! addendum, 2026-11-29, #1035; decision 0128).
//!
//! Which closed-list duties apply is decided solely by this type, never by a
//! `bool` and never by probing `sqlite_schema`, a pragma, or a missing table:
//! - [`Backend::journal`] is scoped to `crate::queue` for the monolith
//!   journal (`Store`), which holds `runs` and `events` and enforces all four
//!   closed-list duties including both journal foreign keys and answered-probe
//!   clearing.
//! - [`Backend::for_coordination`] requires a live
//!   [`crate::ports::SqliteCoordinationStore`] witness (`queue.db`), which
//!   holds no journal tables, enforces duties 1, 2 (without the two journal
//!   foreign keys), 3, and 4 on `provider_cooldowns`, and never reads
//!   `provider_lifts` or `provider_lift_probes` (fail-closed: clears nothing).
//!
//! No `pub` constructor exists, so no caller outside `brokkr-store` can select
//! coordination duties on a monolith connection.

/// Backend witness passed into [`super::super::cooldown::in_force`] and every
/// judged schema, candidate, and lift helper it calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Backend(BackendKind);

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

    /// Split coordination backend (`queue.db`), requiring a live
    /// [`crate::ports::SqliteCoordinationStore`] witness so no monolith path
    /// can select coordination duties.
    pub(crate) fn for_coordination(_store: &crate::ports::SqliteCoordinationStore) -> Self {
        Self(BackendKind::Coordination)
    }

    pub(super) const fn kind(self) -> BackendKind {
        self.0
    }
}
