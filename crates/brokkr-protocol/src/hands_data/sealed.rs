//! The reach a workspace box is built from, as a record (decision 0065
//! slice two, U8a2c): what was sealed, how it is written and read, and the
//! read access the hands need to it. Observing the paths it names, sealing
//! it and building a box from it are the hands' (`hands::seal`,
//! `hands::drifted`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};

use crate::object;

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
        home: PathBuf,
        worktree: Source => [serde(deserialize_with = "object::one")],
        git: Option<Git> => [serde(default, deserialize_with = "driver_git")],
        binds: Vec<Source> => [serde(deserialize_with = "object::list")],
        #[serde(deserialize_with = "Option::deserialize")]
        store: Option<Store> => [serde(deserialize_with = "object::optional")],
    }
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
            home,
            worktree,
            git,
            binds,
            store,
        }
    }

    /// Read the start input's reach, including one carried by its MCP command.
    pub fn read_driver<'de, D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        object::one(reader).map(DriverReach::into_record)
    }

    /// The HOME the binds' `~/` named.
    pub fn home(&self) -> &Path {
        &self.home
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
