//! Realm lookup through journaled Brokkr-managed worktree records (decision
//! 0138 ruling 4): resolves a tree path via indexed `worktree_by_path` lookup
//! (with active-row canonical-path alias fallback, including non-UTF-8
//! canonical symlink targets) against active (`TreeState::Active`) records
//! only. Mapped-hearth authorization matches Unix `(dev, ino)` file identity
//! (canonical pathname fallback when absent), while already-queried hearth
//! skipping matches canonical pathname only so a hard link without an adjacent
//! `-wal` never suppresses an authoritative WAL-bearing hearth. Unreadable
//! journals, non-`NotFound` metadata errors, and symlink cycles fail closed as
//! [`WorldError::TreeLookup`].

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use brokkr_core::realms::Realm;
use brokkr_core::worktree::TreeState;
use brokkr_store::{canonical_worktree_path, Store, StoreError, TreeRecord};

use super::{Hearth, WorldError};

fn lookup_err(journal: &Path, source: StoreError) -> WorldError {
    WorldError::TreeLookup {
        journal: journal.display().to_string(),
        source: Box::new(source),
    }
}

fn canonical_journal(path: &Path) -> Result<PathBuf, WorldError> {
    canonical_worktree_path(path).map_err(|source| lookup_err(path, source.into()))
}

/// File identity of a journal path: Unix `(dev, ino)` when the file exists on
/// disk (catching hard-link and symlink aliases alike), falling back to the
/// normalized canonical path when absent (`NotFound`). Non-`NotFound` metadata
/// errors fail closed as [`WorldError::TreeLookup`].
struct JournalId {
    canonical: PathBuf,
    file_id: Option<(u64, u64)>,
}

impl JournalId {
    fn of(path: &Path) -> Result<Self, WorldError> {
        let canonical = canonical_journal(path)?;
        let file_id = match std::fs::metadata(path) {
            Ok(meta) => Some((meta.dev(), meta.ino())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(lookup_err(path, StoreError::Io(err))),
        };
        Ok(Self { canonical, file_id })
    }

    fn same_file(&self, other: &Self) -> bool {
        match (self.file_id, other.file_id) {
            (Some(a), Some(b)) => a == b,
            _ => self.canonical == other.canonical,
        }
    }
}

/// Maximum time a read-only tree-record probe spends waiting on a peer lock.
const LOOKUP_PATIENCE: Duration = Duration::from_secs(1);

/// Active tree-record resolver over a world's hearths and mapped realms
/// (decision 0138 ruling 4).
pub(super) struct HearthLookup<'a> {
    hearths: Vec<Hearth>,
    realms: &'a [Realm],
}

impl<'a> HearthLookup<'a> {
    pub(super) fn new(hearths: Vec<Hearth>, realms: &'a [Realm]) -> Self {
        Self { hearths, realms }
    }

    pub(super) fn resolve_at(
        &self,
        repo: &Path,
        journal: Option<&Path>,
        fallback: Option<&'a Realm>,
    ) -> Result<Option<&'a Realm>, WorldError> {
        if let Some(path) = journal {
            if let Some(name) = realm_name_at_journal(path, repo)? {
                if self.journal_authorizes(Some(path), &name)? {
                    return Ok(self.realm_named(&name));
                }
            }
        }
        self.resolve_hearths(repo, journal, fallback)
    }

    pub(super) fn resolve_with(
        &self,
        repo: &Path,
        label: &str,
        skip_hearth: Option<&Path>,
        fallback: Option<&'a Realm>,
        mut lookup: impl FnMut(&Path) -> Result<Option<TreeRecord>, StoreError>,
    ) -> Result<Option<&'a Realm>, WorldError> {
        if let Some(name) =
            realm_name_with(repo, &mut lookup).map_err(|source| WorldError::TreeLookup {
                journal: label.to_string(),
                source: Box::new(source),
            })?
        {
            if self.journal_authorizes(skip_hearth, &name)? {
                return Ok(self.realm_named(&name));
            }
        }
        self.resolve_hearths(repo, skip_hearth, fallback)
    }

    pub(super) fn resolve_hearths(
        &self,
        repo: &Path,
        skip_hearth: Option<&Path>,
        fallback: Option<&'a Realm>,
    ) -> Result<Option<&'a Realm>, WorldError> {
        // Skip only an identical canonical pathname — never a distinct hard-link
        // pathname sharing `(dev, ino)`, which lacks an adjacent `-wal` file and
        // would miss uncheckpointed WAL rows at the authoritative hearth path.
        let skipped = skip_hearth.map(canonical_journal).transpose()?;
        for hearth in &self.hearths {
            let hearth_path = canonical_journal(&hearth.journal)?;
            if skipped.as_ref().is_some_and(|s| *s == hearth_path) {
                continue;
            }
            if let Some(name) = realm_name_at_journal(&hearth.journal, repo)? {
                if self.journal_authorizes(Some(&hearth.journal), &name)? {
                    return Ok(self.realm_named(&name));
                }
            }
        }
        Ok(fallback)
    }

    /// Whether `journal` is authorized to claim `realm` (decision 0138 ruling 4):
    /// a mapped hearth journal (matched by Unix `(dev, ino)` file identity with
    /// canonical-path fallback when absent) may only claim realms authorized by
    /// at least one matching mapped hearth; an unmapped operator override (`--db`)
    /// or remote backend (`None`) is not constrained to a single SQLite hearth.
    fn journal_authorizes(&self, journal: Option<&Path>, realm: &str) -> Result<bool, WorldError> {
        let Some(path) = journal else {
            return Ok(true);
        };
        let target = JournalId::of(path)?;
        let mut matched_any = false;
        for hearth in &self.hearths {
            if target.same_file(&JournalId::of(&hearth.journal)?) {
                matched_any = true;
                if hearth.realms.iter().any(|allowed| allowed == realm) {
                    return Ok(true);
                }
            }
        }
        Ok(!matched_any)
    }

    fn realm_named(&self, name: &str) -> Option<&'a Realm> {
        self.realms.iter().find(|r| r.name == name)
    }
}

/// Look up the realm name recorded for `repo` via indexed `worktree_by_path`
/// lookup against the canonicalized path of `repo`. Only active
/// (`TreeState::Active`) records participate; `Removed` records are ignored
/// and never re-canonicalized against the live filesystem.
fn realm_name_with(
    repo: &Path,
    lookup: &mut impl FnMut(&Path) -> Result<Option<TreeRecord>, StoreError>,
) -> Result<Option<String>, StoreError> {
    let target = canonical_worktree_path(repo)?;
    let record = lookup(&target)?;
    Ok(record
        .filter(|rec| rec.state == TreeState::Active)
        .map(|rec| rec.realm))
}

/// Read-only probe of one SQLite journal at `journal` for an active tree record
/// matching `repo`, creating no sidecars and mutating no schema.
///
/// Distinguishes a not-yet-created journal file (`NotFound` -> `Ok(None)`) and
/// a pre-v0.18 journal without a `worktrees` table (`Ok(None)`) from real I/O,
/// corruption, lock, or read errors (`Err(WorldError::TreeLookup)`).
fn realm_name_at_journal(journal: &Path, repo: &Path) -> Result<Option<String>, WorldError> {
    match std::fs::symlink_metadata(journal) {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(lookup_err(journal, StoreError::Io(err))),
    }
    Store::read_untouched(journal, LOOKUP_PATIENCE, |store| {
        realm_name_with(repo, &mut |path| store.worktree_by_path(path))
    })
    .map_err(|source| lookup_err(journal, source))
}
