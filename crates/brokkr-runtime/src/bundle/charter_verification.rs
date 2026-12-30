use super::*;

/// A path with its `.` and `..` folded away, without touching the disk:
/// the spelling a layer's file map keys a file under. `Path::components`
/// already drops every `.` but a leading one, and every path folded here is
/// absolute — a reference joined to its layer's canonical root — so only
/// `..` is left to fold.
pub(super) fn folded(path: &Path) -> PathBuf {
    let mut folded = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                folded.pop();
            }
            other => folded.push(other),
        }
    }
    folded
}

/// Decision 0066 ruling 5 at the dispatch door: the charter a seat is
/// about to be told must still be the bytes its layer's file map pinned.
/// The driver reads a role when it renders the prompt, long after the
/// compile that hashed it; without this check an edit in between reaches
/// the seat as fresh instructions under the old identity. The role is read
/// through any link exactly as the walk read it, so a link retargeted since
/// the compile is a change like any other. `None` where the pin holds.
///
/// Rebuild unit 17: the owner is the one the compile selected with each
/// site that is told this path — the declaring layer of an inline role, the
/// library of an agent's charter — found by the exact path, never by the
/// longest layer root the path starts with, and never by folding a spelling
/// onto a neighbouring pin. Every binding of the path must hold.
///
/// Second council H6: A CHARTER NO LAYER KEYS IS NOT A CHARTER NOBODY
/// PINNED. An agent's charter stands in the library, outside every
/// layer's file map, and the first repair answered `None` for it — so a
/// bundle could be compiled once, `agents/charters/worker.md` edited, and
/// the seat dispatched with `render_prompt` consuming the changed text
/// under the old identity. The library record's own `charter_digest`
/// already existed; it is compared HERE, at the door, against the bytes
/// the driver is about to be handed. A role neither route pins is refused
/// rather than launched, because a charter nothing pins is a charter
/// nobody ruled on.
/// The verified charter TEXT, from the same read the pin was checked
/// against (second council H6; task 6.3). A driver that reopened
/// `role_path` would read whatever the file said by then — after the door
/// read what it said at the door — so the bytes that were compared are the
/// bytes the seat is told, and nothing reopens the path to render them.
/// Rebuild unit 18: each binding is checked by [`pinned_charter`], through
/// its owner's bound read; the dispatch door itself checks only the site's
/// own binding, through [`site_charter_text`].
///
/// `Err((owner, what))` is the pin's complaint, in the two pieces the
/// dispatch refusal is written from.
pub fn charter_text(bundle: &Bundle, role: &Path) -> Result<String, (String, String)> {
    let pins: Vec<&CharterPin> = bundle.charters.get(role).into_iter().flatten().collect();
    if pins.is_empty() {
        return unbound_charter(bundle, role);
    }
    let mut texts = pins
        .into_iter()
        .map(|pin| pinned_charter(bundle, pin))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(texts.swap_remove(0))
}

/// Rebuild unit 18 (design D7): the charter ONE site is told, from the
/// binding the compile selected with that site — never from every binding
/// of a path, and never from the path the input names. `role` is the path
/// the site's input carries; it must be the path its binding was compiled
/// for, because an input whose `role_path` was merged over names a charter
/// the site was never bound to (a neighbour's, pinned or not). A site with
/// no binding is [`charter_text`]'s unbound case exactly.
pub fn site_charter_text(
    bundle: &Bundle,
    pin: Option<&CharterPin>,
    role: &Path,
) -> Result<String, (String, String)> {
    let Some(pin) = pin else {
        return unbound_charter(bundle, role);
    };
    let (name, key) = owned(bundle, pin)?;
    if role != pin.path {
        return Err((name, format!("replaced: {key}")));
    }
    pinned_charter(bundle, pin)
}

/// Rebuild unit 19 (design D7; task 19.1): EVERY charter this bundle bound,
/// checked exactly as the dispatch door checks one site's — through its
/// owner's bound read, owner, target and bytes ([`pinned_charter`]) — so a
/// run is neither started nor resumed over a charter that moved since the
/// compile. `Err` is the first binding's complaint, in the two pieces a
/// refusal is written from. Nothing read here is kept: every dispatch still
/// reads its own site's charter at the door.
///
/// Its review return (F1): `Ok` is what a run records at its start, one
/// entry per binding — its owner, key, target and [`binding_digest`] — so
/// that a resume, whose bundle is compiled again, is held to the bindings
/// the run STARTED over ([`charters_as_started`]), not the recompile's.
pub fn charters_intact(bundle: &Bundle) -> Result<Value, (String, String)> {
    bound_charters(bundle).map(|bound| charter_record(&bound))
}

/// Rebuild unit 19, review return (F1): a pinned resume over the bindings
/// its run started over. A recompile reads each charter afresh, so an
/// equal-byte retarget inside the owner, or a file replaced by equal bytes,
/// compiles to the very manifest the run pinned and binds anew; checked
/// against `started` — the run's own record, from [`charters_intact`] at its
/// start — each binding must be the one the run began with. A binding the
/// run did not record (a run started before its record existed) refuses:
/// nothing vouches for it.
///
/// Its second review return (F1): a run whose start recorded no bindings
/// at all refuses as `unrecorded` even when the bundle binds none, since
/// its start vouched for nothing (operator ruling 2026-09-29, point 1).
pub fn charters_as_started(
    bundle: &Bundle,
    started: Option<&Value>,
) -> Result<(), (String, String)> {
    let now = bound_charters(bundle)?;
    let Some(started) = started.cloned() else {
        let first = now
            .first()
            .map(|(owner, _, key, _, _)| (owner.clone(), key.clone()));
        let (owner, key) = first.unwrap_or_else(|| {
            let owner = format!("bundle '{}'", bundle.name);
            (owner, "the run started with no charter record".to_string())
        });
        return Err((owner, format!("unrecorded: {key}")));
    };
    for (owner, reference, key, target, binding) in &now {
        // Matched by owner and reference as written: a library's key is its
        // charter's file name, which a retarget moves.
        let was =
            started.as_array().into_iter().flatten().find(|was| {
                was["owner"] == owner.as_str() && was["reference"] == reference.as_str()
            });
        let cause = match was {
            None => "unrecorded",
            Some(was) if was["target"] != target.as_str() => "retargeted",
            Some(was) if was["binding"] != binding.as_str() => "replaced",
            Some(_) => continue,
        };
        let key = was.and_then(|was| was["key"].as_str()).unwrap_or(key);
        return Err((owner.clone(), format!("{cause}: {key}")));
    }
    // Every binding matched one the run recorded; a recorded binding this
    // bundle no longer selects is the one thing left to differ.
    match started == charter_record(&now) {
        true => Ok(()),
        false => Err((
            format!("bundle '{}'", bundle.name),
            "unselected: a charter the run started over".to_string(),
        )),
    }
}

/// One binding as a run records it: owner, reference, key, target, binding
/// digest.
type BoundCharter = (String, String, String, String, String);

/// Every charter the bundle bound, each checked through [`pinned_charter`],
/// as a run records it.
fn bound_charters(bundle: &Bundle) -> Result<BTreeSet<BoundCharter>, (String, String)> {
    let mut bound = BTreeSet::new();
    for pin in bundle.charters.values().flatten() {
        pinned_charter(bundle, pin)?;
        let (owner, key) = owned(bundle, pin)?;
        let (reference, target) = (pin.reference.clone(), pin.binding.target_key.clone());
        bound.insert((owner, reference, key, target, binding_digest(pin)));
    }
    Ok(bound)
}

fn charter_record(bound: &BTreeSet<BoundCharter>) -> Value {
    bound
        .iter()
        .map(|(owner, reference, key, target, binding)| {
            json!({"owner": owner, "reference": reference, "key": key, "target": target,
                   "binding": binding})
        })
        .collect()
}

/// The digest of a pin's whole binding and the owner directory its read
/// reached: every key, step, link text and `(dev, ino)` [`pinned_charter`]
/// compares, each part length-prefixed so no two bindings encode alike.
fn binding_digest(pin: &CharterPin) -> String {
    let Binding {
        key,
        target_key,
        id,
        steps,
    } = &pin.binding;
    let identity = |(dev, ino): (u64, u64)| [dev.to_be_bytes(), ino.to_be_bytes()].concat();
    let mut bytes = Vec::new();
    let mut put = |part: &[u8]| {
        bytes.extend_from_slice(&(part.len() as u64).to_be_bytes());
        bytes.extend_from_slice(part);
    };
    put(key.as_bytes());
    put(target_key.as_bytes());
    put(&identity(*id));
    for step in steps {
        match step {
            Step::Entry(name, id) => {
                put(b"entry");
                put(name.as_encoded_bytes());
                put(&identity(*id));
            }
            Step::Link(name, text) => {
                put(b"link");
                put(name.as_encoded_bytes());
                put(text.as_encoded_bytes());
            }
        }
    }
    for directory in &pin.directory.0 {
        put(&identity(*directory));
    }
    sha256_bytes(&bytes)
}

/// The owner and key a pin's refusals name. A pin whose layer is not one of
/// this bundle's is a charter the bundle's identity does not answer for.
pub(super) fn owned(
    bundle: &Bundle,
    pin: &CharterPin,
) -> Result<(String, String), (String, String)> {
    pin.named(bundle).ok_or_else(|| {
        (
            format!("bundle '{}'", bundle.name),
            format!("unpinned: {}", pin.path.display()),
        )
    })
}

/// A role no site was bound to. After a compile every role is bound — an
/// inline charter to the layer that declared it, an agent's to the library
/// it was loaded from — so reaching here means the bundle's identity does
/// not answer for what this seat is about to be told, and the launch stops.
///
/// A RELATIVE role was not produced by this engine at all: `parse_role`
/// joins its layer's absolute directory and the library resolves an
/// absolute charter, so an absolute path is the only shape a compile
/// writes. Such a role reads as it always did.
fn unbound_charter(bundle: &Bundle, role: &Path) -> Result<String, (String, String)> {
    if !role.is_absolute() {
        return Ok(std::fs::read_to_string(role).unwrap_or_default());
    }
    Err((
        format!("bundle '{}'", bundle.name),
        format!("unpinned: {}", role.display()),
    ))
}

/// Rebuild unit 18 (design D7, operator ruling 3): one binding checked at
/// consumption, and the text of the read that checked it. The reference is
/// resolved again from its OWNER's canonical root — the declaring layer's,
/// or the library's own, wherever that library stands — through unit 16's
/// handle-bound read ([`bound_input`]), so a link that now leaves the owner,
/// a FIFO, or a replacement mid-read refuses exactly as it does at compile.
/// The buffer read must hash to the pinned digest, and the file it was read
/// from must be the target the compile bound: a retarget to equal bytes is
/// a moved charter, not an unchanged one. Only then is the buffer the text.
///
/// Rebuild unit 18-fix (council F1): the owner's directory is not opened by
/// its stored path, which follows whatever now stands there — a link to an
/// equal-byte tree outside, or such a tree renamed into place. Both of the
/// read's resolutions reach it from `/` without following a link, and it
/// must be the directory the compile bound, it and every directory above it
/// ([`owner_read`]).
///
/// Rebuild unit 18-fix-b (council F1): the owner the door requires is the
/// one the compile's read found, carried on the pin, and the read's WHOLE
/// binding must be the pin's — both keys and the file read. Equal bytes at
/// the same path in another file, or in a replaced directory, are
/// `replaced`; a target reached under another key is `retargeted`.
/// Its return (council F1): the binding carries every directory
/// the compile's read walked, so the very file read, moved into a directory
/// that replaced its own, is `replaced` too.
fn pinned_charter(bundle: &Bundle, pin: &CharterPin) -> Result<String, (String, String)> {
    let (name, key) = owned(bundle, pin)?;
    let refused = |cause: &str| (name.clone(), format!("{cause}: {key}"));
    let root = pin.owner.root();
    let bound = owner_read(
        root,
        &pin.directory,
        &pin.reference,
        crate::container::hands_boundary(bundle.boundary),
    )
    .map_err(|fault| refused(fault_kind(&fault)))?;
    if sha256_bytes(&bound.bytes) != pin.digest {
        return Err(refused("changed"));
    }
    let now = bound.held.binding();
    if now != &pin.binding {
        return Err(refused(match now.target_key == pin.binding.target_key {
            true => "replaced",
            false => "retargeted",
        }));
    }
    // The pin is over BYTES; what a seat is told is text. A charter whose
    // bytes are not text is refused rather than rendered with its
    // undecodable parts replaced, because what the seat would then read is
    // not what the digest names.
    String::from_utf8(bound.bytes).map_err(|_| refused("unreadable"))
}

/// The one word a dispatch refusal names a failed bound read by: bounded,
/// never the clause's path or the value that failed, and taken from the
/// kind the resolver refused with, never from its prose (council F4).
fn fault_kind(fault: &InputFault) -> &'static str {
    match fault {
        InputFault::Missing(_) => "missing",
        InputFault::Place(place) => match place.kind {
            FaultKind::Nonregular => "nonregular",
            FaultKind::Outward => "outward",
            FaultKind::Replaced => "replaced",
            FaultKind::Unreadable => "unreadable",
            FaultKind::Unbound => "unbound",
        },
    }
}
