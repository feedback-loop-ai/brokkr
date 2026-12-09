//! Decision 0132 ruling 7: no module of `brokkr-protocol` or of
//! `brokkr-hands` imports a driver. `hands` once reached up for the MCP
//! document builder and `secret` for the escape stripper and the
//! refusal-line sink; the crate root once reached up for the route form and
//! the served-home names, the process layer's reaper suite for the exec
//! driver, and `native_controls` for the final check's serving builder and
//! the adapter data (ruling 8). Each primitive now lives below its readers,
//! and the drivers and the hands are crates of their own, `brokkr-drivers`
//! and `brokkr-hands`, which the crate graph holds (`brokkr-cli`'s layering
//! test): this crate depends on neither. This test keeps a driver or a hands
//! module from being written back here, and holds the one edge the crate
//! graph cannot (ruling 9): `brokkr-hands` depends on this crate but reads
//! no `native_controls`, nor does a primitive below it here.
//!
//! The scan is closed: every top-level module of the two crates is listed in
//! exactly one of the two sets, this crate's root is `lib.rs` alone and the
//! hands' root is read as the hands', every other module is every `.rs` file
//! under its path, tests included, and a use is either a `use` statement
//! whose tree names a module as the first segment of any path it spells
//! (`use crate::adapters::x`, `use crate::oneshot as o`,
//! `use crate::{adapters}`, `use crate::{secret, fake::run}`,
//! `use brokkr_protocol::{native_controls}`, `pub use served_home::x`), or a
//! path naming one on a line that is not a comment
//! (`crate::adapters::x()`). One name is also a protocol module's own
//! submodule, `process::tree`: it is the hands' only where its path starts
//! at a crate root ([`SHADOWED`]).
//!
//! One edge is allowed, by name: the deprecated `hands::mcp_config`
//! forward, until the release that removes it ([`ALLOWED_EDGE`]).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The modules of `brokkr-protocol`, by their path under `src/`: the crate
/// root, the wire and the transport, the capability grammar, the pure data it
/// and the engine read, the primitives below them, and what the drivers' and
/// the hands' suites read under the `test-support` feature.
const PROTOCOL: [&str; 12] = [
    "lib",
    "wire",
    "process",
    "native_controls",
    "adapter_data",
    "hands_data",
    "declared_transcript",
    "bounded",
    "object",
    "base64",
    "zstd",
    "test_support",
];

/// The modules `brokkr-hands` holds, by their path under its `src/`, none of
/// which comes back here.
const HANDS: [&str; 6] = ["hands", "protected", "secret", "broker", "tree", "egress"];

/// The modules `brokkr-drivers` holds, none of which comes back here.
const DRIVERS: [&str; 8] = [
    "adapters",
    "dsh_sandbox",
    "transcript",
    "fake",
    "oneshot",
    "probe",
    "overrides",
    "served_home",
];

/// The protocol module no hands module reads, nor a primitive below it
/// ([`BELOW`]): the capability grammar.
const GRAMMAR: &str = "native_controls";

/// The primitives the capability grammar reads, none of which reads it back.
const BELOW: [&str; 4] = ["bounded", "object", "base64", "hands_data"];

/// The one hands module whose name a protocol module also gives a submodule
/// of its own (`process::tree`).
const SHADOWED: &str = "tree";

/// The modules the scan finds a use of: the drivers, the grammar and the
/// hands.
const NAMED: [&str; 15] = [
    "adapters",
    "dsh_sandbox",
    "transcript",
    "fake",
    "oneshot",
    "probe",
    "overrides",
    "served_home",
    GRAMMAR,
    "hands",
    "protected",
    "secret",
    "broker",
    SHADOWED,
    "egress",
];

/// The one use of [`GRAMMAR`] a hands module is allowed: the deprecated
/// forward of `hands::mcp_config` to the builder that moved into it, in this
/// file and on this line alone, removed with release 0.17.0.
const ALLOWED_EDGE: (&str, &str, &str) = (
    "hands/deprecated.rs",
    GRAMMAR,
    "brokkr_protocol::native_controls::mcp_config(brokkr, workdir, artifacts, sealed, spec)",
);

/// The named module `name` is, where it is one.
fn named(name: &str) -> Option<&'static str> {
    NAMED.into_iter().find(|module| *module == name)
}

/// Whether the module `reader` may not use the named module `read`: no
/// module below the drivers reads a driver, no module of this crate reads the
/// hands, and neither the hands nor a primitive below the grammar reads it.
fn refused(reader: &str, read: &str) -> bool {
    DRIVERS.contains(&read)
        || (HANDS.contains(&read) && PROTOCOL.contains(&reader))
        || (read == GRAMMAR && (HANDS.contains(&reader) || BELOW.contains(&reader)))
}

/// What a path spells before its first named segment: a crate root, `crate`
/// or, in a crate above, `brokkr_protocol`, and how many `super`s.
#[derive(Clone, Copy, Default)]
struct Prefix {
    krate: bool,
    supers: usize,
}

impl Prefix {
    /// This prefix with `word` after it, where `word` is a prefix segment.
    fn with(self, word: &str) -> Option<Prefix> {
        match word {
            "crate" | "brokkr_protocol" => Some(Prefix {
                krate: true,
                ..self
            }),
            "super" => Some(Prefix {
                supers: self.supers + 1,
                ..self
            }),
            "self" => Some(self),
            _ => None,
        }
    }

    /// Whether the path starts at the crate root, spelled in a module
    /// `depth` below it: by `crate`, or by as many `super`s as climb there,
    /// which is none in the crate root itself.
    fn reaches_root(self, depth: usize) -> bool {
        self.krate || self.supers >= depth
    }
}

/// Whether `name`, spelled after `prefix` in a module `depth` below the
/// crate root, can name the named module of that name: every one can but
/// [`SHADOWED`], which only a path from the root does. No prefix is another
/// segment's path.
fn names_module(name: &str, prefix: Option<Prefix>, depth: usize) -> bool {
    name != SHADOWED || prefix.is_some_and(|prefix| prefix.reaches_root(depth))
}

/// The first named segment of every path a `use` tree spells, after its
/// `crate`, `super` and `self` prefixes, with those prefixes:
/// `crate::{adapters, secret::x}` spells two, `adapters` and `secret`. An
/// alias is no segment.
fn use_heads(tree: &str) -> Vec<(String, Prefix)> {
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
    walk_list(&tokens, &mut 0, Some(Prefix::default()), &mut heads);
    heads
}

/// Paths separated by commas, up to the `}` or `;` that closes them, each
/// opening after `before`: the prefix so far, or none where a head was
/// already named before the list opened.
fn walk_list(
    tokens: &[String],
    at: &mut usize,
    before: Option<Prefix>,
    heads: &mut Vec<(String, Prefix)>,
) {
    loop {
        walk_path(tokens, at, before, heads);
        if tokens.get(*at).is_some_and(|token| token == ",") {
            *at += 1;
        } else {
            return;
        }
    }
}

/// One path, up to the `,`, `}` or `;` that ends it, its head recorded.
fn walk_path(
    tokens: &[String],
    at: &mut usize,
    mut before: Option<Prefix>,
    heads: &mut Vec<(String, Prefix)>,
) {
    while let Some(token) = tokens.get(*at) {
        match token.as_str() {
            "," | "}" | ";" => return,
            "{" => {
                *at += 1;
                walk_list(tokens, at, before, heads);
                *at += usize::from(tokens.get(*at).is_some_and(|token| token == "}"));
            }
            word => {
                if let Some(prefix) = before {
                    before = prefix.with(word);
                    if before.is_none() {
                        heads.push((word.to_string(), prefix));
                    }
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

/// Whether `line`, in a module `depth` below the crate root, names the
/// module as a path segment, `<module>::`, with no identifier character
/// before it.
fn names_path(line: &str, module: &str, depth: usize) -> bool {
    let path = format!("{module}::");
    line.match_indices(&path).any(|(at, _)| {
        let before = &line[..at];
        !before.chars().next_back().is_some_and(ident)
            && names_module(module, spelled_prefix(before), depth)
    })
}

/// The prefix a path spells right before a segment, `before` ending where
/// the segment starts; none where another segment stands between it and the
/// path's start.
fn spelled_prefix(mut before: &str) -> Option<Prefix> {
    let mut prefix = Prefix::default();
    while let Some(rest) = before.strip_suffix("::") {
        let start = rest.trim_end_matches(ident).len();
        prefix = prefix.with(&rest[start..])?;
        before = &rest[..start];
    }
    Some(prefix)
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

/// Every [`NAMED`] module `text`, in a module `depth` below the crate root,
/// names on a non-comment line, as `(line number, module)`: a `use`
/// statement by its first line, every other line by the path it spells.
fn named_uses(text: &str, depth: usize) -> Vec<(usize, &'static str)> {
    let text = strip_comments(text);
    let mut found = BTreeSet::new();
    let mut statement: Option<(usize, String)> = None;
    for (index, line) in text.lines().enumerate() {
        if statement.is_none() {
            if let Some(body) = use_body(line) {
                statement = Some((index + 1, body.to_string()));
            } else {
                found.extend(
                    NAMED
                        .into_iter()
                        .filter(|m| names_path(line, m, depth))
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
            let heads = use_heads(&body).into_iter();
            found.extend(heads.filter_map(|(head, prefix)| {
                let module = named(&head)?;
                names_module(module, Some(prefix), depth).then_some((first, module))
            }));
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

/// How many modules below the crate root the module written in `file`,
/// under `src`, is: none for the root itself.
fn depth(src: &Path, file: &Path) -> usize {
    let under = file.strip_prefix(src).unwrap();
    if under == Path::new("lib.rs") {
        0
    } else {
        under.components().count()
    }
}

/// Whether the use at `line` of `text` in `file` is the one edge allowed.
fn allowed(file: &Path, text: &str, line: usize, module: &str) -> bool {
    let (path, allowed, spelled) = ALLOWED_EDGE;
    let spelled_here = text.lines().nth(line - 1).map(str::trim);
    file.ends_with(path) && module == allowed && spelled_here.is_some_and(|l| l.contains(spelled))
}

/// This crate's `src/` and the hands' beside it.
fn roots() -> (PathBuf, PathBuf) {
    let protocol = Path::new(env!("CARGO_MANIFEST_DIR"));
    let hands = protocol.with_file_name("brokkr-hands");
    (protocol.join("src"), hands.join("src"))
}

#[test]
fn no_module_imports_a_driver_the_protocol_no_hands_and_the_hands_no_grammar() {
    let (protocol, hands) = roots();
    // Each module beside its crate's `src/` and the reader it is judged as:
    // itself, but for the hands' crate root, which is one of the hands'.
    let stays = PROTOCOL.map(|module| (&protocol, module, module));
    let moved = HANDS.map(|module| (&hands, module, module));
    let modules = stays.into_iter().chain(moved);
    let mut read = 0;
    let mut refusals = Vec::new();
    let mut edge = 0;
    for (src, module, reader) in modules.chain([(&hands, "lib", HANDS[0])]) {
        for file in sources(src, module) {
            read += 1;
            let text = std::fs::read_to_string(&file).unwrap();
            for (line, used) in named_uses(&text, depth(src, &file)) {
                if !refused(reader, used) {
                    continue;
                }
                if allowed(&file, &text, line, used) {
                    edge += 1;
                } else {
                    refusals.push(format!("{}:{line} names `{used}`", file.display()));
                }
            }
        }
    }
    // A scan that read next to nothing proves nothing: `hands` and
    // `process` alone are dozens of files.
    assert!(read > 50, "the scan read only {read} files");
    assert_eq!(refusals, Vec::<String>::new());
    // The allowed edge is held, not forgotten: it is there until removed.
    assert_eq!(edge, 1, "the allowed edge is spelled once, where it is");
}

/// No module escapes the scan by being listed nowhere, and no driver module
/// is written in either crate, nor a hands module back here.
#[test]
fn every_top_level_module_is_listed_in_exactly_one_set() {
    let written = |src: &Path| -> BTreeSet<String> {
        std::fs::read_dir(src)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
            .map(|path| path.file_stem().unwrap().to_string_lossy().into_owned())
            .collect()
    };
    let set = |modules: &[&str]| -> BTreeSet<String> {
        modules.iter().map(|module| module.to_string()).collect()
    };
    let listed: Vec<&str> = PROTOCOL.into_iter().chain(HANDS).collect();
    assert_eq!(listed.len(), set(&listed).len(), "a module is listed twice");
    let (protocol, hands) = roots();
    // No driver is in either set, so one written in either crate fails this.
    let mut stays = set(&PROTOCOL);
    stays.insert("module_layers_tests".to_string());
    assert_eq!(written(&protocol), stays);
    let mut moved = set(&HANDS);
    moved.extend(set(&["lib", "path_writes_tests"]));
    assert_eq!(written(&hands), moved);
}

/// A module of the crate below is found where a crate above spells it from
/// that crate's root, in a `use` and in a path.
#[test]
fn a_grammar_named_through_the_crate_below_is_found() {
    let text = "use brokkr_protocol::{native_controls as grammar, process};\n\
                use brokkr_protocol::native_controls::bounded_line;\n\
                brokkr_protocol::native_controls::mcp_config(a, b);\n\
                use brokkr_protocol::{base64, bounded_line, hands_data};\n";
    let found = [
        (1, "native_controls"),
        (2, "native_controls"),
        (3, "native_controls"),
    ];
    assert_eq!(named_uses(text, 1), found);
}

/// The rule itself: a driver is read from no module below it, a hands module
/// from no module that stays, and the grammar from no hands module and no
/// primitive below it.
#[test]
fn a_driver_is_refused_below_the_hands_to_the_protocol_and_the_grammar_beneath_it() {
    // Ruling 9 names these readers; the grammar itself may not be read by
    // the last four and the hands.
    let named = [
        "lib",
        "process",
        "native_controls",
        "adapter_data",
        "hands_data",
        "object",
        "base64",
        "bounded",
    ];
    for reader in named {
        for hands in ["hands", "secret", "broker", "tree"] {
            assert!(refused(reader, hands), "{reader} reads {hands}");
        }
    }
    for reader in PROTOCOL.into_iter().chain(HANDS) {
        for driver in DRIVERS {
            assert!(refused(reader, driver), "{reader} reads {driver}");
        }
        let stays = PROTOCOL.contains(&reader);
        for hands in HANDS {
            assert_eq!(refused(reader, hands), stays, "{reader} reads {hands}");
        }
        let beneath = !stays || named[4..].contains(&reader);
        assert_eq!(refused(reader, GRAMMAR), beneath, "{reader}");
    }
    // The names the scan finds are the drivers, the grammar and the hands.
    let all = DRIVERS.into_iter().chain([GRAMMAR]).chain(HANDS);
    assert_eq!(NAMED.to_vec(), all.collect::<Vec<_>>());
}

/// A hands module is found however it is spelled, and `tree` from the crate
/// root alone: `process`'s own submodule of that name is not the hands'.
#[test]
fn a_hands_module_is_found_however_spelled_and_tree_from_the_root_alone() {
    let text = "use crate::{hands::Sealed, secret as s, broker, tree::Tree};\n\
                crate::hands::serve_args();\n\
                let n = secret::valid_name(x);\n\
                super::broker::Refusal::Identity;\n\
                crate::tree::Tree::new();\n\
                super::super::tree::new();\n\
                use super::{super::tree, Bounds};\n\
                use super::{tree, Unsettled};\n\
                super::tree::end();\n\
                tree::end();\n\
                crate::process::tree::end(); ::tree::end(); other::tree::end();\n\
                use crate::process::{tree, Host};\n\
                use super::tree::{self, GroupRefusal};\n";
    let from_two = [
        (1, "broker"),
        (1, "hands"),
        (1, "secret"),
        (1, "tree"),
        (2, "hands"),
        (3, "secret"),
        (4, "broker"),
        (5, "tree"),
        (6, "tree"),
        (7, "tree"),
    ];
    assert_eq!(named_uses(text, 2), from_two);
    // One below the root, `super` is the root; in the root, a bare path is.
    let tree_at = |depth: usize| -> Vec<usize> {
        let found = named_uses(text, depth).into_iter();
        let found = found.filter(|(_, module)| *module == "tree");
        found.map(|(line, _)| line).collect()
    };
    assert_eq!(tree_at(1), [1, 5, 6, 7, 8, 9, 13]);
    assert_eq!(tree_at(0), [1, 5, 6, 7, 8, 9, 10, 13]);
    assert_eq!(tree_at(3), [1, 5]);
}

#[test]
fn a_module_is_as_deep_as_its_file_lies_under_the_root() {
    let src = Path::new("/src");
    for (file, below) in [
        ("lib.rs", 0),
        ("process.rs", 1),
        ("process/launched.rs", 2),
        ("native_controls/mcp/tests.rs", 3),
    ] {
        assert_eq!(depth(src, &src.join(file)), below, "{file}");
    }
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
        named_uses(text, 1),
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
                use crate::{tree::Tree, adapters::escapes::{a, b}};\n\
                pub use served_home::{dsh_served, holds_dotenv};\n\
                use crate::{probe::Plan, overrides::read};\n";
    let modules = |line: usize| -> Vec<&str> {
        let found = named_uses(text, 1);
        found
            .iter()
            .filter(|(at, _)| *at == line)
            .map(|(_, m)| *m)
            .collect()
    };
    assert_eq!(modules(1), ["native_controls"]);
    assert_eq!(modules(2), ["adapters"]);
    assert_eq!(modules(3), ["dsh_sandbox", "secret"]);
    assert_eq!(modules(4), ["broker", "oneshot"]);
    assert_eq!(modules(5), ["broker", "transcript"]);
    // A leaf that is named like an upper module, an alias, a lookalike
    // and a glob are not a first segment.
    for line in [6, 7, 8, 9, 10, 13, 14] {
        assert_eq!(modules(line), Vec::<&str>::new(), "line {line}");
    }
    assert_eq!(modules(11), ["hands"]);
    assert_eq!(modules(12), ["secret"]);
    assert_eq!(modules(16), ["adapters", "tree"]);
    assert_eq!(modules(17), ["served_home"]);
    assert_eq!(modules(18), ["overrides", "probe"]);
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
        named_uses(text, 1),
        [
            (1, "adapters"),
            (1, "secret"),
            (3, "fake"),
            (3, "secret"),
            (4, "oneshot"),
            (4, "secret"),
            (8, "secret"),
            (8, "tree"),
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
    assert_eq!(named_uses(written, 1), [(1, "adapters")]);
    for prefix in ["r", "br", "cr"] {
        for hashes in ["", "#", "##"] {
            let raw = format!("{prefix}{hashes}\"\\\"{hashes}");
            let text = format!("let a = {raw}; let b = \"x // \"; crate::adapters::x();");
            assert_eq!(named_uses(&text, 1), [(1, "adapters")], "{text}");
        }
    }
}

#[test]
fn use_trees_name_the_first_segment_of_every_path_they_spell() {
    let heads = |tree: &str| -> Vec<String> {
        let heads = use_heads(tree).into_iter();
        heads.map(|(head, _)| head).collect()
    };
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
