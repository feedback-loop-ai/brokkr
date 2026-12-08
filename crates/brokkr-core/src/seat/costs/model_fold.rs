//! An ordered, persistent AVL index of model contributions. Point updates
//! only rebuild one path, including when a finish arrives out of key order.
//! A request's row can keep the earlier root while its effect continues.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use super::attempts::MemberKey;
use super::{merge_model_usage, ModelUsage};

type Site = (usize, MemberKey);
type Models = BTreeMap<String, ModelUsage>;
type Tree = Option<Arc<Node>>;

#[derive(Debug)]
struct Contribution {
    site: Site,
    models: Arc<Models>,
}

#[derive(Debug)]
struct Node {
    entry: Arc<Contribution>,
    children: [Tree; 2],
    height: usize,
}

fn height(tree: &Tree) -> usize {
    tree.as_ref().map_or(0, |node| node.height)
}

impl Node {
    fn new(entry: Arc<Contribution>, children: [Tree; 2]) -> Arc<Self> {
        Arc::new(Self {
            entry,
            height: 1 + height(&children[0]).max(height(&children[1])),
            children,
        })
    }

    fn set(tree: &Tree, entry: Arc<Contribution>, #[cfg(test)] visits: &mut usize) -> Arc<Self> {
        #[cfg(test)]
        {
            *visits += 1;
        }
        let Some(node) = tree else {
            return Self::new(entry, [None, None]);
        };
        let mut children = node.children.clone();
        let side = match entry.site.cmp(&node.entry.site) {
            Ordering::Less => 0,
            Ordering::Equal => return Self::new(entry, children),
            Ordering::Greater => 1,
        };
        children[side] = Some(Self::set(
            &children[side],
            entry,
            #[cfg(test)]
            visits,
        ));
        Self::balance(node.entry.clone(), children, side)
    }

    fn balance(entry: Arc<Contribution>, children: [Tree; 2], side: usize) -> Arc<Self> {
        let other = 1 - side;
        let Some(heavy) = children[side]
            .as_ref()
            .filter(|heavy| heavy.height > height(&children[other]) + 1)
        else {
            return Self::new(entry, children);
        };
        if let Some(inner) = heavy.children[other]
            .as_ref()
            .filter(|inner| inner.height > height(&heavy.children[side]))
        {
            let turned = Self::promote(heavy.entry.clone(), &heavy.children, other, inner);
            Self::promote(entry, &children, side, &turned)
        } else {
            Self::promote(entry, &children, side, heavy)
        }
    }

    fn promote(
        entry: Arc<Contribution>,
        children: &[Tree; 2],
        side: usize,
        top: &Self,
    ) -> Arc<Self> {
        let mut lower = children.clone();
        let mut upper = top.children.clone();
        lower[side] = upper[1 - side].take();
        upper[1 - side] = Some(Self::new(entry, lower));
        Self::new(top.entry.clone(), upper)
    }

    fn reduce(&self, total: &mut Models) {
        if let Some(left) = &self.children[0] {
            left.reduce(total);
        }
        merge_model_usage(total, &self.entry.models);
        if let Some(right) = &self.children[1] {
            right.reduce(total);
        }
    }

    #[cfg(test)]
    fn model_clones(&self) -> usize {
        self.entry
            .models
            .values()
            .map(|model| model.clones.get())
            .sum::<usize>()
            + self
                .children
                .iter()
                .flatten()
                .map(|child| child.model_clones())
                .sum::<usize>()
    }
}

/// Each index version shares its nodes and memoized report with its clones.
/// AVL nodes compose ordered contributions, leaving rounding to the report:
/// a read folds from left to right with one IEEE-754 addition per contribution
/// after the first. Subtree cost totals would change those bits. The first
/// read of a version walks its sites once, in addition to the model-map merges.
#[derive(Debug, Clone, Default)]
pub(crate) struct ModelFold {
    root: Tree,
    total: Arc<OnceLock<Models>>,
    #[cfg(test)]
    pub(super) node_visits: usize,
    #[cfg(test)]
    pub(super) entry_writes: usize,
}

impl PartialEq for ModelFold {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.total, &other.total) || self.total() == other.total()
    }
}

impl ModelFold {
    /// A decoded projection has the materialized totals; only a fold of
    /// journal events builds and updates the site index.
    pub(crate) fn from_kept(total: Models) -> Self {
        Self {
            total: Arc::new(OnceLock::from(total)),
            ..Self::default()
        }
    }

    pub(super) fn set(&mut self, site: Site, models: Arc<Models>) {
        #[cfg(test)]
        {
            self.entry_writes += models.len();
        }
        // Keep the index position even when a finish clears its models.
        self.root = Some(Node::set(
            &self.root,
            Arc::new(Contribution { site, models }),
            #[cfg(test)]
            &mut self.node_visits,
        ));
        self.total = Arc::default();
    }

    pub(crate) fn total(&self) -> &Models {
        self.total.get_or_init(|| {
            let mut total = Models::new();
            if let Some(root) = &self.root {
                root.reduce(&mut total);
            }
            total
        })
    }

    #[cfg(test)]
    pub(super) fn model_clones(&self) -> usize {
        self.root.as_ref().map_or(0, |node| node.model_clones())
    }
}
