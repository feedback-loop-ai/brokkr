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
    let mut held: Option<&PathBuf> = None;
    let mut region: Option<&PathBuf> = None;
    for reader in readers {
        match reader {
            ConfigReader::Shared | ConfigReader::Template(_) => return BudgetOwner::SharedConfig,
            ConfigReader::Held(module) => held = Some(held.map_or(module, |h| h.min(module))),
            ConfigReader::Region(top) => region = Some(region.map_or(top, |r| r.min(top))),
        }
    }
    held.or(region)
        .cloned()
        .map_or(BudgetOwner::SharedConfig, BudgetOwner::Repository)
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
    if bytes.starts_with(b"~") || bytes.starts_with(b"/") {
        let Some(hooks) = expand_value(observed, bytes) else {
            return vec![HookOutcome::Refuse(RouteCause::UnsupportedForm)];
        };
        return vec![target(hooks, readers, regions, held)];
    }
    let mut outcomes = Vec::new();
    for reader in readers {
        match reader {
            ConfigReader::Region(top) => {
                let hooks = top.join(super::bytes_os(bytes));
                outcomes.push(target(hooks, readers, regions, held));
            }
            ConfigReader::Shared | ConfigReader::Held(_) | ConfigReader::Template(_) => {
                return vec![HookOutcome::Refuse(RouteCause::RelativeHooksPath)];
            }
        }
    }
    outcomes
}
