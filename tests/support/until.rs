//! The driver reaper suites' bounded wait (#1133), shared by the process
//! layer's (`brokkr-protocol`) and the drivers' (`brokkr-drivers`).

use std::time::{Duration, Instant};

/// How long any wait here may take before the test fails.
pub(crate) const PATIENCE: Duration = Duration::from_secs(30);

/// `probe`'s first answer within [`PATIENCE`].
pub(crate) fn until<T>(mut probe: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        if let Some(found) = probe() {
            return Some(found);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}
