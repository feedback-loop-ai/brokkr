/// Owner-only temporary directory on an ancestor chain that satisfies the agy
/// workspace-chain guard (#1217), even when `/tmp` is world-writable (`01777`).
pub(crate) fn agy_safe_tempdir() -> tempfile::TempDir {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::PathBuf;

    let exe = std::env::current_exe().unwrap();
    let uid = std::fs::metadata(&exe).unwrap().uid();
    let base = [
        std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
        exe.parent().map(std::path::Path::to_path_buf),
        Some(std::env::temp_dir()),
    ]
    .into_iter()
    .flatten()
    .filter_map(|p| std::fs::canonicalize(p).ok())
    .find(|root| {
        root.ancestors().all(|dir| {
            std::fs::symlink_metadata(dir).is_ok_and(|m| {
                m.file_type().is_dir()
                    && (m.uid() == uid || m.uid() == 0)
                    && (m.mode() & 0o022 == 0)
            }) && !dir.join(".agents").exists()
        })
    })
    .expect("no operator-protected ancestor chain for agy test tempdir");
    let td = tempfile::tempdir_in(base).unwrap();
    std::fs::set_permissions(td.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    td
}
