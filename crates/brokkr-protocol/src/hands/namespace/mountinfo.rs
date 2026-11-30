//! Pure decoding of Linux mountinfo records and mount identities.

use std::ffi::OsString;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use crate::broker::Refusal;

/// Maximum number of mount records read for one observation.
pub(in crate::hands) const MOUNT_RECORDS: usize = 65_536;

/// The mount an object lies on, as the kernel answers for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::hands) enum Contained {
    /// The mount id the kernel names.
    Mount(u64),
    /// An answer that carries no mount id.
    Unnamed,
    /// No answer, and why.
    Unobserved(ErrorKind),
}

/// One mount table record, as MB3 reads it: its id and device, its root in
/// its filesystem, its place here, whether its own option is `rw`, whether
/// its filesystem is one of [`LOCAL`] (device and inode name one object),
/// its type and source decoded, and its super options as the table spells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hands) struct Record {
    pub(in crate::hands) id: u64,
    pub(in crate::hands) parent: u64,
    pub(in crate::hands) dev: (u32, u32),
    pub(in crate::hands) root: PathBuf,
    pub(in crate::hands) point: PathBuf,
    pub(in crate::hands) writable: bool,
    pub(in crate::hands) local: bool,
    pub(in crate::hands) filesystem: OsString,
    pub(in crate::hands) source: OsString,
    pub(in crate::hands) supers: Vec<Vec<u8>>,
}

/// Every mount whose point is at or below the canonical path `source`.
pub(in crate::hands) fn mounts_at_or_below<'a>(
    records: &'a [Record],
    source: &'a Path,
) -> impl Iterator<Item = &'a Record> {
    records
        .iter()
        .filter(move |record| record.point.starts_with(source))
}

/// The overlay filesystem's names.
const OVERLAY: [&str; 2] = ["overlay", "overlayfs"];

/// Whether `record` is an overlay mount (`overlay` or `overlayfs`).
pub(in crate::hands) fn is_overlay(record: &Record) -> bool {
    let filesystem = record.filesystem.as_os_str();
    OVERLAY.iter().any(|name| filesystem == *name)
}

/// Whether one path is the other or lies inside it, compared by path component.
pub(in crate::hands) fn overlapping(one: &Path, other: &Path) -> bool {
    one.starts_with(other) | other.starts_with(one)
}

/// The local filesystems whose identity the observer proves; overlay,
/// FUSE, network and anything else are not proved.
const LOCAL: [&str; 9] = [
    "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "tmpfs", "squashfs", "erofs",
];

/// The mount table `text`, strictly: each line its six fields, optional
/// fields ([`tagged`]), a lone `-` and three more, none empty but a source
/// (a device named empty); `rw` or `ro` first among its options, each whole;
/// octal escapes only, no NUL; no id twice; at most `bound` records, checked first.
pub(in crate::hands) fn records(text: &[u8], bound: usize) -> Result<Vec<Record>, Refusal> {
    let body = text.strip_suffix(b"\n").ok_or(Refusal::Identity)?;
    let lines = body.split(|byte| *byte == b'\n');
    let count = lines.clone().count();
    (count <= bound).then_some(()).ok_or(Refusal::Identity)?;
    let records = lines.map(record).collect::<Result<Vec<_>, _>>()?;
    let mut ids: Vec<u64> = records.iter().map(|record| record.id).collect();
    ids.sort_unstable();
    let unique = ids.windows(2).all(|pair| pair[0] != pair[1]);
    unique.then_some(records).ok_or(Refusal::Identity)
}

/// One mount table line, refused where any field is malformed.
fn record(line: &[u8]) -> Result<Record, Refusal> {
    let mut fields = line.split(|byte| *byte == b' ');
    let mut six = [&b""[..]; 6];
    for field in &mut six {
        *field = fields.next().ok_or(Refusal::Identity)?;
    }
    let ended = (fields.by_ref()).find(|field| (*field == b"-") | !tagged(field));
    let tail = [fields.next(), fields.next(), fields.next(), fields.next()];
    let [id, parent, dev, root, point, options] = six;
    let ([Some(filesystem), Some(source), Some(supers), None], true, false) =
        (tail, ended == Some(&b"-"[..]), six.contains(&&b"-"[..]))
    else {
        return Err(Refusal::Identity);
    };
    let source = (source.is_empty().then(PathBuf::new)).or_else(|| unescaped(source));
    let decoded = [root, point, filesystem].map(unescaped);
    let ([Some(root), Some(point), Some(filesystem)], Some(source)) = (decoded, source) else {
        return Err(Refusal::Identity);
    };
    let local = LOCAL.iter().any(|name| filesystem.as_os_str() == *name);
    // A pseudo filesystem's root names no path (nsfs: `mnt:[4026532867]`).
    let named = point.is_absolute() & (root.is_absolute() | !local);
    let parsed = (number(id), number(parent), device(dev), writable(options));
    let (true, (Some(id), Some(parent), Some(dev), Some(writable))) = (named, parsed) else {
        return Err(Refusal::Identity);
    };
    let supers = supers.split(|byte| *byte == b',').map(<[u8]>::to_vec);
    Ok(Record {
        id,
        parent,
        dev,
        root,
        point,
        writable,
        local,
        filesystem: filesystem.into_os_string(),
        source: source.into_os_string(),
        supers: supers.collect(),
    })
}

/// An optional field the kernel writes: `shared:N`, `master:N`, `propagate_from:N`, `unbindable`.
fn tagged(field: &[u8]) -> bool {
    let tags: [&[u8]; 3] = [b"shared:", b"master:", b"propagate_from:"];
    let numbered = (tags.iter()).any(|tag| field.strip_prefix(*tag).and_then(number).is_some());
    numbered | (field == b"unbindable")
}

/// A `major:minor` device, each part decimal.
fn device(dev: &[u8]) -> Option<(u32, u32)> {
    let (major, minor) = dev.split_at(dev.iter().position(|byte| *byte == b':')?);
    let major = number(major)?.try_into().ok()?;
    Some((major, number(&minor[1..])?.try_into().ok()?))
}

/// Whether a mount's own options, each whole, `rw` or `ro` first, let it be written.
fn writable(options: &[u8]) -> Option<bool> {
    let mut items = options.split(|byte| *byte == b',');
    let whole = items.clone().all(|item| unescaped(item).is_some());
    match (whole, items.next()?) {
        (true, b"rw") => Some(true),
        (true, b"ro") => Some(false),
        _ => None,
    }
}

/// Decimal digits and nothing else.
fn number(text: &[u8]) -> Option<u64> {
    let digits = !text.is_empty() & text.iter().all(u8::is_ascii_digit);
    digits.then(|| std::str::from_utf8(text).ok()?.parse().ok())?
}

/// A mount table field with its `\ooo` escapes decoded: none where it is
/// empty, an escape is not three octal digits up to `\377`, or any NUL.
pub(in crate::hands) fn unescaped(text: &[u8]) -> Option<PathBuf> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = (!text.is_empty() & !text.contains(&0)).then_some(text)?;
    while let Some((first, tail)) = rest.split_first() {
        rest = tail;
        if *first != b'\\' {
            bytes.push(*first);
            continue;
        }
        let (digits, tail) = (rest.get(..3)?, &rest[3..]);
        let octal = digits.iter().all(|digit| (b'0'..=b'7').contains(digit));
        let value = octal.then(|| u8::from_str_radix(std::str::from_utf8(digits).ok()?, 8).ok());
        bytes.push(value.flatten().filter(|value| *value != 0)?);
        rest = tail;
    }
    Some(PathBuf::from(OsString::from_vec(bytes)))
}
