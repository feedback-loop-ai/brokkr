//! Shared observation records and their compare keys (design DD3, DD6).

use std::path::PathBuf;

use super::budget::BudgetOwner;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Record {
    Present,
    Identified { device: u64, inode: u64 },
    Regular { digest: [u8; 32], executable: bool },
    Symlink { link: Vec<u8> },
    Special { format: u32, rdev: u64 },
    Absent,
    Unreadable,
}

impl Record {
    /// Keep the stronger observation when two uses name one canonical entry.
    pub(super) fn merge(self, other: Self) -> Self {
        if self == other {
            return self;
        }
        let rank = |record: &Self| match record {
            Self::Unreadable => 7,
            Self::Regular { .. } => 6,
            Self::Symlink { .. } => 5,
            Self::Identified { .. } => 4,
            Self::Special { .. } => 3,
            Self::Present => 2,
            Self::Absent => 1,
        };
        if rank(&self) >= rank(&other) {
            self
        } else {
            other
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(in crate::hands) enum RecordClass {
    Entry,
    Component,
    Resolution,
    Content,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct OrderKey {
    pub(super) phase: u8,
    pub(super) repository: usize,
    pub(super) class: RecordClass,
    pub(super) path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ArmedEntry {
    pub(super) record: Record,
    pub(super) bytes: usize,
    pub(super) owners: Vec<BudgetOwner>,
    pub(super) order: OrderKey,
}

impl ArmedEntry {
    pub(super) fn new(
        record: Record,
        bytes: usize,
        owner: BudgetOwner,
        phase: u8,
        repository: usize,
        class: RecordClass,
        path: PathBuf,
    ) -> Self {
        Self {
            record,
            bytes,
            owners: vec![owner],
            order: OrderKey {
                phase,
                repository,
                class,
                path,
            },
        }
    }

    pub(super) fn add_owner(&mut self, owner: BudgetOwner) {
        if !self.owners.contains(&owner) {
            self.owners.push(owner);
        }
    }
}
