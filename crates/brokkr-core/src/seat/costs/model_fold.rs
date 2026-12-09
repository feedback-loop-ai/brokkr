//! Ordered model contributions with logarithmic point updates. Reports
//! reduce sites from left to right to preserve the IEEE-754 addition order.

use std::collections::BTreeMap;

use super::attempts::MemberKey;
#[cfg(test)]
use super::TestCounter;
use super::{merge_model_usage, ModelUsage};

type Models = BTreeMap<String, ModelUsage>;

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(test), derive(PartialOrd, Ord))]
pub(super) struct Site {
    opening: usize,
    member: MemberKey,
    #[cfg(test)]
    comparisons: TestCounter,
}

impl Site {
    fn new(opening: usize, member: MemberKey) -> Self {
        Self {
            opening,
            member,
            #[cfg(test)]
            comparisons: TestCounter::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn counted_key(&self) -> (usize, &MemberKey) {
        self.comparisons.inc();
        (self.opening, &self.member)
    }
}

pub(crate) enum ModelTotal<'a> {
    Borrowed(&'a Models),
    Owned(Models),
}

impl AsRef<Models> for ModelTotal<'_> {
    fn as_ref(&self) -> &Models {
        match self {
            Self::Borrowed(models) => models,
            Self::Owned(models) => models,
        }
    }
}

/// A journal fold holds each contribution once, keyed by its opening and
/// member. A decoded projection holds only the already materialized total.
#[derive(Debug, Clone, Default)]
pub(crate) struct ModelFold {
    sites: BTreeMap<Site, Models>,
    kept: Option<Models>,
    #[cfg(test)]
    pub(super) entry_writes: usize,
}

impl PartialEq for ModelFold {
    fn eq(&self, other: &Self) -> bool {
        self.total().as_ref() == other.total().as_ref()
    }
}

impl ModelFold {
    pub(crate) fn from_kept(total: Models) -> Self {
        Self {
            kept: Some(total),
            ..Self::default()
        }
    }

    pub(super) fn set(&mut self, (opening, member): (usize, MemberKey), models: Models) -> bool {
        let site = Site::new(opening, member);
        if models.is_empty() {
            return self.sites.remove(&site).is_some();
        }
        // ModelUsage compares costs by bits, including the sign of zero.
        let existing = self.sites.entry(site).or_default();
        if *existing == models {
            return false;
        }
        #[cfg(test)]
        {
            self.entry_writes += models.len();
        }
        *existing = models;
        self.kept = None;
        true
    }

    pub(super) fn has_usage_for(&self, opening: usize, step: Option<&str>) -> bool {
        let first = Site::new(opening, (step.map(str::to_string), false));
        self.sites.range(first..).next().is_some_and(|(site, _)| {
            site.opening == opening
                && step.is_none_or(|step| site.member.0.as_deref() == Some(step))
        })
    }

    pub(crate) fn total(&self) -> ModelTotal<'_> {
        if let Some(kept) = &self.kept {
            return ModelTotal::Borrowed(kept);
        }
        let mut total = Models::new();
        for models in self.sites.values() {
            merge_model_usage(&mut total, models);
        }
        ModelTotal::Owned(total)
    }

    #[cfg(test)]
    pub(super) fn site_comparisons(&self) -> usize {
        self.sites.keys().map(|site| site.comparisons.get()).sum()
    }

    #[cfg(test)]
    pub(super) fn model_clones(&self) -> usize {
        self.sites
            .values()
            .flat_map(Models::values)
            .map(|model| model.clones.get())
            .sum()
    }
}

#[cfg(test)]
mod tests;
