//! The strict reading of a judged mount record (decision 0065 slice two,
//! U8a; H6): its super options, an overlay's layers as the kernel shows
//! them, and the paths a record and its layers name. Each reading is
//! `None` wherever the table spells anything the kernel does not write,
//! and the verdict refuses on it, never guessing a second spelling.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use crate::hands::namespace::mountinfo::unescaped;

/// Whether every super option of a judged mount is whole: none empty, and
/// each one's escapes three octal digits up to `\377`, none a NUL.
pub(in crate::hands) fn whole(supers: &[Vec<u8>]) -> bool {
    supers.iter().all(|option| unescaped(option).is_some())
}

/// The path `bytes` spell, strictly: absolute, with no NUL, no empty, `.`
/// or `..` component, and not ending in the kernel's mark of a deleted
/// entry. Only `/` itself ends in `/`: the kernel writes no `//` and no
/// trailing `/` for a live path, and marks a deleted root `//deleted`.
pub(in crate::hands) fn path(bytes: &[u8]) -> Option<PathBuf> {
    let strict = bytes.starts_with(b"/") & !bytes.contains(&0) & !dotted(bytes);
    let mut parts = (bytes.get(1..).unwrap_or_default()).split(|byte| *byte == b'/');
    let whole = (bytes == b"/") | !parts.any(<[u8]>::is_empty);
    let named = strict & whole & !bytes.ends_with(b" (deleted)");
    named.then(|| PathBuf::from(OsString::from_vec(bytes.to_vec())))
}

/// Whether the path `bytes` spell has a `.` or `..` component, which no
/// path the kernel writes has and no prefix can place.
pub(super) fn dotted(bytes: &[u8]) -> bool {
    let mut parts = bytes.split(|byte| *byte == b'/');
    parts.any(|part| matches!(part, b"." | b".."))
}

/// A read-only overlay layer option.
enum ReadLayer {
    /// A legacy `lowerdir`, every lower and data layer in one value.
    Lowers,
    /// One `lowerdir+` or `datadir+`, which the kernel takes as given.
    Read,
}

/// A written overlay layer option.
enum WrittenLayer {
    /// The `upperdir`, which the kernel unescapes.
    Upper,
    /// The `workdir`, which the kernel unescapes.
    Work,
}

/// The super option that names a layer.
enum Layer {
    Read(ReadLayer),
    Written(WrittenLayer),
}

impl Layer {
    /// The layer the super option `key` names; `None` for any other.
    fn named(key: &[u8]) -> Option<Layer> {
        match key {
            b"lowerdir" => Some(Layer::Read(ReadLayer::Lowers)),
            b"lowerdir+" | b"datadir+" => Some(Layer::Read(ReadLayer::Read)),
            b"upperdir" => Some(Layer::Written(WrittenLayer::Upper)),
            b"workdir" => Some(Layer::Written(WrittenLayer::Work)),
            _ => None,
        }
    }
}

/// The upper and work directories an overlay writes, both or neither, from
/// its super options, strictly: each value as `seq_show_option` writes it
/// ([`shown`]), then read as the kernel reads that option: a legacy
/// `lowerdir` split into its layers ([`lowers`]), an upper or work
/// directory unescaped ([`plain`]), a `lowerdir+` or `datadir+` as it is;
/// every layer a strict [`path`]; at least one layer read, and an upper
/// directory exactly where there is a work directory, once. Any other
/// option is not a layer.
pub(in crate::hands) fn written(supers: &[Vec<u8>]) -> Option<Vec<PathBuf>> {
    parse_written(supers, true)
}

/// Only the `upperdir` and `workdir` of an overlay's super options, strictly:
/// both or neither, once, decoded and paired by [`parse_written`] without
/// inspecting lower and data layers (#1091 ar21 L1, ar22 L1), so containerd
/// and Docker compact lowerdirs (`lowerdir=l/AB:l/CD`) elsewhere in the mount
/// table are not refused.
pub(in crate::hands) fn written_layers(supers: &[Vec<u8>]) -> Option<Vec<PathBuf>> {
    parse_written(supers, false)
}

/// One parser owning the decoding and pairing of `upperdir` and `workdir`
/// (#1091 ar22, L1); `inspect_read` controls whether lower and data layer
/// options are also inspected and required.
fn parse_written(supers: &[Vec<u8>], inspect_read: bool) -> Option<Vec<PathBuf>> {
    let (mut read, mut upper, mut work) = (Vec::new(), Vec::new(), Vec::new());
    for option in supers {
        let (layer, raw) = split_layer(option, inspect_read)?;
        match layer {
            None => continue,
            Some(Layer::Read(kind)) => push_read(kind, raw, &mut read)?,
            Some(Layer::Written(which)) => {
                let target = match which {
                    WrittenLayer::Upper => &mut upper,
                    WrittenLayer::Work => &mut work,
                };
                target.push(decode_written(raw)?);
            }
        }
    }
    let paired = matches!((upper.len(), work.len()), (0, 0) | (1, 1));
    let whole = (!inspect_read || !read.is_empty()) && paired;
    upper.append(&mut work);
    whole.then_some(upper)
}

/// Split one overlay option into its classified [`Layer`] and raw value bytes,
/// returning `Some((None, b""))` when the option is ignored and `None` when a
/// recognized inspected layer option carries no `=`.
fn split_layer(option: &[u8], inspect_read: bool) -> Option<(Option<Layer>, &[u8])> {
    let at = option.iter().position(|byte| *byte == b'=');
    let Some(layer) = Layer::named(&option[..at.unwrap_or(option.len())]) else {
        return Some((None, b""));
    };
    if !inspect_read && matches!(layer, Layer::Read(_)) {
        return Some((None, b""));
    }
    Some((Some(layer), &option[at? + 1..]))
}

/// Decode one read-only overlay layer option (`lowerdir`, `lowerdir+`, or
/// `datadir+`) and append its strict paths to `read`.
fn push_read(kind: ReadLayer, raw: &[u8], read: &mut Vec<PathBuf>) -> Option<()> {
    let value = shown(raw)?;
    match kind {
        ReadLayer::Lowers => read.extend(lowers(&value)?),
        ReadLayer::Read => read.push(path(&value)?),
    }
    Some(())
}

/// Decode one written overlay layer option (`upperdir` or `workdir`) through
/// `seq_show_option`, `ovl_unescape`, and strict [`path`].
fn decode_written(raw: &[u8]) -> Option<PathBuf> {
    path(&plain(&shown(raw)?)?)
}

/// The bytes the kernel's `seq_show_option` escapes in an option value,
/// each as `\ooo`, and no other.
const SHOWN: &[u8] = b",= \t\n\\";

/// An option value decoded, where `raw` is exactly how `seq_show_option`
/// writes it: an escape of any byte it does not escape, or a bare byte it
/// does, is not the kernel's spelling.
fn shown(raw: &[u8]) -> Option<Vec<u8>> {
    let decoded = unescaped(raw)?.into_os_string().into_vec();
    let escape = |byte: &u8| match SHOWN.contains(byte) {
        true => format!("\\{byte:03o}").into_bytes(),
        false => vec![*byte],
    };
    let respelled: Vec<u8> = decoded.iter().flat_map(escape).collect();
    (respelled == raw).then_some(decoded)
}

/// `value` with each `\` taking the byte after it as itself, as the
/// kernel's `ovl_unescape` reads an upper or work directory; none where a
/// `\` ends it.
fn plain(value: &[u8]) -> Option<Vec<u8>> {
    let mut plain = Vec::with_capacity(value.len());
    let mut bytes = value.iter();
    while let Some(byte) = bytes.next() {
        plain.push(match byte {
            b'\\' => *bytes.next()?,
            _ => *byte,
        });
    }
    Some(plain)
}

/// The layers of a legacy `lowerdir` value: `:` between layers, one `::`
/// at most before the data layers, and `\` taking the byte after it as
/// itself, as the kernel splits and unescapes it. No other layer may be
/// empty, and a `\` may not end the value.
fn lowers(value: &[u8]) -> Option<Vec<PathBuf>> {
    let (mut found, mut layer) = (Vec::new(), Vec::new());
    let mut bytes = value.iter();
    while let Some(byte) = bytes.next() {
        match byte {
            b'\\' => layer.push(*bytes.next()?),
            b':' => found.push(std::mem::take(&mut layer)),
            _ => layer.push(*byte),
        }
    }
    found.push(layer);
    let empty = found.iter().filter(|layer| layer.is_empty()).count();
    let ends = found.first().zip(found.last());
    let ended = ends.is_some_and(|(first, last)| !first.is_empty() & !last.is_empty());
    (ended & (empty <= 1)).then_some(())?;
    let named = found.iter().filter(|layer| !layer.is_empty());
    named.map(|layer| path(layer)).collect()
}
