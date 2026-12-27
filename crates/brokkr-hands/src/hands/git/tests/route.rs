use super::*;
use std::os::unix::fs::{symlink, PermissionsExt};

#[test]
fn canonical_locations_stop_at_the_entry_or_first_missing_name() {
    #[cfg(target_os = "macos")]
    assert_eq!(
        CanonicalPath::of(Path::new("/var/tmp")).unwrap().as_path(),
        Path::new("/private/var/tmp")
    );
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    #[cfg(target_os = "macos")]
    let name = OsStr::new("file-utf8");
    #[cfg(not(target_os = "macos"))]
    let name = OsStr::from_bytes(b"file-\xff");
    fs::create_dir_all(root.join("actual/deep")).unwrap();
    fs::write(root.join("actual").join(name), "data").unwrap();
    symlink("actual/deep", root.join("alias")).unwrap();
    let link = dir.path().join("alias");
    assert_eq!(
        CanonicalPath::of(&link).unwrap().into_path(),
        root.join("alias")
    );
    let file = link.join("..").join(name);
    let expected = root.join("actual").join(name);
    assert_eq!(CanonicalPath::of(&file).unwrap().into_path(), expected);
    let route = resolve(&SpelledPath::observed(&file)).unwrap();
    assert_eq!(route.spelled.path().as_os_str(), file.as_os_str());
    assert!(matches!(route.steps.first(),Some(Step::Dir {path,..}) if path.0==Path::new("/")));
    assert!(route
        .steps
        .iter()
        .any(|s| matches!(s,Step::Link {path,target}
        if path.0==root.join("alias") && target=="actual/deep")));
    assert!(
        matches!(route.resolution,Resolution::Reached{path,kind} if path.0 == expected && kind.is_file())
    );
    assert_eq!(
        CanonicalPath::of(&link.join("missing/suffix"))
            .unwrap()
            .into_path(),
        root.join("actual/deep/missing")
    );
    assert!(
        matches!(destination(&file.join("child")),Err(GitPinError::Io{path,kind:io::ErrorKind::NotADirectory,..}) if path.as_path() == expected)
    );
}

#[test]
fn search_denial_stops_the_route_and_refuses_a_directory_read() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let denied = root.join(".config/git");
    fs::create_dir_all(&denied).unwrap();
    let file = denied.join("config");
    fs::write(&file, "inert").unwrap();
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
    let key = CanonicalPath::of(&file);
    let route = resolve(&SpelledPath::observed(&file));
    let result = destination(&file);
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(key.unwrap().into_path(), denied);
    assert!(matches!(route.unwrap().resolution, Resolution::Unreadable(path) if path.0 == denied));
    assert!(
        matches!(result,Err(GitPinError::Io {path,kind:io::ErrorKind::PermissionDenied,..}) if path.as_path() == denied)
    );
}

#[test]
fn forty_links_resolve_and_the_next_hop_fails_at_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::write(root.join("0"), "data").unwrap();
    for n in 1..=41 {
        symlink(root.join((n - 1).to_string()), root.join(n.to_string())).unwrap();
    }
    let route = resolve(&SpelledPath::observed(&root.join("40"))).unwrap();
    assert_eq!(
        route
            .steps
            .iter()
            .filter(|s| matches!(s, Step::Link { .. }))
            .count(),
        40
    );
    assert!(matches!(route.resolution,Resolution::Reached{path,..} if path.0==root.join("0")));
    let expected = io::Error::from_raw_os_error(libc::ELOOP);
    assert_eq!(
        destination(&root.join("41")),
        Err(entry_io(&root.join("1"), expected))
    );
}

#[test]
fn file_values_start_beside_the_spelled_link() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let base = root.join("reader");
    fs::create_dir(&base).unwrap();
    fs::write(root.join("value"), "next\n").unwrap();
    for (name, kind) in [
        (".git", NextStepFile::Gitfile),
        ("commondir", NextStepFile::Commondir),
        ("gitdir", NextStepFile::AdminGitdir),
    ] {
        let link = base.join(name);
        symlink("../value", &link).unwrap();
        let (resolved, _) = destination(&link).unwrap().unwrap();
        let line = read_small_line(&resolved).unwrap().unwrap();
        assert_eq!(kind.target(&link, &line), base.join("next"), "{kind:?}");
        assert_eq!(kind.target(&link, b"/absolute"), Path::new("/absolute"));
    }
    // Alternates resolve from the object directory holding info/.
    let objects = root.join("objects");
    std::fs::create_dir_all(objects.join("info")).unwrap();
    let alternates = objects.join("info/alternates");
    symlink("../../value", &alternates).unwrap();
    let (resolved, _) = destination(&alternates).unwrap().unwrap();
    let line = read_small_line(&resolved).unwrap().unwrap();
    assert_eq!(
        NextStepFile::Alternates.target(&alternates, &line),
        objects.join("next")
    );
    // Include and Worktree use the directory of the path Git opened, even
    // when the file itself is a link.
    let modules = root.join(".git/modules");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    let store = root.join("store/x/modules");
    std::fs::create_dir_all(store.join("lib")).unwrap();
    symlink("../store/x/modules", &modules).unwrap();
    std::fs::write(store.join("lib/config"), "[core]\n").unwrap();
    let canonical_git = std::fs::canonicalize(modules.join("lib")).unwrap();
    let read_by = canonical_git.join("config");
    assert_eq!(
        NextStepFile::Worktree.target(&read_by, b"../../../lib"),
        root.join("store/x/modules/lib/../../../lib")
    );
    let include = base.join("include.cfg");
    symlink("../value", &include).unwrap();
    assert_eq!(
        NextStepFile::Include.target(&include, b"../next"),
        base.join("../next")
    );
}

#[test]
fn slice_b_route_edge_paths_and_bounded_reads() {
    struct FailingReader;
    impl Read for FailingReader {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("boom"))
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();

    // Relative path + trailing slash + "/" root.
    assert!(CanonicalPath::of(Path::new(".")).is_ok());
    assert!(CanonicalPath::of(Path::new("/")).is_ok());
    let trailing = format!("{}/", root.display());
    assert!(resolve(&SpelledPath::observed(Path::new(&trailing))).is_ok());

    // root_failure and read_link_at error paths.
    assert!(matches!(
        root_failure(io::Error::other("cwd gone")),
        GitPinError::Io { .. }
    ));
    let reg = root.join("reg");
    fs::write(&reg, "hello").unwrap();
    assert!(read_link_at(&reg).is_err());

    // Non-NotFound/PermissionDenied error in Walker::finish (ENAMETOOLONG) + canonical_entry fallback.
    let too_long = root.join("a".repeat(300));
    assert!(CanonicalPath::of(&too_long).is_err());
    assert_eq!(canonical_entry(&too_long), too_long);
    assert!(matches!(
        entry_io_context(&too_long, "ctx", io::Error::other("err")),
        GitPinError::Io { .. }
    ));

    // read_small_file missing, unreadable, directory, and read_small_opened(None).
    assert_eq!(read_small_file(&root.join("missing")).unwrap(), None);
    assert_eq!(read_small_opened(&reg, None).unwrap(), None);
    assert_eq!(read_small_file(&root).unwrap(), None);

    let denied = root.join("denied");
    fs::write(&denied, "secret").unwrap();
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
    let small_err = read_small_file(&denied);
    let reg_err = read_regular_bounded(&denied);
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(small_err.is_err());
    assert!(reg_err.is_err());

    // read_regular_bounded missing, directory (irregular), and oversized.
    assert_eq!(read_regular_bounded(&root.join("missing")).unwrap(), None);
    assert!(matches!(
        read_regular_bounded(&root),
        Err(GitPinError::Io {
            kind: io::ErrorKind::InvalidData,
            ..
        })
    ));
    let big = root.join("big");
    fs::write(&big, vec![b'x'; DIRECTION_FILE_BYTE_LIMIT as usize + 1]).unwrap();
    assert!(matches!(
        read_regular_bounded(&big),
        Err(GitPinError::DirectionEntryTooLarge { .. })
    ));

    // read_regular_from growing past limit and read_bounded_bytes error.
    let oversized = vec![b'y'; DIRECTION_FILE_BYTE_LIMIT as usize + 1];
    assert!(matches!(
        read_regular_from(&reg, 0, &mut oversized.as_slice()),
        Err(GitPinError::DirectionEntryTooLarge { .. })
    ));
    assert!(read_bounded_bytes(&reg, &mut FailingReader).is_err());
}
