//! Unprivileged outer-container execution for `brokkr hands serve` and
//! `brokkr hands exec` (proposed decision 0142; #1570).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Context;
use brokkr_hands::hands::{
    self, ContainerHandsPolicy, EnvAllowlist, HandsBoundary, HandsSpec, NetworkIsolation, Sealed,
    ALLOW_ENV_OPTION, ALLOW_SHARED_STORE_OPTION, ALLOW_UNISOLATED_BINDS_OPTION, ATTEST_HOST_OPTION,
    BOUNDARY_OPTION, NETWORK_ISOLATED_OPTION, SCRATCH_ROOT_OPTION,
};
use clap::Args;

use crate::Exit;

/// Shared CLI flags selecting the unprivileged outer-container execution
/// profile on `brokkr hands serve` and `brokkr hands exec` (#1570).
#[derive(Args, Debug, Default)]
pub struct ContainerArgs {
    /// Hands execution boundary: `namespace` (default, bwrap) or `container`.
    #[arg(long = BOUNDARY_OPTION, default_value = "namespace")]
    pub(super) boundary: HandsBoundary,
    /// Comma-separated bounded proxy/harness-home env allowlist (container mode only).
    #[arg(long = ALLOW_ENV_OPTION)]
    pub(super) allow_env: Option<String>,
    /// Explicit scratch root for container session homes/tmps (e.g. `.brokkr/work/sessions`).
    #[arg(long = SCRATCH_ROOT_OPTION)]
    pub(super) scratch_root: Option<PathBuf>,
    /// Explicit attestation that this host runs inside an isolated outer container (container mode only).
    #[arg(long = ATTEST_HOST_OPTION, default_value_t = false)]
    pub(super) attest_host: bool,
    /// Explicit attestation that the outer container isolates declared extra `hands.binds` (container mode only).
    #[arg(long = ALLOW_UNISOLATED_BINDS_OPTION, default_value_t = false)]
    pub(super) allow_unisolated_binds: bool,
    /// Network and shared-store attestation flags (container mode only).
    #[command(flatten)]
    isolation: ContainerIsolationArgs,
}

/// Network and shared-store attestation flags flattened onto [`ContainerArgs`].
#[derive(Args, Debug, Default)]
struct ContainerIsolationArgs {
    /// Explicit attestation that the outer container isolates outbound network egress (container mode only).
    #[arg(long = NETWORK_ISOLATED_OPTION, default_value_t = false)]
    network_isolated: bool,
    /// Explicit opt-in allowing shared secrets-store reach under container mode.
    #[arg(long = ALLOW_SHARED_STORE_OPTION, default_value_t = false)]
    allow_shared_store: bool,
}

impl ContainerArgs {
    pub(super) fn policy(&self) -> ContainerHandsPolicy {
        ContainerHandsPolicy {
            attest_outer_container: self.attest_host,
            allow_unisolated_binds: self.allow_unisolated_binds,
            network: NetworkIsolation::from_attested(self.isolation.network_isolated),
            allow_shared_store_reach: self.isolation.allow_shared_store,
        }
    }

    pub(super) fn validate_for_boundary(&self) -> anyhow::Result<EnvAllowlist> {
        if self.boundary == HandsBoundary::Namespace {
            if self.allow_env.is_some() {
                return Err(anyhow::Error::msg(
                    "--allow-env is only admitted under --boundary container",
                ));
            }
            if self.attest_host
                || self.allow_unisolated_binds
                || self.isolation.network_isolated
                || self.isolation.allow_shared_store
            {
                return Err(anyhow::Error::msg(
                    "container attestation flags are only admitted under --boundary container",
                ));
            }
            return Ok(EnvAllowlist::default());
        }
        match self.allow_env.as_deref() {
            None => Ok(EnvAllowlist::default()),
            Some(csv) => EnvAllowlist::parse_csv(csv).map_err(anyhow::Error::msg),
        }
    }
}

/// Create a per-invocation session scratch directory under `scratch_root`
/// (e.g. `<workdir>/.brokkr/work/sessions`) when supplied, or under the
/// system temporary directory otherwise.
fn session_dir(prefix: &str, scratch_root: Option<&Path>) -> anyhow::Result<tempfile::TempDir> {
    let base = match scratch_root {
        Some(root) => {
            std::fs::create_dir_all(root).context("hands container scratch")?;
            root.to_path_buf()
        }
        None => std::env::temp_dir(),
    };
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(&base)
        .context("hands container session")
}

/// Serve `mcp__brokkr__workspace` under the unprivileged outer-container
/// boundary (no nested `bwrap` required), enforcing outer-container host,
/// binds, and secrets-store reach rules (proposed decision 0142 rulings 2 and 3).
pub(super) fn serve_container(
    workdir: &Path,
    artifacts: &Path,
    spec: &HandsSpec,
    sealed: &Sealed,
    allowlist: EnvAllowlist,
    policy: ContainerHandsPolicy,
    scratch_root: Option<&Path>,
) -> anyhow::Result<ExitCode> {
    hands::validate_container_hands(spec, sealed, policy).map_err(anyhow::Error::msg)?;
    let dir = session_dir("brokkr-container-serve-", scratch_root)?;
    let session_path: PathBuf = dir.path().to_path_buf();
    let stdin = std::io::stdin();
    let (input, output) = (stdin.lock(), std::io::stdout());
    let run: &hands::Executor = &move |spec, work, _, _, command, timeout| {
        hands::execute_container(spec, work, &session_path, &allowlist, command, timeout)
    };
    hands::serve(input, output, workdir, artifacts, dir.path(), spec, run)?;
    Ok(Exit::Completed.into())
}

/// Run one command whole under the unprivileged outer-container boundary with
/// stdio inherited (no nested `bwrap` required), enforcing outer-container host,
/// binds, and secrets-store reach rules (proposed decision 0142 rulings 2 and 3).
pub(super) fn exec_container(
    workdir: &Path,
    spec: &HandsSpec,
    sealed: &Sealed,
    allowlist: &EnvAllowlist,
    policy: ContainerHandsPolicy,
    scratch_root: Option<&Path>,
    command: &[String],
) -> anyhow::Result<ExitCode> {
    hands::validate_container_hands(spec, sealed, policy).map_err(anyhow::Error::msg)?;
    let dir = session_dir("brokkr-container-exec-", scratch_root)?;
    let code = hands::run_container(spec, workdir, dir.path(), allowlist, command)
        .map_err(anyhow::Error::msg)?;
    Ok(Exit::of_box(code).into())
}

#[cfg(test)]
mod tests;
