use super::*;
use crate::hands::git::corpus::{Layout, Ordinary};

#[test]
fn find_git_in_falls_back_when_absent() {
    assert_eq!(
        find_git_in(std::ffi::OsStr::new("")),
        PathBuf::from("/usr/bin/git")
    );
    let dir = tempfile::tempdir().unwrap();
    let fake = dir.path().join("git");
    fs::write(&fake, "#!/bin/sh\n").unwrap();
    assert_eq!(find_git_in(dir.path().as_os_str()), fake);
}

#[test]
fn launcher_decode_reports_missing_and_io_errors() {
    let mut fixture = Layout::Ordinary(Ordinary::Plain).build();
    let launcher = Launcher::install(&mut fixture);
    assert!(matches!(launcher.decode(), Err(LaunchLogError::Missing(_))));

    fs::create_dir(&launcher.log).unwrap();
    assert!(matches!(launcher.decode(), Err(LaunchLogError::Io { .. })));
}

#[test]
fn decode_bytes_rejects_truncated_malformed_and_bad_magic() {
    let path = Path::new("launches.log");
    let magic_field = format!("{}:{MAGIC}", MAGIC.len());

    // Truncated right after magic (hits *at >= bytes.len() in field).
    assert!(matches!(
        decode_bytes(path, magic_field.as_bytes()),
        Err(LaunchLogError::Truncated { .. })
    ));
    // Field with no colon.
    assert!(matches!(
        decode_bytes(path, b"nocolon"),
        Err(LaunchLogError::Malformed { .. })
    ));
    // Non-UTF8 field length.
    assert!(matches!(
        decode_bytes(path, b"\xff:abc"),
        Err(LaunchLogError::Malformed { .. })
    ));
    // Non-numeric field length.
    assert!(matches!(
        decode_bytes(path, b"abc:def"),
        Err(LaunchLogError::Malformed { .. })
    ));
    // Field length overflow.
    assert!(matches!(
        decode_bytes(path, format!("{}:x", usize::MAX).as_bytes()),
        Err(LaunchLogError::Malformed { .. })
    ));
    // Truncated payload (end > bytes.len()).
    assert!(matches!(
        decode_bytes(path, b"99:short"),
        Err(LaunchLogError::Truncated { .. })
    ));
    // Unknown magic.
    assert!(matches!(
        decode_bytes(path, b"3:bad"),
        Err(LaunchLogError::UnknownMagic { .. })
    ));
    // Invalid argument count.
    let bad_count = format!("{magic_field}1:/1:g3:NaN");
    assert!(matches!(
        decode_bytes(path, bad_count.as_bytes()),
        Err(LaunchLogError::Malformed { .. })
    ));
}
