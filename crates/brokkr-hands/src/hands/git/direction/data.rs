//! Pure classification of a Git directory entry by scope, name and kind
//! (design DD4). One table owns CC7's data list.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum Scope {
    Admin,
    Info,
    Lfs,
    Modules,
    Worktrees,
    Store,
    Whole,
    Template,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FileKind {
    Dir,
    File,
    Symlink,
    Special(libc::mode_t),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DataName {
    Objects,
    Refs,
    Logs,
    RrCache,
    Sequencer,
    RebaseMerge,
    RebaseApply,
    LfsObjects,
    LfsTmp,
    FsmonitorDaemon,
    PackedRefs,
    Index,
    Head,
    OrigHead,
    CommitEditMsg,
    AutoMerge,
    FetchHead,
    CherryPickHead,
    RevertHead,
    SquashMsg,
    Shallow,
    GcPid,
    GcLog,
    InfoRefs,
    FsmonitorIpc,
    MergePrefix,
    RebasePrefix,
    BisectPrefix,
    SharedIndex,
    Lock,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Classified {
    Data(DataName),
    DataLink(DataName),
    Record,
    Descend(Scope),
}

pub(super) const DATA_NAMES: &[(DataName, &str)] = &[
    (DataName::Objects, "objects/"),
    (DataName::Refs, "refs/"),
    (DataName::Logs, "logs/"),
    (DataName::RrCache, "rr-cache/"),
    (DataName::Sequencer, "sequencer/"),
    (DataName::RebaseMerge, "rebase-merge/"),
    (DataName::RebaseApply, "rebase-apply/"),
    (DataName::LfsObjects, "lfs/objects/"),
    (DataName::LfsTmp, "lfs/tmp/"),
    (DataName::FsmonitorDaemon, "fsmonitor--daemon/"),
    (DataName::PackedRefs, "packed-refs"),
    (DataName::Index, "index"),
    (DataName::Head, "HEAD"),
    (DataName::OrigHead, "ORIG_HEAD"),
    (DataName::CommitEditMsg, "COMMIT_EDITMSG"),
    (DataName::AutoMerge, "AUTO_MERGE"),
    (DataName::FetchHead, "FETCH_HEAD"),
    (DataName::CherryPickHead, "CHERRY_PICK_HEAD"),
    (DataName::RevertHead, "REVERT_HEAD"),
    (DataName::SquashMsg, "SQUASH_MSG"),
    (DataName::Shallow, "shallow"),
    (DataName::GcPid, "gc.pid"),
    (DataName::GcLog, "gc.log"),
    (DataName::InfoRefs, "info/refs"),
    (DataName::FsmonitorIpc, "fsmonitor--daemon.ipc"),
    (DataName::MergePrefix, "MERGE_*"),
    (DataName::RebasePrefix, "REBASE_*"),
    (DataName::BisectPrefix, "BISECT_*"),
    (DataName::SharedIndex, "sharedindex.*"),
    (DataName::Lock, "*.lock"),
];

const EXACT_DATA_NAMES: &[(&[u8], (DataName, bool))] = &[
    (b"packed-refs", (DataName::PackedRefs, false)),
    (b"index", (DataName::Index, false)),
    (b"HEAD", (DataName::Head, false)),
    (b"ORIG_HEAD", (DataName::OrigHead, false)),
    (b"COMMIT_EDITMSG", (DataName::CommitEditMsg, false)),
    (b"AUTO_MERGE", (DataName::AutoMerge, false)),
    (b"FETCH_HEAD", (DataName::FetchHead, false)),
    (b"CHERRY_PICK_HEAD", (DataName::CherryPickHead, false)),
    (b"REVERT_HEAD", (DataName::RevertHead, false)),
    (b"SQUASH_MSG", (DataName::SquashMsg, false)),
    (b"shallow", (DataName::Shallow, false)),
    (b"gc.pid", (DataName::GcPid, false)),
    (b"gc.log", (DataName::GcLog, false)),
    (b"fsmonitor--daemon.ipc", (DataName::FsmonitorIpc, true)),
];

fn name_match(name: &[u8]) -> Option<(DataName, bool)> {
    use DataName::*;
    if name.ends_with(b".lock") {
        return Some((Lock, false));
    }
    if name.starts_with(b"sharedindex.") {
        return Some((SharedIndex, false));
    }
    // A directory prefix is reported separately by the caller.
    for (prefix, tag) in [
        (b"MERGE_".as_slice(), MergePrefix),
        (b"REBASE_".as_slice(), RebasePrefix),
        (b"BISECT_".as_slice(), BisectPrefix),
    ] {
        if name.starts_with(prefix) {
            return Some((tag, false));
        }
    }
    EXACT_DATA_NAMES
        .iter()
        .find(|&&(key, _)| key == name)
        .map(|&(_, value)| value)
}

fn directory_match(name: &[u8]) -> Option<DataName> {
    use DataName::*;
    Some(match name {
        b"objects" => Objects,
        b"refs" => Refs,
        b"logs" => Logs,
        b"rr-cache" => RrCache,
        b"sequencer" => Sequencer,
        b"rebase-merge" => RebaseMerge,
        b"rebase-apply" => RebaseApply,
        b"fsmonitor--daemon" => FsmonitorDaemon,
        _ => return None,
    })
}

fn classify_store(name: &OsStr, kind: FileKind) -> Classified {
    match (name, kind) {
        (n, FileKind::Dir) if n == "info" => Classified::Descend(Scope::Store),
        _ => Classified::Data(DataName::Objects),
    }
}

fn classify_info(bytes: &[u8], kind: FileKind) -> Classified {
    match kind {
        FileKind::Dir => Classified::Descend(Scope::Whole),
        FileKind::File if bytes == b"refs" => Classified::Data(DataName::InfoRefs),
        FileKind::Symlink if bytes == b"refs" => Classified::DataLink(DataName::InfoRefs),
        _ => Classified::Record,
    }
}

fn classify_lfs(bytes: &[u8], kind: FileKind) -> Classified {
    match kind {
        FileKind::Dir if bytes == b"objects" => Classified::Data(DataName::LfsObjects),
        FileKind::Dir if bytes == b"tmp" => Classified::Data(DataName::LfsTmp),
        FileKind::Dir | FileKind::File => Classified::Record,
        FileKind::Symlink if bytes == b"objects" => Classified::DataLink(DataName::LfsObjects),
        FileKind::Symlink if bytes == b"tmp" => Classified::DataLink(DataName::LfsTmp),
        FileKind::Symlink | FileKind::Special(_) => Classified::Record,
    }
}

fn classify_whole(kind: FileKind) -> Classified {
    match kind {
        FileKind::Dir => Classified::Descend(Scope::Whole),
        FileKind::File | FileKind::Symlink | FileKind::Special(_) => Classified::Record,
    }
}

fn classify_git_dir(bytes: &[u8], scope: Scope) -> Classified {
    if let Some(data) = directory_match(bytes) {
        if data == DataName::Objects && scope == Scope::Admin {
            return Classified::Descend(Scope::Store);
        }
        return Classified::Data(data);
    }
    if scope == Scope::Admin {
        match bytes {
            b"lfs" => return Classified::Descend(Scope::Lfs),
            b"info" => return Classified::Descend(Scope::Info),
            b"modules" => return Classified::Descend(Scope::Modules),
            b"worktrees" => return Classified::Descend(Scope::Worktrees),
            _ => {}
        }
    }
    Classified::Descend(Scope::Whole)
}

fn classify_git_entry(bytes: &[u8], kind: FileKind, scope: Scope) -> Classified {
    match kind {
        FileKind::Dir => classify_git_dir(bytes, scope),
        FileKind::File | FileKind::Special(_) => {
            if let Some((data, socket_only)) = name_match(bytes) {
                if socket_only && !matches!(kind, FileKind::Special(mode) if mode == libc::S_IFSOCK)
                {
                    return Classified::Record;
                }
                return Classified::Data(data);
            }
            Classified::Record
        }
        FileKind::Symlink => {
            if let Some((data, _)) = name_match(bytes) {
                return Classified::DataLink(data);
            }
            if let Some(data) = directory_match(bytes) {
                return Classified::DataLink(data);
            }
            Classified::Record
        }
    }
}

pub(super) fn classify(scope: Scope, name: &OsStr, kind: FileKind) -> Classified {
    debug_assert!(!DATA_NAMES.is_empty());
    let bytes = name.as_bytes();
    match scope {
        Scope::Template => Classified::Record,
        Scope::Store => classify_store(name, kind),
        Scope::Info => classify_info(bytes, kind),
        Scope::Lfs => classify_lfs(bytes, kind),
        Scope::Whole => classify_whole(kind),
        Scope::Admin | Scope::Modules | Scope::Worktrees => classify_git_entry(bytes, kind, scope),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn data_names_match_the_cc7_table_in_both_directions() {
        for (index, (name, text)) in DATA_NAMES.iter().enumerate() {
            assert!(DATA_NAMES[..index].iter().all(|(other, _)| other != name));
            let leaf = text.trim_end_matches('/').rsplit('/').next().unwrap();
            if text.ends_with('/') {
                let kind = if text.starts_with("lfs/") {
                    Scope::Lfs
                } else {
                    Scope::Admin
                };
                let class = classify(kind, OsStr::new(leaf), FileKind::Dir);
                assert!(
                    matches!(class, Classified::Descend(_) | Classified::Data(_)),
                    "{text}"
                );
            } else if leaf.contains('*') {
                let sample = leaf.replace('*', "x");
                let class = classify(Scope::Admin, OsStr::new(&sample), FileKind::File);
                assert!(matches!(class, Classified::Data(_)), "{text}: {class:?}");
            } else {
                let scope = if text.starts_with("info/") {
                    Scope::Info
                } else {
                    Scope::Admin
                };
                let kind = if text.ends_with(".ipc") {
                    FileKind::Special(libc::S_IFSOCK)
                } else {
                    FileKind::File
                };
                let class = classify(scope, OsStr::new(leaf), kind);
                assert!(matches!(class, Classified::Data(_)), "{text}: {class:?}");
            }
        }
    }

    #[test]
    fn scopes_distinguish_admin_template_and_store() {
        assert_eq!(
            classify(Scope::Admin, OsStr::new("objects"), FileKind::Dir),
            Classified::Descend(Scope::Store)
        );
        assert_eq!(
            classify(Scope::Admin, OsStr::new("index"), FileKind::File),
            Classified::Data(DataName::Index)
        );
        assert_eq!(
            classify(Scope::Template, OsStr::new("index"), FileKind::File),
            Classified::Record
        );
        assert_eq!(
            classify(Scope::Template, OsStr::new("hooks"), FileKind::Symlink),
            Classified::Record
        );
        assert_eq!(
            classify(
                Scope::Admin,
                OsStr::new("fsmonitor--daemon.ipc"),
                FileKind::File
            ),
            Classified::Record
        );
        assert_eq!(
            classify(
                Scope::Admin,
                OsStr::new("fsmonitor--daemon.ipc"),
                FileKind::Special(libc::S_IFIFO)
            ),
            Classified::Record
        );
        assert_eq!(
            classify(
                Scope::Admin,
                OsStr::new("fsmonitor--daemon.ipc"),
                FileKind::Special(libc::S_IFSOCK)
            ),
            Classified::Data(DataName::FsmonitorIpc)
        );
    }

    #[test]
    fn lfs_info_store_and_template_scopes_classify_exactly() {
        for (name, kind, expected) in [
            (
                "objects",
                FileKind::Dir,
                Classified::Data(DataName::LfsObjects),
            ),
            ("tmp", FileKind::Dir, Classified::Data(DataName::LfsTmp)),
            (
                "objects",
                FileKind::Symlink,
                Classified::DataLink(DataName::LfsObjects),
            ),
            (
                "tmp",
                FileKind::Symlink,
                Classified::DataLink(DataName::LfsTmp),
            ),
            ("extra", FileKind::File, Classified::Record),
            ("extra", FileKind::Dir, Classified::Record),
            ("extra", FileKind::Symlink, Classified::Record),
            (
                "extra",
                FileKind::Special(libc::S_IFIFO),
                Classified::Record,
            ),
        ] {
            assert_eq!(
                classify(Scope::Lfs, OsStr::new(name), kind),
                expected,
                "{name}"
            );
        }
        assert_eq!(
            classify(Scope::Info, OsStr::new("refs"), FileKind::File),
            Classified::Data(DataName::InfoRefs)
        );
        assert_eq!(
            classify(Scope::Info, OsStr::new("refs"), FileKind::Symlink),
            Classified::DataLink(DataName::InfoRefs)
        );
        assert_eq!(
            classify(Scope::Info, OsStr::new("exclude"), FileKind::File),
            Classified::Record
        );
        assert_eq!(
            classify(Scope::Store, OsStr::new("info"), FileKind::Dir),
            Classified::Descend(Scope::Store)
        );
        assert_eq!(
            classify(Scope::Store, OsStr::new("pack"), FileKind::Dir),
            Classified::Data(DataName::Objects)
        );
        assert_eq!(
            classify(Scope::Whole, OsStr::new("entry"), FileKind::Dir),
            Classified::Descend(Scope::Whole)
        );
        assert_eq!(
            classify(
                Scope::Whole,
                OsStr::new("fsmonitor--daemon.ipc"),
                FileKind::Special(libc::S_IFSOCK)
            ),
            Classified::Record
        );
        assert_eq!(
            classify(Scope::Template, OsStr::new("hooks"), FileKind::Dir),
            Classified::Record
        );
        assert_eq!(
            classify(Scope::Template, OsStr::new("index"), FileKind::File),
            Classified::Record
        );
        assert_eq!(
            classify(
                Scope::Admin,
                OsStr::new("fsmonitor--daemon.ipc"),
                FileKind::Symlink
            ),
            Classified::DataLink(DataName::FsmonitorIpc)
        );
        assert_eq!(
            classify(Scope::Admin, OsStr::new("objects"), FileKind::Dir),
            Classified::Descend(Scope::Store)
        );
        assert_eq!(
            classify(Scope::Modules, OsStr::new("objects"), FileKind::Dir),
            Classified::Data(DataName::Objects)
        );
    }
}
