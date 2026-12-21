//! Command-scope configuration rows (design DD7, DD8, DD9).

use super::super::answers::{AnswerShape, ConfigOrigin, ConfigSource, ConfigValue, ListedScope};
use super::super::ask::{Question, RouteQuestion, Routes, Unanswered};
use super::super::direction::budget::BudgetOwner;
use super::super::env::ObservedEnv;
use super::super::refusal::ArmRefusal;
use super::super::refusal::RouteCause;
use super::super::route::CanonicalPath;
use super::super::GitPinError;
use super::RegionSeed;
use super::{
    canonical_or, expand_value, is_hooks_key, is_include_key, is_template_key, normalize_key,
    ConfigReader, Discovery, ExternalDir, ExternalKind,
};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

impl<'a> Discovery<'a> {
    pub(super) fn add_command_scope(&mut self) -> Result<(), GitPinError> {
        let rows = std::mem::take(&mut self.command_rows);
        let Some(attributed) = attribute_command_rows(rows, &self.command_keys) else {
            return Err(self.unmatched_command()?);
        };
        for (variable, key, value) in &attributed {
            if is_include_key(key) {
                self.command_include(variable, value)?;
            } else if is_hooks_key(key) {
                self.command_hooks(variable, value);
            } else if is_template_key(key) {
                self.command_template(variable, value)?;
            }
        }
        Ok(())
    }

    fn command_include(&mut self, variable: &str, value: &ConfigValue) -> Result<(), GitPinError> {
        match value {
            ConfigValue::Bare => {
                self.unsupported_command(variable, RouteCause::BareInclude);
            }
            ConfigValue::Explicit(bytes) if bytes.is_empty() => {
                self.unsupported_command(variable, RouteCause::EmptyInclude);
            }
            ConfigValue::Explicit(bytes) => {
                if (bytes.starts_with(b"~") && !bytes.starts_with(b"~/"))
                    || bytes.starts_with(b"%(prefix)")
                {
                    self.unsupported_command(variable, RouteCause::UnsupportedForm);
                } else if bytes.starts_with(b"/") || bytes.starts_with(b"~/") {
                    match expand_value(self.observed, bytes) {
                        Some(path) => self.enqueue(path, ConfigReader::Shared)?,
                        None => self.unsupported_command(variable, RouteCause::UnsupportedForm),
                    }
                } else {
                    self.unsupported_command(variable, RouteCause::RelativeCommandInclude);
                }
            }
        }
        Ok(())
    }

    fn command_hooks(&mut self, variable: &str, value: &ConfigValue) {
        let bytes = match value {
            ConfigValue::Bare => {
                self.unsupported_command(variable, RouteCause::EmptyHooksPath);
                return;
            }
            ConfigValue::Explicit(bytes) if bytes.is_empty() => {
                self.unsupported_command(variable, RouteCause::EmptyHooksPath);
                return;
            }
            ConfigValue::Explicit(bytes) => bytes,
        };
        if bytes.starts_with(b":(optional)") {
            self.unsupported_command(variable, RouteCause::OptionalPath);
            return;
        }
        if (bytes.starts_with(b"~") && !bytes.starts_with(b"~/")) || bytes.starts_with(b"%(prefix)")
        {
            self.unsupported_command(variable, RouteCause::UnsupportedForm);
            return;
        }
        if bytes.starts_with(b"/") || bytes.starts_with(b"~/") {
            match expand_value(self.observed, bytes) {
                Some(path) => {
                    let canonical = canonical_or(&path);
                    self.plan.external_dirs.push(ExternalDir {
                        spelling: path,
                        route_owner: BudgetOwner::SharedConfig,
                        content_owner: BudgetOwner::HooksOrTemplate(canonical),
                        phase: 1,
                        repository: 0,
                        kind: ExternalKind::Hooks,
                    });
                }
                None => self.unsupported_command(variable, RouteCause::UnsupportedForm),
            }
        } else {
            self.unsupported_command(variable, RouteCause::RelativeHooksPath);
        }
    }

    fn command_template(&mut self, variable: &str, value: &ConfigValue) -> Result<(), GitPinError> {
        match value {
            ConfigValue::Bare => {}
            ConfigValue::Explicit(bytes) if bytes.is_empty() => {}
            ConfigValue::Explicit(bytes) => {
                if bytes.starts_with(b":(optional)") {
                    self.unsupported_command(variable, RouteCause::OptionalPath);
                } else if (bytes.starts_with(b"~") && !bytes.starts_with(b"~/"))
                    || bytes.starts_with(b"%(prefix)")
                {
                    self.unsupported_command(variable, RouteCause::UnsupportedForm);
                } else if let Some(path) = expand_value(self.observed, bytes) {
                    if path.is_absolute() {
                        let canonical = canonical_or(&path);
                        self.plan.external_dirs.push(ExternalDir {
                            spelling: path.clone(),
                            route_owner: BudgetOwner::SharedConfig,
                            content_owner: BudgetOwner::HooksOrTemplate(canonical.clone()),
                            phase: 1,
                            repository: 0,
                            kind: ExternalKind::Template,
                        });
                        let reader = ConfigReader::Template(canonical);
                        self.enqueue(path.join("config"), reader.clone())?;
                        self.enqueue(path.join("config.worktree"), reader)?;
                    } else {
                        self.unsupported_command(variable, RouteCause::RelativeTemplate);
                    }
                } else {
                    self.unsupported_command(variable, RouteCause::UnsupportedForm);
                }
            }
        }
        Ok(())
    }
    pub(super) fn origin_path(&self, base: &Path, path: &Path) -> PathBuf {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            base.join(path)
        }
    }

    pub(super) fn seed_listings(&mut self) -> Result<(), GitPinError> {
        let mut entries: Vec<(PathBuf, RegionSeed)> = self
            .regions
            .iter()
            .map(|region| (region.top.clone(), region.clone()))
            .collect();
        if entries.is_empty() {
            let seed = RegionSeed {
                top: self.entry.clone(),
                git_dir: self.entry.clone(),
                common_dir: self.entry.clone(),
                order: 0,
            };
            entries.push((self.entry.clone(), seed));
        }
        let mut first = true;
        for (entry_dir, region) in entries {
            let profile = Routes {
                git: self.git,
                observed: self.observed,
                entry: &entry_dir,
                trust: self.trust,
            };
            let listing = match &self.cached_report {
                Some((entry, report)) if first && *entry == entry_dir => report.clone(),
                _ => profile.config_list()?,
            };
            self.plan
                .region_listings
                .push((entry_dir.clone(), listing.clone()));
            for row in listing.entries() {
                match &row.source {
                    ConfigSource::Report(scope, ConfigOrigin::CommandLine)
                        if first && *scope == ListedScope::Command =>
                    {
                        self.command_rows.push((row.key.clone(), row.value.clone()));
                    }
                    ConfigSource::Report(ListedScope::Worktree, ConfigOrigin::File(file)) => {
                        let path = self.origin_path(&entry_dir, file.path());
                        let canonical = canonical_or(&path);
                        self.plan.worktree_enabled.push(canonical);
                    }
                    ConfigSource::Report(
                        ListedScope::System | ListedScope::Global,
                        ConfigOrigin::File(file),
                    ) if file.path().is_absolute() => {
                        self.enqueue(file.path().to_path_buf(), ConfigReader::Shared)?;
                    }
                    _ => {}
                }
            }
            first = false;
            let _ = region;
        }
        Ok(())
    }

    pub(super) fn unmatched_command(&self) -> Result<GitPinError, GitPinError> {
        Ok(GitPinError::Arm(ArmRefusal::Question {
            repository: CanonicalPath::of(&self.entry)?,
            question: Question::Route(RouteQuestion::ConfigList),
            cause: Unanswered::Malformed(AnswerShape::UnmatchedCommandKey),
            diagnostic: None,
        }))
    }
}

pub(super) fn command_scope_keys(observed: &ObservedEnv<'_>) -> Vec<(String, Vec<u8>)> {
    let count = observed
        .value("GIT_CONFIG_COUNT")
        .and_then(|value| value.to_str())
        .and_then(|text| text.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut keys = Vec::new();
    for index in 0..count {
        let key_name = format!("GIT_CONFIG_KEY_{index}");
        if let Some(value) = observed.value(&key_name) {
            keys.push((key_name, value.as_bytes().to_vec()));
        }
    }
    keys
}

/// Attribute the command-origin rows by position (design DD9, Q91): each pair
/// is checked against its `GIT_CONFIG_KEY_<n>` in Git's listed form, and the
/// remaining rows come from `GIT_CONFIG_PARAMETERS`.
fn attribute_command_rows(
    rows: Vec<(Vec<u8>, ConfigValue)>,
    keys: &[(String, Vec<u8>)],
) -> Option<Vec<(String, Vec<u8>, ConfigValue)>> {
    if rows.len() < keys.len() {
        return None;
    }
    let mut attributed = Vec::with_capacity(rows.len());
    for (index, (key, value)) in rows.into_iter().enumerate() {
        let variable = if index < keys.len() {
            if normalize_key(&key) != normalize_key(&keys[index].1) {
                return None;
            }
            keys[index].0.clone()
        } else {
            "GIT_CONFIG_PARAMETERS".to_string()
        };
        attributed.push((variable, key, value));
    }
    Some(attributed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_pair_mismatch_is_unreadable_and_parameters_follow_the_pairs() {
        let rows = vec![
            (b"core.hookspath".to_vec(), ConfigValue::Bare),
            (b"include.path".to_vec(), ConfigValue::Bare),
        ];
        let keys = vec![
            ("GIT_CONFIG_KEY_0".to_string(), b"include.path".to_vec()),
            ("GIT_CONFIG_KEY_1".to_string(), b"core.hookspath".to_vec()),
        ];
        // A pair whose listed key is not the key its variable names is an
        // unreadable answer.
        assert_eq!(attribute_command_rows(rows.clone(), &keys), None);
        let matched = vec![
            (b"include.path".to_vec(), ConfigValue::Bare),
            (b"core.hookspath".to_vec(), ConfigValue::Bare),
        ];
        let attributed = attribute_command_rows(matched, &keys).unwrap();
        assert_eq!(attributed[0].0, "GIT_CONFIG_KEY_0");
        assert_eq!(attributed[1].0, "GIT_CONFIG_KEY_1");
        let parameter_rows = vec![(b"core.hookspath".to_vec(), ConfigValue::Bare)];
        let attributed = attribute_command_rows(parameter_rows, &[]).unwrap();
        assert_eq!(attributed[0].0, "GIT_CONFIG_PARAMETERS");
        assert_eq!(attribute_command_rows(Vec::new(), &keys), None);
    }
}
