//! Serialized compare-and-swap write-back for rotated Mistral Vibe OIDC tokens.
//!
//! Mistral Vibe 3.2.7 uses OAuth 2.1 refresh-token rotation: when a boxed seat
//! renews its short-lived ID token inside its ephemeral `VIBE_HOME`, Mistral's
//! OIDC server invalidates the previous `refresh_token`. Without writing the
//! validated rotated document back to the operator's `~/.vibe/oidc_tokens.json`,
//! the next seat (or the operator's own `vibe` CLI) replays the revoked token
//! and is logged out.
//!
//! Write-back runs only on the host side after `verify_staged()` has already
//! parsed and masked the refreshed file, acquires Vibe's own cross-process lock
//! (`.oidc_tokens.json.refresh.lock`), and replaces the operator's file via
//! atomic `0600` temp-file rename only when the operator's file still holds the
//! exact digest that was staged (so a concurrent `vibe --setup` is never
//! clobbered).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use crate::drivers::secret_mask::{sha256, StagedRead};

use super::stage::{read_bounded, read_oidc_secrets, OIDC_FILE};

const REFRESH_LOCK_FILE: &str = ".oidc_tokens.json.refresh.lock";

fn lock_refresh(source_dir: &Path) -> io::Result<File> {
    let lock_path = source_dir.join(REFRESH_LOCK_FILE);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(&lock_path)?;
    file.lock()?;
    Ok(file)
}

fn read_regular_oidc(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    read_bounded(path, OIDC_FILE).ok()
}

fn atomic_replace_private(source_dir: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp_name = format!(
        ".{OIDC_FILE}.brokkr-sync-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    );
    let tmp_path = source_dir.join(tmp_name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(&tmp_path)?;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp_path, source_dir.join(OIDC_FILE))
}

/// Write a validated, rotated `oidc_tokens.json` from `staged_home` back to
/// `source_dir` if and only if:
/// 1. The staged file exists, is a valid OIDC document, and differs from
///    `initial_digest`.
/// 2. Under `.oidc_tokens.json.refresh.lock`, the operator's `oidc_tokens.json`
///    is still a regular file whose digest equals `initial_digest`.
///
/// Returns `true` when the operator's file was updated.
pub(crate) fn sync_refreshed_oidc(
    source_dir: &Path,
    staged_home: &Path,
    initial_digest: [u8; 32],
) -> bool {
    let Some(staged) = read_regular_oidc(&staged_home.join(OIDC_FILE)) else {
        return false;
    };
    if sha256(&staged) == initial_digest {
        return false;
    }
    if !matches!(read_oidc_secrets(&staged), StagedRead::Valid(_)) {
        return false;
    }
    let Ok(_guard) = lock_refresh(source_dir) else {
        return false;
    };
    let Some(current) = read_regular_oidc(&source_dir.join(OIDC_FILE)) else {
        return false;
    };
    if sha256(&current) != initial_digest {
        return false;
    }
    atomic_replace_private(source_dir, &staged).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn oidc_doc(access: &str, refresh: &str) -> Vec<u8> {
        let inner = serde_json::json!({
            "access_token": access,
            "refresh_token": refresh,
        })
        .to_string();
        serde_json::json!({
            "version": 1,
            "entries": { "cli-oidc:v1:tokens": inner }
        })
        .to_string()
        .into_bytes()
    }

    fn test_dirs() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("operator");
        let staged = dir.path().join("staged");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&staged).unwrap();
        (dir, source, staged)
    }

    #[test]
    fn sync_writes_back_rotated_oidc_and_preserves_0600_mode() {
        let (_dir, source, staged) = test_dirs();
        let initial = oidc_doc("acc-1", "ref-1");
        let rotated = oidc_doc("acc-2", "ref-2");
        let initial_digest = sha256(&initial);

        fs::write(source.join(OIDC_FILE), &initial).unwrap();
        fs::write(staged.join(OIDC_FILE), &initial).unwrap();
        assert!(!sync_refreshed_oidc(&source, &staged, initial_digest));
        assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), initial);

        fs::write(staged.join(OIDC_FILE), &rotated).unwrap();
        assert!(sync_refreshed_oidc(&source, &staged, initial_digest));
        assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), rotated);
        let mode = fs::metadata(source.join(OIDC_FILE))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        assert!(source.join(REFRESH_LOCK_FILE).is_file());
    }

    #[test]
    fn sync_refuses_cas_mismatch_invalid_staged_missing_and_symlinks() {
        let (dir, source, staged) = test_dirs();
        let initial = oidc_doc("acc-1", "ref-1");
        let rotated = oidc_doc("acc-2", "ref-2");
        let relogin = oidc_doc("acc-3", "ref-3");
        let initial_digest = sha256(&initial);

        // Missing staged file.
        assert!(!sync_refreshed_oidc(&source, &staged, initial_digest));

        // Invalid staged OIDC document.
        fs::write(source.join(OIDC_FILE), &initial).unwrap();
        fs::write(staged.join(OIDC_FILE), b"{}").unwrap();
        assert!(!sync_refreshed_oidc(&source, &staged, initial_digest));
        assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), initial);

        // CAS mismatch: operator already re-logged in with a newer token.
        fs::write(source.join(OIDC_FILE), &relogin).unwrap();
        fs::write(staged.join(OIDC_FILE), &rotated).unwrap();
        assert!(!sync_refreshed_oidc(&source, &staged, initial_digest));
        assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), relogin);

        // Symlink target in operator dir is refused.
        let outside = dir.path().join("outside.json");
        fs::write(&outside, &initial).unwrap();
        fs::remove_file(source.join(OIDC_FILE)).unwrap();
        symlink(&outside, source.join(OIDC_FILE)).unwrap();
        assert!(!sync_refreshed_oidc(&source, &staged, initial_digest));
        assert_eq!(fs::read(&outside).unwrap(), initial);

        // Missing source directory fails closed on lock.
        let missing = dir.path().join("nonexistent");
        assert!(!sync_refreshed_oidc(&missing, &staged, initial_digest));
    }
}
