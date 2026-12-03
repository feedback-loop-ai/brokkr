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

/// Whether a path that ends where `rest` begins ends at a boundary: at the
/// end of the text, at a path separator (the path's children follow), or at
/// a character no path name in the output continues with, a quote,
/// whitespace, `:` or `)`. A longer name, a sibling sharing the prefix, does
/// not.
fn ends_a_path(rest: &str) -> bool {
    rest.chars().next().is_none_or(|next| {
        next == '/' || next.is_whitespace() || matches!(next, '"' | '\'' | ':' | ')')
    })
}

/// `text` with `spelling` taken out wherever it ends at a boundary
/// ([`ends_a_path`]), and left where a longer name continues it.
fn take_out(text: &str, spelling: &str) -> String {
    let (mut taken, mut from) = (String::with_capacity(text.len()), 0);
    for (at, found) in text.match_indices(spelling) {
        let end = at + found.len();
        if ends_a_path(&text[end..]) {
            taken.push_str(&text[from..at]);
            taken.push_str("<own path>");
            from = end;
        }
    }
    taken.push_str(&text[from..]);
    taken
}

/// `shown` with every spelling of each of `paths` taken out where it ends at
/// a path boundary, the longest first, so the paths a test made under one
/// another leave nothing behind and a sibling named longer than one of them
/// keeps its text.
pub(crate) fn without_own_paths(shown: &str, paths: &[&Path]) -> String {
    let mut spelled: Vec<String> = paths.iter().flat_map(|path| spellings(path)).collect();
    spelled.sort_by_key(|spelling| std::cmp::Reverse(spelling.len()));
    spelled.iter().fold(shown.to_string(), |text, spelling| {
        take_out(&text, spelling)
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

    /// An owned path is taken out where it ends at a boundary: with its
    /// children, at the end of the text and before a quote, whitespace, `:`
    /// or `)`. A sibling named longer keeps its text, at each such place.
    #[test]
    fn a_path_is_taken_out_only_where_it_ends_at_a_boundary() {
        let owned = Path::new("/tmp/own dir");
        let kept = "/tmp/own dir-different/secrets.env";
        for after in ["", "/secrets.env", "\"", " x", ":1", ")", "'"] {
            let shown = format!("see {}{after}", owned.display());
            assert_eq!(
                without_own_paths(&shown, &[owned]),
                format!("see <own path>{after}")
            );
        }
        for sibling in [kept, "/tmp/own dir.bak", "/tmp/own dirs/x", "/tmp/own dir_"] {
            let shown = format!("see {sibling} and {sibling:?} at {sibling}");
            assert_eq!(without_own_paths(&shown, &[owned]), shown);
        }
        let mixed = format!(
            "{kept} then {}/a and ({})",
            owned.display(),
            owned.display()
        );
        assert_eq!(
            without_own_paths(&mixed, &[owned]),
            format!("{kept} then <own path>/a and (<own path>)")
        );
    }
}
