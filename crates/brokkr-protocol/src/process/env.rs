//! The environment a driver process starts in.

/// Remaining attempt wall-clock budget in milliseconds, passed by the engine
/// in a model driver process's environment so bounded subcommands finish and
/// flush any decline/retraction checkpoint before the runtime watchdog fires.
pub const ATTEMPT_BUDGET_MS_ENV: &str = "BROKKR_ATTEMPT_BUDGET_MS";

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::process::Command;

/// The environment a driver starts in. `Inherit` is the engine's own
/// environment — model sites without per-seat environment overlays, because
/// their harness needs the operator's keys, and every driver before this enum
/// existed. `InheritWith` (#1572) inherits the engine's own environment and
/// overlays explicit UTF-8 key-value pairs (such as per-seat `BROKKR_MAX_CPUS`
/// and bounded concurrency hints for non-exec model seats under `harness` or
/// `open`) without clearing operator credentials, preserving the model-site
/// inheritance rule while enforcing per-seat CPU caps. `InheritOverlay`
/// (#1571) keeps the engine's ambient environment verbatim (including
/// non-UTF-8 keys and values) and overlays the named lossless `OsString`
/// entries. `Exactly` (decision 0046 ruling 4; design DD18) is a composed
/// table and nothing else: an unboxed exec dispatch under `harness` or `open`
/// starts from an empty environment holding the box's own allow-list, so the
/// credentials the environment carried never reach the script. `ExactlyOs`
/// (#1571) is the same cleared-environment contract with lossless `OsString`
/// entries. A named enum rather than an `Option`, because a `None` at a spawn
/// site would read as *no environment*, the opposite of inheriting the
/// engine's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnEnv {
    Inherit,
    InheritWith(BTreeMap<String, String>),
    /// Inherit the engine's ambient environment verbatim (including any
    /// non-UTF-8 keys and values) and overlay the specified lossless entries.
    InheritOverlay(BTreeMap<OsString, OsString>),
    Exactly(BTreeMap<String, String>),
    /// Clear the ambient environment and populate exact lossless entries.
    ExactlyOs(BTreeMap<OsString, OsString>),
}

impl SpawnEnv {
    pub(super) fn apply(&self, builder: &mut Command) {
        match self {
            SpawnEnv::Inherit => {}
            SpawnEnv::InheritWith(overlay) => {
                builder.envs(overlay);
            }
            SpawnEnv::InheritOverlay(overrides) => {
                builder.envs(overrides);
            }
            SpawnEnv::Exactly(table) => {
                builder.env_clear().envs(table);
            }
            SpawnEnv::ExactlyOs(table) => {
                builder.env_clear().envs(table);
            }
        }
    }
}
