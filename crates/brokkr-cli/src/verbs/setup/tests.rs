use std::path::{Path, PathBuf};

use brokkr_runtime::admission::HostError;

use super::seeded;

/// Ask E's seed never refuses `init`: a host file that cannot be placed,
/// or that its seed cannot write, is a note naming why (1193c's review,
/// finding 3).
#[test]
fn seeding_a_host_file_never_refuses_init() {
    let named = |file: &Path| Ok(vec![file.display().to_string()]);
    let placed = seeded(Ok(PathBuf::from("/h/host.json")), named);
    assert_eq!(placed, ["/h/host.json"]);
    let unplaced = seeded(Err(HostError::Unplaced), named);
    assert_eq!(unplaced.len(), 1, "{unplaced:?}");
    assert!(
        unplaced[0].starts_with("No host file was seeded: no host configuration can be found"),
        "{unplaced:?}"
    );
    let failed = seeded(Ok(PathBuf::from("/h/host.json")), |_| {
        Err(anyhow::anyhow!("denied"))
    });
    assert_eq!(
        failed,
        [
            "No host file was seeded: denied. The .brokkr folder is written; declare a host file \
          by hand (contracts/host.v5.schema.json)."
        ]
    );
}

/// #1461: `--host` conflicts with `--secrets-file` on every `system secrets` verb.
#[test]
fn secrets_host_conflicts_with_secrets_file_in_clap() {
    use clap::Parser;
    for argv in [
        &[
            "brokkr",
            "system",
            "secrets",
            "set",
            "NAME",
            "--host",
            "--secrets-file",
            "x.env",
        ][..],
        &[
            "brokkr",
            "system",
            "secrets",
            "list",
            "--host",
            "--secrets-file",
            "x.env",
        ][..],
        &[
            "brokkr",
            "system",
            "secrets",
            "remove",
            "NAME",
            "--host",
            "--secrets-file",
            "x.env",
        ][..],
    ] {
        let err = crate::Cli::try_parse_from(argv)
            .err()
            .expect("must conflict");
        assert_eq!(
            err.kind(),
            clap::error::ErrorKind::ArgumentConflict,
            "{argv:?}: {err}"
        );
        let msg = err.to_string();
        assert!(
            msg.contains("--host") && msg.contains("--secrets-file"),
            "{argv:?}: {msg}"
        );
    }
}

/// #1461 ruling A: `ensure_host_dir` creates missing directories with mode 0700
/// and never alters the mode of directories that already exist.
#[test]
fn ensure_host_dir_creates_missing_0700_and_keeps_existing_modes() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();

    // Pre-existing parent with mode 0755; missing child brokkr/.
    let config = dir.path().join("cfg");
    std::fs::create_dir(&config).unwrap();
    std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o755)).unwrap();
    let store = config.join("brokkr/secrets.env");
    super::ensure_host_dir(&store).unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&config), 0o755, "existing parent mode must not change");
    assert_eq!(
        mode(&config.join("brokkr")),
        0o700,
        "created dir must be 0700"
    );

    // Pre-existing brokkr/ with mode 0755 stays 0755.
    let existing = dir.path().join("existing/brokkr");
    std::fs::create_dir_all(&existing).unwrap();
    std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o755)).unwrap();
    super::ensure_host_dir(&existing.join("secrets.env")).unwrap();
    assert_eq!(
        mode(&existing),
        0o755,
        "existing brokkr/ mode must not change"
    );
}

/// #1461r4 C3: `ensure_host_dir` returns `Ok(())` without creating anything
/// when given a store path with an empty parent (a bare file name) or no
/// parent (`/` or empty path).
#[test]
fn ensure_host_dir_is_noop_when_store_has_no_or_empty_parent() {
    for store in [Path::new("secrets.env"), Path::new("/"), Path::new("")] {
        super::ensure_host_dir(store)
            .unwrap_or_else(|err| panic!("expected Ok(()) for {}: {err}", store.display()));
    }
}
