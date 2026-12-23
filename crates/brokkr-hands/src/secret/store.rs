//! The store reader: one open handle checked, read and parsed once.
//!
//! The mode check and the read go through the same descriptor, so a path
//! replaced between them cannot pass one file's mode off as another's
//! contents, and a later caller can hand in a descriptor it already
//! admitted. Every cause names the store path, a line number or a binding
//! name, never a value. The `String` surfaces in the parent render these
//! causes at their own edge.

use std::io::Read;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::{valid_name, wipe, BoundSecret, Secret};

/// Why the store yielded no binding.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("cannot read secrets store {}: {source}", .path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(
        "refusing secrets store {}: permissions {mode:03o} are broader than 0600",
        .path.display()
    )]
    BroadMode { path: PathBuf, mode: u32 },
    #[error(
        "refusing secrets store {}: it is a {file_type}, not a regular file",
        .path.display()
    )]
    NotRegularFile {
        path: PathBuf,
        file_type: &'static str,
    },
    #[error("secrets store {} line {line} is not NAME=value", .path.display())]
    NotAssignment { path: PathBuf, line: usize },
    #[error("secrets store {} line {line} has a non-UTF-8 name", .path.display())]
    NonUtf8Name { path: PathBuf, line: usize },
    #[error("secrets store {} line {line} has an ill-formed name", .path.display())]
    IllFormedName { path: PathBuf, line: usize },
    #[error(
        "secret '{name}' is not in the store at {} (brokkr system secrets set {name})",
        .path.display()
    )]
    MissingName { name: String, path: PathBuf },
}

/// Why the store was not written. Like `StoreError`, a cause names a path
/// and an I/O error, never a binding's value or any byte of the store.
#[derive(Debug, thiserror::Error)]
pub(super) enum WriteRefusal {
    #[error("cannot create {}: {source}", .parent.display())]
    Create {
        parent: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot stage secrets store {}: {source}", .path.display())]
    Stage {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot set secrets store mode: {source}")]
    Mode { source: std::io::Error },
    #[error("cannot write secrets store {}: {source}", .path.display())]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
    /// tempfile's `PersistError` reads "failed to persist temporary file:
    /// {error}"; only its I/O error is held, so the staged file it carries
    /// is dropped, and removed, where the refusal is built.
    #[error(
        "cannot replace secrets store {}: failed to persist temporary file: {source}",
        .path.display()
    )]
    Replace {
        path: PathBuf,
        source: std::io::Error,
    },
}

/// Whether anything stands at `path`. A store is absent only where
/// `symlink_metadata` reports `NotFound` (#1461): any other lookup error
/// refuses, naming the path and the cause, so a store that cannot be looked
/// up is never read as holding nothing. A dangling link stands, and its open
/// refuses.
pub(super) fn stands(path: &Path) -> Result<bool, StoreError> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(StoreError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Every entry the store at `path` holds, through the one handle the reader
/// checks and reads; none where nothing stands there ([`stands`]).
pub(super) fn read_standing(path: &Path) -> Result<Vec<(String, Secret)>, StoreError> {
    match stands(path)? {
        true => super::open_store(path),
        false => Ok(Vec::new()),
    }
}

/// Every binding the store at `path` holds, from one open, for a read
/// surface to mask against: none where nothing stands there, and a refusal
/// for anything else that yields none, so no second lookup answers for a
/// store the first one saw (#1461).
pub fn store_bindings(path: &Path) -> Result<Vec<BoundSecret>, StoreError> {
    read_standing(path).map(|entries| {
        let bound = entries.into_iter();
        bound
            .map(|(name, secret)| BoundSecret {
                name,
                secret,
                mask_only: false,
            })
            .collect()
    })
}

/// One name a store holds, with the binder's answer for its value.
type Answered = (String, Result<(), BindError>);

/// Each name the store at `path` holds, from one read, with whether the
/// driver's binder takes its value ([`bindable`]) or why it refuses it, and
/// never a value: what `brokkr doctor` reads before it calls a credential
/// delivered (#1461).
pub fn store_bindability(path: &Path) -> Result<Vec<Answered>, StoreError> {
    let entries = read_standing(path)?;
    let answered = entries.into_iter().map(|(name, secret)| {
        let binds = bindable(&name, &secret.bytes).map(|_| ());
        (name, binds)
    });
    Ok(answered.collect())
}

/// A binding the spawn injector cannot hand a child. The text names the
/// binding, never its value.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum BindError {
    #[error("secret '{0}' is not valid UTF-8")]
    NotUtf8(String),
    #[error("secret '{0}' holds a NUL byte, which no environment value can carry")]
    HoldsNul(String),
}

/// The binder's one acceptance rule: the text a child's environment is given
/// for `name`'s `value`, or why it cannot be given one. It must be UTF-8 and
/// hold no NUL, the one byte an environment value cannot carry (#1461).
/// [`super::bind_environment`] binds by it, and [`store_bindability`]
/// answers by it.
pub(super) fn bindable<'v>(name: &str, value: &'v [u8]) -> Result<&'v str, BindError> {
    std::str::from_utf8(value)
        .map_err(|_| BindError::NotUtf8(name.to_string()))
        .and_then(|text| {
            let whole = (!text.contains('\0')).then_some(text);
            whole.ok_or_else(|| BindError::HoldsNul(name.to_string()))
        })
}

/// The store at `path` opened for reading without waiting on a peer
/// (#1461): a writerless FIFO, or any other special file whose open would
/// wait, answers at once, and [`read_store_file`] refuses its type. A
/// regular file reads as it does without the flag.
pub(super) fn open_unwaiting(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
}

/// Read the store behind `file`, which `path` only names in a cause.
/// Refuses a handle that is not a regular file, and a store whose
/// permissions are broader than 0600 — ssh's posture; a silent read of a
/// world-readable file would make the create-time mode meaningless.
pub(super) fn read_store_file(
    mut file: std::fs::File,
    path: &Path,
) -> Result<Vec<(String, Secret)>, StoreError> {
    let io = |source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    };
    let meta = file.metadata().map_err(io)?;
    check_handle(&meta, path)?;
    // Sized from the same handle, so a store that does not grow after its
    // metadata is read fills without a reallocation. Best effort only: one
    // that grows meanwhile reallocates, and the abandoned copy is not wiped.
    let mut buf = store_buffer(meta.len()).map_err(io)?;
    let read = file.read_to_end(&mut buf).map_err(io);
    let parsed = read.and_then(|_| parse_store(&buf, path));
    wipe(&mut buf);
    parsed
}

/// What an opened store's own `meta` must be: a regular file, no broader
/// than 0600.
fn check_handle(meta: &std::fs::Metadata, path: &Path) -> Result<(), StoreError> {
    if !meta.is_file() {
        return Err(StoreError::NotRegularFile {
            path: path.to_path_buf(),
            file_type: file_type_label(meta.file_type()),
        });
    }
    check_mode(meta, path)
}

/// A non-regular file's type, in the words an operator acts on: the one
/// vocabulary this reader and the runtime's store resolver refuse with.
pub fn file_type_label(file_type: std::fs::FileType) -> &'static str {
    [
        (file_type.is_dir(), "directory"),
        (file_type.is_fifo(), "FIFO"),
        (file_type.is_socket(), "socket"),
        (file_type.is_char_device(), "character device"),
        (file_type.is_block_device(), "block device"),
    ]
    .into_iter()
    .find_map(|(matched, label)| matched.then_some(label))
    .unwrap_or("non-regular file")
}

/// The 0600 ceiling on `meta`'s mode, from a handle or from the path.
pub(super) fn check_mode(meta: &std::fs::Metadata, path: &Path) -> Result<(), StoreError> {
    let mode = meta.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(StoreError::BroadMode {
            path: path.to_path_buf(),
            mode,
        });
    }
    Ok(())
}

/// An empty buffer with room for `len` bytes, reserved fallibly: a size
/// the allocator refuses is the `out of memory` I/O cause `fs::read`
/// gave, never an abort.
pub(super) fn store_buffer(len: u64) -> std::io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    buf.try_reserve_exact(usize::try_from(len).unwrap_or(0))
        .map_err(|_| std::io::ErrorKind::OutOfMemory)?;
    Ok(buf)
}

/// The env format: `NAME=value` lines split at the first `=`, CRLF
/// tolerated, blank and `#` lines skipped, and a later assignment
/// overriding an earlier one. Values keep their raw bytes.
fn parse_store(buf: &[u8], path: &Path) -> Result<Vec<(String, Secret)>, StoreError> {
    let path = || path.to_path_buf();
    let mut entries: Vec<(String, Secret)> = Vec::new();
    for (index, line) in buf.split(|b| *b == b'\n').enumerate() {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() || line.first() == Some(&b'#') {
            continue;
        }
        let line_number = index + 1;
        let Some(eq) = line.iter().position(|b| *b == b'=') else {
            return Err(StoreError::NotAssignment {
                path: path(),
                line: line_number,
            });
        };
        let Ok(name) = std::str::from_utf8(&line[..eq]) else {
            return Err(StoreError::NonUtf8Name {
                path: path(),
                line: line_number,
            });
        };
        if !valid_name(name) {
            return Err(StoreError::IllFormedName {
                path: path(),
                line: line_number,
            });
        }
        let value = Secret::new(line[eq + 1..].to_vec());
        if let Some(existing) = entries.iter_mut().find(|(n, _)| n == name) {
            existing.1 = value;
        } else {
            entries.push((name.to_string(), value));
        }
    }
    Ok(entries)
}

/// Take each requested name out of the parsed store, in request order. A
/// name the store lacks refuses: there is no fallback to the ambient
/// environment and no empty-string binding.
pub(super) fn bind_names(
    mut entries: Vec<(String, Secret)>,
    names: &[String],
    path: &Path,
) -> Result<Vec<BoundSecret>, StoreError> {
    let mut bindings = Vec::with_capacity(names.len());
    for name in names {
        let index =
            entries
                .iter()
                .position(|(n, _)| n == name)
                .ok_or_else(|| StoreError::MissingName {
                    name: name.clone(),
                    path: path.to_path_buf(),
                })?;
        let (name, secret) = entries.swap_remove(index);
        bindings.push(BoundSecret {
            name,
            secret,
            mask_only: false,
        });
    }
    Ok(bindings)
}

/// Look up one optional binding `name` in `entries`, returning `None` when
/// absent (decision 0012's 2026-11-30 addendum, #1461 item 5, R5).
pub(super) fn bind_optional(entries: Vec<(String, Secret)>, name: &str) -> Option<BoundSecret> {
    entries
        .into_iter()
        .find(|(entry, _)| entry == name)
        .map(|(name, secret)| BoundSecret {
            name,
            secret,
            mask_only: false,
        })
}
