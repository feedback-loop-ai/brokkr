//! Which realms' logical queues a queue verb covers (decision 0152 ruling
//! 7): the active realm's by default, every realm's on `--all-realms` or
//! where no realm resolves, and a move refused for an entry of another
//! realm than the one it covers.

use std::path::Path;

use brokkr_runtime::realms::{World, WorldError};
use brokkr_store::EntryId;
use thiserror::Error;

use crate::cli_args::QueueScopeArgs;

/// The realms a queue verb covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RealmScope {
    /// Every realm's queue; `asked` when `--all-realms` named it.
    All { asked: bool },
    /// The queue of the one realm named.
    Realm(String),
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
fn named(realm: Option<&str>) -> String {
    match realm {
        Some(realm) => format!("realm {realm}'s queue"),
        None => "the queue of entries with no realm".to_string(),
    }
}

impl RealmScope {
    /// The scope `args` asks for without a map: `--realm`'s realm, else
    /// every realm's queue.
    pub(super) fn named(args: &QueueScopeArgs) -> RealmScope {
        match &args.realm {
            Some(realm) => RealmScope::Realm(realm.clone()),
            None => RealmScope::All {
                asked: args.all_realms,
            },
        }
    }

    /// The scope `args` asks for under `world`: `--all-realms`, `--realm`,
    /// else the realm the repository at `--repo` (else `workspace`)
    /// resolves to, consulting `journal` as a run's realm would; every
    /// realm's queue where none resolves.
    pub(super) fn resolve(
        args: &QueueScopeArgs,
        world: Option<&World>,
        (workspace, journal): (&Path, &Path),
    ) -> Result<RealmScope, WorldError> {
        let (RealmScope::All { asked: false }, Some(world)) = (RealmScope::named(args), world)
        else {
            return Ok(RealmScope::named(args));
        };
        let repo = args
            .repo
            .as_deref()
            .map_or_else(|| workspace.to_path_buf(), |repo| workspace.join(repo));
        let active = world.try_realm_for_at(&repo, Some(journal))?;
        Ok(active.map_or(RealmScope::All { asked: false }, |realm| {
            RealmScope::Realm(realm.name.clone())
        }))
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

    /// Is each listed entry labelled with its realm: on `--all-realms`, or
    /// wherever the listing holds more than one realm's queue?
    pub(super) fn labels<'a>(&self, mut realms: impl Iterator<Item = Option<&'a str>>) -> bool {
        let first = realms.next();
        matches!(self, RealmScope::All { asked: true }) || realms.any(|realm| Some(realm) != first)
    }

    /// The line a listing of one realm's queue is told under, on stderr.
    pub(super) fn note(&self) -> Option<String> {
        match self {
            RealmScope::Realm(realm) => Some(format!(
                "realm {realm}'s queue; --all-realms lists every realm's"
            )),
            RealmScope::All { .. } => None,
        }
    }
}
