//! Decision 0129 ruling 7: the modules that become `brokkr-hands` import
//! nothing of the modules that become `brokkr-drivers`, so the crate
//! split of slices two and three has no cycle to cut. `hands` once reached
//! up into `native_controls` (for the MCP document builder) and `secret`
//! into `adapters` (for the escape stripper and the refusal-line sink); both
//! primitives now live below, and this test holds the edge shut.
//!
//! The scan is closed: a lower module is every `.rs` file under its path,
//! tests included, and a use is any path whose first or later segment is an
//! upper module's name followed by `::`, on a line that is not a comment.

use std::path::{Path, PathBuf};

/// The modules that become `brokkr-hands`, by their path under `src/`.
const LOWER: [&str; 6] = ["hands", "secret", "broker", "tree", "base64", "object"];

/// The modules that become `brokkr-drivers`.
const UPPER: [&str; 6] = [
    "adapters",
    "native_controls",
    "dsh_sandbox",
    "transcript",
    "fake",
    "oneshot",
];

/// Every upper module `text` names as a path segment on a non-comment
/// line, as `(line number, module)`.
fn upward_uses(text: &str) -> Vec<(usize, &'static str)> {
    let mut found = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        for module in UPPER {
            let path = format!("{module}::");
            let named = line.match_indices(&path).any(|(at, _)| {
                !line[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|before| before.is_alphanumeric() || before == '_')
            });
            if named {
                found.push((index + 1, module));
            }
        }
    }
    found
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

#[test]
fn the_hands_side_modules_import_nothing_of_the_driver_side() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut read = 0;
    let mut upward = Vec::new();
    for module in LOWER {
        for file in sources(&src, module) {
            read += 1;
            let text = std::fs::read_to_string(&file).unwrap();
            for (line, upper) in upward_uses(&text) {
                upward.push(format!("{}:{line} names `{upper}`", file.display()));
            }
        }
    }
    // A scan that read next to nothing proves nothing: `hands` and
    // `secret` alone are dozens of files.
    assert!(read > 50, "the scan read only {read} files");
    assert_eq!(upward, Vec::<String>::new());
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
