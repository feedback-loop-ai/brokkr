//! Decision 0129 ruling 7: the modules that become `brokkr-hands` import
//! nothing of the modules that become `brokkr-drivers`, so the crate
//! split of slices two and three has no cycle to cut. `hands` once reached
//! up into `native_controls` (for the MCP document builder) and `secret`
//! into `adapters` (for the escape stripper and the refusal-line sink); both
//! primitives now live below, and this test holds the edge shut.
//!
//! The scan is closed: a lower module is every `.rs` file under its path,
//! tests included, and an upward use is either a `use` statement whose
//! tree names an upper module as the first segment of any path it spells
//! (`use crate::adapters::x`, `use crate::native_controls as nc`,
//! `use crate::{adapters}`, `use crate::{secret, fake::run}`), or a path
//! naming an upper module on a line that is not a comment
//! (`crate::adapters::x()`).
//!
//! One edge is allowed, by name: the deprecated `hands::mcp_config`
//! forward, until the release that removes it ([`ALLOWED_EDGE`]).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The modules that become `brokkr-hands`, by their path under `src/`.
const LOWER: [&str; 7] = [
    "hands", "secret", "broker", "tree", "base64", "object", "bounded",
];

/// The modules that become `brokkr-drivers`.
const UPPER: [&str; 6] = [
    "adapters",
    "native_controls",
    "dsh_sandbox",
    "transcript",
    "fake",
    "oneshot",
];

/// The one upward edge allowed: the deprecated forward of `hands::mcp_config`
/// to the builder that moved above it, in this file and on this line alone,
/// removed with release 0.17.0, before the hands are a crate of their own.
const ALLOWED_EDGE: (&str, &str, &str) = (
    "hands/deprecated.rs",
    "native_controls",
    "crate::native_controls::mcp_config(brokkr, workdir, artifacts, sealed, spec)",
);

/// The upper module `name` is, where it is one.
fn upper(name: &str) -> Option<&'static str> {
    UPPER.into_iter().find(|module| *module == name)
}

/// The first named segment of every path a `use` tree spells, after its
/// `crate`, `super` and `self` prefixes: `crate::{adapters, secret::x}`
/// spells two, `adapters` and `secret`. An alias is no segment.
fn use_heads(tree: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    for next in tree.chars().chain(std::iter::once(' ')) {
        if ident(next) {
            word.push(next);
            continue;
        }
        if !word.is_empty() {
            tokens.push(std::mem::take(&mut word));
        }
        if matches!(next, '{' | '}' | ',' | ';') {
            tokens.push(next.to_string());
        }
    }
    let mut heads = Vec::new();
    walk_list(&tokens, &mut 0, false, &mut heads);
    heads
}

/// Paths separated by commas, up to the `}` or `;` that closes them;
/// `named` where a head was already named before the list opened.
fn walk_list(tokens: &[String], at: &mut usize, named: bool, heads: &mut Vec<String>) {
    loop {
        walk_path(tokens, at, named, heads);
        if tokens.get(*at).is_some_and(|token| token == ",") {
            *at += 1;
        } else {
            return;
        }
    }
}

/// One path, up to the `,`, `}` or `;` that ends it, its head recorded.
fn walk_path(tokens: &[String], at: &mut usize, mut named: bool, heads: &mut Vec<String>) {
    while let Some(token) = tokens.get(*at) {
        match token.as_str() {
            "," | "}" | ";" => return,
            "{" => {
                *at += 1;
                walk_list(tokens, at, named, heads);
                *at += usize::from(tokens.get(*at).is_some_and(|token| token == "}"));
            }
            "crate" | "super" | "self" if !named => *at += 1,
            head => {
                if !named {
                    heads.push(head.to_string());
                    named = true;
                }
                *at += 1;
            }
        }
    }
}

/// What follows `use ` on a line that opens a `use` statement, whatever
/// its visibility.
fn use_body(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let rest = match line.strip_prefix("pub") {
        Some(rest) => match rest.trim_start().strip_prefix('(') {
            Some(scoped) => scoped.split_once(')').map_or(rest, |(_, after)| after),
            None => rest,
        },
        None => line,
    };
    rest.trim_start().strip_prefix("use ")
}

/// Whether `line` names an upper module as a path segment, `<module>::`,
/// with no identifier character before it.
fn names_path(line: &str, module: &str) -> bool {
    let path = format!("{module}::");
    line.match_indices(&path)
        .any(|(at, _)| !line[..at].chars().next_back().is_some_and(ident))
}

/// Whether `c` can be part of an identifier.
fn ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `text` with every comment taken out and the strings and characters kept
/// as they are: a `// ...` runs to the end of its line, a `/* ... */` may
/// span lines and nest, and the newlines inside one stay, so a line keeps its
/// number. A comment in a `use` statement is no path word, and a `;` or a
/// module name in one ends or names nothing.
fn strip_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    while at < chars.len() {
        if let Some(close) = raw_close(&chars, at) {
            at = copy_until(&chars, (at, close.len() + 1), (&close, false), &mut out);
            continue;
        }
        at = match (chars[at], chars.get(at + 1)) {
            ('/', Some('/')) => chars[at..]
                .iter()
                .position(|c| *c == '\n')
                .map_or(chars.len(), |end| at + end),
            ('/', Some('*')) => block_comment(&chars, at, &mut out),
            ('"', _) => copy_until(&chars, (at, 1), (&['"'], true), &mut out),
            ('\'', Some('\\')) => copy_until(&chars, (at, 3), (&['\''], false), &mut out),
            ('\'', _) if chars.get(at + 2) == Some(&'\'') => {
                out.extend(&chars[at..at + 3]);
                at + 3
            }
            (c, _) => {
                out.push(c);
                at + 1
            }
        };
    }
    out
}

/// The text that closes a raw string whose `r` is at `at` (`r#"` closes with
/// `"#`, and so does a `br#"` or `cr#"` one), or none where `at` does not
/// open one.
fn raw_close(chars: &[char], at: usize) -> Option<Vec<char>> {
    let prefixed = at > 0 && matches!(chars[at - 1], 'b' | 'c');
    let start = at - usize::from(prefixed);
    if chars[at] != 'r' || (start > 0 && ident(chars[start - 1])) {
        return None;
    }
    let hashes = chars[at + 1..].iter().take_while(|c| **c == '#').count();
    (chars.get(at + 1 + hashes) == Some(&'"'))
        .then(|| std::iter::once('"').chain(vec!['#'; hashes]).collect())
}

/// A block comment from `at`, closed with its own `*/` however many it
/// nests; its newlines are kept and the rest is one space. Returns the
/// index after it.
fn block_comment(chars: &[char], at: usize, out: &mut String) -> usize {
    let (mut depth, mut i) = (0, at);
    while i < chars.len() {
        match (chars[i], chars.get(i + 1)) {
            ('/', Some('*')) => (depth, i) = (depth + 1, i + 2),
            ('*', Some('/')) => {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    break;
                }
            }
            (c, _) => {
                if c == '\n' {
                    out.push(c);
                }
                i += 1;
            }
        }
    }
    out.push(' ');
    i
}

/// Copy a literal that opens at `open.0` with `open.1` characters, up to and
/// past the first `end.0`, taking the character after a `\` with it where
/// `end.1`; returns the index after it.
fn copy_until(
    chars: &[char],
    open: (usize, usize),
    end: (&[char], bool),
    out: &mut String,
) -> usize {
    let (close, escapes) = end;
    let mut i = (open.0 + open.1).min(chars.len());
    out.extend(&chars[open.0..i]);
    while i < chars.len() {
        if chars[i..].starts_with(close) {
            out.extend(close);
            return i + close.len();
        }
        let width = if escapes && chars[i] == '\\' { 2 } else { 1 };
        out.extend(&chars[i..(i + width).min(chars.len())]);
        i += width;
    }
    i
}

/// Every upper module `text` names on a non-comment line, as `(line
/// number, module)`: a `use` statement by its first line, every other line
/// by the path it spells.
fn upward_uses(text: &str) -> Vec<(usize, &'static str)> {
    let text = strip_comments(text);
    let mut found = BTreeSet::new();
    let mut statement: Option<(usize, String)> = None;
    for (index, line) in text.lines().enumerate() {
        if statement.is_none() {
            if let Some(body) = use_body(line) {
                statement = Some((index + 1, body.to_string()));
            } else {
                found.extend(
                    UPPER
                        .into_iter()
                        .filter(|m| names_path(line, m))
                        .map(|m| (index + 1, m)),
                );
                continue;
            }
        } else if let Some((_, body)) = statement.as_mut() {
            body.push(' ');
            body.push_str(line);
        }
        if line.contains(';') {
            let (first, body) = statement.take().unwrap_or_default();
            let heads = use_heads(&body);
            found.extend(
                heads
                    .iter()
                    .filter_map(|head| upper(head))
                    .map(|m| (first, m)),
            );
        }
    }
    found.into_iter().collect()
}

/// Every `.rs` file of the module at `path` under `src/`: its file and its
/// directory, recursively.
fn sources(src: &Path, module: &str) -> Vec<PathBuf> {
    let mut files = vec![src.join(format!("{module}.rs"))];
    let mut pending = vec![src.join(module)];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                files.push(path);
            }
        }
    }
    files.retain(|file| file.exists());
    files.sort();
    files
}

/// Whether the upward use at `line` of `text` in `file` is the one edge
/// allowed.
fn allowed(file: &Path, text: &str, line: usize, module: &str) -> bool {
    let (path, allowed, spelled) = ALLOWED_EDGE;
    let spelled_here = text.lines().nth(line - 1).map(str::trim);
    file.ends_with(path) && module == allowed && spelled_here.is_some_and(|l| l.contains(spelled))
}

#[test]
fn the_hands_side_modules_import_nothing_of_the_driver_side() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut read = 0;
    let mut upward = Vec::new();
    let mut edge = 0;
    for module in LOWER {
        for file in sources(&src, module) {
            read += 1;
            let text = std::fs::read_to_string(&file).unwrap();
            for (line, upper) in upward_uses(&text) {
                if allowed(&file, &text, line, upper) {
                    edge += 1;
                } else {
                    upward.push(format!("{}:{line} names `{upper}`", file.display()));
                }
            }
        }
    }
    // A scan that read next to nothing proves nothing: `hands` and
    // `secret` alone are dozens of files.
    assert!(read > 50, "the scan read only {read} files");
    assert_eq!(upward, Vec::<String>::new());
    // The allowed edge is held, not forgotten: it is there until removed.
    assert_eq!(edge, 1, "the allowed edge is spelled once, where it is");
}

#[test]
fn a_path_segment_is_found_and_a_comment_or_a_longer_name_is_not() {
    let text = "use crate::adapters::escapes::without_ansi;\n\
                // crate::native_controls::bounded_line is a comment\n\
                let transport = crate::native_controls::Transport {};\n\
                let unrelated = my_adapters::thing();\n\
                use super::super::fake::run;\n\
                let ok = crate::bounded::bounded_line;\n";
    assert_eq!(
        upward_uses(text),
        [(1, "adapters"), (3, "native_controls"), (5, "fake")]
    );
}

#[test]
fn aliased_grouped_and_wrapped_imports_of_an_upper_module_are_found() {
    let text = "use crate::native_controls as nc;\n\
                use crate::{adapters};\n\
                pub(crate) use crate::{secret::ansi, dsh_sandbox as sandbox};\n\
                pub use super::{broker::Refusal, oneshot::{self, Thing}};\n\
                use crate::{\n\
                    broker::Refusal,\n\
                    // fake::x is a comment\n\
                    transcript::{kind, other as renamed},\n\
                };\n\
                use super::*;\n\
                use crate::hands::{fake, transcript as t};\n\
                use crate::secret::oneshot_like;\n\
                use std::fake as not_a_module;\n\
                use crate::bounded::{self as b, fake_line};\n\
                #[cfg(test)]\n\
                use crate::{tree::Tree, adapters::escapes::{a, b}};\n";
    let modules = |line: usize| -> Vec<&str> {
        let found = upward_uses(text);
        found
            .iter()
            .filter(|(at, _)| *at == line)
            .map(|(_, m)| *m)
            .collect()
    };
    assert_eq!(modules(1), ["native_controls"]);
    assert_eq!(modules(2), ["adapters"]);
    assert_eq!(modules(3), ["dsh_sandbox"]);
    assert_eq!(modules(4), ["oneshot"]);
    assert_eq!(modules(5), ["transcript"]);
    // A leaf that is named like an upper module, an alias, a lookalike
    // and a glob are not a first segment.
    for line in [6, 7, 8, 9, 10, 11, 12, 13, 14] {
        assert_eq!(modules(line), Vec::<&str>::new(), "line {line}");
    }
    assert_eq!(modules(16), ["adapters"]);
}

#[test]
fn a_comment_inside_a_grouped_use_is_no_path_word_and_hides_no_path() {
    let text = "use crate::{secret, // trailing; adapters is here\n\
                    adapters as a};\n\
                use crate::{secret, /* inline */ fake::run};\n\
                use crate::{\n\
                    secret, /* block\n\
                    over /* nested */ lines; */ oneshot,\n\
                };\n\
                use crate::{secret, // adapters::x;\n\
                    tree};\n\
                /* crate::transcript::x */ let n = 1;\n\
                let s = \"// not a comment\"; crate::dsh_sandbox::run();\n\
                let q = \"\\\" // still a string\"; crate::fake::run();\n\
                let r = r#\"a \"/*\" b\"#; crate::oneshot::run();\n\
                let c = ['/', '\\'', '\"', '\\n']; crate::transcript::run();\n\
                let l: &'static str = \"\"; crate::native_controls::run();\n";
    assert_eq!(
        upward_uses(text),
        [
            (1, "adapters"),
            (3, "fake"),
            (4, "oneshot"),
            (11, "dsh_sandbox"),
            (12, "fake"),
            (13, "oneshot"),
            (14, "transcript"),
            (15, "native_controls"),
        ]
    );
}

#[test]
fn comments_are_taken_out_and_strings_and_lines_are_kept() {
    assert_eq!(strip_comments("a // b\nc"), "a \nc");
    assert_eq!(strip_comments("a /* b\n c */ d"), "a \n  d");
    assert_eq!(strip_comments("/* a /* b */ c */x"), " x");
    assert_eq!(strip_comments("/* open"), " ");
    assert_eq!(strip_comments("\"a // b\" // c"), "\"a // b\" ");
    assert_eq!(
        strip_comments("\"a \\\" /* b\" /* c */"),
        "\"a \\\" /* b\"  "
    );
    assert_eq!(
        strip_comments("r##\"a \"# /* b\"## /* c */"),
        "r##\"a \"# /* b\"##  "
    );
    assert_eq!(strip_comments("br\"a\" // b"), "br\"a\" ");
    assert_eq!(strip_comments("'/' /* c */ '\\'' x"), "'/'   '\\'' x");
    assert_eq!(strip_comments("'a // b"), "'a ");
    assert_eq!(strip_comments("\"open // b"), "\"open // b");
    assert_eq!(strip_comments("r\"open // b"), "r\"open // b");
    assert_eq!(strip_comments("'\\"), "'\\");
    assert_eq!(strip_comments("var \"x\""), "var \"x\"");
    // A name that only ends in `br` opens no raw string.
    assert_eq!(strip_comments("abr\"\\\" // x\" // c"), "abr\"\\\" // x\" ");
}

/// A `\` in a raw string escapes nothing, whatever its prefix, so the string
/// closes at its quote and a `//` in the next one hides no path.
#[test]
fn a_backslash_ending_a_raw_string_of_any_prefix_hides_no_path() {
    let written = r#"let a = br"\"; let b = "x // "; crate::adapters::x();"#;
    assert_eq!(upward_uses(written), [(1, "adapters")]);
    for prefix in ["r", "br", "cr"] {
        for hashes in ["", "#", "##"] {
            let raw = format!("{prefix}{hashes}\"\\\"{hashes}");
            let text = format!("let a = {raw}; let b = \"x // \"; crate::adapters::x();");
            assert_eq!(upward_uses(&text), [(1, "adapters")], "{text}");
        }
    }
}

#[test]
fn use_trees_name_the_first_segment_of_every_path_they_spell() {
    let heads = |tree: &str| use_heads(tree);
    assert_eq!(
        heads("crate::{a, b::c, d as e, f::{g, h}};"),
        ["a", "b", "d", "f"]
    );
    assert_eq!(heads("super::super::x::{y, z};"), ["x"]);
    assert_eq!(heads("a::b as c;"), ["a"]);
    assert_eq!(heads("crate::{a, b,};"), ["a", "b"]);
    assert_eq!(heads("self::*;"), Vec::<String>::new());
}

#[test]
fn only_the_one_named_edge_is_allowed() {
    let (path, module, spelled) = ALLOWED_EDGE;
    let text = format!("    {spelled}\n");
    let file = Path::new("/src/hands").join(Path::new(path).file_name().unwrap());
    assert!(allowed(&file, &text, 1, module));
    assert!(!allowed(&file, &text, 1, "adapters"));
    assert!(!allowed(
        &file,
        "    crate::native_controls::other()\n",
        1,
        module
    ));
    assert!(!allowed(
        Path::new("/src/hands/sealed.rs"),
        &text,
        1,
        module
    ));
}
