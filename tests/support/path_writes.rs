//! Every process-wide PATH write in a crate's library sources, so each
//! crate's suite can hold them to a rerun of their own: sibling tests and
//! the children they spawn keep the parent test binary's PATH (#1368).
//! Shared by `brokkr-protocol`'s suite and `brokkr-drivers`'.

use std::{fs, path::Path};

/// Walk every `.rs` file under the `src` of the crate at `manifest_dir`,
/// reading `sentinel` among them, and return every PATH write as
/// `<file>:<line>`, relative to `src`, beside whether it runs in an engine
/// of its own, sorted.
pub(crate) fn walk(manifest_dir: &str, sentinel: &str) -> Vec<(String, bool)> {
    let root = Path::new(manifest_dir).join("src");
    let mut directories = vec![root.clone()];
    let (mut read, mut writes) = (false, Vec::new());
    while let Some(dir) = directories.pop() {
        for entry in fs::read_dir(&dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                directories.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let source = fs::read_to_string(&path)
                    .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                let relative = path.strip_prefix(&root).unwrap();
                read |= relative == Path::new(sentinel);
                writes.extend(
                    path_writes(&source).into_iter().map(|(line, isolated)| {
                        (format!("{}:{line}", relative.display()), isolated)
                    }),
                );
            }
        }
    }
    assert!(read, "{sentinel} unread");
    writes.sort_unstable();
    writes
}

/// Find guard calls with PATH on the same line or the next non-blank line,
/// and record whether the enclosing function has already called the rerun.
fn path_writes(source: &str) -> Vec<(usize, bool)> {
    let mut lines = source
        .lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line.trim()))
        .filter(|(_, line)| !line.is_empty())
        .peekable();
    let mut writes = Vec::new();
    let mut isolated = false;
    while let Some((number, line)) = lines.next() {
        if line.starts_with("//") {
            continue;
        }
        if line.split_whitespace().any(|word| word == "fn") {
            isolated = false;
        }
        let next = lines.peek().map_or("", |(_, line)| *line);
        let path = "\"PATH\"";
        if [".set(", ".remove("].iter().any(|method| {
            line.match_indices(method).any(|(index, _)| {
                let argument = &line[index + method.len()..];
                argument.starts_with(path) || (argument.is_empty() && next.starts_with(path))
            })
        }) {
            writes.push((number, isolated));
        }
        isolated |= line.contains("in_its_own_engine(");
    }
    writes
}
