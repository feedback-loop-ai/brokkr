//! Fixtures the drivers' suites read, shared with the protocol's suites
//! through `tests/support/` so each has one home (decision 0132 slice 2B).

use std::path::PathBuf;

use crate::adapters::tests::dsh_version_shim;
use crate::env_guard::EnvGuard;

/// The DSH capability plan.
#[path = "../../../tests/support/dsh_plan.rs"]
pub(crate) mod dsh_plan;

/// The capability-grammar fixtures the final check's suite shares.
#[path = "../../../tests/support/native_fixtures.rs"]
pub(crate) mod native;

/// A seat's shell under dsh's credential scrub.
#[path = "../../../tests/support/seat_git_shell.rs"]
pub(crate) mod seat_git_shell;

/// The web row a DSH launch writes with both tools off.
pub(crate) const OFF_ROW: &str = "- id: tool-web\n  config:\n    fetch: false\n    search: false\n";

/// A temporary DSH home and version shim that hold the environment lock
/// until the fixture drops at the end of the test.
#[cfg(unix)]
pub(crate) struct DshLaunchFixture {
    pub(crate) dir: tempfile::TempDir,
    pub(crate) shim: PathBuf,
    _env: EnvGuard,
}

#[cfg(unix)]
impl DshLaunchFixture {
    pub(crate) fn new(name: &str, version: &str) -> Self {
        let mut env = EnvGuard::lock();
        let dir = tempfile::tempdir().unwrap();
        env.set("DSH_HOME", dir.path());
        Self {
            shim: dsh_version_shim(dir.path(), name, version),
            dir,
            _env: env,
        }
    }

    pub(crate) fn workdir(&self) -> &str {
        self.dir.path().to_str().unwrap()
    }
}
