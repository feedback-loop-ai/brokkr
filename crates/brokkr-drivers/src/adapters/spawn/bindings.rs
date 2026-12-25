//! Config-variable displacement guards for clean harness spawns
//! (decision 0012 layer 3; decision 0071 ruling 5).

use std::collections::BTreeMap;
use std::ffi::OsString;

use crate::drivers::secret_mask::AttemptSecrets;
use crate::secret;

/// A declared secret binding refused because its name would displace an
/// engine-owned isolation or harness configuration variable (decision 0012
/// layer 3; decision 0071 ruling 5).
#[derive(Debug, thiserror::Error)]
#[error("{harness} cannot bind the configuration variable {name}")]
pub(crate) struct BindingConflict {
    harness: &'static str,
    name: String,
}

/// Measured harness credential and configuration variable names a clean spawn
/// must never accept from a seat declaration: each would displace the
/// harness's linked login or provider configuration (decision 0012 layer 3;
/// decision 0071 ruling 5). Muse Code 1.4.28 measured `META_API_KEY` (which
/// wins over the linked login), `CLAUDE_CONFIG_DIR`, `CODEX_HOME` and
/// `OTEL_EXPORTER_OTLP_ENDPOINT`; Grok Build 1.0.106 measured `XAI_API_KEY`;
/// Mistral Vibe 3.2.7 measured `MISTRAL_API_KEY` beside its staged OIDC tokens.
const DISPLACING_CONFIG_NAMES: [&str; 6] = [
    "META_API_KEY",
    "XAI_API_KEY",
    "MISTRAL_API_KEY",
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "OTEL_EXPORTER_OTLP_ENDPOINT",
];

/// Measured provider credential prefixes with the same force: Muse Code
/// 1.4.28's record names `ANTHROPIC_*`, `OPENAI_*` and `OPENROUTER_*` keys and
/// base URLs.
const DISPLACING_CONFIG_PREFIXES: [&str; 3] = ["ANTHROPIC_", "OPENAI_", "OPENROUTER_"];

/// Whether declaring `name` would displace a harness credential or
/// configuration variable measured in its record.
fn displaces_config(name: &str) -> bool {
    DISPLACING_CONFIG_NAMES.contains(&name)
        || DISPLACING_CONFIG_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

/// Refuse a declared binding that would displace an engine-owned isolation or
/// harness configuration variable: an `XDG_*` base directory, a name under one
/// of the harness's configuration `prefixes`, a measured credential or
/// configuration variable the harness reads beside its linked login, or a key
/// already staged in the clean `env` other than `key` (the driver's own
/// declared auth name). Every harness whose spawn environment is engine-built
/// calls this from `pre_spawn_check` before its probe and turn.
pub(crate) fn refuse_config_bindings(
    harness: &'static str,
    bindings: &[secret::BoundSecret],
    env: &BTreeMap<String, OsString>,
    prefixes: &[&str],
    key: Option<&str>,
) -> Result<(), BindingConflict> {
    refuse_config_names(
        harness,
        bindings.iter().map(secret::BoundSecret::name),
        env,
        prefixes,
        key,
    )
}

/// [`refuse_config_bindings`] over declared binding names, so a driver's own
/// mask-only staged secrets never conflict with its fixed configuration.
fn refuse_config_names<'a>(
    harness: &'static str,
    names: impl IntoIterator<Item = &'a str>,
    env: &BTreeMap<String, OsString>,
    prefixes: &[&str],
    key: Option<&str>,
) -> Result<(), BindingConflict> {
    for name in names {
        if refuses_config_name(name, env, prefixes, key) {
            return Err(BindingConflict {
                harness,
                name: name.to_owned(),
            });
        }
    }
    Ok(())
}

/// Refuse a seat's own declared bindings beside the clean environment, using
/// the driver's own mask set before staged or observed secrets join it.
pub(crate) fn refuse_declared_bindings(
    harness: &'static str,
    secrets: &AttemptSecrets,
    env: &BTreeMap<String, OsString>,
    prefixes: &[&str],
) -> Result<(), BindingConflict> {
    let names = secrets.declared_names();
    refuse_config_names(
        harness,
        names.iter().map(String::as_str),
        env,
        prefixes,
        None,
    )
}

fn refuses_config_name(
    name: &str,
    env: &BTreeMap<String, OsString>,
    prefixes: &[&str],
    key: Option<&str>,
) -> bool {
    name.starts_with("XDG_")
        || prefixes.iter().any(|prefix| name.starts_with(*prefix))
        || (Some(name) != key && displaces_config(name))
        || (env.contains_key(name) && Some(name) != key)
}
