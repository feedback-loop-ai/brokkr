//! What ran before an attempt, and so is none of its tree. Every attempt
//! but a Git question reads the full table for it. A question reads the
//! engine's own children, so a dispatch's reads of the full table do not
//! grow with the questions it asks (#1088).

use std::collections::BTreeSet;

use super::table::{Entry, Identity};

pub(super) enum Before {
    /// Every process the full table listed before the spawn.
    Table(BTreeSet<Identity>),
    /// A Git question's: the engine's own children before the spawn, and
    /// the birth of the question's leader. A process born before the
    /// leader is not its descendant, so the stamp stands for the rest of
    /// the table.
    Children {
        ids: BTreeSet<Identity>,
        born: Option<u64>,
    },
}

impl Before {
    pub(super) fn table(entries: &[Entry]) -> Self {
        Self::Table(ids(entries))
    }

    pub(super) fn children(entries: &[Entry], born: Option<u64>) -> Self {
        Self::Children {
            ids: ids(entries),
            born,
        }
    }

    /// Did `id` run before the attempt? Births are clock ticks, so one in
    /// the leader's own tick is decided by the children alone.
    pub(super) fn holds(&self, id: &Identity) -> bool {
        let older = match self {
            Self::Table(_) => false,
            Self::Children { born, .. } => born.zip(id.born()).is_some_and(|(born, id)| id < born),
        };
        older || self.lists(id)
    }

    /// Did the read before the spawn show `id`? An older process it did not
    /// show is news to the tracker, whose it is still to be read.
    pub(super) fn lists(&self, id: &Identity) -> bool {
        let (Self::Table(ids) | Self::Children { ids, .. }) = self;
        ids.contains(id)
    }
}

fn ids(entries: &[Entry]) -> BTreeSet<Identity> {
    entries.iter().map(|entry| entry.id.clone()).collect()
}
