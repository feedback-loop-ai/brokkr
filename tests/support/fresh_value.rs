//! A fresh fake value for an absence check, and the proof that no path a
//! test made can hold it (#1461).
//!
//! A test that binds a fake value and asserts it absent from the whole of a
//! session's or a store's output must be sure the output cannot hold it for
//! any other reason: the output legitimately names the test's own temporary
//! paths. So the value is a readable fake marker plus a token drawn when the
//! test runs, the token is never written into a path, and
//! [`assert_no_path_holds`] says so before the absence check, in its own
//! words. The check that follows is then a plain "does not contain" over the
//! whole output, with nothing taken out of it first.
//!
//! Each test binary includes this file once through `#[path]`; it is test
//! code by its path, so it stays outside the coverage denominator.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::path::Path;

/// 128 bits drawn when the test runs, from the keys std seeds its hashing
/// with, which come from the operating system's entropy on Linux and macOS.
/// Two draws, each hashed with its own random keys, make the 32 hex digits.
fn token() -> String {
    let draw = || RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", draw(), draw())
}

/// `marker`, an obviously fake readable name for the value, and a fresh
/// token after it: `fake-marker-<32 hex digits>`.
pub(crate) fn fresh_value(marker: &str) -> String {
    format!("{marker}-{}", token())
}

/// Asserts that none of `paths`, nor the temporary root they sit in, holds
/// `value`, each as displayed and as resolved. A failure is the arrangement
/// of the test, a path named after the value, and never a leak of it.
pub(crate) fn assert_no_path_holds(value: &str, paths: &[&Path]) {
    let root = std::env::temp_dir();
    for path in paths.iter().copied().chain([root.as_path()]) {
        let resolved = path.canonicalize().ok();
        for spelled in [Some(path), resolved.as_deref()].into_iter().flatten() {
            let shown = spelled.display().to_string();
            assert!(
                !shown.contains(value),
                "the arrangement is wrong, not the output: the test's own path {shown} holds \
                 the fresh value {value}"
            );
        }
    }
}
