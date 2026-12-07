//! Unprivileged outer-container execution profile data (#1570): the
//! `hands` boundary selector (`namespace` vs `container`), the closed,
//! auditable egress-proxy and harness-home environment allowlist, and
//! the in-workspace scratch/work/result option.
//!
//! Pure data only (decision 0071 rulings 1, 3 and 8): no I/O, no ambient
//! environment reads, closed wire objects (`deny_unknown_fields`), and
//! typed refusals naming every invalid field or disallowed variable.

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Long option name selecting the hands execution boundary (`namespace` or `container`).
pub const BOUNDARY_OPTION: &str = "boundary";
/// Long option name carrying the comma-separated allowlisted env names for container mode.
pub const ALLOW_ENV_OPTION: &str = "allow-env";
/// Long option name placing container session scratch inside an explicit root (e.g. `.brokkr/work/sessions`).
pub const SCRATCH_ROOT_OPTION: &str = "scratch-root";
/// Long option name carrying explicit outer-container host attestation when host
/// container markers are absent (proposed decision 0142 ruling 2).
pub const ATTEST_HOST_OPTION: &str = "attest-host";
/// Long option name explicitly attesting that the outer container isolates and
/// masks declared extra `hands.binds` (proposed decision 0142 ruling 3).
pub const ALLOW_UNISOLATED_BINDS_OPTION: &str = "allow-unisolated-binds";
/// Long option name explicitly attesting that the outer container isolates
/// outbound network egress when seats declare `hands.network: false`
/// (proposed decision 0142 ruling 3).
pub const NETWORK_ISOLATED_OPTION: &str = "network-isolated";
/// Long option name explicitly permitting shared secrets-store reach under
/// `boundary: container` (proposed decision 0142 ruling 3).
pub const ALLOW_SHARED_STORE_OPTION: &str = "allow-shared-store";
/// The driver-input key carrying sealed container serving options beside
/// `artifact_root` and `sealed_reach` (decision 0071 ruling 5; #1570).
pub const CONTAINER_SERVE: &str = "container_serve";
/// The optional realm/host file declaring container execution options.
pub const CONTAINER_PROFILE_FILE: &str = "container.json";

/// Bounded egress-proxy environment variable names a container profile may
/// explicitly opt into forwarding. Strictly disjoint from `#1461` denylisted
/// loader/shell/override names and host credential variables.
pub const PROXY_ENV_NAMES: [&str; 6] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
];

/// Bounded harness-home path environment variable names a container profile
/// may explicitly opt into forwarding. Values must resolve to clean absolute
/// paths without parent-directory traversal.
pub const HARNESS_HOME_ENV_NAMES: [&str; 5] = [
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    "DSH_HOME",
    "QODER_HOME",
    "AGY_HOME",
];

/// Which execution mechanism `brokkr hands serve` and `brokkr hands exec` run under.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HandsBoundary {
    /// Decision 0043's nested bubblewrap empty-root user namespace (default).
    #[default]
    Namespace,
    /// Unprivileged outer-container execution profile (#1570): relies on the
    /// outer container for OS isolation and requires no nested `bwrap` or
    /// `CLONE_NEWUSER`.
    Container,
}

impl HandsBoundary {
    /// The canonical CLI word for this hands boundary.
    pub const fn word(self) -> &'static str {
        match self {
            HandsBoundary::Namespace => "namespace",
            HandsBoundary::Container => "container",
        }
    }
}

impl fmt::Display for HandsBoundary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.word())
    }
}

/// Refusal when a `--boundary` value is outside `namespace` and `container`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("'{0}' is not a hands boundary; expected 'namespace' or 'container'")]
pub struct HandsBoundaryError(pub String);

impl FromStr for HandsBoundary {
    type Err = HandsBoundaryError;

    fn from_str(word: &str) -> Result<Self, Self::Err> {
        match word {
            "namespace" => Ok(HandsBoundary::Namespace),
            "container" => Ok(HandsBoundary::Container),
            other => Err(HandsBoundaryError(other.to_string())),
        }
    }
}

/// Refusals for an invalid container profile declaration or `--allow-env` list.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ContainerProfileError {
    #[error("{path} is not a readable container profile: {detail}")]
    Malformed { path: String, detail: String },
    #[error(
        "proxy allowlist variable '{name}' is not admitted; only {:?} may be opted into",
        PROXY_ENV_NAMES
    )]
    DisallowedProxyVar { name: String },
    #[error(
        "harness-home allowlist variable '{name}' is not admitted; only {:?} may be opted into",
        HARNESS_HOME_ENV_NAMES
    )]
    DisallowedHarnessHomeVar { name: String },
    #[error("allowlist variable '{name}' is declared more than once")]
    DuplicateVar { name: String },
    #[error(
        "allowlist variable '{name}' is not admitted; only bounded egress-proxy {:?} or \
         harness-home {:?} variables may be opted into",
        PROXY_ENV_NAMES,
        HARNESS_HOME_ENV_NAMES
    )]
    DisallowedEnvName { name: String },
}

/// Explicit, auditable opt-in allowlist for container-mode environment forwarding.
/// Empty by default: every proxy and harness-home variable is scrubbed unless
/// explicitly listed here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvAllowlist {
    #[serde(default)]
    pub proxy: Vec<String>,
    #[serde(default)]
    pub harness_homes: Vec<String>,
}

impl EnvAllowlist {
    /// Whether no variable is opted into forwarding.
    pub fn is_empty(&self) -> bool {
        self.proxy.is_empty() && self.harness_homes.is_empty()
    }

    /// Validate that every entry belongs to its closed bounded vocabulary and
    /// appears at most once.
    pub fn validate(&self) -> Result<(), ContainerProfileError> {
        let mut seen = BTreeSet::new();
        for name in &self.proxy {
            if !is_proxy_env(name) {
                return Err(ContainerProfileError::DisallowedProxyVar { name: name.clone() });
            }
            if !seen.insert(name.as_str()) {
                return Err(ContainerProfileError::DuplicateVar { name: name.clone() });
            }
        }
        for name in &self.harness_homes {
            if !is_harness_home_env(name) {
                return Err(ContainerProfileError::DisallowedHarnessHomeVar { name: name.clone() });
            }
            if !seen.insert(name.as_str()) {
                return Err(ContainerProfileError::DuplicateVar { name: name.clone() });
            }
        }
        Ok(())
    }

    /// Every explicitly opted-in variable name, sorted and deduplicated.
    pub fn all_names(&self) -> Vec<String> {
        let mut names = BTreeSet::new();
        names.extend(self.proxy.iter().cloned());
        names.extend(self.harness_homes.iter().cloned());
        names.into_iter().collect()
    }

    /// Canonical comma-separated spelling for `--allow-env`.
    pub fn to_csv(&self) -> String {
        self.all_names().join(",")
    }

    /// Parse a comma-separated `--allow-env` value into a validated allowlist,
    /// refusing any empty segment, duplicate, or variable outside the closed
    /// bounded vocabularies.
    pub fn parse_csv(raw: &str) -> Result<Self, ContainerProfileError> {
        let mut list = EnvAllowlist::default();
        let mut seen = BTreeSet::new();
        for token in raw.split(',') {
            let name = token.trim();
            if name.is_empty() {
                return Err(ContainerProfileError::DisallowedEnvName {
                    name: token.to_string(),
                });
            }
            if !seen.insert(name.to_string()) {
                return Err(ContainerProfileError::DuplicateVar {
                    name: name.to_string(),
                });
            }
            if is_proxy_env(name) {
                list.proxy.push(name.to_string());
            } else if is_harness_home_env(name) {
                list.harness_homes.push(name.to_string());
            } else {
                return Err(ContainerProfileError::DisallowedEnvName {
                    name: name.to_string(),
                });
            }
        }
        Ok(list)
    }

    /// Combine two validated allowlists into one canonical, deduplicated union.
    pub fn merge(&self, other: &Self) -> Self {
        let proxy: BTreeSet<String> = self
            .proxy
            .iter()
            .chain(other.proxy.iter())
            .cloned()
            .collect();
        let harness_homes: BTreeSet<String> = self
            .harness_homes
            .iter()
            .chain(other.harness_homes.iter())
            .cloned()
            .collect();
        Self {
            proxy: proxy.into_iter().collect(),
            harness_homes: harness_homes.into_iter().collect(),
        }
    }
}

/// Realm/host container execution declaration (`container.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContainerProfile {
    #[serde(default)]
    pub env_allowlist: EnvAllowlist,
    #[serde(default)]
    pub workspace_scratch: Option<bool>,
    /// Explicit operator attestation that this host runs inside an outer
    /// container providing OS/network isolation even when standard container
    /// markers (`/.dockerenv`, `/run/.containerenv`, cgroup, `container` env)
    /// are absent (proposed decision 0142 ruling 2).
    #[serde(default)]
    pub attest_outer_container: Option<bool>,
    /// Explicit operator attestation that the outer container isolates and
    /// masks declared `hands.binds` paths (proposed decision 0142 ruling 3).
    #[serde(default)]
    pub allow_unisolated_binds: Option<bool>,
    /// Explicit operator attestation that the outer container isolates
    /// outbound network egress, required when any seat declares
    /// `hands.network: false` under `boundary: container` (proposed decision
    /// 0142 rulings 2 and 3).
    #[serde(default)]
    pub network_isolated: Option<bool>,
    /// Explicit operator opt-in allowing container seats to run even when a
    /// non-empty engine secrets store stands on the shared container filesystem
    /// (proposed decision 0142 ruling 3).
    #[serde(default)]
    pub allow_shared_store_reach: Option<bool>,
}

impl ContainerProfile {
    /// Parse and validate a `container.json` document strictly (closed object,
    /// no duplicate JSON keys, bounded allowlist vocabularies).
    pub fn parse(path: &str, text: &str) -> Result<Self, ContainerProfileError> {
        brokkr_core::canonical::parse_strict(text).map_err(|detail| {
            ContainerProfileError::Malformed {
                path: path.to_string(),
                detail: detail.to_string(),
            }
        })?;
        let profile: ContainerProfile =
            serde_json::from_str(text).map_err(|error| ContainerProfileError::Malformed {
                path: path.to_string(),
                detail: error.to_string(),
            })?;
        profile.env_allowlist.validate()?;
        Ok(profile)
    }

    /// Whether seat prompt, work, and result scratch files live inside
    /// `<workdir>/.brokkr/work/` instead of `/tmp` or external run state.
    pub fn workspace_scratch(&self) -> bool {
        self.workspace_scratch.unwrap_or(false)
    }

    /// Whether the operator explicitly attested outer-container isolation on a
    /// host without standard container markers (proposed decision 0142 ruling 2).
    pub fn attest_outer_container(&self) -> bool {
        self.attest_outer_container.unwrap_or(false)
    }

    /// Whether the operator explicitly allowed `hands.binds` under `container`
    /// mode (proposed decision 0142 ruling 3).
    pub fn allow_unisolated_binds(&self) -> bool {
        self.allow_unisolated_binds.unwrap_or(false)
    }

    /// Whether the operator explicitly attested that the outer container
    /// isolates outbound network egress (proposed decision 0142 ruling 3).
    pub fn network_isolated(&self) -> bool {
        self.network_isolated.unwrap_or(false)
    }

    /// Whether the operator explicitly allowed shared secrets-store reach under
    /// `container` mode (proposed decision 0142 ruling 3).
    pub fn allow_shared_store_reach(&self) -> bool {
        self.allow_shared_store_reach.unwrap_or(false)
    }

    /// Layer `overlay` (realm) over `self` (host): bounded allowlists union
    /// cleanly, and explicit realm booleans override host.
    pub fn merge(&self, overlay: &Self) -> Self {
        Self {
            env_allowlist: self.env_allowlist.merge(&overlay.env_allowlist),
            workspace_scratch: overlay.workspace_scratch.or(self.workspace_scratch),
            attest_outer_container: overlay
                .attest_outer_container
                .or(self.attest_outer_container),
            allow_unisolated_binds: overlay
                .allow_unisolated_binds
                .or(self.allow_unisolated_binds),
            network_isolated: overlay.network_isolated.or(self.network_isolated),
            allow_shared_store_reach: overlay
                .allow_shared_store_reach
                .or(self.allow_shared_store_reach),
        }
    }

    /// Derive the sealed container serving configuration for `scratch_root`
    /// (decision 0071 ruling 5).
    pub fn sealed_serve(&self, scratch_root: Option<PathBuf>) -> SealedContainer {
        SealedContainer {
            allow_env: self.env_allowlist.clone(),
            scratch_root,
            attest_host: self.attest_outer_container(),
            allow_unisolated_binds: self.allow_unisolated_binds(),
            network: NetworkIsolation::from_attested(self.network_isolated()),
            allow_shared_store_reach: self.allow_shared_store_reach(),
        }
    }
}

/// Explicit operator attestation that the outer container isolates outbound
/// network egress for `hands.network: false` seats (proposed decision 0142
/// ruling 3; #1570).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NetworkIsolation {
    #[default]
    Unattested,
    Isolated,
}

impl NetworkIsolation {
    /// Convert a profile or CLI boolean attestation into the typed policy.
    pub fn from_attested(attested: bool) -> Self {
        if attested {
            Self::Isolated
        } else {
            Self::Unattested
        }
    }

    /// Whether the operator explicitly attested outer-container network isolation.
    pub fn is_isolated(self) -> bool {
        self == Self::Isolated
    }

    fn is_unattested(&self) -> bool {
        *self == Self::Unattested
    }
}

/// Owned, closed container serving options sealed beside a launch's typed
/// serving inputs so `boxed.rs`, `isolation.rs` (brokered seats), `dsh_hands_at`
/// (`dsh` seats), and `final_check` all derive the exact same [`ServeOptions`]
/// through one shared helper (decision 0071 ruling 5; #1570).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealedContainer {
    #[serde(default)]
    pub allow_env: EnvAllowlist,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scratch_root: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub attest_host: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_unisolated_binds: bool,
    #[serde(default, skip_serializing_if = "NetworkIsolation::is_unattested")]
    pub network: NetworkIsolation,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_shared_store_reach: bool,
}

impl SealedContainer {
    /// Validate every embedded allowlist entry after deserializing at the edge.
    pub fn validate(&self) -> Result<(), ContainerProfileError> {
        self.allow_env.validate()
    }
}

/// Additional `brokkr hands serve` and `brokkr hands exec` options carried
/// under container mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ServeOptions<'a> {
    pub boundary: HandsBoundary,
    pub allow_env: Option<&'a EnvAllowlist>,
    pub scratch_root: Option<&'a Path>,
    pub attest_host: bool,
    pub allow_unisolated_binds: bool,
    pub network: NetworkIsolation,
    pub allow_shared_store_reach: bool,
}

impl<'a> ServeOptions<'a> {
    /// The one shared derivation of [`ServeOptions`] for `boundary` and
    /// optional sealed container options (decision 0071 ruling 5; #1570).
    pub fn for_container(
        boundary: HandsBoundary,
        sealed: Option<&'a SealedContainer>,
    ) -> ServeOptions<'a> {
        if boundary != HandsBoundary::Container {
            return ServeOptions::default();
        }
        let Some(sealed) = sealed else {
            return ServeOptions {
                boundary: HandsBoundary::Container,
                ..ServeOptions::default()
            };
        };
        let allow_env = (!sealed.allow_env.is_empty()).then_some(&sealed.allow_env);
        ServeOptions {
            boundary: HandsBoundary::Container,
            allow_env,
            scratch_root: sealed.scratch_root.as_deref(),
            attest_host: sealed.attest_host,
            allow_unisolated_binds: sealed.allow_unisolated_binds,
            network: sealed.network,
            allow_shared_store_reach: sealed.allow_shared_store_reach,
        }
    }

    /// Canonical trailing CLI arguments for `brokkr hands serve` and
    /// `brokkr hands exec` (decision 0071 ruling 5). Empty under `namespace`.
    pub fn cli_args(&self) -> Vec<String> {
        if self.boundary != HandsBoundary::Container {
            return Vec::new();
        }
        let mut args = vec![
            format!("--{BOUNDARY_OPTION}"),
            self.boundary.word().to_string(),
        ];
        if let Some(allow_env) = self.allow_env.filter(|list| !list.is_empty()) {
            args.push(format!("--{ALLOW_ENV_OPTION}"));
            args.push(allow_env.to_csv());
        }
        if let Some(scratch_root) = self.scratch_root {
            args.push(format!("--{SCRATCH_ROOT_OPTION}"));
            args.push(scratch_root.to_string_lossy().into_owned());
        }
        if self.attest_host {
            args.push(format!("--{ATTEST_HOST_OPTION}"));
        }
        if self.allow_unisolated_binds {
            args.push(format!("--{ALLOW_UNISOLATED_BINDS_OPTION}"));
        }
        if self.network.is_isolated() {
            args.push(format!("--{NETWORK_ISOLATED_OPTION}"));
        }
        if self.allow_shared_store_reach {
            args.push(format!("--{ALLOW_SHARED_STORE_OPTION}"));
        }
        args
    }

    /// Whether `tail` matches this option set's exact canonical CLI arguments.
    pub(crate) fn matches_tail(&self, tail: &[&str]) -> bool {
        let expected = self.cli_args();
        expected.len() == tail.len()
            && expected
                .iter()
                .zip(tail.iter())
                .all(|(lhs, rhs)| lhs == rhs)
    }
}

/// Whether `name` is in the closed egress-proxy allowlist vocabulary.
pub fn is_proxy_env(name: &str) -> bool {
    PROXY_ENV_NAMES.contains(&name)
}

/// Whether `name` is in the closed harness-home allowlist vocabulary.
pub fn is_harness_home_env(name: &str) -> bool {
    HARNESS_HOME_ENV_NAMES.contains(&name)
}

/// Whether a proxy environment value is safe to forward (non-empty and free of
/// NUL/CR/LF control characters).
pub fn is_valid_proxy_value(value: &str) -> bool {
    !value.is_empty() && !value.bytes().any(|b| matches!(b, b'\0' | b'\r' | b'\n'))
}

/// Whether a harness-home value is a clean absolute path without traversal or
/// control characters.
pub fn is_valid_harness_home_value(value: &str) -> bool {
    if value.is_empty() || value.bytes().any(|b| matches!(b, b'\0' | b'\r' | b'\n')) {
        return false;
    }
    let path = Path::new(value);
    path.is_absolute()
        && !path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
}

#[cfg(test)]
mod tests;
