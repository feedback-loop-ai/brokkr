//! The reach a workspace box is built from, as a record (decision 0065
//! slice two, U8a2c): what was sealed, how it is written and read, and the
//! read access the hands need to it. Observing the paths it names, sealing
//! it and building a box from it are the hands' (`hands::seal`,
//! `hands::drifted`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};

use super::StateKey;
use crate::object;

/// Decode an empty HOME in an older reach as absence.
fn read_home<'de, D: Deserializer<'de>>(read: D) -> Result<Option<PathBuf>, D::Error> {
    PathBuf::deserialize(read).map(present_home)
}

/// Keep the original wire spelling of an unsealed HOME for checked commands.
fn write_home<S: serde::Serializer>(home: &Option<PathBuf>, write: S) -> Result<S::Ok, S::Error> {
    home.as_deref().unwrap_or(Path::new("")).serialize(write)
}

/// The empty HOME spelling carries no path.
fn present_home(home: PathBuf) -> Option<PathBuf> {
    (!home.as_os_str().is_empty()).then_some(home)
}

// Declare the fields once. Direct deserialization keeps the CLI's reach
// grammar (decision 0127), while the driver reads objects at every depth.
macro_rules! reach_record {
    (
        $(#[$record_attr:meta])*
        $visibility:vis struct $record:ident, $driver:ident {
            $(
                $(#[$direct:meta])*
                $field:ident: $ty:ty $(=> [$driver_attr:meta])?
            ),+ $(,)?
        }
    ) => {
        $(#[$record_attr])*
        #[serde(deny_unknown_fields)]
        $visibility struct $record {
            $($(#[$direct])* $field: $ty,)+
        }

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct $driver {
            $($(#[$driver_attr])? $field: $ty,)+
        }

        impl $driver {
            fn into_record(self) -> $record {
                $record { $($field: self.$field,)+ }
            }
        }
    };
}

reach_record! {
    /// What one writer's boxes are built from, as it was sealed: the HOME its
    /// binds' `~/` named, the worktree, its two Git directories where it is a
    /// repository, each bind's source in the order the hands declare them, and
    /// the secrets store its boxes hide, by its canonical place and the
    /// absolute path the engine spells it at, or none. The store must be
    /// written, `null` where none is sealed: a reach without it does not read.
    /// The default seals nothing, and no box is built from it.
    #[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Sealed, DriverReach {
        #[serde(default, deserialize_with = "read_home", serialize_with = "write_home")]
        home: Option<PathBuf> => [serde(default, deserialize_with = "read_home")],
        worktree: Source => [serde(deserialize_with = "object::one")],
        git: Option<Git> => [serde(default, deserialize_with = "driver_git")],
        binds: Vec<Source> => [serde(deserialize_with = "object::list")],
        #[serde(deserialize_with = "Option::deserialize")]
        store: Option<Store> => [serde(deserialize_with = "object::optional")],
        /// The key of the run state whose root under `home` a server's and an
        /// exec box's session stands in (#1091 ar14, W3), sealed by admission
        /// beside the HOME; never read from the artifact root.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run_state: Option<StateKey> => [serde(default)],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        egress: Option<EgressMount> => [serde(default, deserialize_with = "object::optional")],
        /// The staged private Git common directory and read-only control files
        /// for a boxed seat in a linked worktree (decision 0138 ruling 7).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        private_common: Option<PrivateCommon> => [serde(default, deserialize_with = "driver_private_common")],
    }
}

reach_record! {
    /// The staged private Git common directory (`store`) and read-only control
    /// directory (`trusted`) for a boxed seat in a linked Git worktree
    /// (decision 0138 ruling 7).
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct PrivateCommon, DriverPrivateCommon {
        store: Source => [serde(deserialize_with = "object::one")],
        trusted: Source => [serde(deserialize_with = "object::one")],
    }
}

fn driver_private_common<'de, D: Deserializer<'de>>(
    reader: D,
) -> Result<Option<PrivateCommon>, D::Error> {
    object::optional::<_, DriverPrivateCommon>(reader)
        .map(|private| private.map(DriverPrivateCommon::into_record))
}

reach_record! {
    /// The worktree's Git directory and Git common directory, as sealed.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Git, DriverGit {
        dir: Source => [serde(deserialize_with = "object::one")],
        common: Source => [serde(deserialize_with = "object::one")],
    }
}

fn driver_git<'de, D: Deserializer<'de>>(reader: D) -> Result<Option<Git>, D::Error> {
    object::optional::<_, DriverGit>(reader).map(|git| git.map(DriverGit::into_record))
}

/// One path a box is built from: canonical where it resolves, as spelled
/// where it does not, and its device and inode where it stands.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    path: PathBuf,
    identity: Option<(u64, u64)>,
}

/// The secrets store a reach seals: its canonical place, and the absolute
/// spelling the engine configured it at, which must still lead there
/// (operator ruling 17 of 2026-10-25).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Store {
    place: PathBuf,
    spelling: PathBuf,
}

/// Per-launch host socket and opaque credential placeholders. Never authored
/// by the bundle, and never included in the manifest or durable seat input.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressMount {
    #[serde(deserialize_with = "object::one")]
    pub socket: Source,
    pub placeholders: std::collections::BTreeMap<String, String>,
}

impl std::fmt::Debug for EgressMount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EgressMount")
            .field("socket", &self.socket)
            .finish_non_exhaustive()
    }
}

impl Sealed {
    /// The reach of these parts, held exactly as handed: nothing is
    /// observed or resolved here.
    pub fn new(
        home: PathBuf,
        worktree: Source,
        git: Option<Git>,
        binds: Vec<Source>,
        store: Option<Store>,
    ) -> Sealed {
        Sealed {
            home: present_home(home),
            worktree,
            git,
            binds,
            store,
            run_state: None,
            private_common: None,
            egress: None,
        }
    }

    pub fn with_egress(mut self, mount: EgressMount) -> Self {
        self.egress = Some(mount);
        self
    }

    pub fn egress(&self) -> Option<&EgressMount> {
        self.egress.as_ref()
    }

    /// Seal the staged private Git common directory beside this reach
    /// (decision 0138 ruling 7).
    pub fn with_private_common(mut self, private_common: PrivateCommon) -> Sealed {
        self.private_common = Some(private_common);
        self
    }

    /// Seal the run state's key beside the HOME (#1091 ar14, W3), so a
    /// server or exec box places its session under the engine's protected
    /// per-user root.
    pub fn for_run_state(mut self, key: StateKey) -> Sealed {
        self.run_state = Some(key);
        self
    }

    /// Read the start input's reach, including one carried by its MCP command.
    pub fn read_driver<'de, D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        object::one(reader).map(DriverReach::into_record)
    }

    /// The HOME the binds' `~/` named, where one was sealed.
    pub fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    /// The worktree, as sealed.
    pub fn worktree(&self) -> &Source {
        &self.worktree
    }

    /// The two Git directories, where the worktree is a repository.
    pub fn git(&self) -> Option<&Git> {
        self.git.as_ref()
    }

    /// Each bind's source, in the order the hands declare the binds.
    pub fn binds(&self) -> &[Source] {
        &self.binds
    }

    /// The secrets store the boxes hide, where one is sealed.
    pub fn store(&self) -> Option<&Store> {
        self.store.as_ref()
    }

    /// The key of the run state whose root under `home` a server's and an
    /// exec box's session stands in, where sealed.
    pub fn run_state(&self) -> Option<&StateKey> {
        self.run_state.as_ref()
    }

    /// The staged private Git common directory for a linked worktree, where sealed.
    pub fn private_common(&self) -> Option<&PrivateCommon> {
        self.private_common.as_ref()
    }

    /// Return a copy of this reach with one additional sealed bind source.
    pub fn with_extra_bind(&self, extra: Source) -> Sealed {
        let mut sealed = self.clone();
        sealed.binds.push(extra);
        sealed
    }
}

impl PrivateCommon {
    /// The staged private Git common directory and read-only control files, as sealed.
    pub fn new(store: Source, trusted: Source) -> PrivateCommon {
        PrivateCommon { store, trusted }
    }

    /// The private common directory bound read-write for the seat.
    pub fn store(&self) -> &Source {
        &self.store
    }

    /// The read-only staged control files directory.
    pub fn trusted(&self) -> &Source {
        &self.trusted
    }
}

impl Git {
    /// The worktree's Git directory and Git common directory, as sealed.
    pub fn new(dir: Source, common: Source) -> Git {
        Git { dir, common }
    }

    /// The per-worktree Git directory.
    pub fn dir(&self) -> &Source {
        &self.dir
    }

    /// The shared Git directory.
    pub fn common(&self) -> &Source {
        &self.common
    }
}

impl Source {
    /// The source at `path` with the device and inode seen there, or none.
    pub fn new(path: PathBuf, identity: Option<(u64, u64)>) -> Source {
        Source { path, identity }
    }

    /// The path sealed.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The device and inode sealed, none where nothing stood.
    pub fn identity(&self) -> Option<(u64, u64)> {
        self.identity
    }
}

impl Store {
    /// The store the engine keeps at `place`, configured at `spelling`, as
    /// it hands them: the place it resolved once for the run, never
    /// resolved again here (ruling 18).
    pub fn new(place: PathBuf, spelling: PathBuf) -> Store {
        Store { place, spelling }
    }

    /// The store's canonical place.
    pub fn place(&self) -> &Path {
        &self.place
    }

    /// The absolute spelling the engine configured the store at.
    pub fn spelling(&self) -> &Path {
        &self.spelling
    }
}

#[cfg(test)]
mod tests;
