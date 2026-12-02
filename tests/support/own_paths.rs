//! The absence check for a bound value in output that names the paths a test
//! made (#1461).
//!
//! A test that binds a fake value and asserts it absent from a session's or a
//! store's output must let that output name the session and store paths
//! legitimately, and a temporary directory named like the value would then
//! fail it for the path alone. [`without_own_paths`] takes those paths out
//! first, so the assertion that follows fails only for the value anywhere
//! else.
//!
//! Each binary includes this file once through `#[path]`; it is test code by
//! its path, so it stays outside the coverage denominator.

use std::path::Path;

/// A temporary directory named like `value`, the arrangement that proves a
/// check passes where a path carries the value.
pub(crate) fn tempdir_named(value: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(value).tempdir().unwrap()
}

/// How `path` can read in output: as displayed, as resolved where that
/// differs, and each as a `Debug` string spells it.
fn spellings(path: &Path) -> Vec<String> {
    let resolved = path.canonicalize().ok();
    let plain = [Some(path), resolved.as_deref()].into_iter().flatten();
    plain
        .flat_map(|path| {
            let shown = path.display().to_string();
            let debugged = format!("{shown:?}");
            let escaped = debugged[1..debugged.len() - 1].to_string();
            [shown, escaped]
        })
        .collect()
}

/// `shown` with every spelling of each of `paths` taken out, the longest
/// first, so the paths a test made under one another leave nothing behind.
pub(crate) fn without_own_paths(shown: &str, paths: &[&Path]) -> String {
    let mut spelled: Vec<String> = paths.iter().flat_map(|path| spellings(path)).collect();
    spelled.sort_by_key(|spelling| std::cmp::Reverse(spelling.len()));
    spelled.iter().fold(shown.to_string(), |text, spelling| {
        text.replace(spelling.as_str(), "<own path>")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path named like the value is taken out whole, however it is
    /// spelled, and the value anywhere else is left to fail the check.
    #[test]
    fn a_path_named_like_the_value_is_taken_out_and_the_value_elsewhere_is_not() {
        let value = "fake?own*path value";
        let dir = tempdir_named(value);
        let store = dir.path().join("secrets.env");
        let shown = format!("refusing {} and {:?}", store.display(), dir.path());
        let stripped = without_own_paths(&shown, &[dir.path(), &store]);
        assert_eq!(stripped, "refusing <own path> and \"<own path>\"");
        let leaked = format!("{shown} says {value}");
        assert_eq!(
            without_own_paths(&leaked, &[dir.path(), &store]),
            format!("{stripped} says {value}")
        );
    }
}
