//! The adversary's poisoned `.git/commondir` fixture shared by the anchor,
//! keep-refs and ledger regression tests: a primary checkout whose seat-written
//! `.git/commondir` redirects Git to `evil/config` carrying
//! `[log] showSignature = true` and `[gpg] program = <marker script>`, with a
//! branch at a commit carrying a `gpgsig` header.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[path = "git_signed_fixture.rs"]
mod signed;

/// A poisoned checkout and the marker its redirected `gpg.program` writes.
pub(crate) struct CommondirGpgFixture {
    pub(crate) repo: PathBuf,
    pub(crate) marker: PathBuf,
    pub(crate) signed_commit: String,
}

/// Plant the adversarial layout under `root` and return its coordinates.
pub(crate) fn plant(root: &Path) -> CommondirGpgFixture {
    let repo = signed::base_repo(root);
    let signed_commit = signed::sign_branch(&repo);

    let dot_git = repo.join(".git");
    let evil = dot_git.join("evil");
    std::fs::create_dir(&evil).unwrap();
    std::os::unix::fs::symlink("../objects", evil.join("objects")).unwrap();
    std::os::unix::fs::symlink("../refs", evil.join("refs")).unwrap();
    let marker = root.join("gpg-marker");
    let script = root.join("pwn-gpg.sh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\ntouch '{}'\necho PWNED >&2\nexit 1\n",
            marker.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(
        evil.join("config"),
        format!(
            "[log]\n\tshowSignature = true\n[gpg]\n\tprogram = \"{}\"\n",
            script.display()
        ),
    )
    .unwrap();
    std::fs::write(dot_git.join("commondir"), "evil\n").unwrap();

    CommondirGpgFixture {
        repo,
        marker,
        signed_commit,
    }
}
