//! Drop-guarded scratch and temporary files for journal backup, verify, and restore.

use std::path::{Path, PathBuf};

use super::{parent_of, BackupError};

/// Temporary names one backup owns, all under one random prefix, so a
/// failed or interrupted attempt never leaves a file the next backup
/// could mistake for its own — and never leaves one of its own behind.
pub(super) struct Scratch {
    dir: PathBuf,
    prefix: String,
}

impl Scratch {
    pub(super) fn in_directory(dir: &Path) -> Scratch {
        Scratch {
            dir: dir.to_path_buf(),
            prefix: format!(".brokkr-backup-{}-", uuid::Uuid::new_v4()),
        }
    }

    pub(super) fn path(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{}{name}", self.prefix))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A directory that cannot be read holds nothing this can remove.
        for entry in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with(&self.prefix)
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// One restore's or verifier's temporary file, removed on drop unless it was
/// published: a refusal leaves neither the destination nor a temporary behind.
pub(super) struct Temp {
    path: PathBuf,
    live: bool,
}

impl Temp {
    pub(super) fn beside(to: &Path) -> Result<Temp, BackupError> {
        let parent = parent_of(to);
        std::fs::create_dir_all(parent)?;
        Ok(Self::in_dir(parent))
    }

    pub(super) fn in_dir(dir: &Path) -> Temp {
        Temp {
            path: dir.join(format!(".brokkr-restore-{}.tmp", uuid::Uuid::new_v4())),
            live: true,
        }
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn disarm(mut self) {
        self.live = false;
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        if self.live {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// A private owner-only (`0o700`) temporary directory holding a snapshot copy
/// during verification so no other local user can plant SQLite `-journal`,
/// `-wal`, or `-shm` sidecars beside the copy. Removed recursively on drop.
pub(super) struct PrivateVerifyDir {
    dir: PathBuf,
}

impl PrivateVerifyDir {
    pub(super) fn create() -> Result<Self, BackupError> {
        let dir = std::env::temp_dir().join(format!(".brokkr-verify-{}", uuid::Uuid::new_v4()));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir)?;
        Ok(Self { dir })
    }

    pub(super) fn snapshot_path(&self) -> PathBuf {
        self.dir.join(super::SNAPSHOT_FILE)
    }
}

impl Drop for PrivateVerifyDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
