//! How each armed record was reached (design DD6, clarify Q150): the routes
//! in traversal order, and the content roots whose walk met an entry. The
//! close reads it to tell a changed record from a tail its route left.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Reaches {
    routes: Vec<Vec<PathBuf>>,
    walked: BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    walking: Option<PathBuf>,
}

impl Reaches {
    /// Keep a route's records, each step and then its resolution.
    pub(super) fn route(&mut self, keys: Vec<PathBuf>) {
        self.routes.push(keys);
    }

    /// Note that the content walk in progress, if any, met `path`.
    pub(super) fn met(&mut self, path: &Path) {
        if let Some(root) = &self.walking {
            self.walked
                .entry(path.to_path_buf())
                .or_default()
                .insert(root.clone());
        }
    }

    /// Make `root` the walk in progress and return the one it interrupts,
    /// which the caller gives back when it is done.
    pub(super) fn walk(&mut self, root: Option<PathBuf>) -> Option<PathBuf> {
        std::mem::replace(&mut self.walking, root)
    }

    /// The steps before `path` on every route that holds it.
    pub(super) fn prefixes<'a>(&'a self, path: &Path) -> Vec<&'a [PathBuf]> {
        self.routes
            .iter()
            .filter_map(|keys| {
                let at = keys.iter().position(|key| key == path)?;
                Some(&keys[..at])
            })
            .collect()
    }

    /// The content roots whose walk met `path`.
    pub(super) fn roots(&self, path: &Path) -> Vec<&Path> {
        self.walked
            .get(path)
            .into_iter()
            .flatten()
            .map(PathBuf::as_path)
            .collect()
    }
}
