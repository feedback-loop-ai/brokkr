//! A seat's shell under dsh's credential scrub (#1109), shared by the suite
//! of every seat's git environment (`brokkr-protocol`'s `hands`) and the one
//! of the dsh harness's own child (`brokkr-drivers`' `adapters`).

use std::path::{Path, PathBuf};
use std::process::Command;

/// The words dsh 0.2.1's `SENSITIVE_ENV_PATTERN`
/// (`/KEY|PASSWORD|SECRET|TOKEN/i`, `@deepseek-ai/dsh-subprocess`) drops
/// an inherited name for.
const SCRUBBED: [&str; 4] = ["KEY", "PASSWORD", "SECRET", "TOKEN"];

/// Whether a credential scrub of that pattern drops `name`.
pub(crate) fn scrubbed(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    SCRUBBED.iter().any(|word| name.contains(word))
}

/// A seat's shell: drop every name the scrub matches, as dsh drops it
/// from each child, then ask git for the signing setting and the status.
pub(crate) const SCRUB_THEN_GIT: &str = "\
for name in $(env | sed -n 's/^\\([A-Za-z_][A-Za-z0-9_]*\\)=.*/\\1/p' \
| grep -iE 'KEY|PASSWORD|SECRET|TOKEN'); do unset \"$name\"; done
git config --get commit.gpgsign 2>&1; echo \"get=$?\"
git status --porcelain 2>&1; echo \"status=$?\"
";

/// What [`SCRUB_THEN_GIT`] prints in an empty repository whose
/// environment carries the seat's git setting whole.
pub(crate) const READS_UNSIGNED: &str = "false\nget=0\nstatus=0\n";

/// An empty repository under `dir`, made with no setting of the host's.
pub(crate) fn repository(dir: &Path) -> PathBuf {
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let out = Command::new("git")
        .args(["init", "-q", "-b", "main"])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    repo
}
