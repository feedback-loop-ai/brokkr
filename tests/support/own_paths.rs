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

/// Whether `c` can continue a path name: a letter, a digit or one of the
/// marks file names carry.
fn in_a_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '~' | '+' | '@' | '%')
}

/// The quote a path sits inside, when it begins right after one.
fn quote_before(before: Option<char>) -> Option<char> {
    before.filter(|c| matches!(c, '"' | '\''))
}

/// Whether a path begins where `before` is the character ahead of it: at the
/// start of the text, after whitespace, a quote, or a mark that opens or
/// separates a value in output. A longer path that ends in the owned
/// spelling, with a name character ahead of it, does not.
fn starts_a_path(before: Option<char>) -> bool {
    before.is_none_or(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '\'' | '(' | '=' | ':' | ',' | '[' | '{' | '<' | '`'
            )
    })
}

/// Whether a path that ends where `rest` begins ends at a boundary: at the
/// end of the text or at a path separator (the path's children follow).
/// Inside a quoted name only the closing quote also ends it, so a longer
/// name carrying `:` or `)` keeps its text. Outside quotes it ends before
/// whitespace, and before a quote, `:` or `)` that no name character follows
/// (`:` also before the digits of a line number). A longer name, a sibling
/// sharing the prefix, does not.
fn ends_a_path(rest: &str, quote: Option<char>) -> bool {
    let mut chars = rest.chars();
    let Some(next) = chars.next() else {
        return true;
    };
    if next == '/' || Some(next) == quote {
        return true;
    }
    if quote.is_some() {
        return false;
    }
    let after = chars.next();
    match next {
        ':' => after.is_none_or(|c| c.is_ascii_digit() || !in_a_name(c)),
        '"' | '\'' | ')' => after.is_none_or(|c| !in_a_name(c)),
        _ => next.is_whitespace(),
    }
}

/// `text` with `spelling` taken out wherever it begins and ends at a path
/// boundary ([`starts_a_path`], [`ends_a_path`]), and left where a longer
/// name continues it on either side.
fn take_out(text: &str, spelling: &str) -> String {
    let (mut taken, mut from) = (String::with_capacity(text.len()), 0);
    for (at, found) in text.match_indices(spelling) {
        let end = at + found.len();
        let before = text[..at].chars().next_back();
        if starts_a_path(before) && ends_a_path(&text[end..], quote_before(before)) {
            taken.push_str(&text[from..at]);
            taken.push_str("<own path>");
            from = end;
        }
    }
    taken.push_str(&text[from..]);
    taken
}

/// `shown` with every spelling of each of `paths` taken out where it begins
/// and ends at a path boundary, the longest first, so the paths a test made
/// under one another leave nothing behind and a longer name that holds one of
/// them keeps its text.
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
        let own = owned.display();
        for sibling in [
            format!("{own}:different"),
            format!("{own})different"),
            format!("/x{own}"),
            format!("/x/{own}/y"),
            format!("a{own}"),
        ] {
            let shown = format!("see {sibling} and \"{sibling}\" and '{sibling}'");
            assert_eq!(without_own_paths(&shown, &[owned]), shown);
        }
        let quoted = format!("\"{own}:x\" '{own} y' \"{own}\" and ({own}) at {own}:7");
        assert_eq!(
            without_own_paths(&quoted, &[owned]),
            format!("\"{own}:x\" '{own} y' \"<own path>\" and (<own path>) at <own path>:7")
        );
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
