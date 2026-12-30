//! Unprivileged outer-container execution for `brokkr hands` (#1570).
//!
//! Under `boundary: container`, the outer container already provides OS
//! isolation, so nested `bwrap` (`CAP_SYS_ADMIN` / `CLONE_NEWUSER`) is not
//! required. Every call still runs with a cleared environment (`env_clear`),
//! private per-call `HOME` and `TMPDIR`/`TMP`/`TEMP`, scoped git
//! `safe.directory=<exact_worktree_path>` (never `*`), and strictly bounded,
//! explicitly opted-in egress-proxy and harness-home variables harmonized with
//! `#1461` secret-egress rules.

use std::collections::BTreeMap;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use brokkr_protocol::hands_data::{
    is_harness_home_env, is_proxy_env, is_valid_harness_home_value, is_valid_proxy_value,
    EnvAllowlist, HandsBoundary, NetworkIsolation, Sealed,
};
use thiserror::Error;

use super::{
    call, environment, git, home_dir, io_context, unboxed_environment, Executed, HandsSpec,
};
use crate::secret::{DENYLIST, DENYLIST_PREFIXES};

/// Container cgroup markers inspected in `/proc/1/cgroup` when detecting an
/// outer container runtime (decision 0142 ruling 2).
const CGROUP_MARKERS: [&str; 7] = [
    "docker",
    "containerd",
    "kubepods",
    "lxc",
    "libpod",
    "podman",
    "crio",
];

/// Explicit operator opt-ins governing `boundary: container` hands admission
/// (decision 0142 rulings 2 and 3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ContainerHandsPolicy {
    pub attest_outer_container: bool,
    pub allow_unisolated_binds: bool,
    pub network: NetworkIsolation,
    pub allow_shared_store_reach: bool,
}

/// Refusal when `boundary: container` cannot honor a seat's `HandsSpec` or
/// sealed reach without explicit operator attestation (decision 0142
/// rulings 2 and 3; decision 0071 ruling 8).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ContainerHandsError {
    #[error(
        "the `container` boundary requires running inside a detected outer container \
         (or explicit \"attest_outer_container\": true in container.json / --attest-host); \
         refusing on an unverified host rather than silently dropping isolation \
         (decision 0142 ruling 2)"
    )]
    UnverifiedHost,
    #[error(
        "the `container` boundary builds no network namespace and cannot enforce \
         `hands.network: false` from container presence alone; declare \
         \"network_isolated\": true in container.json (or --network-isolated) only \
         when the outer container isolates outbound network egress \
         (decision 0142 ruling 3)"
    )]
    UnisolatedNetwork,
    #[error("hands.egress requires the namespace boundary")]
    Egress,
    #[error(
        "the `container` boundary builds no mount namespace and cannot enforce {count} extra \
         `hands.binds` mount(s) or mask(s); declare \"allow_unisolated_binds\": true in \
         container.json (or --allow-unisolated-binds) only when the outer container isolates \
         and masks those paths (decision 0142 ruling 3)"
    )]
    UnisolatedBinds { count: usize },
    #[error(
        "the `container` boundary builds no mount namespace and cannot hide the non-empty or \
         uninspectable secrets store at {}; declare \"allow_shared_store_reach\": true in \
         container.json (or --allow-shared-store) only when the outer container isolates it \
         (decision 0142 ruling 3)",
        path.display()
    )]
    ExposedSecretsStore { path: PathBuf },
}

/// Detect whether the current host environment carries standard outer-container
/// runtime markers (`/.dockerenv`, `/run/.containerenv`, container cgroup in
/// `/proc/1/cgroup`, or non-empty `container` / `KUBERNETES_SERVICE_HOST` env).
pub fn detect_outer_container() -> Option<&'static str> {
    let dockerenv = Path::new("/.dockerenv").exists();
    let containerenv = Path::new("/run/.containerenv").exists();
    let cgroup = std::fs::read_to_string("/proc/1/cgroup").ok();
    let container_env = std::env::var("container").ok();
    let kube_host = std::env::var("KUBERNETES_SERVICE_HOST").ok();
    detect_outer_container_in(
        dockerenv,
        containerenv,
        cgroup.as_deref(),
        container_env.as_deref(),
        kube_host.as_deref(),
    )
}

/// Pure detection core behind [`detect_outer_container`] so callers and tests
/// can exercise every marker without mutating host files or environment.
pub(crate) fn detect_outer_container_in(
    dockerenv: bool,
    containerenv: bool,
    cgroup: Option<&str>,
    container_env: Option<&str>,
    kube_host: Option<&str>,
) -> Option<&'static str> {
    if dockerenv {
        return Some("docker (/.dockerenv)");
    }
    if containerenv {
        return Some("container (/run/.containerenv)");
    }
    if let Some(text) = cgroup {
        let lower = text.to_ascii_lowercase();
        if CGROUP_MARKERS.iter().any(|marker| lower.contains(marker)) {
            return Some("container cgroup (/proc/1/cgroup)");
        }
    }
    if container_env.is_some_and(|val| !val.trim().is_empty()) {
        return Some("container environment marker");
    }
    if kube_host.is_some_and(|val| !val.trim().is_empty()) {
        return Some("kubernetes environment marker");
    }
    None
}

/// Whether `path` exposes non-empty or uninspectable secret-store bytes on the
/// shared container filesystem. Absent or empty (0-byte) regular files carry
/// no secret bytes to expose.
fn store_exposes_secrets(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Ok(meta) if meta.file_type().is_file() && meta.len() == 0 => false,
        _ => true,
    }
}

/// Enforce decision 0142 rulings 2 and 3 before serving or executing
/// hands under `boundary: container` so `HandsSpec.network: false`,
/// `HandsSpec.binds`, and `Sealed.store` are never silently dropped.
pub fn validate_container_hands(
    spec: &HandsSpec,
    sealed: &Sealed,
    policy: ContainerHandsPolicy,
) -> Result<(), ContainerHandsError> {
    validate_container_hands_in(spec, sealed, policy, detect_outer_container().is_some())
}

/// [`validate_container_hands`] with an explicit `outer_container_detected`
/// boolean seam for deterministic tests.
pub(crate) fn validate_container_hands_in(
    spec: &HandsSpec,
    sealed: &Sealed,
    policy: ContainerHandsPolicy,
    outer_container_detected: bool,
) -> Result<(), ContainerHandsError> {
    if spec.egress.is_some() {
        return Err(ContainerHandsError::Egress);
    }
    if !outer_container_detected && !policy.attest_outer_container {
        return Err(ContainerHandsError::UnverifiedHost);
    }
    if !spec.network && !policy.network.is_isolated() {
        return Err(ContainerHandsError::UnisolatedNetwork);
    }
    if !spec.binds.is_empty() && !policy.allow_unisolated_binds {
        return Err(ContainerHandsError::UnisolatedBinds {
            count: spec.binds.len(),
        });
    }
    if let Some(store) = sealed.store() {
        validate_container_store(store.place(), policy.allow_shared_store_reach)?;
    }
    Ok(())
}

/// Apply the container's shared-store rule at both Codex and hands dispatch.
pub fn validate_container_store(
    place: &Path,
    allow_shared_store_reach: bool,
) -> Result<(), ContainerHandsError> {
    if !allow_shared_store_reach && store_exposes_secrets(place) {
        return Err(ContainerHandsError::ExposedSecretsStore {
            path: place.to_path_buf(),
        });
    }
    Ok(())
}

/// Parameter object for [`container_environment`] (decision 0071 ruling 10).
pub struct ContainerEnvInput<'a> {
    pub engine_env: &'a BTreeMap<String, String>,
    pub home: &'a Path,
    pub spec: &'a HandsSpec,
    pub identity: &'a [(String, String)],
    pub workdir: &'a Path,
    pub private_home: &'a Path,
    pub private_tmp: &'a Path,
    pub allowlist: &'a EnvAllowlist,
    pub bound_secret_names: &'a [String],
}

/// Whether `name` is reserved by `#1461` secret/loader denylists or already
/// bound as a sealed secret on the seat.
fn is_forbidden_forward(name: &str, bound_secret_names: &[String]) -> bool {
    DENYLIST.contains(&name)
        || DENYLIST_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
        || bound_secret_names.iter().any(|bound| bound == name)
}

/// Build the scrubbed container-mode child environment:
/// - starts from the empty-table [`unboxed_environment`] base (private `HOME`,
///   private `TMPDIR`/`TMP`/`TEMP`, safe toolchain homes, no host credentials);
/// - extends `GIT_CONFIG_PARAMETERS` with a strictly scoped
///   `'safe.directory'='<exact_worktree_path>'` (never `*`);
/// - forwards ONLY explicitly opted-in bounded proxy or harness-home variables
///   from `allowlist`, harmonized with `#1461` denylist & bound-secret rules.
pub fn container_environment(input: &ContainerEnvInput<'_>) -> BTreeMap<String, String> {
    let mut table = unboxed_environment(
        input.engine_env,
        input.home,
        input.spec,
        input.identity,
        input.private_home,
        input.private_tmp,
    );
    let (git_key, git_val) = environment::seat_git_environment_for(input.workdir);
    table.insert(git_key.to_string(), git_val);
    forward_allowlisted(
        &mut table,
        input.engine_env,
        input.allowlist,
        input.bound_secret_names,
    );
    table
}

fn forward_allowlisted(
    table: &mut BTreeMap<String, String>,
    engine_env: &BTreeMap<String, String>,
    allowlist: &EnvAllowlist,
    bound_secret_names: &[String],
) {
    for name in &allowlist.proxy {
        if !is_proxy_env(name) || is_forbidden_forward(name, bound_secret_names) {
            continue;
        }
        if let Some(value) = engine_env.get(name).filter(|val| is_valid_proxy_value(val)) {
            table.insert(name.clone(), value.clone());
        }
    }
    for name in &allowlist.harness_homes {
        if !is_harness_home_env(name) || is_forbidden_forward(name, bound_secret_names) {
            continue;
        }
        if let Some(value) = engine_env
            .get(name)
            .filter(|val| is_valid_harness_home_value(val))
        {
            table.insert(name.clone(), value.clone());
        }
    }
}

/// Prepare a private per-call `home` and `tmp` directory inside `session_dir`
/// along with its scrubbed container environment. The temporary directory is
/// removed automatically when the returned guard drops.
fn prepare_call(
    spec: &HandsSpec,
    workdir: &Path,
    session_dir: &Path,
    allowlist: &EnvAllowlist,
) -> Result<(tempfile::TempDir, BTreeMap<String, String>), String> {
    io_context(std::fs::create_dir_all(session_dir), "container session")?;
    let made = tempfile::Builder::new()
        .prefix("container-call-")
        .tempdir_in(session_dir);
    let call_dir = io_context(made, "container scratch")?;
    let private_home = call_dir.path().join("home");
    let private_tmp = call_dir.path().join("tmp");
    io_context(std::fs::create_dir_all(&private_home), "container home")?;
    io_context(std::fs::create_dir_all(&private_tmp), "container tmp")?;
    let engine_env: BTreeMap<String, String> = std::env::vars().collect();
    let home = home_dir(&engine_env);
    let identity = git::git_identity_for(workdir, HandsBoundary::Container)
        .map_err(|error| format!("container: {error}"))?;
    let env = container_environment(&ContainerEnvInput {
        engine_env: &engine_env,
        home: &home,
        spec,
        identity: &identity,
        workdir,
        private_home: &private_home,
        private_tmp: &private_tmp,
        allowlist,
        bound_secret_names: &[],
    });
    Ok((call_dir, env))
}

/// Run one `bash -lc <command>` under the unprivileged container profile
/// (no nested `bwrap`), bounded in time and output, with a scrubbed environment
/// and scoped git `safe.directory`.
pub fn execute_container(
    spec: &HandsSpec,
    workdir: &Path,
    session_dir: &Path,
    allowlist: &EnvAllowlist,
    command: &str,
    timeout: Duration,
) -> Result<Executed, String> {
    let (_call_dir, env) = prepare_call(spec, workdir, session_dir, allowlist)?;
    let mut cmd = Command::new("/bin/bash");
    cmd.args(["-lc", command])
        .current_dir(workdir)
        .env_clear()
        .envs(&env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let spawned = crate::process::spawned::spawn(&mut cmd);
    let child = io_context(spawned, "could not spawn container bash")?;
    call::wait_bounded_group(child, timeout)
}

/// Run one whole command under the unprivileged container profile with stdio
/// inherited (no nested `bwrap`), returning its exit code.
pub fn run_container(
    spec: &HandsSpec,
    workdir: &Path,
    session_dir: &Path,
    allowlist: &EnvAllowlist,
    command: &[String],
) -> Result<i32, String> {
    let Some((program, args)) = command.split_first() else {
        return Err("hands container exec requires a command".to_string());
    };
    let (_call_dir, env) = prepare_call(spec, workdir, session_dir, allowlist)?;
    let mut cmd = Command::new(program);
    cmd.args(args).current_dir(workdir).env_clear().envs(&env);
    let ran = crate::process::spawned::status(&mut cmd);
    let status = io_context(ran, "could not spawn container command")?;
    Ok(status.code().unwrap_or(-1))
}

#[cfg(test)]
mod tests;
