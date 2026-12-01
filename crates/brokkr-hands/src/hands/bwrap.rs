//! The one bubblewrap argv builder (decision 0132 ruling 5; decision 0071
//! ruling 10). A box's argv is built in mount order, because a later mount
//! shadows an earlier one and the order the calls are made in is the
//! boundary. The hands' namespace builder and the dsh sandbox runner both
//! write their mounts through [`Bwrap`], so the flag spelling, the way a
//! mask is placed and the one ordering rule live here and nowhere else.
//!
//! The rule, held when the argv is finished: a MASK, an empty tmpfs or a
//! staged file mounted over a path to hide what lies there, is never
//! shadowed by a later mount of the same path or of a directory above it.
//! Such a mount would put back what the mask hid, so the masks follow the
//! binds they sit under, and an argv that breaks the rule is refused, never
//! built.
//!
//! The rule reads targets as the words spell them, so every target, a
//! mount's or a made one's (`--proc`, `--dev`, `--dir`), must be absolute
//! and free of `..`. A target that does not start at `/` cannot be compared
//! with a mask's: `data` may be `/data` to the box and is not to the words.
//! Nor can a `..` be: bubblewrap resolves it in the box, through whatever
//! symlinks lie on the way, so `/data/x/..` may be `/data` or somewhere
//! else. Either is refused, wherever it stands and whether or not a mask is
//! placed, rather than guessed at. Within an absolute target a `.` segment
//! and a doubled or trailing `/` change no path and are read through.

use std::path::{Component, Path, PathBuf};

use thiserror::Error;

/// How a host path is mounted into the box. The `-try` forms skip an
/// absent source rather than fail; the others refuse to build without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mount {
    Bind,
    BindTry,
    RoBind,
    RoBindTry,
}

impl Mount {
    /// Every mount kind: the one table [`Mount::flag`] is read back from.
    const ALL: [Mount; 4] = [Mount::Bind, Mount::BindTry, Mount::RoBind, Mount::RoBindTry];

    /// The bubblewrap option that mounts this kind.
    pub const fn flag(self) -> &'static str {
        match self {
            Mount::Bind => "--bind",
            Mount::BindTry => "--bind-try",
            Mount::RoBind => "--ro-bind",
            Mount::RoBindTry => "--ro-bind-try",
        }
    }

    /// The kind an option spells, or none where it is not one of these:
    /// [`Mount::flag`] read back, so the two cannot disagree.
    pub fn from_flag(flag: &str) -> Option<Mount> {
        Mount::ALL.into_iter().find(|mount| mount.flag() == flag)
    }

    /// Whether the box may write the host source through this kind.
    pub const fn writable(self) -> bool {
        match self {
            Mount::Bind | Mount::BindTry => true,
            Mount::RoBind | Mount::RoBindTry => false,
        }
    }
}

/// A mount list the ordering rule refuses, by what breaks it.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
enum Refusal {
    /// A mask that a later mount would put back: the path the mask hides
    /// and the later mount's, which is that path or a directory above it.
    #[error(
        "the mount at {shadowing} comes after the mask at {masked} and covers it, which would \
         put back what the mask hides; a mask follows the binds it sits under"
    )]
    Shadowed { masked: String, shadowing: String },
    /// A mount whose target has a `..` segment, which the rule cannot place.
    #[error(
        "the mount at {0} spells a `..` segment, which the box resolves through its own \
         symlinks, so the mounts it covers cannot be told; a mount target is spelled without it"
    )]
    ParentDir(String),
    /// A target that does not start at the root, which the rule cannot
    /// place.
    #[error(
        "the mount at {0} is not absolute, so the mounts it covers cannot be told; a mount \
         target is spelled from `/`"
    )]
    Relative(String),
}

/// A mount list the builder refuses: a mask that a later mount would put
/// back, or a mount target the rule cannot place.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error(transparent)]
pub struct MountOrder {
    refusal: Refusal,
}

/// One mount the builder placed, by its target and whether it hides what
/// lies beneath it.
#[derive(Debug)]
struct Placed {
    target: PathBuf,
    masks: bool,
    /// Not in the argv any more: a rewrite dropped the mount, so it
    /// shadows nothing and puts nothing back.
    dropped: bool,
}

/// A bubblewrap argv under construction. The words are kept in the order
/// they were written; each mount, and each made target, is recorded beside
/// them for the rule [`Bwrap::finish`] holds.
#[derive(Debug, Default)]
pub struct Bwrap {
    argv: Vec<String>,
    placed: Vec<Placed>,
    made: Vec<PathBuf>,
}

impl Bwrap {
    /// An argv already written, none of its targets recorded: the entry's
    /// argv is rebuilt from words its box laid down earlier.
    #[cfg(test)]
    pub(crate) fn from_words(words: Vec<String>) -> Bwrap {
        Bwrap {
            argv: words,
            ..Bwrap::default()
        }
    }

    /// The words so far.
    #[cfg(test)]
    pub(crate) fn words(&self) -> &[String] {
        &self.argv
    }

    /// How many mounts have been placed: the number the next one is
    /// recorded under, which a rewrite names a mount it drops by.
    #[cfg(test)]
    pub(crate) fn placed(&self) -> usize {
        self.placed.len()
    }

    /// Replace the words in place: a rewrite that changes how each source
    /// is named and keeps the order. Each mount it leaves out of the words
    /// is named in `dropped`, by the number [`Bwrap::placed`] gave it, so
    /// the ordering rule is held over the mounts the argv still holds.
    #[cfg(test)]
    pub(crate) fn replace(&mut self, words: Vec<String>, dropped: &[usize]) {
        self.argv = words;
        for number in dropped {
            self.placed[*number].dropped = true;
        }
    }

    /// Words that are options and no mount: the isolation set, an
    /// environment entry, a mode, the `--` and the command.
    pub(crate) fn flags<W: Into<String>>(&mut self, words: impl IntoIterator<Item = W>) {
        self.argv.extend(words.into_iter().map(Into::into));
    }

    /// An option that makes `target` in the box and mounts nothing of the
    /// host's: `--proc`, `--dev` or `--dir`.
    #[cfg(test)]
    pub(crate) fn made(&mut self, flag: &str, target: &str) {
        self.made.push(PathBuf::from(target));
        self.flags([flag, target]);
    }

    /// Mount `host` at `target` in the box as `mount` says.
    pub(crate) fn bind(&mut self, mount: Mount, host: &Path, target: &Path) {
        self.place(target, false);
        self.flags([
            mount.flag().to_string(),
            host.to_string_lossy().into_owned(),
            target.to_string_lossy().into_owned(),
        ]);
    }

    /// Mount `path` at its own path in the box.
    pub fn bind_in_place(&mut self, mount: Mount, path: &Path) {
        self.bind(mount, path, path);
    }

    /// Mount one staged host file read-only over `target`, whether or not
    /// the host's file exists: a mask of what lies there. Bubblewrap
    /// creates the mount point for a missing destination under a writable
    /// parent, so the host gains an empty file rather than a writable path.
    ///
    /// The source of a mask git reads is always a REGULAR file, never
    /// `/dev/null` ([`Bwrap::null_mask`] is for the rest): bubblewrap
    /// mounts every bind source with `MS_NODEV`, so a bound character device
    /// cannot be opened inside the box, and git answers an unreadable
    /// configuration file with `fatal: unknown error occurred while reading
    /// the configuration files` — which would break every git command in the
    /// seat, in exactly the repositories (`extensions.worktreeConfig`) the
    /// mask exists for. Measured on Linux 6.17 with bubblewrap 0.11.
    pub fn mask(&mut self, source: &Path, target: &Path) {
        self.place(target, true);
        self.flags([
            Mount::RoBind.flag().to_string(),
            source.to_string_lossy().into_owned(),
            target.to_string_lossy().into_owned(),
        ]);
    }

    /// Mount `/dev/null` read-only over `target`, hiding what lies there:
    /// a secret of the box's own, never a file git reads, so the character
    /// device is no hazard (see [`Bwrap::mask`]). The words are those of
    /// any read-only bind of the device; the mount is recorded as a mask.
    #[cfg(test)]
    pub(crate) fn null_mask(&mut self, target: &Path) {
        self.mask(Path::new("/dev/null"), target);
    }

    /// An overlay at `target`, written as `words`: a mount like any bind,
    /// recorded so a mask above it is not put back by it.
    #[cfg(test)]
    pub(crate) fn overlaid(&mut self, target: &Path, words: Vec<String>) {
        self.place(target, false);
        self.flags(words);
    }

    /// An empty tmpfs over `target`, hiding what lies beneath it.
    pub fn tmpfs(&mut self, target: &Path) {
        self.place(target, true);
        self.flags(["--tmpfs".to_string(), target.to_string_lossy().into_owned()]);
    }

    fn place(&mut self, target: &Path, masks: bool) {
        self.placed.push(Placed {
            target: target.to_path_buf(),
            masks,
            dropped: false,
        });
    }

    /// The argv, once every target, of a mount it holds or made in the box,
    /// is absolute and free of `..`, and no mask is shadowed by a mount
    /// after it.
    pub fn finish(self) -> Result<Vec<String>, MountOrder> {
        let held: Vec<&Placed> = self.placed.iter().filter(|mount| !mount.dropped).collect();
        let mut targets = held.iter().map(|mount| &mount.target).chain(&self.made);
        if let Some(refusal) = targets.find_map(|target| unplaceable(target)) {
            return Err(MountOrder { refusal });
        }
        let shadowed = held.iter().enumerate().find_map(|(at, mask)| {
            let shadowing = held[at + 1..]
                .iter()
                .find(|mount| mask.masks && mask.target.starts_with(&mount.target))?;
            let refusal = Refusal::Shadowed {
                masked: mask.target.to_string_lossy().into_owned(),
                shadowing: shadowing.target.to_string_lossy().into_owned(),
            };
            Some(MountOrder { refusal })
        });
        shadowed.map_or(Ok(self.argv), Err)
    }
}

/// Why the rule cannot place `target`, or none where it can: it compares
/// paths spelled from the root and without `..`.
fn unplaceable(target: &Path) -> Option<Refusal> {
    let spelled = || target.to_string_lossy().into_owned();
    if target.components().any(|part| part == Component::ParentDir) {
        return Some(Refusal::ParentDir(spelled()));
    }
    let rooted = target.components().next() == Some(Component::RootDir);
    (!rooted).then(|| Refusal::Relative(spelled()))
}

#[cfg(test)]
mod tests;
