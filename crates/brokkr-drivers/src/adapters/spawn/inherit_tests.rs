use super::*;
use rustix::io::{fcntl_getfd, fcntl_setfd, FdFlags};

#[test]
fn inherit_fd_clears_cloexec_and_reports_invalid_descriptors() {
    let file = tempfile::tempfile().unwrap();
    fcntl_setfd(&file, FdFlags::CLOEXEC).unwrap();
    assert_eq!(fcntl_getfd(&file).unwrap(), FdFlags::CLOEXEC);
    let mut hook = inherit_fd(file.as_raw_fd());
    hook().unwrap();
    assert_eq!(fcntl_getfd(&file).unwrap(), FdFlags::empty());

    let invalid = rustix::process::getrlimit(rustix::process::Resource::Nofile)
        .current
        .and_then(|value| i32::try_from(value).ok())
        .map_or(i32::MAX, |limit| limit.saturating_add(1));
    let mut bad = inherit_fd(invalid);
    assert_eq!(bad().unwrap_err().raw_os_error(), Some(libc::EBADF));
}

#[test]
fn spawn_null_clean_reports_spawn_error_for_missing_binary() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("no-such-brokkr-harness-bin");
    let command = vec![missing.to_string_lossy().into_owned()];
    let env = std::collections::BTreeMap::new();
    let err = spawn_null_clean(CleanCommand {
        command: &command,
        workdir: dir.path(),
        env: &env,
        bindings: &[],
    })
    .err()
    .unwrap();
    assert!(matches!(err, Unstarted::Spawn(_)), "{err:?}");
}

#[test]
fn spawn_null_clean_refuses_empty_command_before_spawning() {
    let dir = tempfile::tempdir().unwrap();
    let env = std::collections::BTreeMap::new();
    let err = spawn_null_clean(CleanCommand {
        command: &[],
        workdir: dir.path(),
        env: &env,
        bindings: &[],
    })
    .err()
    .unwrap();
    assert!(
        matches!(err, Unstarted::Command(HarnessCommandRefusal::Empty)),
        "{err:?}"
    );
}
