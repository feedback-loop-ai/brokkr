//! The machine-wide host secrets store and the one resolver that chooses which
//! store a run or CLI verb uses (decision 0012 addendum, #1461 rulings A and B).

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use thiserror::Error;

use super::SECRETS;
/// The store reader's file-type words, which this resolver refuses with too.
pub(super) use brokkr_hands::secret::file_type_label;

/// Why resolving a secrets store or its canonical kept place refused (#1461).
#[derive(Debug, Error)]
pub enum SecretsStoreError {
    /// A store symlink whose target leaf does not exist (#1461 H1).
    #[error(
        "secrets store '{}' is a dangling symlink pointing to '{}' (target does not exist)",
        link.display(),
        target.display()
    )]
    DanglingLink { link: PathBuf, target: PathBuf },
    /// Walking the store to its canonical kept place failed (#1461 H1).
    #[error(
        "secrets store '{}' cannot be resolved to its canonical place: {source}",
        path.display()
    )]
    Unresolvable {
        path: PathBuf,
        kind: std::io::ErrorKind,
        #[source]
        source: std::io::Error,
    },
    /// Probing whether a candidate secrets store exists failed (#1461 H3).
    #[error(
        "secrets store '{}' cannot be inspected: {source}",
        path.display()
    )]
    Probe {
        path: PathBuf,
        kind: std::io::ErrorKind,
        #[source]
        source: std::io::Error,
    },
    /// A candidate secrets store path exists but is not a regular file (#1461 H3).
    #[error(
        "secrets store '{}' is a {file_type}, not a regular file",
        path.display()
    )]
    NotRegularFile {
        path: PathBuf,
        file_type: &'static str,
    },
    /// The resolved store path is not valid UTF-8 and cannot be pinned
    /// losslessly in the JSON journal (#1461 M1).
    #[error(
        "secrets store '{}' is not valid UTF-8 and cannot be pinned losslessly in the journal",
        path.display()
    )]
    NonUtf8 { path: PathBuf },
    /// Consulting the host store failed because the host configuration
    /// directory could not be placed (#1461 M3).
    #[error(transparent)]
    HostUnplaced(Box<crate::admission::HostError>),
}

impl From<crate::admission::HostError> for SecretsStoreError {
    fn from(error: crate::admission::HostError) -> Self {
        Self::HostUnplaced(Box::new(error))
    }
}

/// Why the secrets store a run or verb uses was chosen (decision 0012
/// addendum, #1461 ruling B).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretsStoreSource {
    /// Named explicitly by `--secrets-file`.
    Flag,
    /// The workspace's store file exists, and wins whole.
    Workspace,
    /// No workspace store file exists, and the host store file exists.
    Host,
    /// Neither store file exists; today's workspace spelling stands.
    Default,
}

impl SecretsStoreSource {
    /// The short reason printed beside the store path by CLI verbs and doctor.
    pub fn word(self) -> &'static str {
        match self {
            Self::Flag => "flag",
            Self::Workspace => "workspace",
            Self::Host => "host",
            Self::Default => "default",
        }
    }
}

impl fmt::Display for SecretsStoreSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.word())
    }
}

/// The one secrets store a run or verb uses, and why it was chosen
/// (#1461 ruling B).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretsStore {
    pub path: PathBuf,
    pub source: SecretsStoreSource,
}

/// The host secrets store (#1461 ruling A): `secrets.env` in the machine's
/// configuration directory beside `host.json` (`$XDG_CONFIG_HOME/brokkr`, else
/// `$HOME/.config/brokkr`). Placed by the one root `host.json` is, and refused
/// as its lookup is where neither names an absolute directory.
pub fn host_secrets(
    xdg: Option<OsString>,
    home: Option<OsString>,
) -> Result<PathBuf, crate::admission::HostError> {
    Ok(crate::admission::config_dir(xdg, home)?.join(SECRETS))
}

/// [`host_secrets`] as this process's environment places it: the one read of
/// `XDG_CONFIG_HOME` and `HOME` that the CLI's verbs and every run launch take
/// (#1461).
pub fn host_secrets_here() -> Result<PathBuf, crate::admission::HostError> {
    host_secrets(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
}

/// Resolve the one secrets store a run or verb uses (#1461 ruling B):
/// `--secrets-file`, else `workspace` if that file exists, else `host` if that
/// file exists, else `workspace` as today's default spelling. There is no
/// per-name fallthrough between stores.
///
/// Existence is decided fail-closed (#1461 H3): `NotFound` means absent; any
/// other probe error (such as `EACCES` or `ELOOP`), a dangling symlink, or a
/// non-regular entry (such as a directory or FIFO) refuses rather than falling
/// through to another store.
pub fn resolve_secrets_store(
    flag: Option<PathBuf>,
    workspace: PathBuf,
    host: Result<PathBuf, crate::admission::HostError>,
) -> Result<SecretsStore, SecretsStoreError> {
    if let Some(path) = flag {
        return Ok(SecretsStore {
            path,
            source: SecretsStoreSource::Flag,
        });
    }
    if probe_store_candidate(&workspace)? {
        return Ok(SecretsStore {
            path: workspace,
            source: SecretsStoreSource::Workspace,
        });
    }
    let host_path = host?;
    if probe_store_candidate(&host_path)? {
        return Ok(SecretsStore {
            path: host_path,
            source: SecretsStoreSource::Host,
        });
    }
    Ok(SecretsStore {
        path: workspace,
        source: SecretsStoreSource::Default,
    })
}

/// [`resolve_secrets_store`] using this process's host store placement
/// ([`host_secrets_here`]). When neither `flag` nor `workspace` answers, a
/// host configuration directory that cannot be placed refuses (#1461 M3).
pub fn resolve_secrets_store_here(
    flag: Option<PathBuf>,
    workspace: PathBuf,
) -> Result<SecretsStore, SecretsStoreError> {
    let host = if flag.is_some() {
        Err(crate::admission::HostError::Unplaced)
    } else {
        host_secrets_here()
    };
    resolve_secrets_store(flag, workspace, host)
}

/// Classify candidate store `path` fail-closed (#1461 H3, L6):
/// - `Ok(None)` when `path` does not exist (`NotFound`);
/// - `Ok(Some(meta))` when `path` exists (following a symlink to its target);
/// - `Err(SecretsStoreError::DanglingLink { link, target })` when `path` is a
///   symlink whose target does not exist;
/// - `Err(SecretsStoreError::Probe { path, kind, source })` on any other I/O
///   error, including a `read_link` failure after `symlink_metadata` succeeded.
pub(super) fn classify_store_entry(
    path: &Path,
) -> Result<Option<std::fs::Metadata>, SecretsStoreError> {
    classify_store_entry_with(path, |link| std::fs::read_link(link))
}

/// [`classify_store_entry`], with the `read_link` effect injected (closure
/// seam, decision 0071 ruling 2) so a failed `read_link` after
/// `symlink_metadata` succeeded is proved deterministically.
pub(super) fn classify_store_entry_with<F>(
    path: &Path,
    read_link: F,
) -> Result<Option<std::fs::Metadata>, SecretsStoreError>
where
    F: FnOnce(&Path) -> std::io::Result<PathBuf>,
{
    let probe_err = |source: std::io::Error| SecretsStoreError::Probe {
        path: path.to_path_buf(),
        kind: source.kind(),
        source,
    };
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(probe_err(source)),
    };
    if !meta.file_type().is_symlink() {
        return Ok(Some(meta));
    }
    match std::fs::metadata(path) {
        Ok(target_meta) => Ok(Some(target_meta)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let target = read_link(path).map_err(probe_err)?;
            Err(SecretsStoreError::DanglingLink {
                link: path.to_path_buf(),
                target,
            })
        }
        Err(source) => Err(probe_err(source)),
    }
}

/// Decide fail-closed whether candidate store `path` exists as a regular file
/// (following symlinks to a regular file) (#1461 H3).
fn probe_store_candidate(path: &Path) -> Result<bool, SecretsStoreError> {
    let Some(effective) = classify_store_entry(path)? else {
        return Ok(false);
    };
    if !effective.file_type().is_file() {
        return Err(SecretsStoreError::NotRegularFile {
            path: path.to_path_buf(),
            file_type: file_type_label(effective.file_type()),
        });
    }
    Ok(true)
}

/// A secrets store's one resolution (#1461): its canonical kept place, and
/// whether that place lies in the run's own run-local folder, both read off
/// the same walk by [`kept_store_place`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct KeptStore {
    pub(crate) place: PathBuf,
    pub(crate) in_run_local: bool,
}

/// What [`standing`] found of a path: its place, how many entries at its
/// end are missing, and the answer the file system gave for the first of them.
struct Standing {
    place: PathBuf,
    missing: usize,
    absence: Option<std::io::Error>,
}

/// The place of the absolute `path`, by the one
/// [`brokkr_hands::hands::store_place`] walk of its deepest ancestor that
/// stands, with the entries below it, which are missing, re-appended as
/// spelled. A link that stands but leads nowhere, with entries below it,
/// refuses as a missing folder does. Nothing is created.
fn standing(path: &Path) -> std::io::Result<Standing> {
    let (mut at, mut tail, mut absence) = (path, Vec::new(), None);
    loop {
        match std::fs::symlink_metadata(at) {
            Ok(_) => break,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match (at.parent(), at.file_name()) {
                    (Some(parent), Some(name)) => {
                        tail.push(name);
                        at = parent;
                        absence.get_or_insert(error);
                    }
                    _ => return Err(error),
                }
            }
            Err(error) => return Err(error),
        }
    }
    let place = brokkr_hands::hands::store_place(at)?;
    if !tail.is_empty() {
        std::fs::symlink_metadata(&place)?;
    }
    Ok(Standing {
        missing: tail.len(),
        place: tail
            .iter()
            .rev()
            .fold(place, |place, name| place.join(name)),
        absence,
    })
}

/// The place of the run-local folder `run_local`, which the engine creates on
/// demand and so may not stand yet; `None` where it cannot be placed. The
/// deepest of its entries that stands must stand as a place: a run-local
/// folder that is a link to a folder that is absent is no place, so a store
/// in that folder refuses at launch as one in any other absent folder does.
fn run_local_place(run_local: &Path) -> Option<PathBuf> {
    let abs = std::path::absolute(run_local).ok()?;
    standing(&abs).ok().filter(stands).map(|found| found.place)
}

/// Whether what [`standing`] found is a place: entries are missing below its
/// deepest ancestor, which the engine makes, or that ancestor's place exists,
/// as a link that leads nowhere does not.
fn stands(found: &Standing) -> bool {
    found.missing > 0 || std::fs::symlink_metadata(&found.place).is_ok()
}

/// Resolve `store` ONCE to its canonical kept place and say whether that
/// place is the run's own `run_local` folder's (#1461 H1, S1; U8h rulings 17
/// and 18), by the one [`brokkr_hands::hands::store_place`] walk: a store is
/// the run-local folder's by its place, not its spelling, so a path through a
/// linked ancestor of a run-local folder that does not stand yet is judged as
/// the canonical spelling is. A [`SecretsStoreSource::Default`] store is
/// always the run-local folder's.
///
/// The store and the run-local folder may be missing, and nothing else may:
/// a store that is not the run-local folder's stands in a folder that stands,
/// and one that is, in a folder that stands or whose parent does, as the
/// engine makes it. A store that is a symlink whose target leaf does not exist
/// is refused with [`SecretsStoreError::DanglingLink`], naming the link and its
/// target.
pub(crate) fn kept_store_place(
    store: &SecretsStore,
    run_local: &Path,
) -> Result<KeptStore, SecretsStoreError> {
    let abs =
        std::path::absolute(&store.path).map_err(|source| SecretsStoreError::Unresolvable {
            path: store.path.clone(),
            kind: source.kind(),
            source,
        })?;
    if store.source == SecretsStoreSource::Flag {
        classify_store_entry(&abs)?;
    }
    let unresolvable = |source: std::io::Error| SecretsStoreError::Unresolvable {
        path: abs.clone(),
        kind: source.kind(),
        source,
    };
    let Standing {
        place,
        missing,
        absence,
    } = standing(&abs).map_err(&unresolvable)?;
    let in_run_local = store.source == SecretsStoreSource::Default
        || place
            .parent()
            .zip(run_local_place(run_local).as_deref())
            .is_some_and(|(parent, folder)| parent == folder);
    match absence {
        Some(error) if missing > 1 + usize::from(in_run_local) => Err(unresolvable(error)),
        _ => Ok(KeptStore {
            place,
            in_run_local,
        }),
    }
}
