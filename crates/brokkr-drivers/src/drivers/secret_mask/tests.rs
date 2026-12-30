use super::*;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;

fn noop_reader(_: &[u8]) -> StagedRead {
    StagedRead::Valid(Vec::new())
}

fn make_fifo(fifo: &Path) {
    let c_fifo = CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: `c_fifo` is a valid NUL-terminated path for `mkfifo`.
    assert_eq!(unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) }, 0);
}

#[test]
fn refresh_refuses_fifo_symlink_oversize_and_unreadable_paths_promptly() {
    let dir = tempfile::tempdir().unwrap();

    let fifo = dir.path().join("auth.fifo");
    make_fifo(&fifo);
    let secrets = AttemptSecrets::new(Vec::new());
    secrets.watch_staged(fifo.clone(), [0; 32], Vec::new(), noop_reader);
    secrets.refresh();
    let err = secrets.violation().expect("FIFO must latch a refusal");
    assert_eq!(
        err,
        StagedRefreshError::NotRegularFile { path: fifo.clone() }
    );
    assert!(err.to_string().contains(&fifo.display().to_string()));

    let link = dir.path().join("auth.link");
    symlink("/dev/zero", &link).unwrap();
    let secrets = AttemptSecrets::new(Vec::new());
    secrets.watch_staged(link.clone(), [0; 32], Vec::new(), noop_reader);
    secrets.refresh();
    let err = secrets.violation().expect("symlink must latch a refusal");
    assert_eq!(err, StagedRefreshError::Symlink { path: link.clone() });
    assert!(err.to_string().contains(&link.display().to_string()));

    let big = dir.path().join("auth.big");
    let mut payload = b"SECRET_OVERSIZE_SENTINEL".to_vec();
    payload.resize(MAX_STAGED_REFRESH_BYTES + 1, b'x');
    std::fs::write(&big, &payload).unwrap();
    let secrets = AttemptSecrets::new(Vec::new());
    secrets.watch_staged(big.clone(), [0; 32], Vec::new(), noop_reader);
    secrets.refresh();
    let err = secrets
        .violation()
        .expect("oversize file must latch a refusal");
    assert_eq!(
        err,
        StagedRefreshError::Oversize {
            path: big.clone(),
            limit: MAX_STAGED_REFRESH_BYTES,
        }
    );
    let text = err.to_string();
    assert!(text.contains(&big.display().to_string()));
    assert!(!text.contains("SECRET_OVERSIZE_SENTINEL"));

    let regular = dir.path().join("regular");
    std::fs::write(&regular, b"x").unwrap();
    let bad_parent = regular.join("auth.json");
    let secrets = AttemptSecrets::new(Vec::new());
    secrets.watch_staged(bad_parent.clone(), [0; 32], Vec::new(), noop_reader);
    secrets.refresh();
    let err = secrets.violation().expect("ENOTDIR must latch a refusal");
    assert!(matches!(err, StagedRefreshError::Unreadable { ref path, .. } if path == &bad_parent));
    assert!(err.to_string().contains(&bad_parent.display().to_string()));

    struct FailingReader;
    impl Read for FailingReader {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "boom"))
        }
    }
    let err = read_bounded(&mut FailingReader, &big, MAX_STAGED_REFRESH_BYTES).unwrap_err();
    assert_eq!(
        err,
        StagedRefreshError::Unreadable {
            path: big,
            kind: io::ErrorKind::BrokenPipe,
        }
    );
}

#[test]
fn bounded_refresh_read_requests_at_most_the_limit_plus_one() {
    struct CountedRepeat {
        reader: io::Repeat,
        count: usize,
    }

    impl Read for CountedRepeat {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            assert!(self.count + buf.len() <= MAX_STAGED_REFRESH_BYTES + 1);
            let read = self.reader.read(buf)?;
            self.count += read;
            Ok(read)
        }
    }

    let path = Path::new("auth.json");
    let mut reader = CountedRepeat {
        reader: io::repeat(b'x'),
        count: 0,
    };
    assert_eq!(
        read_bounded(&mut reader, path, MAX_STAGED_REFRESH_BYTES).unwrap_err(),
        StagedRefreshError::Oversize {
            path: path.to_path_buf(),
            limit: MAX_STAGED_REFRESH_BYTES,
        }
    );
    assert_eq!(reader.count, MAX_STAGED_REFRESH_BYTES + 1);
}

#[test]
fn final_refresh_refuses_invalid_content_while_live_refresh_tolerates_half_written_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    std::fs::write(&path, b"VALID:initial-valid:END").unwrap();

    let secrets = AttemptSecrets::new(Vec::new());
    secrets.watch_staged(
        path.clone(),
        sha256(b"VALID:initial-valid:END"),
        Vec::new(),
        parse_prefixed,
    );

    // Mid-turn live refresh tolerates a half-written file.
    std::fs::write(&path, b"PARTIAL_SECRET_BYTES").unwrap();
    secrets.refresh();
    assert_eq!(secrets.violation(), None);

    // Post-exit authoritative refresh refuses invalid content naming only the path.
    let err = secrets
        .verify_staged()
        .expect_err("post-exit invalid content must refuse");
    assert_eq!(
        err,
        StagedRefreshError::InvalidContent { path: path.clone() }
    );
    let text = err.to_string();
    assert!(text.contains(&path.display().to_string()), "{text}");
    assert!(!text.contains("PARTIAL_SECRET_BYTES"), "{text}");

    // verify_staged returns the latched error without clearing it.
    assert_eq!(
        secrets.verify_staged(),
        Err(StagedRefreshError::InvalidContent { path: path.clone() })
    );

    // When the file recovers to valid content before exit, verify_staged succeeds,
    // and bindings() borrows the verified set without refreshing again.
    let fresh = AttemptSecrets::new(Vec::new());
    std::fs::write(&path, b"VALID:initial-tok:END").unwrap();
    fresh.watch_staged(
        path.clone(),
        sha256(b"VALID:initial-tok:END"),
        vec![("TOKEN", b"initial-tok".to_vec())],
        parse_prefixed,
    );
    std::fs::write(&path, b"VALID:refres").unwrap();
    fresh.refresh();
    assert_eq!(fresh.violation(), None);
    std::fs::write(&path, b"VALID:refreshed-tok:END").unwrap();
    fresh.verify_staged().unwrap();
    std::fs::remove_file(&path).unwrap();
    let bindings = fresh.bindings();
    assert_eq!(
        crate::secret::mask_projected("refreshed-tok", &bindings),
        "[secret:TOKEN]"
    );
    drop(bindings);
    assert_eq!(fresh.violation(), None);

    // unwatch_staged stops watching before removal while keeping collected secrets.
    fresh.unwatch_staged();
    let after_unwatch = fresh.current();
    assert_eq!(
        crate::secret::mask_projected("refreshed-tok", &after_unwatch),
        "[secret:TOKEN]"
    );
    drop(after_unwatch);
    assert_eq!(fresh.violation(), None);
}

fn parse_prefixed(raw: &[u8]) -> StagedRead {
    if let Some(rest) = raw.strip_prefix(b"VALID:") {
        if let Some(secret) = rest.strip_suffix(b":END") {
            return StagedRead::Valid(vec![("TOKEN", secret.to_vec())]);
        }
    } else if let Some(rest) = raw.strip_prefix(b"INVALID:") {
        if let Some(secret) = rest.strip_suffix(b":END") {
            return StagedRead::Invalid {
                secrets: vec![("TOKEN", secret.to_vec())],
            };
        }
    }
    StagedRead::Unparseable
}

fn watch_prefixed(path: &Path, initial: &[u8]) -> AttemptSecrets {
    std::fs::write(path, initial).unwrap();
    let initial_entries = match parse_prefixed(initial) {
        StagedRead::Valid(entries) => entries,
        StagedRead::Invalid { secrets } => secrets,
        StagedRead::Unparseable => Vec::new(),
    };
    let secrets = AttemptSecrets::new(Vec::new());
    secrets.watch_staged(
        path.to_path_buf(),
        sha256(initial),
        initial_entries,
        parse_prefixed,
    );
    secrets
}

#[test]
fn live_mask_tracks_stale_recovery_and_hold_limit_violation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let secrets = watch_prefixed(&path, b"VALID:initial-tok:END");
    assert!(matches!(secrets.live_mask(), LiveMaskState::Ready(_)));

    // Changed digest with an unparseable prefix enters Stale without latching a violation.
    std::fs::write(&path, b"VALID:second").unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Stale));
    assert_eq!(secrets.violation(), None);

    // The completing valid version extends that prefix, clears Stale, learns the new secret,
    // and returns Ready.
    std::fs::write(&path, b"VALID:second-tok:END").unwrap();
    {
        let LiveMaskState::Ready(bindings) = secrets.live_mask() else {
            panic!("new valid version must end stale window");
        };
        assert_eq!(
            crate::secret::mask_projected("second-tok", &bindings),
            "[secret:TOKEN]"
        );
    }

    // Entering Stale again and latching a hold limit transitions to Violated.
    std::fs::write(&path, b"VALID:third").unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Stale));
    secrets.latch_hold_limit(64);
    assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
    let expected = StagedRefreshError::HoldLimitExceeded {
        path: path.clone(),
        limit: 64,
    };
    assert_eq!(secrets.verify_staged(), Err(expected.clone()));
    let text = expected.to_string();
    assert!(text.contains(&path.display().to_string()), "{text}");
    assert!(text.contains("64"), "{text}");
}

#[test]
fn live_mask_refuses_return_to_earlier_parsed_digest_after_stale_window() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let initial = b"VALID:initial-tok:END";
    let refreshed = b"VALID:refreshed-tok:END";
    let expected = StagedRefreshError::Reverted { path: path.clone() };

    // Returning to the staged original after truncation refuses with Reverted.
    let secrets = watch_prefixed(&path, initial);
    std::fs::write(&path, b"VALID:r").unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Stale));
    std::fs::write(&path, initial).unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
    assert_eq!(secrets.verify_staged(), Err(expected.clone()));
    let text = expected.to_string();
    assert!(text.contains(&path.display().to_string()), "{text}");
    assert!(!text.contains("initial-tok"), "{text}");

    // Returning to an earlier refreshed version after a second stale window also refuses.
    let secrets = watch_prefixed(&path, initial);
    std::fs::write(&path, refreshed).unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Ready(_)));
    std::fs::write(&path, b"VALID:r").unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Stale));
    std::fs::write(&path, refreshed).unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
    assert_eq!(secrets.verify_staged(), Err(expected));
}

#[test]
fn live_mask_refuses_return_to_middle_parsed_digest_after_newer_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let version_a = b"VALID:version-a-tok:END";
    let version_b = b"VALID:version-b-tok:END";
    let version_c = b"VALID:version-c-tok:END";
    let expected = StagedRefreshError::Reverted { path: path.clone() };

    // Parse A, B, C, enter a stale window, then restore middle version B: must refuse.
    let secrets = watch_prefixed(&path, version_a);
    std::fs::write(&path, version_b).unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Ready(_)));
    std::fs::write(&path, version_c).unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Ready(_)));
    std::fs::write(&path, b"VALID:r").unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Stale));
    std::fs::write(&path, version_b).unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
    assert_eq!(secrets.verify_staged(), Err(expected.clone()));

    // Parse A, B, C, then restore middle version B directly without truncation: must refuse.
    let direct = watch_prefixed(&path, version_a);
    std::fs::write(&path, version_b).unwrap();
    assert!(matches!(direct.live_mask(), LiveMaskState::Ready(_)));
    std::fs::write(&path, version_c).unwrap();
    assert!(matches!(direct.live_mask(), LiveMaskState::Ready(_)));
    std::fs::write(&path, version_b).unwrap();
    assert!(matches!(direct.live_mask(), LiveMaskState::Violated));
    assert_eq!(direct.verify_staged(), Err(expected));
}

#[test]
fn live_mask_learns_secrets_and_latches_invalid_content_on_invalid_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let secrets = watch_prefixed(&path, b"VALID:version-a-tok:END");
    let expected = StagedRefreshError::InvalidContent { path: path.clone() };

    // An invalid parseable version latches InvalidContent AND still teaches the mask its secret.
    std::fs::write(&path, b"INVALID:version-b-bad-tok:END").unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
    assert_eq!(secrets.violation(), Some(expected.clone()));
    assert_eq!(
        crate::secret::mask_projected("version-b-bad-tok", &secrets.current()),
        "[secret:TOKEN]"
    );

    // A later valid version also joins the mask, but never clears the latched violation.
    std::fs::write(&path, b"VALID:version-c-good-tok:END").unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
    assert_eq!(secrets.verify_staged(), Err(expected));
    assert_eq!(
        crate::secret::mask_projected("version-b-bad-tok version-c-good-tok", &secrets.current()),
        "[secret:TOKEN] [secret:TOKEN]"
    );
}

#[test]
fn live_mask_requires_stale_recovery_to_extend_every_unparseable_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let expected = StagedRefreshError::InvalidContent { path: path.clone() };

    // Prefix-compatible snapshots (a longer extension then a shorter prefix)
    // followed by the completing version recover cleanly and learn its secret.
    let secrets = watch_prefixed(&path, b"VALID:version-a-tok:END");
    for snapshot in [
        b"VALID:version-c".as_slice(),
        b"VALID:version-c-".as_slice(),
        b"VALID:ver".as_slice(),
    ] {
        std::fs::write(&path, snapshot).unwrap();
        assert!(matches!(secrets.live_mask(), LiveMaskState::Stale));
        assert_eq!(secrets.violation(), None);
    }
    std::fs::write(&path, b"VALID:version-c-tok:END").unwrap();
    let LiveMaskState::Ready(bindings) = secrets.live_mask() else {
        panic!("extending valid version must end stale window");
    };
    assert_eq!(
        crate::secret::mask_projected("version-c-tok", &bindings),
        "[secret:TOKEN]"
    );
    drop(bindings);
    secrets.verify_staged().unwrap();

    // An unrelated valid version refuses, still learns its secrets, and never ends the window.
    let secrets = watch_prefixed(&path, b"VALID:version-a-tok:END");
    std::fs::write(&path, b"TAMPERED-SECRET-TB").unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Stale));
    std::fs::write(&path, b"VALID:version-c-tok:END").unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
    assert_eq!(secrets.violation(), Some(expected.clone()));
    assert_eq!(
        crate::secret::mask_projected("version-c-tok", &secrets.bindings()),
        "[secret:TOKEN]"
    );
    assert_eq!(secrets.verify_staged(), Err(expected.clone()));
    let text = expected.to_string();
    assert!(text.contains(&path.display().to_string()), "{text}");
    assert!(!text.contains("TAMPERED-SECRET-TB"), "{text}");

    // Two unparseable snapshots that are not byte prefixes of one another can
    // never share a recovering version, so the second latches a refusal.
    let secrets = watch_prefixed(&path, b"VALID:version-a-tok:END");
    std::fs::write(&path, b"AAA-UNPARSEABLE").unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Stale));
    std::fs::write(&path, b"BBB-UNPARSEABLE").unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
    assert_eq!(secrets.violation(), Some(expected.clone()));
    std::fs::write(&path, b"VALID:version-c-tok:END").unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
    assert_eq!(secrets.verify_staged(), Err(expected));
}

const DB_GENERATION: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

pub(crate) fn sqlite_fixture(path: &Path, counter: u32, body: &str) {
    let mut bytes = vec![0_u8; 100];
    bytes[..16].copy_from_slice(b"SQLite format 3\0");
    bytes[24..28].copy_from_slice(&counter.to_be_bytes());
    bytes[60..64].copy_from_slice(&DB_GENERATION[..4]);
    bytes[68..72].copy_from_slice(&DB_GENERATION[4..]);
    bytes.extend_from_slice(body.as_bytes());
    std::fs::write(path, bytes).unwrap();
}

fn db_watch_reader(path: &Path) -> StagedRead {
    let Ok(bytes) = std::fs::read(path) else {
        return StagedRead::Unparseable;
    };
    let Some(body) = bytes.get(100..) else {
        return StagedRead::Unparseable;
    };
    let Ok(text) = std::str::from_utf8(body) else {
        return StagedRead::Unparseable;
    };
    if let Some(rest) = text.strip_prefix("VALID:") {
        let entries = rest
            .split(',')
            .map(|secret| ("DB", secret.as_bytes().to_vec()))
            .collect();
        StagedRead::Valid(entries)
    } else if let Some(secret) = text.strip_prefix("INVALID:") {
        StagedRead::Invalid {
            secrets: vec![("DB", secret.as_bytes().to_vec())],
        }
    } else {
        StagedRead::Unparseable
    }
}

fn watch_database(path: &Path) -> AttemptSecrets {
    sqlite_fixture(path, 1, "VALID:initial-db-token");
    let secrets = AttemptSecrets::new(Vec::new());
    secrets.watch_staged_database(
        path.to_path_buf(),
        vec![("DB", b"initial-db-token".to_vec())],
        db_watch_reader,
    );
    secrets
}

#[test]
fn database_watch_learns_live_secrets_and_latches_invalid_or_unparseable_reads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("seat.db");
    let secrets = watch_database(&path);
    assert!(matches!(secrets.live_mask(), LiveMaskState::Ready(_)));

    sqlite_fixture(&path, 2, "VALID:initial-db-token,refreshed-db-token");
    {
        let LiveMaskState::Ready(bindings) = secrets.live_mask() else {
            panic!("valid database read must be ready");
        };
        assert_eq!(
            crate::secret::mask_projected("initial-db-token", &bindings),
            "[secret:DB]"
        );
        assert_eq!(
            crate::secret::mask_projected("refreshed-db-token", &bindings),
            "[secret:DB]"
        );
    }

    sqlite_fixture(&path, 3, "INVALID:invalid-db-token");
    let expected = StagedRefreshError::InvalidContent { path: path.clone() };
    assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
    assert_eq!(secrets.violation(), Some(expected.clone()));
    assert_eq!(
        crate::secret::mask_projected("invalid-db-token", &secrets.current()),
        "[secret:DB]"
    );
    assert_eq!(secrets.verify_staged(), Err(expected.clone()));

    let fresh = AttemptSecrets::new(Vec::new());
    std::fs::write(&path, b"garbage").unwrap();
    fresh.watch_staged_database(path.clone(), Vec::new(), db_watch_reader);
    assert_eq!(fresh.violation(), Some(expected.clone()));
    assert!(matches!(fresh.live_mask(), LiveMaskState::Violated));
    assert_eq!(fresh.verify_staged(), Err(expected));
}

#[test]
fn database_watch_refuses_a_valid_replacement_that_drops_a_learned_secret() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("seat.db");
    let secrets = watch_database(&path);
    sqlite_fixture(&path, 2, "VALID:initial-db-token,refreshed-db-token");
    assert!(matches!(secrets.live_mask(), LiveMaskState::Ready(_)));
    sqlite_fixture(&path, 3, "VALID:replacement-db-token");
    assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
    assert_eq!(
        secrets.violation(),
        Some(StagedRefreshError::InvalidContent { path })
    );
}

#[test]
fn database_watch_requires_both_generation_words_before_completion() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("seat.db");
    for offset in [60, 68] {
        let watched = watch_database(&path);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[offset..offset + 4].fill(0);
        std::fs::write(&path, bytes).unwrap();
        let expected = StagedRefreshError::InvalidContent { path: path.clone() };
        assert_eq!(watched.verify_staged(), Err(expected.clone()));
        let initial = AttemptSecrets::new(Vec::new());
        initial.watch_staged_database(path.clone(), Vec::new(), db_watch_reader);
        assert_eq!(initial.violation(), Some(expected), "offset {offset}");
    }
}

#[test]
fn database_refresh_skips_completion_for_unsafe_sidecars() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sessions.db");
    sqlite_fixture(&path, 1, "VALID:token");
    for name in ["sessions.db-journal", "sessions.db-wal", "sessions.db-shm"] {
        let sidecar = dir.path().join(name);
        std::fs::write(&sidecar, []).unwrap();
        let secrets = AttemptSecrets::new(Vec::new());
        secrets.watch_staged_database(path.clone(), Vec::new(), |_| {
            panic!("complete called with an unsafe sidecar")
        });
        assert_eq!(secrets.violation(), None);
        std::fs::remove_file(&sidecar).unwrap();
        if name == "sessions.db-journal" {
            make_fifo(&sidecar);
        } else {
            symlink(&path, &sidecar).unwrap();
        }
        assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
        assert_eq!(
            secrets.verify_staged(),
            Err(StagedRefreshError::InvalidContent { path: path.clone() })
        );
        std::fs::remove_file(sidecar).unwrap();
    }
}

#[test]
fn database_refresh_skips_completion_for_symlinks_and_writerless_fifos() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("seat.db");
    let original = dir.path().join("original.db");
    sqlite_fixture(&original, 1, "VALID:token");
    for link in [true, false] {
        std::fs::hard_link(&original, &path).unwrap();
        let secrets = AttemptSecrets::new(Vec::new());
        secrets.watch_staged_database(path.clone(), Vec::new(), |_| {
            panic!("complete called after failed database identity check")
        });
        assert_eq!(secrets.violation(), None);
        std::fs::remove_file(&path).unwrap();
        if link {
            symlink(&original, &path).unwrap();
        } else {
            use std::io::Write;

            make_fifo(&path);
            // Even a FIFO supplying a valid header must fail the file-type
            // check. Drop both ends before exercising the writerless case.
            let _reader = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&path)
                .unwrap();
            let mut writer = OpenOptions::new().write(true).open(&path).unwrap();
            writer
                .write_all(&std::fs::read(&original).unwrap())
                .unwrap();
            assert!(matches!(read_database_identity(&path), Ok(None)));
        }
        let expected = StagedRefreshError::InvalidContent { path: path.clone() };
        assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
        assert_eq!(secrets.verify_staged(), Err(expected));
        std::fs::remove_file(&path).unwrap();
    }
}

#[test]
fn database_identity_fails_closed_on_unreadable_files_and_refuses_inode_replacement() {
    let dir = tempfile::tempdir().unwrap();
    for (name, contents) in [
        (
            "garbage.db",
            format!("VALID:{}", "x".repeat(128)).into_bytes(),
        ),
        ("short.db", b"short".to_vec()),
        ("wrong-header.db", vec![0_u8; 100]),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, contents).unwrap();
        let token = vec![b'x'; 128];
        let secrets = AttemptSecrets::new(Vec::new());
        secrets.watch_staged_database(path.clone(), vec![("DB", token)], db_watch_reader);
        let expected = StagedRefreshError::InvalidContent { path: path.clone() };
        assert_eq!(secrets.violation(), Some(expected.clone()), "{name}");
        assert!(
            matches!(secrets.live_mask(), LiveMaskState::Violated),
            "{name}"
        );
        assert_eq!(secrets.verify_staged(), Err(expected), "{name}");
    }
    let missing = dir.path().join("missing.db");
    let absent = AttemptSecrets::new(Vec::new());
    absent.watch_staged_database(missing.clone(), Vec::new(), db_watch_reader);
    assert_eq!(
        absent.violation(),
        Some(StagedRefreshError::InvalidContent {
            path: missing.clone()
        })
    );
    assert!(matches!(absent.live_mask(), LiveMaskState::Violated));

    // A byte-identical database at the same path with a different inode refuses.
    let db = dir.path().join("sessions.db");
    let watched = watch_database(&db);
    assert!(matches!(watched.live_mask(), LiveMaskState::Ready(_)));
    let replacement = dir.path().join("replacement.db");
    std::fs::write(&replacement, std::fs::read(&db).unwrap()).unwrap();
    std::fs::rename(&replacement, &db).unwrap();
    assert!(matches!(watched.live_mask(), LiveMaskState::Violated));
    assert_eq!(
        watched.violation(),
        Some(StagedRefreshError::InvalidContent { path: db })
    );
}

#[test]
fn add_staged_adds_fixed_credential_masks_and_ignores_empty_input() {
    let secrets = AttemptSecrets::new(Vec::new());
    secrets.add_staged(Vec::new());
    assert!(secrets.current().is_empty());
    secrets.add_staged(vec![
        ("QODER_AUTH_CREDENTIAL", b"staged-token-one".to_vec()),
        ("QODER_AUTH_CREDENTIAL", b"staged-token-one".to_vec()),
    ]);
    assert_eq!(
        crate::secret::mask_projected("seen staged-token-one", &secrets.current()),
        "seen [secret:QODER_AUTH_CREDENTIAL]"
    );
}
