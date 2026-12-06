//! Single shared reader of `contracts/` (decision 0071 ruling 5, #361):
//! walks `contracts/` recursively and collects every entry other than the
//! directory's living top-level `README.md`. A contract file landed under
//! any name or subdirectory cannot escape the lifecycle table or `FROZEN`.

use std::collections::BTreeSet;
use std::path::Path;

/// The one non-contract file permitted under `contracts/` at its top level.
const README: &str = "README.md";

/// Every file under `<root>/contracts/` except top-level `contracts/README.md`,
/// returned as workspace-relative paths (`contracts/<relpath>`).
pub(crate) fn files(root: &Path) -> BTreeSet<String> {
    files_in(&root.join("contracts"))
}

/// Walk `dir` recursively and return every file (and empty directory, so an
/// unexpected directory cannot hide quietly) as `contracts/<relpath>`,
/// excluding only top-level `README.md`.
pub(crate) fn files_in(dir: &Path) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    walk(dir, dir, &mut found);
    found
}

fn walk(base: &Path, current: &Path, found: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(current)
        .unwrap_or_else(|err| panic!("reading {}: {err}", current.display()))
    {
        let entry = entry.expect("directory entry");
        let path = entry.path();
        let rel = path
            .strip_prefix(base)
            .expect("entry inside base")
            .to_str()
            .expect("UTF-8 path under contracts/");
        if rel == README && path.is_file() {
            continue;
        }
        if path.is_dir() {
            let before = found.len();
            walk(base, &path, found);
            if found.len() == before {
                found.insert(format!("contracts/{rel}/"));
            }
        } else {
            found.insert(format!("contracts/{rel}"));
        }
    }
}
