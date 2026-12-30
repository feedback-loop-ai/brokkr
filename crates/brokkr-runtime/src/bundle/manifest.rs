use super::*;

/// Re-walk the script's directory, including its helpers, against the
/// declaring layer's compiled file map (decision 0046 ruling 4;
/// 0048 narrows DD9). A realm scaffolded by `init .` also holds mutable
/// source, results and its journal; those are outside this spawn check.
/// Ancestor and folder maps are the very maps their digests hash (0091).
/// Paths come from compile's canonical roots and expanded script token;
/// component comparisons never reinterpret a literal filename byte.
pub(crate) fn layer_drift(bundle: &Bundle, directory: &Path) -> Option<(String, String)> {
    let (layer, name, pinned) = match compose::pinned_layer(bundle, directory) {
        Ok(pinned) => pinned,
        Err(unpinned) => return Some(unpinned),
    };
    let current = match walk_files(
        layer,
        directory,
        &BTreeMap::new(),
        crate::container::hands_boundary(bundle.boundary),
    ) {
        Ok(files) => files,
        Err(error) => return Some((name.to_string(), error.to_string())),
    };
    let relative = directory
        .strip_prefix(layer)
        .expect("directory under layer");
    let pinned_files = pinned.iter().filter(|(key, _)| {
        compose::reserved_prefix(key).is_none() && Path::new(key).starts_with(relative)
    });
    for (key, digest) in pinned_files {
        match current.get(key) {
            Some(now) if now == digest => {}
            Some(_) => return Some((name.to_string(), format!("changed: {key}"))),
            None => return Some((name.to_string(), format!("missing: {key}"))),
        }
    }
    current
        .keys()
        .find(|key| !pinned.contains_key(*key))
        .map(|key| (name.to_string(), format!("added: {key}")))
}
/// Fold every site's pinned driver digests into the manifest's `drivers`
/// projection, merging a site's exemption/resume witness with its inline
/// driver evidence under the one label the family table keys on (design
/// D10 F1). A site with neither fact contributes no entry, exactly as the
/// two formerly separate maps did.
pub(super) fn fold_driver_facts(
    drivers: &mut Map<String, Value>,
    sites: &BTreeMap<String, SiteFacts>,
) {
    for (label, facts) in sites {
        let mut merged = Map::new();
        for extra in [&facts.pin_drivers, &facts.driver].into_iter().flatten() {
            for (provider, digest) in extra {
                merged.insert(provider.clone(), digest.clone());
            }
        }
        if !merged.is_empty() {
            drivers.insert(label.clone(), Value::Object(merged));
        }
    }
}

/// The projections sealed alongside a layer's files. An ancestor
/// carries no authority from the realm compiling its descendant.
pub(super) struct ManifestRecords<'a> {
    pub(super) agents: Option<&'a Map<String, Value>>,
    pub(super) drivers: Option<&'a Map<String, Value>>,
    pub(super) hands: &'a BTreeMap<String, HandsSpec>,
    pub(super) select: &'a Map<String, Value>,
    pub(super) capabilities: Option<Value>,
}

/// The pinned, content-addressed identity of a bundle. `chain` is the
/// resolved composition (decision 0017): each ancestor rides in `files`
/// under the reserved `@compose/` prefix, zero-padded so canonical key
/// sorting preserves chain order, so changing a base moves the digest of
/// everything derived from it — and so the chain survives the dispatch
/// manifest round-trip, which copies `files` verbatim. `agents` is the
/// resolution record (decision 0016), pinned for the same reason.
/// `consumed` carries the digests of the layer's bound buffers into its
/// walk ([`walk_files`]).
pub(super) fn manifest_for(
    dir: &Path,
    bundle_name: &str,
    chain: &[Ancestor],
    records: ManifestRecords<'_>,
    (boundary, git_boundary): (Boundary, brokkr_hands::hands::HandsBoundary),
    consumed: &BTreeMap<String, Supplied>,
) -> Result<Value, CompileError> {
    let files = manifest_files(dir, chain, consumed, git_boundary)?;
    let mut manifest = json!({
        "engine": ENGINE_VERSION,
        "event_schema": brokkr_core::envelope::EVENT_SCHEMA_VERSION,
        "database_schema": brokkr_store::DATABASE_SCHEMA,
        "driver_protocol": DRIVER_PROTOCOL,
        "bundle_name": bundle_name,
        "files": Value::Object(files),
    });
    records.pin(&mut manifest, boundary)?;
    Ok(manifest)
}

fn manifest_files(
    dir: &Path,
    chain: &[Ancestor],
    consumed: &BTreeMap<String, Supplied>,
    git_boundary: brokkr_hands::hands::HandsBoundary,
) -> Result<Map<String, Value>, CompileError> {
    let mut files = Map::new();
    for (index, ancestor) in chain.iter().enumerate() {
        // A base's directory may legitimately differ from its declared
        // name. Recording only one lets a directory answer to a name it
        // does not declare, in an append-only manifest; record both.
        let label = match &ancestor.reached_as {
            Some(reached) if *reached != ancestor.name => {
                format!("{}@{reached}", ancestor.name)
            }
            _ => ancestor.name.clone(),
        };
        files.insert(
            format!("{COMPOSE_PREFIX}{index:04}/{label}"),
            Value::String(ancestor.digest.clone()),
        );
    }
    for (rel, digest) in walk_files(dir, dir, consumed, git_boundary)? {
        files.insert(rel, Value::String(digest));
    }
    Ok(files)
}

impl ManifestRecords<'_> {
    fn pin(self, manifest: &mut Value, boundary: Boundary) -> Result<(), CompileError> {
        let Self {
            agents,
            drivers,
            hands,
            select,
            capabilities,
        } = self;
        // ALWAYS present in a compiled bundle, unlike every key below
        // (decision 0065 ruling 8; run-manifest v11): "this realm grants
        // nothing and this seat holds nothing" is a fact about the bundle, and
        // a manifest that merely lacked the key could not be told from one
        // written before the word existed. A changed grant, scope, tool
        // subset, restriction, definition or dialect byte moves the digest.
        // Absent only from an ANCESTOR layer's own digest, which is compiled
        // in no realm and holds nothing.
        if let Some(capabilities) = capabilities {
            manifest["capabilities"] = capabilities;
        }
        // ABSENT when no seat references an agent (the decision-0012
        // `if !seat.secrets.is_empty()` precedent, applied verbatim): a
        // non-adopting bundle's manifest is byte-identical to what it was.
        // This key is also the pin that replaces the `manifest.files` entry a
        // charter loses when it leaves the recipe directory — it carries the
        // charter digest.
        if let Some(records) = agents.filter(|records| !records.is_empty()) {
            manifest["agents"] = Value::Object(records.clone());
        }
        // ABSENT on the same terms, and for the same reason: a bundle whose
        // inline seats neither judge nor bind never consults a tier or a
        // grant, so nothing authorised it and there is nothing to pin. Where
        // something did (decision 0021), the adapter digest that answered
        // rides the bundle's identity — a tier demoted in `adapters/` moves
        // the digest of every bundle whose gates it was standing behind.
        if let Some(records) = drivers.filter(|records| !records.is_empty()) {
            manifest["drivers"] = Value::Object(records.clone());
        }
        if !hands.is_empty() || boundary == Boundary::MicroVm {
            assemble::pin_hands(manifest, hands, boundary)?;
        }
        // Absent for every non-selecting bundle: v6 identity is preserved.
        if !select.is_empty() {
            manifest["select"] = Value::Object(select.clone());
        }
        Ok(())
    }
}

/// The manifest walk over one layer's directory: every regular file
/// under `scope`, keyed relative to the layer `dir` and digested, in
/// sorted key order. Compile walks the layer; spawn walks the script's
/// directory with the same filename and byte identity rules.
///
/// A key in `consumed` is a file a bound read already supplied (design D7;
/// rebuild unit 16-fix-b, F3): its digest is the digest of the buffer that
/// was parsed, and the walk never opens its path to hash it again. The
/// caller verifies that each such input still stands as it was read before
/// the digest is sealed.
///
/// The walk is the one place that sees every name in the layer, so it holds
/// each consumed file to exactly one entry (rebuild unit 16-fix-d): a
/// consumed key it lists no entry for is refused, naming who consumed it,
/// a file under no consumed key that IS a consumed file under another entry
/// is refused as another name for it (16-fix-c, F1), and a consumed file
/// met under a second entry, consumed or not, is refused naming both. What
/// was consumed is known by its binding, not by the name the walk happens
/// to list it under. A link is its own entry, so a contained link to a
/// consumed file is one name whose target is the other; and a path through
/// a contained linked directory lists the target's own entry again, which
/// is that entry, never a second one ([`Entry`]).
///
/// A tree under a top-level name the walk skips is still searched for such a
/// second entry whenever the layer consumed anything (rebuild unit 16-fix-d,
/// return F1). It is never pinned, so an unconsulted definition there moves
/// no identity; but a hard link there to a consumed file is a second name for
/// it inside the layer all the same, and is refused on the same terms. That
/// search never follows a link (16-fix-e, F3): a linked directory there is
/// one entry, not a tree, so it cannot leave the layer or loop; a directory
/// there is opened through its parent's handle, never following a link, and
/// listed through that handle only while it is the one its parent listed
/// ([`listing`]; 16-fix-e, return F3 and second return F2); and an entry
/// there it cannot ask what it is is refused naming it (16-fix-e, second
/// return F1). A directory the walk cannot list, skipped or not, is refused
/// naming it, and naming who read a consumed entry it holds.
pub(super) fn walk_files(
    dir: &Path,
    scope: &Path,
    consumed: &BTreeMap<String, Supplied>,
    boundary: brokkr_hands::hands::HandsBoundary,
) -> Result<BTreeMap<String, String>, CompileError> {
    let (paths, unpinned) = Walk::list(dir, scope, consumed, boundary)?;
    let walked = walk_keys(dir, paths)?;
    refuse_unlisted_consumed(consumed, &walked)?;
    refuse_oversized(dir, &walked)?;
    walk_digests(dir, walked, unpinned, consumed)
}

/// How the walk found a directory in a skipped tree: the handle on the
/// directory its parent's listing named it in, its name there, and the
/// `(dev, ino)` it was, asked without following a link.
pub(super) type Found = (std::rc::Rc<std::fs::File>, OsString, (u64, u64));

/// The names `current`, a directory under the layer `dir`, lists, and the
/// handle they were listed through: the listing reads that handle, never a
/// path (rebuild unit 16-fix-e, second return F2). A pinned directory is
/// opened as its path reaches it. One in a skipped tree was `found` by its
/// parent's listing (return F3): it is opened through its parent's handle,
/// never following a link, and listed only while that handle holds the
/// directory found and its entry still stands as it, checked when it is
/// opened and again after the listing. A link or anything else put in its
/// place is refused before a name listed there is walked, and the walk never
/// opens or lists a directory outside the layer.
pub(super) fn listing(
    dir: &Path,
    current: &Path,
    found: Option<Found>,
    consumed: &BTreeMap<String, Supplied>,
) -> Result<(std::fs::File, Vec<OsString>), CompileError> {
    let refuse = |error| unlisted(dir, current, error, consumed);
    at_stage(ReadStage::Listing, current);
    let Some((parent, name, id)) = found else {
        let handle = directory(current).map_err(refuse)?;
        let names = names_in(&handle).map_err(refuse)?;
        return Ok((handle, names));
    };
    let stands = || std::fs::symlink_metadata(current).is_ok_and(|meta| node(&meta) == id);
    let opened = directory_at(&parent, &name)
        .and_then(|handle| handle.metadata().map(|meta| (handle, node(&meta))));
    let handle = match opened {
        Ok((handle, held)) if held == id => handle,
        Err(error) if stands() => return Err(refuse(error)),
        _ => return Err(replaced(dir, current, "before")),
    };
    at_stage(ReadStage::DirectoryChecked, current);
    let names = names_in(&handle).map_err(refuse)?;
    if !stands() {
        return Err(replaced(dir, current, "while"));
    }
    Ok((handle, names))
}

/// The refusal of `directory`, in a skipped tree under the layer `dir`,
/// which stood as another entry `moment` the walk listed it.
pub(super) fn replaced(dir: &Path, directory: &Path, moment: &str) -> CompileError {
    let key = walk_key(dir, directory).unwrap_or_default();
    CompileError::Invalid(format!(
        "bundle directory {} was replaced {moment} the walk listed it: a tree the walk skips is \
         searched only to hold each consumed file to one name, entered as the directory its \
         parent listed there and never through a link, so a directory replaced there is refused \
         rather than followed (decision 0065 slice one, design D7)",
        bounded_reference(&format!("./{key}"))
    ))
}

/// The refusal of the entry at `path`, in a skipped tree under the layer
/// `dir`, which the walk listed but could not ask what it is (rebuild unit
/// 16-fix-e, second return F1 and F3): named by its own place in the layer,
/// never as its directory, with the kind of failure, never an unbounded io
/// message.
pub(super) fn unobservable(dir: &Path, path: &Path, error: &std::io::Error) -> CompileError {
    let key = walk_key(dir, path).unwrap_or_default();
    CompileError::Invalid(format!(
        "bundle entry {}, in a tree the walk skips, cannot be observed ({}): the walk asks each \
         entry there what it is, without following a link, to hold each consumed file to one \
         name, so an entry it cannot observe is refused rather than passed over (decision 0065 \
         slice one, design D7)",
        bounded_reference(&format!("./{key}")),
        error.kind()
    ))
}

/// The refusal of `directory`, under the layer `dir`, which the walk could
/// not list (rebuild unit 16-fix-e, F3): named by its place in the layer,
/// with the kind of failure, never an unbounded io message. Where it holds a
/// consumed entry, the refusal opens with who read that entry, as the
/// input's own refusals do (16-fix-e, return F1).
pub(super) fn unlisted(
    dir: &Path,
    directory: &Path,
    error: std::io::Error,
    consumed: &BTreeMap<String, Supplied>,
) -> CompileError {
    let key = walk_key(dir, directory).unwrap_or_default();
    let refusal = format!(
        "bundle directory {} cannot be listed ({}): the walk that pins a layer lists every \
         directory it enters, a skipped tree's included where it holds each consumed file to one \
         name, so a directory it cannot list is refused rather than passed over (decision 0065 \
         slice one, design D7)",
        bounded_reference(&format!("./{key}")),
        error.kind()
    );
    match consumed
        .iter()
        .find(|(held, _)| Path::new(held).starts_with(&key))
    {
        Some((held, supplied)) => CompileError::Invalid(format!(
            "{}, whose entry {} stands in {refusal}",
            supplied.consumer,
            bounded_reference(held)
        )),
        None => CompileError::Invalid(refusal),
    }
}

/// The `(dev, ino)` `meta` describes.
pub(super) fn node(meta: &std::fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

/// The refusal of a consumed input whose entry `key` the walk could not
/// observe (rebuild unit 16-fix-e, F1): removed, replaced or made
/// unobservable after the read. It names who consumed it, as the input's own
/// refusals do, and the kind of failure, never a bare io message.
pub(super) fn unobserved(held: &Supplied, key: &str, error: &std::io::Error) -> CompileError {
    CompileError::Invalid(format!(
        "{}, whose entry {} the walk that pins the layer cannot observe ({}): it was removed, \
         replaced or made unobservable after the read. A consumed input the walk cannot observe \
         is refused rather than pinned unobserved (decision 0065 slice one, design D7)",
        held.consumer,
        bounded_reference(key),
        error.kind()
    ))
}

/// Hold the walked `path`, keyed `rel` and consumed as `supplied` or not, to
/// the one-entry rule of [`walk_files`], `named` holding each consumed
/// file's first entry.
pub(super) fn one_entry(
    dir: &Path,
    path: &Path,
    rel: &str,
    supplied: Option<&Supplied>,
    consumed: &BTreeMap<String, Supplied>,
    named: &mut BTreeMap<(u64, u64), (Entry, String)>,
) -> Result<(), CompileError> {
    // A consumed key the walk cannot observe names who read it (16-fix-e,
    // F1); an entry under no consumed key is not known to be one.
    let found = consumed_entry(path, consumed);
    let found = match supplied {
        Some(supplied) => found.map_err(|error| unobserved(supplied, rel, &error))?,
        None => found?,
    };
    let Some((held, entry)) = found else {
        return Ok(());
    };
    // A path through a linked directory lists the target's own entry again:
    // the same file, under the same entry, is the consumed file and not
    // another name for it.
    let same = match supplied {
        Some(supplied) => supplied.id == held.id,
        None => {
            let target = entry_of(&dir.join(&held.target));
            entry == target.map_err(|error| unobserved(held, &held.target, &error))?
        }
    };
    if !same {
        return Err(CompileError::Invalid(format!(
            "bundle file {} is another name for {}, the file a bound read consumed: a layer's \
             identity names a consumed file by the entry it was read by, and a second name for \
             it inside the layer is refused rather than walked as a file nothing consumed \
             (decision 0065 slice one, design D7)",
            bounded_reference(rel),
            bounded_reference(&held.target)
        )));
    }
    let (first_entry, first) = named
        .entry(held.id)
        .or_insert_with(|| (entry.clone(), rel.to_string()));
    if *first_entry != entry {
        return Err(CompileError::Invalid(format!(
            "bundle files {} and {} are two names for one file a bound read consumed: a layer's \
             identity names a consumed file by exactly one entry, and a second name for it \
             inside the layer, consumed or not, is refused rather than bound twice (decision \
             0065 slice one, design D7)",
            bounded_reference(first),
            bounded_reference(rel)
        )));
    }
    Ok(())
}

/// One directory entry: the `(dev, ino)` of the directory that holds it,
/// and its name there. Two walked paths are one entry exactly when both
/// agree, however many linked directories either passed through; two hard
/// links are two entries.
pub(super) type Entry = ((u64, u64), OsString);

/// The entry `path` names: its directory, following links on the way, and
/// its own name.
fn entry_of(path: &Path) -> std::io::Result<Entry> {
    use std::os::unix::fs::MetadataExt;
    let parent = std::fs::metadata(path.parent().expect("a walked path has a parent"))?;
    let name = path.file_name().expect("a walked path has a name");
    Ok(((parent.dev(), parent.ino()), name.to_os_string()))
}

/// The consumed file the entry at `path` is, when it is one — the same
/// `(dev, ino)` as a file a bound read held — with the entry it is. The
/// entry itself is asked, never a link's target, so a link to a consumed
/// file is walked as the link it is.
fn consumed_entry<'a>(
    path: &Path,
    consumed: &'a BTreeMap<String, Supplied>,
) -> std::io::Result<Option<(&'a Supplied, Entry)>> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path)?;
    let id = (meta.dev(), meta.ino());
    match consumed.values().find(|supplied| supplied.id == id) {
        Some(supplied) => Ok(Some((supplied, entry_of(path)?))),
        None => Ok(None),
    }
}
