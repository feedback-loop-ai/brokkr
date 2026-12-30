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
        || (Some(name) != key && brokkr_core::egress::displaces_harness_config(name))
        || (env.contains_key(name) && Some(name) != key)
}
