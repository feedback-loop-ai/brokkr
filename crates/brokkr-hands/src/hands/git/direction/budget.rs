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

/// The one owner assignment for a configuration charge (design DD5, CC9):
/// template content keeps its content budget, shared or template readers
/// pay from the shared budget, then the first held module, then the least
/// reading repository by canonical path.
pub(in crate::hands) fn owner_of(
    path: &Path,
    shared_or_template: bool,
    template_root: Option<&Path>,
    held: &BTreeSet<PathBuf>,
    regions: &[(PathBuf, PathBuf, PathBuf)],
) -> BudgetOwner {
    if let Some(template) = template_root {
        if path.starts_with(template) {
            return BudgetOwner::HooksOrTemplate(template.to_path_buf());
        }
    }
    if shared_or_template {
        return BudgetOwner::SharedConfig;
    }
    if let Some(module) = held.iter().min() {
        return BudgetOwner::GitDir(module.clone());
    }
    let mut ordered: Vec<&(PathBuf, PathBuf, PathBuf)> = regions.iter().collect();
    ordered.sort_by(|left, right| left.0.cmp(&right.0));
    if let Some((top, git_dir, common_dir)) = ordered.first() {
        if path.starts_with(git_dir) || path.starts_with(common_dir) {
            return BudgetOwner::GitDir(git_dir.clone());
        }
        return BudgetOwner::Repository((*top).clone());
    }
    BudgetOwner::SharedConfig
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(in crate::hands) struct Budgets {
    records: BTreeMap<PathBuf, (BudgetOwner, u64)>,
    used: BTreeMap<BudgetOwner, (usize, u64)>,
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
        if let Some((existing, charged_bytes)) = self.records.get(path) {
            let shared_pays = owner == BudgetOwner::SharedConfig
                && match existing {
                    BudgetOwner::SharedConfig => false,
                    BudgetOwner::Repository(_) => true,
                    BudgetOwner::HooksOrTemplate(root) => path == root,
                    BudgetOwner::GitDir(_) => false,
                };
            if !shared_pays {
                return Ok(());
            }
            let previous = existing.clone();
            let add = *charged_bytes;
            let prev = self.used.entry(previous).or_default();
            prev.0 = prev.0.saturating_sub(1);
            prev.1 = prev.1.saturating_sub(add);
            let state = self.used.entry(owner.clone()).or_default();
            if state.0 >= DIRECTION_ENTRY_LIMIT {
                return Err(GitPinError::DirectionManifestTooLarge {
                    path: path.to_path_buf(),
                    limit: DIRECTION_ENTRY_LIMIT,
                });
            }
            if state.1.saturating_add(add) > DIRECTION_TOTAL_BYTE_LIMIT {
                return Err(GitPinError::DirectionManifestBytesTooLarge {
                    path: path.to_path_buf(),
                    limit: DIRECTION_TOTAL_BYTE_LIMIT as usize,
                });
            }
            state.0 += 1;
            state.1 += add;
            self.records.insert(path.to_path_buf(), (owner, add));
            return Ok(());
        }
        let add = bytes.unwrap_or(0);
        let state = self.used.entry(owner.clone()).or_default();
        if state.0 >= DIRECTION_ENTRY_LIMIT {
            return Err(GitPinError::DirectionManifestTooLarge {
                path: path.to_path_buf(),
                limit: DIRECTION_ENTRY_LIMIT,
            });
        }
        if state.1.saturating_add(add) > DIRECTION_TOTAL_BYTE_LIMIT {
            return Err(GitPinError::DirectionManifestBytesTooLarge {
                path: path.to_path_buf(),
                limit: DIRECTION_TOTAL_BYTE_LIMIT as usize,
            });
        }
        state.0 += 1;
        state.1 += add;
        self.records.insert(path.to_path_buf(), (owner, add));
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

    #[cfg(test)]
    pub(in crate::hands) fn used(&self, owner: &BudgetOwner) -> (usize, u64) {
        self.used.get(owner).copied().unwrap_or((0, 0))
    }

    /// Combined remaining capacity of the owners that could pay a pending
    /// charge (design DD5 step 1), counting each owner once.
    pub(in crate::hands) fn remaining(&self, owners: &BTreeSet<BudgetOwner>) -> (usize, u64) {
        owners
            .iter()
            .fold((0usize, 0u64), |(entries, bytes), owner| {
                let (used_entries, used_bytes) = self.used.get(owner).copied().unwrap_or((0, 0));
                (
                    entries.saturating_add(DIRECTION_ENTRY_LIMIT.saturating_sub(used_entries)),
                    bytes.saturating_add(DIRECTION_TOTAL_BYTE_LIMIT.saturating_sub(used_bytes)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slice_b_owner_of_and_budget_transfer_edges() {
        let tpl = Path::new("/tpl");
        let held = BTreeSet::new();
        assert_eq!(
            owner_of(Path::new("/tpl/hook"), false, Some(tpl), &held, &[]),
            BudgetOwner::HooksOrTemplate(tpl.to_path_buf())
        );
        assert_eq!(
            owner_of(Path::new("/other"), false, Some(tpl), &held, &[]),
            BudgetOwner::SharedConfig
        );

        let mut budgets = Budgets::new();
        let git_owner = BudgetOwner::GitDir(PathBuf::from("/repo/.git"));
        let shared_path = Path::new("/repo/.git/config");
        budgets
            .charge(git_owner.clone(), shared_path, Some(10))
            .unwrap();
        budgets
            .charge(BudgetOwner::SharedConfig, shared_path, Some(10))
            .unwrap();
        assert_eq!(budgets.used(&git_owner), (1, 10));
        assert_eq!(budgets.used(&BudgetOwner::SharedConfig), (0, 0));

        // Duplicate charge_listing returns Ok without double-counting.
        let file = Path::new("/cfg");
        let base = Path::new("/base");
        budgets
            .charge_listing(BudgetOwner::SharedConfig, file, base)
            .unwrap();
        budgets
            .charge_listing(BudgetOwner::SharedConfig, file, base)
            .unwrap();
        assert_eq!(budgets.used(&BudgetOwner::SharedConfig), (1, 0));

        // Transfer from Repository to SharedConfig hitting entry limit.
        let mut entry_full = Budgets::new();
        for i in 0..DIRECTION_ENTRY_LIMIT {
            entry_full
                .charge(
                    BudgetOwner::SharedConfig,
                    &PathBuf::from(format!("/s/{i}")),
                    Some(1),
                )
                .unwrap();
        }
        let repo_owner = BudgetOwner::Repository(PathBuf::from("/repo"));
        let movable = Path::new("/repo/cfg");
        entry_full
            .charge(repo_owner.clone(), movable, Some(1))
            .unwrap();
        assert!(matches!(
            entry_full.charge(BudgetOwner::SharedConfig, movable, Some(1)),
            Err(GitPinError::DirectionManifestTooLarge { .. })
        ));

        // Transfer from Repository to SharedConfig hitting byte limit.
        let mut bytes_full = Budgets::new();
        for i in 0..8 {
            bytes_full
                .charge(
                    BudgetOwner::SharedConfig,
                    &PathBuf::from(format!("/b/{i}")),
                    Some(DIRECTION_FILE_BYTE_LIMIT),
                )
                .unwrap();
        }
        bytes_full.charge(repo_owner, movable, Some(1)).unwrap();
        assert!(matches!(
            bytes_full.charge(BudgetOwner::SharedConfig, movable, Some(1)),
            Err(GitPinError::DirectionManifestBytesTooLarge { .. })
        ));
    }
}
