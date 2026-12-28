//! Where a workspace keeps what Brokkr reads and writes (decision 0083):
//! an adopter's `.brokkr/` folder, or a recipe library's own layout. This
//! module is the one judgement of a workspace's layout ([`Layout`]): the
//! walk to the repository's root, the nested folder's refusal, the root's
//! `.brokkr` entry, the library mark, the old layouts, the no-place rule
//! and the map's presence. The CLI's verbs, a launch, a queued launch,
//! the engine and the map's default all take it from the same workspace,
//! so none can admit what another refuses (ruling 3).

use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use brokkr_core::realms::DEFAULT_MAP_FILE;
use thiserror::Error;

use crate::bundle::{CompileError, DEFAULT_ADAPTERS_DIR, DEFAULT_AGENTS_DIR};

/// The adopter's folder, at a repository's root (ruling 1).
pub const FOLDER: &str = ".brokkr";

/// The folder's runtime state, ignored by git and never pinned: the name
/// a folder bundle's walk skips beside [`UNPINNED_TOP_LEVEL`] (ruling 1).
pub const STATE: &str = "state";

/// In-workspace scratch, prompt, work, and result directory under `.brokkr/`
/// when container `workspace_scratch` mode is opted into (#1570): cleanly
/// gitignored and never pinned into bundle identity or deliverables.
pub const WORK: &str = "work";

/// The in-workspace scratch/work/result root `<workdir>/.brokkr/work` (#1570).
pub fn workspace_work_dir(workdir: &Path) -> PathBuf {
    workdir.join(FOLDER).join(WORK)
}

/// A place a workspace's readers cannot take, refused by name with its
/// path rather than read as the library layout or as no map (decision
/// 0083; the operator's ruling of 2026-09-26: fail closed on what cannot
/// be read).
#[derive(Debug, Error)]
pub enum PlacesError {
    /// A `.brokkr` entry the walk met below the repository's root.
    #[error(
        "{}/{FOLDER} is not at this repository's root {} (decision 0083); Brokkr reads only \
         {}/{FOLDER}: move or remove it",
        .path.display(),
        .root.display(),
        .root.display()
    )]
    Nested { path: PathBuf, root: PathBuf },
    /// A root `.brokkr` that is not a directory, a link included.
    #[error(
        "{}/{FOLDER} is not a directory (decision 0083); Brokkr's folder must be one: move or \
         remove it",
        .root.display()
    )]
    NotADirectory { root: PathBuf },
    /// The default map's place holds something that is not a file.
    #[error(
        "{} is not a file (decision 0083): the default realms map is a file, or a link to one; \
         move or remove it",
        .path.display()
    )]
    MapNotAFile { path: PathBuf },
    /// The default map's place is a link to nothing.
    #[error(
        "{} is a link to nothing (decision 0083 ruling 4: a linked entry is the entry); mend or \
         remove the link",
        .path.display()
    )]
    MapDangling { path: PathBuf },
    /// An entry that cannot be read at all.
    #[error("reading {}: {source}", .path.display())]
    Unreadable {
        path: PathBuf,
        source: std::io::Error,
    },
    /// A shelf that cannot be read ([`resolving_shelf`], #697): what stands
    /// `at` it, or above it, does not resolve to a directory, for its
    /// `cause`.
    #[error(
        "the {origin} shelf {} cannot be read (#697): {}: {cause}; a shelf that cannot be read \
         is never read as an empty one, so mend or remove it; nothing was run or installed",
        .shelf.display(),
        .at.display()
    )]
    ShelfUnread {
        origin: Origin,
        shelf: PathBuf,
        at: PathBuf,
        cause: std::io::Error,
    },
    /// A shelf spelled through `..` beneath `at`, the nearest entry of it
    /// that stands ([`resolving_shelf`], #726).
    #[error(
        "the {origin} shelf {} climbs by '..' out of a directory that does not stand beneath {} \
         (#726): a shelf spelled through what does not exist is never read as an empty one, so \
         spell it without the '..'; nothing was run or installed",
        .shelf.display(),
        .at.display()
    )]
    ShelfClimbs {
        origin: Origin,
        shelf: PathBuf,
        at: PathBuf,
    },
    /// A state fact with no place: no folder, no library, and no old
    /// layout's own entry for the `--db` escape (ruling 2's step 4).
    #[error(
        "no {FOLDER}/ folder from {} up to {}, and {} is not a recipe library (decision 0083); \
         nothing was created: run `brokkr init .` from {}",
        .cwd.display(),
        .root.display(),
        .root.display(),
        .root.display()
    )]
    NoPlace { cwd: PathBuf, root: PathBuf },
    /// A dispatched run id that cannot safely name a single directory under
    /// the journal's folder state (decision 0138 ruling 4).
    #[error(
        "run id '{run_id}' is not a safe directory name for dispatched run state (decision 0138 ruling 4)"
    )]
    UnsafeRunId { run_id: String },
    /// The real journal lives inside the operated worktree and no external
    /// state root (`XDG_STATE_HOME` or `HOME`) stands outside that tree
    /// (decision 0138 ruling 4).
    #[error(
        "journal '{}' stands inside worktree '{}' and neither XDG_STATE_HOME nor HOME provides an external state directory outside the tree (decision 0138 ruling 4)",
        journal.display(),
        tree.display()
    )]
    DispatchedStateInsideTree { journal: PathBuf, tree: PathBuf },
    /// A remote journal requires an external host state root.
    #[error(
        "neither XDG_STATE_HOME nor HOME provides a dispatched state directory outside worktree '{}' (decision 0138 ruling 4)",
        tree.display()
    )]
    RemoteDispatchedStateInsideTree { tree: PathBuf },
    /// A path exceeded maximum symlink depth (possible symlink cycle) during
    /// canonical normalization (decision 0138 ruling 4).
    #[error(
        "path '{}' exceeds maximum symlink depth (possible symlink cycle)",
        path.display()
    )]
    SymlinkCycle { path: PathBuf },
}

/// The refusal of the entry at `path`, which cannot be read.
fn unreadable(path: &Path) -> impl FnOnce(std::io::Error) -> PlacesError + '_ {
    move |source| PlacesError::Unreadable {
        path: path.to_path_buf(),
        source,
    }
}

/// The old root layout's signature, `init`'s bundle, and a library's
/// mark under each `recipes/<name>/`.
pub const BUNDLE: &str = "bundle.json";

/// The named recipes' directory: a library's at its root (decision 0078),
/// and the folder's shelf in `.brokkr/` (#696), which a folder bundle's
/// walk skips beside [`STATE`] and composes its base from.
pub const RECIPES: &str = "recipes";

/// The personal shelf (#697): the operator's own named recipes, `recipes`
/// in the machine's configuration directory beside `host.json`
/// (`$XDG_CONFIG_HOME/brokkr`, else `$HOME/.config/brokkr`), never in a
/// repository, so no library mark is judged there. Placed by the one root
/// `host.json` is, and refused as its lookup is where neither names an
/// absolute directory.
pub fn personal_shelf(
    xdg: Option<OsString>,
    home: Option<OsString>,
) -> Result<PathBuf, crate::admission::HostError> {
    Ok(crate::admission::config_dir(xdg, home)?.join(RECIPES))
}

/// [`personal_shelf`] as this process's environment places it: the one
/// read of `XDG_CONFIG_HOME` and `HOME` that the CLI's verbs and every
/// compile's shelves take (#697).
pub fn personal_shelf_here() -> Result<PathBuf, crate::admission::HostError> {
    personal_shelf(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
}

mod shelves;
pub(crate) use shelves::Shelves;
pub use shelves::{resolving_shelf, ComposedLayer, Named, Origin, ResolvedShelf, ShelfRefusal};

/// A recipe library's run-local directory, beside the operated
/// repository, as it has always been (ruling 3's last column).
pub const LIBRARY_STATE: &str = ".forge";

/// The secrets store's name in the run-local directory, where the engine
/// threads it and where the CLI's secrets verbs default (decision 0012).
pub const SECRETS: &str = "secrets.env";

mod secrets;
pub use secrets::{
    host_secrets, host_secrets_here, resolve_secrets_store, resolve_secrets_store_here,
    SecretsStore, SecretsStoreError, SecretsStoreSource,
};
pub(crate) use secrets::{kept_store_place, KeptStore};

/// The journal's name in the run-local directory, which a command opens
/// when neither a map nor `--db` names one (ruling 2).
///
/// It is a fallback, not the steady state. Same-realm parallel burns
/// belong in the realm's one `journal` from `realms.json`, which several
/// `brokkr` processes driving different runs can share safely — measured
/// and fenced at the store layer, see `brokkr_store`'s module doc.
/// Reaching for a journal per worktree to keep parallel burns apart is
/// emergency isolation: it buys nothing the shared journal does not
/// already give, and it scatters one realm's history across files that
/// no single reader can fold together.
pub const JOURNAL: &str = "forge.db";

/// The top-level names every bundle's manifest walk skips (decisions 0042
/// and 0065): workspace declarations pinned into the run manifest, and
/// the operator's capability definitions.
pub(crate) const UNPINNED_TOP_LEVEL: [&str; 3] = [
    DEFAULT_MAP_FILE,
    "dialects",
    crate::capabilities::DEFINITIONS_DIR,
];

/// Git's own metadata directory: never bundle bytes, whatever git says
/// about it (#908).
pub(crate) const GIT: &str = ".git";

/// Why the walk of a layer skips a relative path: one of the fixed
/// answers, or git's own verdict on the path (#908). A closed set matched
/// exhaustively, so a new skip cannot be silently read as operator
/// configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Skip {
    /// One of [`UNPINNED_TOP_LEVEL`].
    Workspace,
    /// A folder bundle's [`STATE`].
    State,
    /// A folder bundle's shelf, [`RECIPES`].
    Shelf,
    /// [`GIT`].
    GitMetadata,
    /// A path git reports ignored for the bundle's repository, and every
    /// entry beneath an ignored tree.
    GitIgnored,
}

/// A git question the bundle's walk could not get answered (#908):
/// refused by name rather than read as "pin everything" or "skip
/// everything".
#[derive(Debug, PartialEq, Eq, Error)]
pub enum SkipError {
    #[error(
        "asking git which trees the bundle at {} ignores failed ({detail}); a bundle's walk \
         skips a git-ignored tree only when git says so, never by guessing",
        .bundle.display()
    )]
    Git {
        bundle: PathBuf,
        detail: String,
        kind: Option<std::io::ErrorKind>,
    },
    #[error(transparent)]
    Pin(#[from] brokkr_hands::hands::GitPinError),
}

/// Why the walk of the layer at `dir`, its canonical directory, skips the
/// entry at `rel`, its path relative to `dir`, or `None` when it pins it.
/// [`Skip`] has one home here: one of [`UNPINNED_TOP_LEVEL`], a folder
/// bundle's [`STATE`] (decision 0083) or shelf [`RECIPES`] (#696), git's
/// metadata [`GIT`], or any path git reports ignored for the bundle's
/// repository (#908).
///
/// The fixed names are judged by `rel`'s first component, so the walk
/// skips a top-level tree whole while a consumed input or a pinned script
/// under it is refused by the same answer. The git question is asked of
/// the full relative path, so an ignored tree nested at any depth is
/// skipped and a consumed file inside one is refused (#908).
///
/// A scaffold may also be the workspace brokkr is invoked from (decision
/// 0042): its realm map and dialect library are workspace declarations
/// pinned into the RUN manifest, never bundle files, and an unconsulted
/// capability definition is no second source of bundle identity (decision
/// 0065). A bundle outside any git work tree skips only [`GIT`], and a
/// layer whose layout cannot be read pins its `state/` and `recipes/` as
/// every other bundle always did: pinning more never lets a file change
/// unseen. The bundle's file walk, its consumed inputs, its pinned-script
/// lookup and its skip reason all ask this one function, so they cannot
/// drift.
#[cfg(test)]
pub(crate) fn unpinned_reason(dir: &Path, rel: &Path) -> Result<Option<Skip>, SkipError> {
    unpinned_reason_under(dir, rel, brokkr_hands::hands::HandsBoundary::Namespace)
}

pub(crate) fn unpinned_reason_under(
    dir: &Path,
    rel: &Path,
    boundary: brokkr_hands::hands::HandsBoundary,
) -> Result<Option<Skip>, SkipError> {
    if let Some(name) = first_name(rel) {
        if [STATE, WORK, RECIPES].contains(&name) && matches!(folder_bundle(dir), Ok(Some(_))) {
            return Ok(Some(match name {
                STATE | WORK => Skip::State,
                _ => Skip::Shelf,
            }));
        }
        if UNPINNED_TOP_LEVEL.contains(&name) {
            return Ok(Some(Skip::Workspace));
        }
        if name == GIT {
            return Ok(Some(Skip::GitMetadata));
        }
    }
    let Some(path) = relative_text(rel) else {
        // A name JSON cannot represent is refused by the walk that writes
        // its keys, naming it; it is never asked of git lossily.
        return Ok(None);
    };
    Ok(ignored::git_ignored_under(dir, &path, boundary)?.then_some(Skip::GitIgnored))
}

/// The first named component of `rel`, if it has one.
fn first_name(rel: &Path) -> Option<&str> {
    match rel.components().next()? {
        std::path::Component::Normal(name) => name.to_str(),
        _ => None,
    }
}

/// `rel` as git spells it, slash-joined, or `None` when a component is
/// not UTF-8: a name git cannot be asked about is left to the walk that
/// refuses it by name.
fn relative_text(rel: &Path) -> Option<String> {
    let parts = rel
        .components()
        .map(|part| match part {
            std::path::Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// What a skipped path holds, in the words of the refusal of a path under
/// it.
pub(crate) fn unpinned_holds(skip: Skip) -> &'static str {
    match skip {
        Skip::Workspace => "operator configuration",
        Skip::State => "the folder's runtime state, which a run writes",
        Skip::Shelf => "the folder's shelf, whose named recipes are bundles of their own (#696)",
        Skip::GitMetadata => "git's own metadata, which no bundle pins",
        Skip::GitIgnored => {
            "a tree git ignores in the bundle's repository, whose bytes are not part of the \
             bundle's identity"
        }
    }
}

mod ignored;
pub use ignored::git_ignored;
#[cfg(test)]
use ignored::git_refusal;

/// The repository root of a folder bundle, by the one judgement of a
/// layout (ruling 1): `dir`, a layer's canonical directory, is
/// `<root>/.brokkr`, where `<root>` is its repository's root ([`root`])
/// and holds the folder ([`Kind::Folder`]). Every other directory named
/// `.brokkr`, a library's recipe or one below the root, is an ordinary
/// bundle, never one by its name alone. `recipes add` asks it of every
/// recipe it plans, so it never copies a folder bundle as one (#696).
pub fn folder_bundle(dir: &Path) -> Result<Option<&Path>, PlacesError> {
    let named = dir.file_name() == Some(FOLDER.as_ref());
    let Some(parent) = dir.parent().filter(|_| named) else {
        return Ok(None);
    };
    let folder = root(parent)? == parent && Kind::of(parent)? == Kind::Folder;
    Ok(folder.then_some(parent))
}

/// The agent library, the adapters, the named recipes and the default map
/// a workspace's launches read. Where their run-local state stands is
/// [`Layout::state`]'s to judge, because a workspace with no place for it
/// refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    pub agents: PathBuf,
    pub adapters: PathBuf,
    /// The named recipes: the folder's shelf, `.brokkr/recipes` (#696),
    /// else the library's `recipes`.
    pub recipes: PathBuf,
    /// The map a workspace adopts when none is named, if it is there.
    pub(crate) map: PathBuf,
}

impl Places {
    /// The places of `workspace`, by the walk every reader takes
    /// ([`Layout::discover`]): the folder's at the root the walk reaches,
    /// else the library layout relative to `workspace`. A nested
    /// `.brokkr`, and a root `.brokkr` that is not a directory, refuse,
    /// never falling back to the library layout.
    pub fn of(workspace: &Path) -> Result<Places, PlacesError> {
        Ok(Layout::discover(workspace)?.places())
    }

    /// The places under `dir`: a folder, or a library's workspace.
    fn under(dir: &Path) -> Places {
        Places {
            agents: dir.join(DEFAULT_AGENTS_DIR),
            adapters: dir.join(DEFAULT_ADAPTERS_DIR),
            recipes: dir.join(RECIPES),
            map: dir.join(DEFAULT_MAP_FILE),
        }
    }
}

/// A workspace's layout (ruling 2): where the walk from it began, the
/// repository root the walk reached, the workspace as it was handed, and
/// what the root holds. The one judgement the CLI's verbs and every
/// dispatch share, so a queued launch is never admitted where `brokkr
/// run` refuses.
#[derive(Debug, Clone)]
pub struct Layout {
    cwd: PathBuf,
    root: PathBuf,
    workspace: PathBuf,
    kind: Kind,
}

impl Layout {
    /// Walk up from `workspace` to the repository root ([`root`]); refuse
    /// a `.brokkr` below the root, and a root `.brokkr` that is not a
    /// directory, before anything is opened. The walk is over the real
    /// directory's ancestors, every link resolved, as the CLI's working
    /// directory names them: a queued workspace that has since become a
    /// link is judged where it now stands, never along the chain its old
    /// name spells. A workspace that cannot be resolved refuses by name.
    pub fn discover(workspace: &Path) -> Result<Layout, PlacesError> {
        let cwd = std::path::absolute(workspace)
            .and_then(std::fs::canonicalize)
            .map_err(unreadable(workspace))?;
        let root = root(&cwd)?;
        for dir in cwd.ancestors().take_while(|dir| *dir != root) {
            if stands(dir, FOLDER)? {
                let path = dir.to_path_buf();
                return Err(PlacesError::Nested { path, root });
            }
        }
        Layout::at(cwd, root, workspace)
    }

    fn at(cwd: PathBuf, root: PathBuf, workspace: &Path) -> Result<Layout, PlacesError> {
        // A library outranks a folder beside it, so its journal never
        // moves to a fresh one under the folder.
        let kind = Kind::of(&root)?;
        Ok(Layout {
            cwd,
            root,
            workspace: workspace.to_path_buf(),
            kind,
        })
    }

    /// What the root holds.
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// The real directory the walk began in, every link resolved.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// The repository root the walk reached.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The tree a workspace's places resolve against: the root, where the
    /// folder is, else the workspace as handed, which a library's facts
    /// still resolve against exactly as they always did.
    pub fn workspace(&self) -> PathBuf {
        match self.kind {
            Kind::Folder => self.root.clone(),
            Kind::Library | Kind::Bare => self.workspace.clone(),
        }
    }

    /// The agent library, the adapters and the default map: the folder's,
    /// else the library layout relative to the workspace as handed.
    pub fn places(&self) -> Places {
        match self.kind {
            Kind::Folder => Places::under(&self.root.join(FOLDER)),
            Kind::Library | Kind::Bare => Places::under(&self.workspace),
        }
    }

    /// The run-local state directory, by `Kind::state`'s one rule.
    /// `escape` is a journal named outright, `--db` or a dispatch's.
    pub fn state(&self, escape: bool) -> Result<Option<PathBuf>, PlacesError> {
        self.kind.state(&self.cwd, &self.root, escape)
    }

    /// The old shape the root holds, if any (ruling 4). A recipe library
    /// keeps its layout and holds none (the operator's ruling 1 of
    /// 2026-10-13).
    pub fn old(&self) -> Result<Option<Old>, PlacesError> {
        let bundle = stands(&self.root, BUNDLE)?;
        let forge = stands(&self.root, LIBRARY_STATE)?;
        Ok(match self.kind {
            Kind::Library => None,
            Kind::Bare if bundle => Some(Old::Root),
            Kind::Bare if forge => Some(Old::StateOnly),
            Kind::Bare => None,
            Kind::Folder => self.half_moved(bundle, forge)?,
        })
    }

    /// The half-moved shape: each Brokkr entry left beside the folder.
    fn half_moved(&self, bundle: bool, forge: bool) -> Result<Option<Old>, PlacesError> {
        let left: Vec<PathBuf> = [(bundle, BUNDLE), (forge, LIBRARY_STATE)]
            .into_iter()
            .filter(|(stands, _)| *stands)
            .map(|(_, name)| self.root.join(name))
            .collect();
        let both_journals = stands(&self.root, &format!("{LIBRARY_STATE}/{JOURNAL}"))?
            && stands(&self.root, &format!("{FOLDER}/{STATE}/{JOURNAL}"))?;
        Ok((!left.is_empty()).then_some(Old::HalfMoved {
            left,
            both_journals,
        }))
    }
}

/// The old shapes of ruling 4 a root can hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Old {
    /// No folder, and a root `bundle.json`: `init`'s old output.
    Root,
    /// No folder, no root `bundle.json`, and a root `.forge` entry.
    StateOnly,
    /// A folder, and Brokkr entries still at its root: each one left, and
    /// whether an entry stands at the journal's name both in `.forge/` and
    /// in the folder's state, judged as the entry itself, so a link there
    /// counts whatever it names, a link to nothing included.
    HalfMoved {
        left: Vec<PathBuf>,
        both_journals: bool,
    },
}

/// What a repository root holds, as ruling 2 tells it: the one judgement
/// the CLI's discovery and every re-derivation at dispatch share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `<root>/.brokkr` is a directory, and the root is no library.
    Folder,
    /// A `recipes/<name>/bundle.json` at the root, which keeps its own
    /// layout whatever else stands there (the operator's ruling 1).
    Library,
    /// Neither.
    Bare,
}

impl Kind {
    /// What `root` holds. A root `.brokkr` that is not a directory, and a
    /// `.brokkr` or a library mark that cannot be read, refuse by name.
    fn of(root: &Path) -> Result<Kind, PlacesError> {
        Ok(match folder(root)? {
            Some(_) => Kind::Folder,
            None if library(root)? => Kind::Library,
            None => Kind::Bare,
        })
    }

    /// The run-local state directory of `root`, which holds `self`: the
    /// folder's `state/`, `None` for a library's own `.forge/`, or no
    /// place at all (ruling 2's step 4). `escape` is a journal named
    /// outright, `--db` or a dispatch's: with no folder and no library,
    /// the state then takes the library column where an old layout's own
    /// entry stands at the root, and nowhere else. `cwd` is where the
    /// walk to `root` began, for the refusal's words.
    fn state(self, cwd: &Path, root: &Path, escape: bool) -> Result<Option<PathBuf>, PlacesError> {
        match self {
            Kind::Folder => Ok(Some(root.join(FOLDER).join(STATE))),
            Kind::Library => Ok(None),
            Kind::Bare if escape && holds_old(root)? => Ok(None),
            Kind::Bare => Err(PlacesError::NoPlace {
                cwd: cwd.to_path_buf(),
                root: root.to_path_buf(),
            }),
        }
    }
}

/// Whether `root` holds a root layout's `bundle.json` or a state-only
/// layout's `.forge`, link or not: what the `--db` escape reads as that
/// layout's own.
fn holds_old(root: &Path) -> Result<bool, PlacesError> {
    Ok(stands(root, BUNDLE)? || stands(root, LIBRARY_STATE)?)
}

/// Whether anything stands at `name` under `dir`, link or not. An entry
/// that cannot be read refuses, never taken as absent.
fn stands(dir: &Path, name: &str) -> Result<bool, PlacesError> {
    let path = dir.join(name);
    let found = entry(&path).map_err(unreadable(&path))?;
    Ok(found.is_some())
}

/// The repository root above `cwd`, an absolute path: the first directory
/// holding a `.git` entry, or `cwd` itself outside any repository. An
/// entry the walk cannot read refuses, never taken as absent. The walk is
/// over the path as it is named, which [`Layout::discover`] resolves
/// first.
pub fn root(cwd: &Path) -> Result<PathBuf, PlacesError> {
    for dir in cwd.ancestors() {
        let git = dir.join(".git");
        if entry(&git).map_err(unreadable(&git))?.is_some() {
            return Ok(dir.to_path_buf());
        }
    }
    Ok(cwd.to_path_buf())
}

/// The run-local state a launch from `workspace` writes in, judged again
/// at dispatch by the CLI's own walk ([`Layout::discover`]) and rule
/// ([`Layout::state`]): a `.brokkr` made below the root since the launch
/// was queued refuses as `brokkr run` would; the journal a launch is
/// handed is always named, so the escape is taken; and a workspace whose
/// folder has gone since it was queued, with no library and no old layout
/// standing, refuses rather than writing a `.forge/` into a bare
/// repository.
pub fn state_of(workspace: &Path) -> Result<Option<PathBuf>, PlacesError> {
    Layout::discover(workspace)?.state(true)
}

/// The one judgement of a root's `.brokkr` entry, which every walk's
/// [`Kind`] takes: the folder
/// when the entry itself, never read through a link, is a directory and
/// `workspace` is no recipe library (a library keeps its own layout, a
/// `.brokkr` beside it included: the operator's ruling 1 of 2026-10-13 on
/// #634); `None` when nothing stands there; and a refusal for anything
/// else, or an entry that cannot be read.
fn folder(workspace: &Path) -> Result<Option<PathBuf>, PlacesError> {
    let folder = workspace.join(FOLDER);
    match entry(&folder).map_err(unreadable(&folder))? {
        Some(found) if !found.is_dir() => Err(PlacesError::NotADirectory {
            root: workspace.to_path_buf(),
        }),
        Some(_) if library(workspace)? => Ok(None),
        found => Ok(found.map(|_| folder)),
    }
}

/// Whether an error says nothing stands at a path: nothing does, or
/// nothing can because a parent is a file.
fn absent(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// What stands at `path`, judged by the entry itself and never through a
/// link: `None` when nothing does, or nothing can because a parent is a
/// file.
pub fn entry(path: &Path) -> std::io::Result<Option<std::fs::Metadata>> {
    match std::fs::symlink_metadata(path) {
        Ok(found) => Ok(Some(found)),
        Err(error) if absent(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The map `workspace` adopts when none is named, if one is there: the
/// one presence rule for a launch, a queued launch and every read of the
/// default (decision 0083 ruling 2). Nothing at its place is no map; a
/// regular file, or a link that resolves to one ([`resolved`]), is the
/// map; anything else refuses with its path.
pub(crate) fn default_map(workspace: &Path) -> Result<Option<PathBuf>, PlacesError> {
    let map = Places::of(workspace)?.map;
    match resolved(&map) {
        Ok(None) => Ok(None),
        Ok(Some(target)) if target.is_file() => Ok(Some(map)),
        Ok(Some(_)) => Err(PlacesError::MapNotAFile { path: map }),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            Err(PlacesError::MapDangling { path: map })
        }
        Err(source) => Err(PlacesError::Unreadable { path: map, source }),
    }
}

/// Where the entry at `path` resolves (ruling 4: a linked entry is the
/// entry): `None` when nothing stands there, else the real path it, or
/// the end of its links, names. A link to nothing fails with `NotFound`,
/// and a looping link, or a path through a file, with its own error, so
/// none is read as absent: the one absent-versus-unreadable judgement the
/// default map ([`default_map`]) and a recipe shelf (#697) take. The path
/// is rebuilt from its components first, so the entry judged is the entry
/// itself: a trailing separator would read through a link to its target,
/// and a link to nothing would read as nothing there.
pub fn resolved(path: &Path) -> std::io::Result<Option<PathBuf>> {
    let entry: PathBuf = path.components().collect();
    match std::fs::symlink_metadata(&entry) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        _ => std::fs::canonicalize(&entry).map(Some),
    }
}

/// A recipe library's one mark (ruling 4): a `recipes/<name>/bundle.json`
/// at `root`, because a library's bundles live under `recipes/` (decision
/// 0078) and `init` never wrote one. Nothing at `recipes` is no library;
/// a `recipes/` that cannot be listed, an entry of it that cannot be
/// read, or a `bundle.json` whose presence cannot be read refuses by name
/// rather than choosing a layout (the operator's ruling of 2026-09-26:
/// fail closed on what cannot be read).
fn library(root: &Path) -> Result<bool, PlacesError> {
    let recipes = root.join(RECIPES);
    let listed = match std::fs::read_dir(&recipes) {
        Err(error) if absent(&error) => return Ok(false),
        listed => listed.map_err(unreadable(&recipes))?,
    };
    for recipe in listed {
        let bundle = recipe.map_err(unreadable(&recipes))?.path().join(BUNDLE);
        if marks(&bundle)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a library's mark stands at `path`: a file, or a link that
/// resolves to one (ruling 4: a linked entry is the entry). Nothing there
/// is no mark; a link to nothing, or an entry that cannot be read,
/// refuses with its path.
fn marks(path: &Path) -> Result<bool, PlacesError> {
    match std::fs::metadata(path) {
        Ok(found) => Ok(found.is_file()),
        Err(error) if absent(&error) && entry(path).map_err(unreadable(path))?.is_none() => {
            Ok(false)
        }
        Err(source) => Err(unreadable(path)(source)),
    }
}

/// Subdirectory under a journal's folder state holding per-run local state
/// (`results`, `artifacts`, `secrets`) for dispatched runs (decision 0138 ruling 4).
pub(crate) const DISPATCHED_RUNS: &str = "runs";

/// Subdirectory holding a storage port's detached driver logs: under an
/// `fs:` store's root, or under the external state root for a journal with
/// no local path (decision 0148 ruling 3.5).
pub(crate) const DRIVERS: &str = "drivers";

/// Normalize `path` for canonical path comparison even when components do not
/// exist yet: walks components left-to-right, resolving live and dangling
/// symlinks before applying `..` (including after popped missing components),
/// and fails closed with [`PlacesError::SymlinkCycle`] on symlink cycles.
pub(crate) fn comparable_path(path: &Path) -> Result<PathBuf, PlacesError> {
    brokkr_store::canonical_worktree_path(path).map_err(|_| PlacesError::SymlinkCycle {
        path: path.to_path_buf(),
    })
}

/// External Brokkr state directory from XDG/HOME: `$XDG_STATE_HOME/brokkr`,
/// else `$HOME/.local/state/brokkr`. Relative env values are passed over per
/// the XDG base directory specification.
pub(crate) fn xdg_brokkr_state(
    xdg_state: Option<OsString>,
    home: Option<OsString>,
) -> Option<PathBuf> {
    let absolute = |dir: Option<OsString>| dir.map(PathBuf::from).filter(|dir| dir.is_absolute());
    let state_home = absolute(xdg_state)
        .or_else(|| absolute(home).map(|home| home.join(".local").join("state")))?;
    Some(state_home.join("brokkr"))
}

/// The journal's folder state directory: the canonical parent directory of
/// `journal`, outside any managed worktree (decision 0138 ruling 4).
pub(crate) fn journal_state_dir(journal: &Path) -> Result<PathBuf, PlacesError> {
    let resolved = comparable_path(journal)?;
    Ok(resolved.parent().unwrap_or(Path::new(".")).to_path_buf())
}

/// The `runs/` subdirectory standing beside `journal` after canonicalizing any
/// symlinked journal path.
pub(crate) fn journal_runs_dir(journal: &Path) -> Result<PathBuf, PlacesError> {
    Ok(journal_state_dir(journal)?.join(DISPATCHED_RUNS))
}

/// Return `<base>/runs` (or `<base>/runs/<run_id>`) when its normalized path
/// and parent `runs/` directory stand strictly outside `real_tree`.
fn runs_outside_tree(
    base: &Path,
    run_id: Option<&str>,
    real_tree: &Path,
) -> Result<Option<PathBuf>, PlacesError> {
    let real_base = comparable_path(base)?;
    if real_base.starts_with(real_tree) {
        return Ok(None);
    }
    let real_runs = comparable_path(&real_base.join(DISPATCHED_RUNS))?;
    if real_runs.starts_with(real_tree) {
        return Ok(None);
    }
    let Some(run_id) = run_id else {
        return Ok(Some(real_runs));
    };
    let real_run = comparable_path(&real_runs.join(run_id))?;
    Ok((!real_run.starts_with(real_tree)).then_some(real_run))
}

fn select_dispatched_path_in(
    journal: &Path,
    tree: &Path,
    run_id: Option<&str>,
    xdg_state: Option<OsString>,
    home: Option<OsString>,
) -> Result<PathBuf, PlacesError> {
    let real_journal = comparable_path(journal)?;
    let journal_dir = real_journal.parent().unwrap_or(Path::new("."));
    let real_tree = comparable_path(tree)?;
    if let Some(found) = runs_outside_tree(journal_dir, run_id, &real_tree)? {
        return Ok(found);
    }
    if let Some(found) = xdg_dispatched_path(&real_tree, run_id, xdg_state, home)? {
        return Ok(found);
    }
    Err(PlacesError::DispatchedStateInsideTree {
        journal: real_journal,
        tree: real_tree,
    })
}

/// External parent directory holding dispatched per-run state directories
/// (`<root>/runs`) strictly outside `tree`: beside `journal` after resolving
/// symlinks when that directory stands outside `tree`, else under the external
/// XDG/HOME state root (decision 0138 ruling 4).
pub(crate) fn dispatched_runs_root_in(
    journal: &Path,
    tree: &Path,
    xdg_state: Option<OsString>,
    home: Option<OsString>,
) -> Result<PathBuf, PlacesError> {
    select_dispatched_path_in(journal, tree, None, xdg_state, home)
}

/// [`dispatched_runs_root_in`] reading `XDG_STATE_HOME` and `HOME` from the
/// process environment.
pub(crate) fn dispatched_runs_root(journal: &Path, tree: &Path) -> Result<PathBuf, PlacesError> {
    dispatched_runs_root_in(
        journal,
        tree,
        std::env::var_os("XDG_STATE_HOME"),
        std::env::var_os("HOME"),
    )
}

/// [`dispatched_run_local`] with explicit `XDG_STATE_HOME` / `HOME` values for
/// hermetic tests.
pub(crate) fn dispatched_run_local_in(
    journal: &Path,
    tree: &Path,
    run_id: &str,
    xdg_state: Option<OsString>,
    home: Option<OsString>,
) -> Result<PathBuf, PlacesError> {
    if !crate::run_lock::safe(run_id) {
        return Err(PlacesError::UnsafeRunId {
            run_id: run_id.to_string(),
        });
    }
    select_dispatched_path_in(journal, tree, Some(run_id), xdg_state, home)
}

fn xdg_dispatched_path(
    real_tree: &Path,
    run_id: Option<&str>,
    xdg_state: Option<OsString>,
    home: Option<OsString>,
) -> Result<Option<PathBuf>, PlacesError> {
    match xdg_brokkr_state(xdg_state, home) {
        Some(dir) => runs_outside_tree(&dir, run_id, real_tree),
        None => Ok(None),
    }
}

/// External state for a dispatched run whose journal has no local path.
/// The caller supplies a freshly generated run id or asks for the shared root.
pub(crate) fn remote_dispatched_path(
    tree: &Path,
    run_id: Option<&str>,
) -> Result<PathBuf, PlacesError> {
    remote_dispatched_path_in(
        tree,
        run_id,
        std::env::var_os("XDG_STATE_HOME"),
        std::env::var_os("HOME"),
    )
}

fn remote_dispatched_path_in(
    tree: &Path,
    run_id: Option<&str>,
    xdg_state: Option<OsString>,
    home: Option<OsString>,
) -> Result<PathBuf, PlacesError> {
    let real_tree = comparable_path(tree)?;
    xdg_dispatched_path(&real_tree, run_id, xdg_state, home)?
        .ok_or(PlacesError::RemoteDispatchedStateInsideTree { tree: real_tree })
}

/// The directory a journal with no local path keeps its detached driver
/// logs in, `<state root>/brokkr/drivers` after resolving links, refused
/// where it would stand inside `tree`, the tree a dispatched run's seats
/// write (decision 0138 ruling 4, decision 0148 ruling 3.5).
pub(crate) fn remote_drivers_path_in(
    tree: &Path,
    xdg_state: Option<OsString>,
    home: Option<OsString>,
) -> Result<PathBuf, PlacesError> {
    let real_tree = comparable_path(tree)?;
    let drivers = match xdg_brokkr_state(xdg_state, home) {
        Some(state) => Some(comparable_path(&state.join(DRIVERS))?),
        None => None,
    };
    drivers
        .filter(|drivers| !drivers.starts_with(&real_tree))
        .ok_or(PlacesError::RemoteDispatchedStateInsideTree { tree: real_tree })
}

/// Resolve a dispatched run's external per-run state directory strictly under
/// the host's XDG/HOME state root (used when inspecting a backend without a
/// local SQLite journal file).
pub(crate) fn dispatched_run_local_xdg_in(
    tree: &Path,
    run_id: &str,
    xdg_state: Option<OsString>,
    home: Option<OsString>,
) -> Result<Option<PathBuf>, PlacesError> {
    if !crate::run_lock::safe(run_id) {
        return Err(PlacesError::UnsafeRunId {
            run_id: run_id.to_string(),
        });
    }
    let real_tree = comparable_path(tree)?;
    xdg_dispatched_path(&real_tree, Some(run_id), xdg_state, home)
}

/// A dispatched run's own local state directory (`results`, `artifacts`,
/// `secrets`, and keyed `scratch` parent), placed outside `tree` — beside the
/// canonical journal or under the external state root when the journal itself
/// lives inside `tree` (decision 0138 ruling 4).
pub fn dispatched_run_local(
    journal: &Path,
    tree: &Path,
    run_id: &str,
) -> Result<PathBuf, PlacesError> {
    dispatched_run_local_in(
        journal,
        tree,
        run_id,
        std::env::var_os("XDG_STATE_HOME"),
        std::env::var_os("HOME"),
    )
}

/// The directory a run's results, scratch and secrets stand in: the
/// folder's `state/` (or a dispatched run's external per-run folder state)
/// when it was handed one, else `workdir/.forge`.
pub fn run_local(state: Option<&Path>, workdir: &Path) -> PathBuf {
    state.map_or_else(|| workdir.join(LIBRARY_STATE), Path::to_path_buf)
}

/// The Markdown ledger for a run under the repository's run-state directory.
pub fn ledger_path(state: &Path, run_id: &str) -> PathBuf {
    state.join("ledger").join(format!("{run_id}.md"))
}

/// The run state a launch from `workspace` writes in: its layout's state
/// ([`state_of`]), or the library's run-local directory ([`run_local`]).
/// Where a box's session stands, whichever journal the workspace keeps:
/// what doctor's probe places its session in and `brokkr queue sweep` reaps
/// (#1091 ar12, M1).
pub fn run_state(workspace: &Path) -> Result<PathBuf, PlacesError> {
    Ok(run_local(state_of(workspace)?.as_deref(), workspace))
}

/// The library the layer at `dir`, its canonical directory, composes its
/// base from (decision 0017): a folder bundle's ([`folder_bundle`]) is
/// its shelf, `.brokkr/recipes`, never the repository root, a directory
/// the project owns (#696, amending decision 0083 ruling 1); every other
/// layer's is its parent, what a recipe library already is. Refused
/// before any base is read where the layer's layout cannot be read. `pop`
/// is total: a directory holding a bundle.json is never the filesystem
/// root, and if it somehow were, the base is "not a recipe" in it anyway.
pub(crate) fn base_library(dir: &Path) -> Result<PathBuf, CompileError> {
    let judged = folder_bundle(dir).map_err(|refused| CompileError::Invalid(refused.to_string()));
    let mut library = dir.to_path_buf();
    match judged? {
        Some(_) => library.push(RECIPES),
        None => {
            library.pop();
        }
    }
    Ok(library)
}

#[cfg(test)]
pub(crate) mod places_tests;
