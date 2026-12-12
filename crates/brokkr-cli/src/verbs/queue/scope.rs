//! Which realms' logical queues a queue verb covers (decision 0152 ruling
//! 7): one realm by default, every realm on `--all-realms`, and an
//! unresolved repository that only a listing may accept.

use std::path::{Path, PathBuf};

use brokkr_runtime::realms::{World, WorldError};
use brokkr_store::{EntryId, QueueRefusal};
use thiserror::Error;

use crate::cli_args::QueueScopeArgs;

/// The realms a queue verb covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RealmScope {
    /// Every realm's queue. A listing may fall back from an unresolved repository.
    All { fallback: Option<PathBuf> },
    /// The queue of the one realm named.
    Realm(String),
}

#[derive(Debug, Error)]
pub(super) enum RealmScopeError {
    #[error(transparent)]
    InvalidName(#[from] QueueRefusal),
    #[error("no realm resolved for {}", .0.display())]
    Unresolved(PathBuf),
    #[error(transparent)]
    World(#[from] WorldError),
}

/// A move of an entry outside the realm the command covers.
#[derive(Debug, Error, PartialEq, Eq)]
#[error(
    "queue entry {entry} waits in {}, not realm {active}'s; name its realm with \
     --realm, or pass --all-realms",
    named(.realm.as_deref())
)]
pub(super) struct OtherRealm {
    pub(super) entry: EntryId,
    pub(super) realm: Option<String>,
    pub(super) active: String,
}

/// A realm as the operator reads it, or the queue of entries with none.
pub(super) fn named(realm: Option<&str>) -> String {
    match realm {
        Some(realm) => format!("realm {realm}'s queue"),
        None => "the queue of entries with no realm".to_string(),
    }
}

impl RealmScope {
    /// The requested scope, consulting journal worktree records when a map is available.
    pub(super) fn resolve(
        args: &QueueScopeArgs,
        world: Option<&World>,
        (workspace, journal): (&Path, &Path),
    ) -> Result<RealmScope, RealmScopeError> {
        if let Some(realm) = &args.realm {
            if !brokkr_core::realms::is_name(realm) {
                return Err(QueueRefusal::InvalidRealmName(realm.clone()).into());
            }
            return Ok(RealmScope::Realm(realm.clone()));
        }
        if args.all_realms {
            return Ok(RealmScope::All { fallback: None });
        }
        let repo = args
            .repo
            .as_deref()
            .map_or_else(|| workspace.to_path_buf(), |repo| workspace.join(repo));
        let active = match world {
            Some(world) => world.try_realm_for_at(&repo, Some(journal))?,
            None => None,
        };
        active
            .map(|realm| RealmScope::Realm(realm.name.clone()))
            .ok_or(RealmScopeError::Unresolved(repo))
    }

    /// Only a listing can fall back to covering every realm.
    pub(super) fn resolve_listing(
        args: &QueueScopeArgs,
        world: Option<&World>,
        paths: (&Path, &Path),
    ) -> Result<RealmScope, RealmScopeError> {
        match Self::resolve(args, world, paths) {
            Err(RealmScopeError::Unresolved(repo)) => Ok(RealmScope::All {
                fallback: Some(repo),
            }),
            scope => scope,
        }
    }

    /// Does the scope cover the queue of `realm`?
    pub(super) fn holds(&self, realm: Option<&str>) -> bool {
        match self {
            RealmScope::All { .. } => true,
            RealmScope::Realm(active) => realm == Some(active.as_str()),
        }
    }

    /// Refuse a move of `entry`, queued in `realm`, outside the scope.
    pub(super) fn admits(&self, entry: EntryId, realm: Option<String>) -> Result<(), OtherRealm> {
        match self {
            RealmScope::Realm(active) if !self.holds(realm.as_deref()) => Err(OtherRealm {
                entry,
                realm,
                active: active.clone(),
            }),
            RealmScope::All { .. } | RealmScope::Realm(_) => Ok(()),
        }
    }

    /// Every listing that covers all realms labels each row.
    pub(super) fn labels(&self) -> bool {
        !matches!(self, RealmScope::Realm(_))
    }

    /// The line a listing of one realm's queue is told under, on stderr.
    pub(super) fn note(&self) -> Option<String> {
        match self {
            RealmScope::Realm(realm) => Some(format!(
                "realm {realm}'s queue; --all-realms lists every realm's"
            )),
            RealmScope::All { fallback } => fallback.as_ref().map(|repo| {
                format!(
                    "no realm resolved for {}; listing every realm",
                    repo.display()
                )
            }),
        }
    }
}
