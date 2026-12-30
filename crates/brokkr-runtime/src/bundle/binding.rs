use super::*;

/// One consumed input, resolved from its layer's directory handle a name at
/// a time and read through the handle that resolution ended at (operator
/// ruling 3; decision 0065 slice one, design D7).
pub(crate) struct BoundInput {
    /// The bytes the handle supplied, a caller hashes and parses.
    pub(crate) bytes: Vec<u8>,
    /// What the resolution observed and the handles it holds, so the walk
    /// can verify the input without opening its path to read it.
    pub(crate) held: Held,
}

/// The names one observation bound its input by, with the file it read
/// (rebuild unit 16-fix-c, F1): built only by [`observe`], in one value,
/// from the handles that resolution holds, and compared whole whenever the
/// input is observed again. A key is never chosen by listing a path.
/// Rebuild unit 18-fix-b (council F1): a charter's pin keeps its binding
/// whole, and the dispatch door compares it whole. Its return (council
/// F1): whole includes every entry the resolution walked, so a
/// directory on the way replaced around the very file that was read is a
/// binding that no longer holds.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Binding {
    /// The file-map key under which the declaring layer's walk pins what the
    /// reference names, as written. Where no step of the written path is a
    /// link it is `target_key`. Through a link it is the written spelling:
    /// the link's own entry where the last step is the link, and otherwise
    /// the path the walk lists through a linked directory, which names the
    /// target's own entry, never a second one (rebuild unit 16-fix-d).
    pub(super) key: String,
    /// The file-map key the declaring layer's walk writes for the target:
    /// each name exactly as it was looked up in the held directory before
    /// it. A spelling the filesystem accepted for an entry its directory
    /// lists otherwise (a case or normalization alias) is bound as written,
    /// and the walk, listing no entry of that name, refuses it.
    pub(super) target_key: String,
    /// The `(dev, ino)` of the handle that was read.
    pub(super) id: (u64, u64),
    /// Every step the resolution took, in order, from the layer's
    /// directory to the file read: each directory it stood in is the one
    /// it held, and each link the text it followed.
    pub(super) steps: Vec<Step>,
}

impl Binding {
    /// The reference's key and the target's key.
    pub(crate) fn keys(&self) -> [&str; 2] {
        [&self.key, &self.target_key]
    }

    /// What a layer's walk is told about `key`, one of these keys, whose
    /// `bytes`-long buffer hashed to `digest`, read for `consumer`.
    pub(crate) fn supplied(&self, digest: &str, bytes: u64, consumer: String) -> Supplied {
        Supplied {
            digest: digest.to_string(),
            bytes,
            id: self.id,
            target: self.target_key.clone(),
            consumer,
        }
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
impl Binding {
    /// The binding a read under `root` names the file at `target` by,
    /// spelled `key`: a test's expected pin (rebuild unit 18-fix-b). Its
    /// steps are looked at by path, one written name at a time, a link's
    /// text followed from the link's own directory (its return).
    pub(crate) fn expected(root: &Path, key: &str, target: &str) -> Binding {
        use std::os::unix::fs::MetadataExt;
        let id = |path: &Path| {
            let meta = std::fs::metadata(path).unwrap();
            (meta.dev(), meta.ino())
        };
        let names = |path: &Path| -> Vec<OsString> {
            path.components()
                .filter(|part| *part != std::path::Component::CurDir)
                .rev()
                .map(|part| part.as_os_str().to_os_string())
                .collect()
        };
        let mut steps = vec![Step::Entry(OsString::new(), id(root))];
        let (mut at, mut pending) = (root.to_path_buf(), names(Path::new(key)));
        while let Some(name) = pending.pop() {
            let path = at.join(&name);
            match std::fs::read_link(&path) {
                Ok(text) => {
                    pending.extend(names(&text));
                    steps.push(Step::Link(name, text.into_os_string()));
                }
                Err(_) if name == ".." => {
                    at.pop();
                }
                Err(_) => {
                    steps.push(Step::Entry(name, id(&path)));
                    at = path;
                }
            }
        }
        Binding {
            key: key.to_string(),
            target_key: target.to_string(),
            id: id(&root.join(target)),
            steps,
        }
    }
}

/// A key a bound read supplied, as its layer's walk takes it (design D7):
/// the digest and length of the buffer read, and the file the read held,
/// named by its target's key so no other name for it is walked as a file
/// nothing consumed.
pub(crate) struct Supplied {
    pub(super) digest: String,
    /// The length of the buffer whose digest it is (#908, fix round 908e).
    pub(super) bytes: u64,
    pub(super) id: (u64, u64),
    pub(super) target: String,
    /// Who consumed it, bounded, as its own refusal opens: the declaring
    /// file, and the document, the table or the seat and its role.
    pub(super) consumer: String,
}

/// One step of an owner-rooted resolution, in the order it was taken: an
/// entry opened by the name it was looked up by, with the `(dev, ino)` its
/// handle holds, or a link, with the text it was followed by. The layer's
/// own directory is the first entry.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Step {
    Entry(OsString, (u64, u64)),
    Link(OsString, OsString),
}

/// A handle a resolution stands in, with the name it was looked up by and
/// the `(dev, ino)` it holds.
type Hold = (std::fs::File, OsString, (u64, u64));

/// What one bound read observed, and the handles its resolution ended
/// holding: the chain from the layer's directory to the read file, the read
/// file last. A handle for a step the resolution left again — a directory a
/// `..` climbed out of, or a chain an absolute link's text restarted at the
/// layer's directory — was closed when it was left and is not among them.
/// The retained handles stay open while the input is consumed, so no file
/// they hold can give its number to another.
pub(crate) struct Held {
    root: PathBuf,
    reference: PathBuf,
    pub(super) binding: Binding,
    /// Who the owner's directory was when this read reached it from `/`
    /// ([`owned_input`]); `None` for a read given its directory by its path.
    pub(super) owner: Option<OwnerIdentity>,
    pub(super) handles: Vec<std::fs::File>,
}

impl Held {
    /// The names the input was bound by, and the file that was read.
    pub(crate) fn binding(&self) -> &Binding {
        &self.binding
    }

    /// Whether `now`, the reference observed again, stands as it stood when
    /// it was read: the same binding — both keys, the file read and the same
    /// steps (every entry the same file, every link the same text) — and
    /// the same owner, it and every directory above it.
    fn stands(&self, now: &Observation) -> bool {
        (&now.binding, &now.owner) == (&self.binding, &self.owner)
    }

    /// Whether the input still stands as it was read: the reference resolved
    /// as the read reached it, and the `bytes` whose digest is `digest` held
    /// and read back at most their length plus one. Any failure is a change.
    pub(crate) fn intact(&self, digest: &str, bytes: u64) -> bool {
        use std::io::Seek;
        let mut file = self.handles.last().expect("a resolution ends at a handle");
        let reread = file
            .rewind()
            .and_then(|()| walk::read_within(&mut file, bytes));
        let held = reread.ok().filter(|again| again.len() as u64 == bytes);
        let held = held.map(|again| sha256_bytes(&again));
        let open = || match self.owner {
            Some(_) => owner_open(&self.root),
            None => by_path(&self.root),
        };
        let stands = observe(&self.root, &open, &self.reference).is_ok_and(|now| self.stands(&now));
        (held.as_deref(), stands) == (Some(digest), true)
    }
}

/// What one owner-rooted resolution saw.
struct Observation {
    handles: Vec<std::fs::File>,
    binding: Binding,
    owner: Option<OwnerIdentity>,
}

/// Why an active input was not bound. `Missing` is said by
/// [`missing_clause`] in the caller's own sentence, because a missing
/// charter and a missing table are not said in the same words; `Place` is
/// the clause a refusal carries.
pub(crate) enum InputFault {
    Missing(std::io::Error),
    Place(Place),
}

/// Where a bound read refused, as the resolver refused it (rebuild unit
/// 18-fix, F4): the closed kind a dispatch refusal is named by, beside the
/// clause a compile refusal carries. The kind is set where the refusal is
/// made and never read back out of the clause's prose.
pub(crate) struct Place {
    pub(super) kind: FaultKind,
    pub(super) clause: String,
    /// What to do about it, where the caller's own remedy does not apply
    /// (rebuild unit 18-fix-b return, F3): moving a charter within its owner
    /// cannot make a directory above that owner readable.
    remedy: Option<&'static str>,
}

/// The kinds of place a bound read refuses, each the one word a dispatch
/// refusal names it by.
#[derive(Clone, Copy)]
pub(super) enum FaultKind {
    /// A FIFO, device or directory where a regular file must be.
    Nonregular,
    /// A link, or a `..`, that leads out of the owner's directory.
    Outward,
    /// A file, or an owner's directory, that is no longer the one bound.
    Replaced,
    /// A file that is there but cannot be read.
    Unreadable,
    /// A reference no bound read can name a file by: a skipped tree, a
    /// `..` step, too many links, a host that cannot bind a read.
    Unbound,
}

impl Place {
    pub(super) fn of(kind: FaultKind, clause: impl Into<String>) -> InputFault {
        InputFault::Place(Place {
            kind,
            clause: clause.into(),
            remedy: None,
        })
    }

    /// The remedy this place carries, if the caller's does not apply.
    pub(crate) fn remedy(&self) -> Option<&'static str> {
        self.remedy
    }
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.clause)
    }
}

/// The clause for an input whose target could not be resolved: absent, or
/// unresolvable with the io kind that says why.
pub(crate) fn missing_clause(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "which does not exist".to_string(),
        kind => format!("which cannot be resolved ({kind})"),
    }
}

/// An authored input reference rendered for a refusal, bounded (decision
/// 0065 slice one, rebuild unit 16): the same shape as [`bounded_site`],
/// over the printable ASCII a path is written in other than the quote. A
/// reference of at most 128 such bytes is quoted whole; any other is named
/// by its leading run of them, at most 64, and its length in bytes, so ten
/// thousand bytes of `./` cannot become a ten-thousand-byte reason.
pub(crate) fn bounded_reference(reference: &str) -> String {
    let printable = |byte: &u8| (b' '..=b'~').contains(byte) && *byte != b'\'';
    if reference.len() <= 128 && reference.bytes().all(|byte| printable(&byte)) {
        return format!("'{reference}'");
    }
    let lead: String = reference
        .bytes()
        .take_while(printable)
        .take(64)
        .map(char::from)
        .collect();
    format!("'{lead}…' ({} bytes, not echoed in full)", reference.len())
}

/// The file-map key the walk writes for `path` in the layer at `root`, or
/// `None` when `path` does not stand inside it.
pub(super) fn walk_key(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    Some(
        relative
            .iter()
            .map(|part| part.to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

/// Where a bound read stands, for the tests' controlled replacements, in
/// the order a read reaches them; and where the walk stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadStage {
    /// The resolution holds a handle on the entry at this path, looked up
    /// in the directory handle before it.
    Entered,
    /// A handle is open on the contained target; nothing is checked yet.
    Opened,
    /// The handle's own kind was checked: it holds a regular file.
    Checked,
    /// The handle's bytes are in the buffer, and the binding is about to be
    /// verified again.
    Read,
    /// The binding was verified and both keys are fixed; the input is about
    /// to be handed to its caller.
    Verified,
    /// The walk is about to judge, then read and hash, a file under no
    /// consumed key.
    Walked,
    /// The walk is about to open and list a directory: one in a skipped tree
    /// is not yet opened through its parent's handle.
    Listing,
    /// A directory in a skipped tree was opened through its parent's handle
    /// and checked to be the directory its parent listed there, and is about
    /// to be listed through that handle.
    DirectoryChecked,
    /// The walk listed this entry in a tree it skips, and is about to ask
    /// what it is without following a link.
    Skipped,
    /// An owner's directory is about to be reached from `/`, and who it is
    /// taken (rebuild unit 18-fix-b, F2).
    Owning,
    /// An owner's directory was reached, and who it is was taken.
    Owned,
}

#[cfg(test)]
type ReadHook = Box<dyn FnMut(ReadStage, &Path)>;

#[cfg(test)]
thread_local! {
    /// A controlled replacement, run at each stage of a bound read on this
    /// thread. Tests only: nothing in production can reach between the
    /// stages.
    pub(crate) static READ_HOOK: std::cell::RefCell<Option<ReadHook>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(super) fn at_stage(stage: ReadStage, target: &Path) {
    READ_HOOK.with(|hook| {
        if let Some(hook) = hook.borrow_mut().as_mut() {
            hook(stage, target);
        }
    });
}

#[cfg(not(test))]
pub(super) fn at_stage(_: ReadStage, _: &Path) {}

/// The most links one resolution follows, as Linux's own lookup does.
const MAX_LINKS: usize = 40;

/// The clause a consumed input whose resolved target leaves its layer
/// carries (operator ruling 3).
pub(super) const OUTWARD: &str = "which resolves through a link to a file outside the layer's own \
                       directory; the walk pins such a link only by the bytes it reaches, so \
                       retargeting it to equal bytes moves nothing, and it is refused rather \
                       than pinned and admitted (operator ruling 3)";

/// The clause a FIFO, device or directory carries.
pub(super) const NONREGULAR: &str =
    "which is not a regular file; only a regular file's bytes are read, \
                          hashed and pinned, and a FIFO, device or directory could supply bytes \
                          the walk never hashed";

/// The clause a read whose reference no longer resolves as it did carries.
pub(super) const REPLACED: &str =
    "which was replaced while it was read: the file the read holds is no \
                        longer the contained target that was checked, so its bytes are not the \
                        ones verified";

/// Every name the directory `handle` holds lists, but `.` and `..`, read
/// through that handle and never by a path (rebuild unit 16-fix-e, second
/// return F2). A listing that cannot be opened or ends in error is an error:
/// the caller fails closed. The calls are rustix's safe ones (operator ruling
/// 2026-09-29: this crate forbids `unsafe`, decision 0071 ruling 1).
pub(super) fn names_in(handle: &std::fs::File) -> std::io::Result<Vec<OsString>> {
    use std::os::unix::ffi::OsStrExt;
    let mut names = Vec::new();
    for entry in rustix::fs::Dir::read_from(handle)? {
        let entry = entry?;
        let name = entry.file_name().to_bytes();
        if !matches!(name, b"." | b"..") {
            names.push(OsStr::from_bytes(name).to_os_string());
        }
    }
    Ok(names)
}

/// A handle on the directory at `path`, reached as a path is (a pinned
/// tree's contained linked directory included), which opens nothing but a
/// directory and never waits.
pub(super) fn directory(path: &Path) -> std::io::Result<std::fs::File> {
    use rustix::fs::{Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NONBLOCK | OFlags::CLOEXEC;
    Ok(rustix::fs::open(path, flags, Mode::empty())?.into())
}

/// A handle on the directory `name` inside the directory `parent` holds,
/// never following a link it names.
pub(super) fn directory_at(parent: &std::fs::File, name: &OsStr) -> std::io::Result<std::fs::File> {
    open_at(parent, name, rustix::fs::OFlags::DIRECTORY)
}

/// Open `name` inside the directory `parent` holds, non-blocking, never
/// following a link it names, with any further `flags`. Non-blocking: a FIFO
/// met on the way to an input is refused by the handle's kind, never waited
/// on. No-follow: each link on the way is seen, its text read, and followed
/// by this code.
fn open_at(
    parent: &std::fs::File,
    name: &OsStr,
    flags: rustix::fs::OFlags,
) -> std::io::Result<std::fs::File> {
    use rustix::fs::{Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC | flags;
    Ok(rustix::fs::openat(parent, name, flags, Mode::empty())?.into())
}

/// The text of the link `name` inside the directory `parent` holds.
fn link_at(parent: &std::fs::File, name: &OsStr) -> std::io::Result<OsString> {
    use std::os::unix::ffi::OsStringExt;
    let text = rustix::fs::readlinkat(parent, name, Vec::new())?;
    Ok(OsString::from_vec(text.into_bytes()))
}

/// Why an entry on the way to an input could not be opened or read: an
/// absent entry, or a parent that is not a directory, is a reference that
/// resolves to nothing, said in the caller's own words; anything else is a
/// file that cannot be read, with its cause.
pub(super) fn unopened(error: std::io::Error) -> InputFault {
    match error.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => {
            InputFault::Missing(error)
        }
        kind => Place::of(
            FaultKind::Unreadable,
            format!("which cannot be read ({kind})"),
        ),
    }
}

/// Put `text`'s names on `pending`, the first on top, each marked `written`
/// or not. An absolute `text` restarts at the layer's directory, which it
/// must stand under; a relative one continues from the current handle.
fn queue(
    root: &Path,
    text: &Path,
    written: bool,
    stack: &mut Vec<Hold>,
    pending: &mut Vec<(OsString, bool)>,
) -> Result<(), InputFault> {
    let relative = if text.is_absolute() {
        stack.truncate(1);
        text.strip_prefix(root)
            .map_err(|_| Place::of(FaultKind::Outward, OUTWARD))?
    } else {
        text
    };
    pending.extend(
        relative
            .components()
            .rev()
            .filter(|part| *part != std::path::Component::CurDir)
            .map(|part| (part.as_os_str().to_os_string(), written)),
    );
    Ok(())
}

/// Resolve `reference` from the layer's directory at `root` a name at a
/// time: each name is looked up inside the directory handle before it,
/// without following a link; a link's text is read and its names are looked
/// up in turn, from the link's own directory or, when absolute, from the
/// layer's. A `..` that would step above the layer, an absolute text outside
/// it, or more than [`MAX_LINKS`] links is refused. No path is canonicalized
/// and then opened: every handle is found inside the one before it. The
/// layer's directory itself is the handle `open` gives: by its path at
/// compile ([`by_path`]), and at dispatch through [`owner_read`]'s check
/// that it is still the directory the compile bound.
fn observe(root: &Path, open: Opener<'_>, reference: &Path) -> Result<Observation, InputFault> {
    use std::os::unix::fs::MetadataExt;
    let identity = |file: &std::fs::File| file.metadata().map(|meta| (meta.dev(), meta.ino()));
    let (top, owner) = open()?;
    let id = identity(&top).map_err(InputFault::Missing)?;
    let mut steps = vec![Step::Entry(OsString::new(), id)];
    let mut stack: Vec<Hold> = vec![(top, OsString::new(), id)];
    let mut pending = Vec::new();
    queue(root, reference, true, &mut stack, &mut pending)?;
    let (mut links, mut through_link) = (0, false);
    while let Some((name, written)) = pending.pop() {
        if name == ".." {
            if stack.len() == 1 {
                return Err(Place::of(FaultKind::Outward, OUTWARD));
            }
            stack.pop();
            continue;
        }
        let parent = &stack.last().expect("the layer's directory stays").0;
        match open_at(parent, &name, rustix::fs::OFlags::empty()) {
            Ok(file) => {
                let id = identity(&file).map_err(InputFault::Missing)?;
                steps.push(Step::Entry(name.clone(), id));
                stack.push((file, name, id));
                let path = stack[1..]
                    .iter()
                    .fold(root.to_path_buf(), |path, (_, name, _)| path.join(name));
                at_stage(ReadStage::Entered, &path);
            }
            Err(error) => {
                let text = link_at(parent, &name).map_err(|_| unopened(error))?;
                links += 1;
                if links > MAX_LINKS {
                    return Err(Place::of(
                        FaultKind::Unbound,
                        format!(
                            "which resolves through more than {MAX_LINKS} links, so it names no \
                             file"
                        ),
                    ));
                }
                through_link |= written;
                steps.push(Step::Link(name, text.clone()));
                queue(root, Path::new(&text), false, &mut stack, &mut pending)?;
            }
        }
    }
    // Each name exactly as it was looked up in the held directory before it
    // (rebuild unit 16-fix-d): no listing, search or inode match ever puts
    // another entry in its place. The keys, and the file read, are bound
    // here and nowhere else.
    let target_key = stack[1..]
        .iter()
        .map(|(_, name, _)| name.to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    // Through a link, the link's own entry as written: `unpinned_active_input`
    // has refused every spelling that leaves the layer or steps up. Without
    // one, the written path IS the target, and its key is the target's.
    let key = match through_link {
        true => walk_key(root, &folded(&root.join(reference))).unwrap_or_default(),
        false => target_key.clone(),
    };
    let id = stack.last().expect("the layer's directory stays").2;
    Ok(Observation {
        handles: stack.into_iter().map(|(file, ..)| file).collect(),
        binding: Binding {
            key,
            target_key,
            id,
            steps,
        },
        owner,
    })
}

/// How a resolution is given its layer's directory: [`by_path`], or reached
/// as an owner's ([`owner_open`], and [`owner_read`]'s checked handle), with
/// who that owner is.
type Opener<'a> = &'a dyn Fn() -> Result<(std::fs::File, Option<OwnerIdentity>), InputFault>;

/// The layer's directory opened by its canonical path, as the compile
/// opens it: the compile has just canonicalized that path.
fn by_path(root: &Path) -> Result<(std::fs::File, Option<OwnerIdentity>), InputFault> {
    Ok((
        std::fs::File::open(root).map_err(InputFault::Missing)?,
        None,
    ))
}

/// Decision 0065 slice one, design D7, under operator ruling 3 ("It is not
/// pinned and admitted"): resolve what `reference` names against the
/// declaring layer's canonical `root`, require the target to stand inside
/// that layer and outside every tree the walk skips, and read it ONCE,
/// through one handle, into the one buffer a caller parses and hashes.
///
/// The target is found by [`observe`], from the layer's directory handle a
/// name at a time, never by canonicalizing a path and opening it: a link
/// inside the layer is followed, and one that leads out of it is refused
/// even where the walk would pin the bytes it reaches, because the walk
/// pins a link only by those bytes and a retarget to equal bytes moves
/// nothing. Every name is opened non-blocking, so a FIFO never blocks the
/// compile, and the handle the resolution ends at must hold a regular file
/// before a byte is read, so a FIFO, device or directory never supplies
/// any. Both file-map keys come from that one observation, bound with the
/// file it read ([`Binding`]): whether a written step was a link is what it
/// saw, and each name is exactly the one it looked up, never another entry
/// found by a later look at the directory or the path.
///
/// After the read, while the handles are still held, the reference is
/// resolved again from the layer's directory and must take exactly the same
/// steps to the same binding, keys included (rebuild unit 16-fix-c, F1).
/// What is guaranteed is exactly this: the bytes returned are the buffer
/// read from the file the observation held, and when the reference no
/// longer resolves to that file in the same steps under the same names, the
/// read is refused.
/// A file put in place BEFORE the resolution is the file resolved; one
/// swapped in and back again between the open and the check is not seen,
/// and the buffer is still the held file's. Bytes written in place into the
/// held file after the read are refused where the layer's walk verifies it
/// ([`Held::intact`]), before that layer's identity is sealed.
#[cfg(test)]
pub(crate) fn bound_input(root: &Path, reference: &str) -> Result<BoundInput, InputFault> {
    bound_input_under(
        root,
        reference,
        brokkr_hands::hands::HandsBoundary::Namespace,
    )
}
pub(crate) fn bound_input_under(
    root: &Path,
    reference: &str,
    boundary: brokkr_hands::hands::HandsBoundary,
) -> Result<BoundInput, InputFault> {
    bound_through(root, &|| by_path(root), reference, boundary)
}

/// [`bound_input`] with the layer's directory given by `open`, for both of
/// the read's resolutions.
fn bound_through(
    root: &Path,
    open: Opener<'_>,
    reference: &str,
    boundary: brokkr_hands::hands::HandsBoundary,
) -> Result<BoundInput, InputFault> {
    let refused =
        |error: crate::places::SkipError| Place::of(FaultKind::Unbound, error.to_string());
    if let Some(place) = unpinned_active_input(root, reference, boundary).map_err(refused)? {
        return Err(Place::of(FaultKind::Unbound, place));
    }
    let reference = PathBuf::from(reference);
    let observed = observe(root, open, &reference)?;
    let target = root.join(&observed.binding.target_key);
    if let Some(place) = skipped_path_under(root, &target, boundary).map_err(refused)? {
        return Err(Place::of(FaultKind::Unbound, place));
    }
    let held = Held {
        root: root.to_path_buf(),
        reference,
        binding: observed.binding,
        owner: observed.owner,
        handles: observed.handles,
    };
    let mut file = held.handles.last().expect("a resolution ends at a handle");
    at_stage(ReadStage::Opened, &target);
    if !file.metadata().map_err(unopened)?.is_file() {
        return Err(Place::of(FaultKind::Nonregular, NONREGULAR));
    }
    at_stage(ReadStage::Checked, &target);
    let bytes = walk::read_within(&mut file, walk::MAX_BYTES).map_err(unopened)?;
    walk::refuse_read_past_bound(root, &held.binding.target_key, &bytes)?;
    at_stage(ReadStage::Read, &target);
    if !observe(root, open, &held.reference).is_ok_and(|now| held.stands(&now)) {
        return Err(Place::of(FaultKind::Replaced, REPLACED));
    }
    at_stage(ReadStage::Verified, &target);
    Ok(BoundInput { bytes, held })
}

/// Who an owner's directory is (rebuild unit 18-fix, F1; design D7): the
/// `(dev, ino)` of every directory from `/` down to it, the owner's own
/// last. Rebuild unit 18-fix-b (council F2): taken by the very read that
/// bound a charter, when it reached the owner's directory, and compared by
/// that read's second resolution, by the seal's check and at the door — never
/// recorded by a walk of its own.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct OwnerIdentity(pub(super) Vec<(u64, u64)>);

/// The clause an owner's directory that is no longer the one bound carries.
const OWNER_REPLACED: &str = "whose owner's directory, or a directory above it, is no longer \
                              the one the compile bound: it was replaced, or reached through a \
                              link";

/// The owner's directory at the canonical `root`, found from `/` a name at a
/// time: each looked up inside the directory handle before it, WITHOUT
/// following a link, and opened as a directory. A link where a directory of
/// the compiled path stood is a replaced component and refuses; nothing is
/// opened by the stored path. The handle comes with the [`OwnerIdentity`] of
/// the directories it was reached through. A directory on the way that is
/// there but cannot be opened is named (rebuild unit 18-fix-b, F3).
pub(super) fn owner_directory(root: &Path) -> Result<(std::fs::File, OwnerIdentity), InputFault> {
    use std::os::unix::fs::MetadataExt;
    let identity = |file: &std::fs::File| {
        file.metadata()
            .map(|meta| (meta.dev(), meta.ino()))
            .map_err(unopened)
    };
    at_stage(ReadStage::Owning, root);
    let mut reached = PathBuf::from("/");
    let mut handle = directory(&reached).map_err(unreached_at(&reached))?;
    let mut ancestry = vec![identity(&handle)?];
    for name in root.strip_prefix("/").unwrap_or(root) {
        reached.push(name);
        handle = directory_at(&handle, name).map_err(|error| match link_at(&handle, name) {
            Ok(_) => Place::of(FaultKind::Replaced, OWNER_REPLACED),
            Err(_) => unreached_at(&reached)(error),
        })?;
        ancestry.push(identity(&handle)?);
    }
    at_stage(ReadStage::Owned, root);
    Ok((handle, OwnerIdentity(ancestry)))
}

/// Why the directory at `path`, on the way from `/` to an owner's, could not
/// be opened: gone, as [`unopened`] says it, or there but not observable —
/// an ancestor without read permission — named, bounded, with its cause
/// (rebuild unit 18-fix-b, F3), so a compile refuses it by name.
/// Its return (F3): the remedy is the directory's, not the charter's.
fn unreached(path: &Path, error: std::io::Error) -> InputFault {
    let kind = error.kind();
    match unopened(error) {
        InputFault::Place(_) => InputFault::Place(Place {
            kind: FaultKind::Unreadable,
            clause: format!(
                "whose owner's directory cannot be reached: {} cannot be opened ({kind}), so the \
                 directory the charter is read from cannot be bound",
                bounded_reference(&path.to_string_lossy())
            ),
            remedy: Some(UNREACHED_REMEDY),
        }),
        missing => missing,
    }
}

/// [`unreached`] at `path`, for `/` and for every directory below it alike
/// (unit 26c).
fn unreached_at(path: &Path) -> impl Fn(std::io::Error) -> InputFault + '_ {
    move |error| unreached(path, error)
}

/// What to do about an owner's directory the compile cannot reach.
const UNREACHED_REMEDY: &str = "The compile opens every directory from '/' down to the charter's \
                                owner, so that directory must be readable by the user who \
                                compiles; grant it, or compile from a realm under directories \
                                that user can read (decision 0065 slice one, design D7)";

/// The owner's directory at `root`, reached by [`owner_directory`], with who
/// it is.
fn owner_open(root: &Path) -> Result<(std::fs::File, Option<OwnerIdentity>), InputFault> {
    let (handle, owner) = owner_directory(root)?;
    Ok((handle, Some(owner)))
}

/// Rebuild unit 18-fix-b (council F1, F2): unit 16's bound read of
/// `reference`, as the compile reads a charter — from its owner's directory
/// at `root`, reached from `/` by [`owner_directory`] in each of the read's
/// two resolutions. Who the owner is is taken by that read and nowhere else:
/// the second resolution must find the same owner, as the seal's check and
/// the dispatch door must, or the read refuses as replaced. An owner the
/// compile cannot observe refuses the read, by name (F3).
#[cfg(test)]
pub(crate) fn owned_input(root: &Path, reference: &str) -> Result<BoundInput, InputFault> {
    owned_input_under(
        root,
        reference,
        brokkr_hands::hands::HandsBoundary::Namespace,
    )
}
pub(crate) fn owned_input_under(
    root: &Path,
    reference: &str,
    boundary: brokkr_hands::hands::HandsBoundary,
) -> Result<BoundInput, InputFault> {
    bound_through(root, &|| owner_open(root), reference, boundary)
}

/// Rebuild unit 18-fix (F1): the same read at the dispatch door, whose
/// owner's directory must be `owner`, the one the compile's read found, or
/// the read refuses as replaced before anything is read. One resolver.
pub(super) fn owner_read(
    root: &Path,
    owner: &OwnerIdentity,
    reference: &str,
    boundary: brokkr_hands::hands::HandsBoundary,
) -> Result<BoundInput, InputFault> {
    let open = || {
        let (handle, now) = owner_directory(root)?;
        if &now != owner {
            return Err(Place::of(FaultKind::Replaced, OWNER_REPLACED));
        }
        Ok((handle, Some(now)))
    };
    bound_through(root, &open, reference, boundary)
}
