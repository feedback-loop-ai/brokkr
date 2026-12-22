//! The `core.hooksPath` route decision (design DD9, Q61, Q104, Q110).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::super::answers::ConfigValue;
use super::super::direction::budget::BudgetOwner;
use super::super::env::ObservedEnv;
use super::super::refusal::RouteCause;
use super::super::route::canonical_entry;
use super::{expand_value, ConfigReader, ExternalDir, ExternalKind, RegionSeed};

pub(super) enum HookOutcome {
    Refuse(RouteCause),
    Target(ExternalDir),
}

fn route_owner(readers: &BTreeSet<ConfigReader>) -> BudgetOwner {
    if readers
        .iter()
        .any(|reader| matches!(reader, ConfigReader::Shared | ConfigReader::Template(_)))
    {
        return BudgetOwner::SharedConfig;
    }
    let mut held: Vec<&PathBuf> = readers
        .iter()
        .filter_map(|reader| match reader {
            ConfigReader::Held(module) => Some(module),
            _ => None,
        })
        .collect();
    held.sort();
    if let Some(module) = held.first() {
        return BudgetOwner::Repository((*module).clone());
    }
    let mut regions: Vec<&PathBuf> = readers
        .iter()
        .filter_map(|reader| match reader {
            ConfigReader::Region(top) => Some(top),
            _ => None,
        })
        .collect();
    regions.sort();
    if let Some(top) = regions.first() {
        return BudgetOwner::Repository((*top).clone());
    }
    BudgetOwner::SharedConfig
}

fn content_owner(canonical: &Path, regions: &[RegionSeed], held: &[PathBuf]) -> BudgetOwner {
    for region in regions {
        if canonical.starts_with(&region.git_dir) || canonical.starts_with(&region.common_dir) {
            return BudgetOwner::GitDir(region.git_dir.clone());
        }
    }
    if let Some(module) = held.iter().find(|module| canonical.starts_with(module)) {
        return BudgetOwner::GitDir(module.clone());
    }
    BudgetOwner::HooksOrTemplate(canonical.to_path_buf())
}

fn target(
    spelling: PathBuf,
    readers: &BTreeSet<ConfigReader>,
    regions: &[RegionSeed],
    held: &[PathBuf],
) -> HookOutcome {
    let canonical = canonical_entry(&spelling);
    let route = route_owner(readers);
    let order = match &route {
        BudgetOwner::Repository(top) => regions
            .iter()
            .find(|region| &region.top == top)
            .map(|region| region.order)
            .unwrap_or(0),
        _ => 0,
    };
    let phase = if route == BudgetOwner::SharedConfig {
        1
    } else {
        0
    };
    HookOutcome::Target(ExternalDir {
        spelling,
        route_owner: route,
        content_owner: content_owner(&canonical, regions, held),
        phase,
        repository: order,
        kind: ExternalKind::Hooks,
    })
}

pub(super) fn decide_hooks(
    readers: &BTreeSet<ConfigReader>,
    value: &ConfigValue,
    observed: &ObservedEnv<'_>,
    regions: &[RegionSeed],
    held: &[PathBuf],
) -> Vec<HookOutcome> {
    let bytes = match value {
        ConfigValue::Bare => {
            return vec![HookOutcome::Refuse(RouteCause::EmptyHooksPath)];
        }
        ConfigValue::Explicit(bytes) if bytes.is_empty() => {
            return vec![HookOutcome::Refuse(RouteCause::EmptyHooksPath)];
        }
        ConfigValue::Explicit(bytes) => bytes,
    };
    if bytes.starts_with(b":(optional)") {
        return vec![HookOutcome::Refuse(RouteCause::OptionalPath)];
    }
    if (bytes.starts_with(b"~") && !bytes.starts_with(b"~/")) || bytes.starts_with(b"%(prefix)") {
        return vec![HookOutcome::Refuse(RouteCause::UnsupportedForm)];
    }
    let later = readers
        .iter()
        .any(|reader| !matches!(reader, ConfigReader::Region(_)));
    if bytes.starts_with(b"~") || bytes.starts_with(b"/") {
        let Some(hooks) = expand_value(observed, bytes) else {
            return vec![HookOutcome::Refuse(RouteCause::UnsupportedForm)];
        };
        return vec![target(hooks, readers, regions, held)];
    }
    if later {
        return vec![HookOutcome::Refuse(RouteCause::RelativeHooksPath)];
    }
    let mut outcomes = Vec::new();
    for reader in readers {
        if let ConfigReader::Region(top) = reader {
            let hooks = top.join(super::bytes_os(bytes));
            outcomes.push(target(hooks, readers, regions, held));
        }
    }
    outcomes
}
