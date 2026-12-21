//! Named owners and per-owner budgets (design DD5, CC9).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::super::GitPinError;

pub(in crate::hands) const DIRECTION_ENTRY_LIMIT: usize = 512;
pub(in crate::hands) const DIRECTION_FILE_BYTE_LIMIT: u64 = 1024 * 1024;
pub(in crate::hands) const DIRECTION_TOTAL_BYTE_LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(in crate::hands) enum BudgetOwner {
    GitDir(PathBuf),
    HooksOrTemplate(PathBuf),
    Repository(PathBuf),
    SharedConfig,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(in crate::hands) struct Budgets {
    used: BTreeMap<BudgetOwner, (usize, u64)>,
    charged: BTreeSet<(BudgetOwner, PathBuf)>,
    listings: BTreeMap<(PathBuf, PathBuf), BudgetOwner>,
}

impl Budgets {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn check_file_size(path: &Path, size: u64) -> Result<(), GitPinError> {
        if size > DIRECTION_FILE_BYTE_LIMIT {
            return Err(GitPinError::DirectionEntryTooLarge {
                path: path.to_path_buf(),
                limit: DIRECTION_FILE_BYTE_LIMIT as usize,
            });
        }
        Ok(())
    }

    pub(super) fn charge(
        &mut self,
        owner: BudgetOwner,
        path: &Path,
        bytes: Option<u64>,
    ) -> Result<(), GitPinError> {
        let key = (owner.clone(), path.to_path_buf());
        if !self.charged.insert(key) {
            return Ok(());
        }
        let state = self.used.entry(owner).or_default();
        if state.0 >= DIRECTION_ENTRY_LIMIT {
            return Err(GitPinError::DirectionManifestTooLarge {
                path: path.to_path_buf(),
                limit: DIRECTION_ENTRY_LIMIT,
            });
        }
        state.0 += 1;
        let add = bytes.unwrap_or(0);
        if state.1.saturating_add(add) > DIRECTION_TOTAL_BYTE_LIMIT {
            return Err(GitPinError::DirectionManifestBytesTooLarge {
                path: path.to_path_buf(),
                limit: DIRECTION_TOTAL_BYTE_LIMIT as usize,
            });
        }
        state.1 += add;
        Ok(())
    }

    pub(super) fn charge_listing(
        &mut self,
        owner: BudgetOwner,
        file: &Path,
        base: &Path,
    ) -> Result<(), GitPinError> {
        let key = (file.to_path_buf(), base.to_path_buf());
        if self.listings.contains_key(&key) {
            return Ok(());
        }
        let state = self.used.entry(owner.clone()).or_default();
        if state.0 >= DIRECTION_ENTRY_LIMIT {
            return Err(GitPinError::DirectionManifestTooLarge {
                path: file.to_path_buf(),
                limit: DIRECTION_ENTRY_LIMIT,
            });
        }
        state.0 += 1;
        self.listings.insert(key, owner);
        Ok(())
    }
}
