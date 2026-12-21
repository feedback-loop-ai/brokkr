//! Pending configuration charges and the combined bound before launch
//! (design DD5 step 1).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::super::direction::budget::{
    BudgetOwner, Budgets, DIRECTION_ENTRY_LIMIT, DIRECTION_FILE_BYTE_LIMIT,
    DIRECTION_TOTAL_BYTE_LIMIT,
};
use super::super::GitPinError;

struct PendingRecord {
    bytes: u64,
    owners: BTreeSet<BudgetOwner>,
}

pub(super) struct PendingBudget {
    definite: BTreeSet<PathBuf>,
    budgets: Budgets,
    records: BTreeMap<PathBuf, PendingRecord>,
    listings: BTreeMap<(PathBuf, PathBuf), BTreeSet<BudgetOwner>>,
}

impl PendingBudget {
    pub(super) fn new(definite: BTreeSet<PathBuf>, budgets: Budgets) -> Self {
        Self {
            definite,
            budgets,
            records: BTreeMap::new(),
            listings: BTreeMap::new(),
        }
    }

    pub(super) fn is_definite(&self, path: &Path) -> bool {
        self.definite.contains(path)
    }

    pub(super) fn add_record(
        &mut self,
        path: PathBuf,
        bytes: u64,
        owners: BTreeSet<BudgetOwner>,
    ) -> Result<(), GitPinError> {
        if self.definite.contains(&path) {
            return Ok(());
        }
        if bytes > DIRECTION_FILE_BYTE_LIMIT {
            return Err(GitPinError::DirectionEntryTooLarge {
                path,
                limit: DIRECTION_FILE_BYTE_LIMIT as usize,
            });
        }
        match self.records.get_mut(&path) {
            Some(pending) => {
                pending.bytes = pending.bytes.max(bytes);
                pending.owners.extend(owners);
            }
            None => {
                self.records.insert(path, PendingRecord { bytes, owners });
            }
        }
        Ok(())
    }

    pub(super) fn has_listing(&self, pair: &(PathBuf, PathBuf)) -> bool {
        self.listings.contains_key(pair)
    }

    pub(super) fn add_listing(&mut self, pair: (PathBuf, PathBuf), owners: BTreeSet<BudgetOwner>) {
        self.listings.insert(pair, owners);
    }

    pub(super) fn refresh_route(
        &mut self,
        touched: &[PathBuf],
        canonical: &Path,
        base: &Path,
        record_owners: &BTreeSet<BudgetOwner>,
        listing_owners: &BTreeSet<BudgetOwner>,
    ) {
        for path in touched {
            if let Some(pending) = self.records.get_mut(path) {
                pending.owners.extend(record_owners.iter().cloned());
            }
        }
        if let Some(owners) = self
            .listings
            .get_mut(&(canonical.to_path_buf(), base.to_path_buf()))
        {
            owners.extend(listing_owners.iter().cloned());
        }
    }

    pub(super) fn check(&self) -> Result<(), GitPinError> {
        let entries_total = self.records.len() + self.listings.len();
        let bytes_total: u64 = self.records.values().map(|item| item.bytes).sum();
        let mut owners: BTreeSet<BudgetOwner> = BTreeSet::new();
        for item in self.records.values() {
            owners.extend(item.owners.iter().cloned());
        }
        for item in self.listings.values() {
            owners.extend(item.iter().cloned());
        }
        if owners.is_empty() {
            return Ok(());
        }
        let (capacity_entries, capacity_bytes) = self.budgets.remaining(&owners);
        if entries_total <= capacity_entries && bytes_total <= capacity_bytes {
            return Ok(());
        }
        let mut entries = 0usize;
        let mut bytes = 0u64;
        for (path, item) in &self.records {
            entries += 1;
            bytes = bytes.saturating_add(item.bytes);
            if entries > capacity_entries {
                return Err(GitPinError::DirectionManifestTooLarge {
                    path: path.clone(),
                    limit: DIRECTION_ENTRY_LIMIT,
                });
            }
            if bytes > capacity_bytes {
                return Err(GitPinError::DirectionManifestBytesTooLarge {
                    path: path.clone(),
                    limit: DIRECTION_TOTAL_BYTE_LIMIT as usize,
                });
            }
        }
        for (file, _base) in self.listings.keys() {
            entries += 1;
            if entries > capacity_entries {
                return Err(GitPinError::DirectionManifestTooLarge {
                    path: file.clone(),
                    limit: DIRECTION_ENTRY_LIMIT,
                });
            }
        }
        Ok(())
    }
}
