use super::*;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;

fn noop_reader(_: &[u8]) -> Option<Vec<(&'static str, Vec<u8>)>> {
    Some(Vec::new())
}

#[test]
fn refresh_refuses_fifo_symlink_oversize_and_unreadable_paths_promptly() {
    let dir = tempfile::tempdir().unwrap();

    let fifo = dir.path().join("auth.fifo");
    let c_fifo = CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: `c_fifo` is a valid NUL-terminated path for `mkfifo`.
    assert_eq!(unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) }, 0);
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
    let err = read_bounded(FailingReader, &big, MAX_STAGED_REFRESH_BYTES).unwrap_err();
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
