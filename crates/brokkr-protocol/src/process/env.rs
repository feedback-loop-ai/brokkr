//! The environment a driver process starts in.

use std::collections::BTreeMap;
use std::process::Command;

/// The environment a driver starts in. `Inherit` is the engine's own
/// environment — model sites without per-seat environment overlays, because
/// their harness needs the operator's keys, and every driver before this enum
/// existed. `InheritWith` (#1572) inherits the engine's own environment and
/// overlays explicit key-value pairs (such as per-seat `BROKKR_MAX_CPUS` and
/// bounded concurrency hints for non-exec model seats under `harness` or
/// `open`) without clearing operator credentials, preserving the model-site
/// inheritance rule while enforcing per-seat CPU caps. `Exactly` (decision
/// 0046 ruling 4; design DD18) is a composed table and nothing else: an unboxed
/// exec dispatch under `harness` or `open` starts from an empty environment
/// holding the box's own allow-list, so the credentials the environment
/// carried never reach the script. A named enum rather than an `Option`,
/// because a `None` at a spawn site would read as *no environment*, the
/// opposite of inheriting the engine's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnEnv {
    Inherit,
    InheritWith(BTreeMap<String, String>),
    Exactly(BTreeMap<String, String>),
}

impl SpawnEnv {
    pub(super) fn apply(&self, builder: &mut Command) {
        match self {
            SpawnEnv::Inherit => {}
            SpawnEnv::InheritWith(overlay) => {
                builder.envs(overlay);
            }
            SpawnEnv::Exactly(table) => {
                builder.env_clear().envs(table);
            }
        }
    }
}
