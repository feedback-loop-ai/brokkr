//! Pre-launch harness major-version check (#1240; decision 0149;
//! decision 0071 ruling 5).
//!
//! One check shared by every model harness driver: reads the sealed adapter
//! record's distinct `measured_on.version` values from the serving inputs,
//! asks the installed binary for its version through the per-launch cached
//! bounded probe ([`crate::adapters::spawn::observed_version_in`]), and
//! refuses the launch before any session process spawns when the shared
//! [`assess_harness_versions`] rule answers
//! [`VersionCompatibility::Incompatible`].

use std::{collections::BTreeMap, ffi::OsString, os::fd::BorrowedFd, path::Path};

use brokkr_protocol::process::MonoInstant;

use serde_json::Value;

use super::secret_mask::AttemptSecrets;
use super::{DriverError, HarnessDriver, LaunchContext};
use crate::adapter_data::{assess_harness_versions, VersionCompatibility};
use crate::adapters::{mcp, spawn, stderr::StderrEnd};
use crate::secret;

/// The executable, working directory and environment for one launch's bounded
/// `--version` probe: the same binary and environment the session will run.
pub(crate) enum VersionProbeTarget<'a> {
    Inherited {
        bin: &'a str,
        workdir: &'a str,
        env: Vec<(&'a str, &'a str)>,
        args: &'a [String],
    },
    Clean {
        bin: &'a str,
        workdir: &'a Path,
        env: &'a BTreeMap<String, OsString>,
        args: &'a [&'a str],
        attempt_deadline: Option<MonoInstant>,
    },
    Isolated {
        bin: &'a str,
        workdir: &'a Path,
        env: &'a BTreeMap<String, OsString>,
        hints: spawn::Hints,
        inherit: Option<BorrowedFd<'a>>,
    },
}

enum ProbeOutcome {
    Inherited(Option<String>),
    Clean(spawn::CleanVersionProbe),
}

impl<'a> VersionProbeTarget<'a> {
    /// The isolated environment probe a driver with a private staged home uses.
    pub(crate) fn isolated_env(
        bin: &'a str,
        workdir: &'a Path,
        env: &'a BTreeMap<String, OsString>,
    ) -> Self {
        Self::Isolated {
            bin,
            workdir,
            env,
            hints: spawn::Hints::Apply,
            inherit: None,
        }
    }

    /// Target for harnesses that add no driver-staged environment variables
    /// beyond the seat's working directory and bound secrets (`claude`,
    /// `lanetally`, `codex`, `qoder`).
    pub(crate) fn in_workdir(bin: &'a str, workdir: &'a str) -> Self {
        Self::Inherited {
            bin,
            workdir,
            env: Vec::new(),
            args: &[],
        }
    }

    pub(crate) fn observed(&self, bindings: &[secret::BoundSecret]) -> Option<String> {
        match self.probe_with(bindings, spawn::observed_version_clean) {
            ProbeOutcome::Inherited(version) => version,
            ProbeOutcome::Clean(probe) => probe.version(),
        }
    }

    fn probe_with(
        &self,
        bindings: &[secret::BoundSecret],
        probe_clean: spawn::CleanVersionProbeFn,
    ) -> ProbeOutcome {
        match self {
            Self::Inherited {
                bin,
                workdir,
                env,
                args,
            } => {
                let command = super::ArgvBuilder::new(*bin)
                    .arg("--version")
                    .args(args.iter().cloned())
                    .build();
                ProbeOutcome::Inherited(spawn::observed_version_in(
                    &command, workdir, env, bindings,
                ))
            }
            Self::Clean {
                bin,
                workdir,
                env,
                args,
                attempt_deadline,
            } => {
                let command = super::ArgvBuilder::new(*bin)
                    .arg("--version")
                    .args(args.iter().copied())
                    .build();
                ProbeOutcome::Clean(probe_clean(
                    &command,
                    workdir,
                    env,
                    bindings,
                    *attempt_deadline,
                ))
            }
            Self::Isolated {
                bin,
                workdir,
                env,
                hints,
                inherit,
            } => {
                let command = [bin.to_string(), "--version".to_owned()];
                ProbeOutcome::Inherited(spawn::observed_version_isolated(
                    &command, workdir, env, bindings, *hints, *inherit,
                ))
            }
        }
    }
}

/// Check the installed harness version against the distinct measured versions
/// sealed in `input`'s serving plan (#1240).
///
/// - A probe start (`probe == true`, as `brokkr system probe harness` uses) is
///   never refused so re-measuring a new major version stays possible.
/// - The shared probe also supplies the version for kept-session qualification.
///   Without either a sealed measurement or qualification, no probe runs.
/// - When [`assess_harness_versions`] answers
///   [`VersionCompatibility::Incompatible`], the launch is refused before any
///   session spawns, naming the harness, the installed version and the
///   incompatible measured versions, masked through `bindings`.
/// - Every other answer (`Same`, `Compatible`, `CannotCompare`, or an
///   unreadable `--version` answer) lets the launch proceed unchanged.
pub(crate) fn check_launch_version(
    harness: &'static str,
    target: Option<&VersionProbeTarget<'_>>,
    input: &Value,
    probe: bool,
    bindings: &[secret::BoundSecret],
    qualifies_rejoin: bool,
) -> Result<Option<String>, DriverError> {
    check_launch_version_with(
        harness,
        target,
        input,
        probe,
        bindings,
        qualifies_rejoin,
        spawn::observed_version_clean,
    )
}

enum MaskSource<'a> {
    Static(&'a [secret::BoundSecret]),
    Live {
        secrets: &'a AttemptSecrets,
        verify: &'a dyn Fn() -> Result<(), DriverError>,
    },
}

impl MaskSource<'_> {
    fn probe(
        &self,
        target: &VersionProbeTarget<'_>,
        probe_clean: spawn::CleanVersionProbeFn,
    ) -> Result<ProbeOutcome, DriverError> {
        Ok(match self {
            Self::Static(bindings) => target.probe_with(bindings, probe_clean),
            Self::Live { secrets, verify } => {
                // Use the driver's typed refusal and the exact mask it verified.
                verify()?;
                target.probe_with(&secrets.bindings(), probe_clean)
            }
        })
    }

    fn mask_text(&self, text: &str) -> String {
        match self {
            Self::Static(bindings) => secret::mask_projected(text, bindings),
            Self::Live { secrets, .. } => secret::mask_projected(text, &secrets.current()),
        }
    }

    fn mask_opencode(&self, err: crate::adapters::opencode::TurnError) -> DriverError {
        match self {
            Self::Static(bindings) => super::opencode::masked_turn(err, bindings),
            Self::Live { secrets, .. } => super::opencode::masked_turn(err, &secrets.current()),
        }
    }
}

struct LaunchVersionRequest<'a> {
    harness: &'static str,
    target: Option<&'a VersionProbeTarget<'a>>,
    input: &'a Value,
    probe: bool,
    qualifies_rejoin: bool,
    probe_clean: spawn::CleanVersionProbeFn,
}

pub(crate) fn check_launch_version_with(
    harness: &'static str,
    target: Option<&VersionProbeTarget<'_>>,
    input: &Value,
    probe: bool,
    bindings: &[secret::BoundSecret],
    qualifies_rejoin: bool,
    probe_clean: spawn::CleanVersionProbeFn,
) -> Result<Option<String>, DriverError> {
    check_launch_version_core(
        &LaunchVersionRequest {
            harness,
            target,
            input,
            probe,
            qualifies_rejoin,
            probe_clean,
        },
        MaskSource::Static(bindings),
    )
}

/// [`check_launch_version`] using the attempt's live unified masked set so
/// staged file-backed credentials (such as pi's Ultra entry) join the version
/// refusal mask from before the probe runs (decision 0166).
pub(crate) fn check_launch_version_with_secrets(
    driver: &impl HarnessDriver,
    target: Option<&VersionProbeTarget<'_>>,
    ctx: &LaunchContext<'_>,
    probe: bool,
    qualifies_rejoin: bool,
    probe_clean: spawn::CleanVersionProbeFn,
) -> Result<Option<String>, DriverError> {
    check_launch_version_core(
        &LaunchVersionRequest {
            harness: driver.provider_name(),
            target,
            input: ctx.input,
            probe,
            qualifies_rejoin,
            probe_clean,
        },
        MaskSource::Live {
            secrets: &ctx.secrets,
            verify: &|| driver.verify_staged(ctx),
        },
    )
}

fn check_launch_version_core(
    req: &LaunchVersionRequest<'_>,
    source: MaskSource<'_>,
) -> Result<Option<String>, DriverError> {
    if req.probe {
        // Probe starts (`EngineMessage::Start { probe: Some(_), .. }`, as
        // `brokkr probe harness` uses) are never refused by this check so
        // re-measuring a new major version stays possible.
        return Ok(None);
    }
    let Some(target) = req.target else {
        return Ok(None);
    };
    let edge = mcp::Edge::new(req.input);
    let measured = edge
        .sealed()
        .and_then(|res| res.as_ref().ok())
        .map(|sealed| sealed.isolation.measured_versions.as_slice())
        .unwrap_or_default();
    if measured.is_empty() && !req.qualifies_rejoin {
        return Ok(None);
    }
    let observed = match source.probe(target, req.probe_clean)? {
        ProbeOutcome::Inherited(version) => version,
        ProbeOutcome::Clean(spawn::CleanVersionProbe::NotSpawned) => None,
        ProbeOutcome::Clean(spawn::CleanVersionProbe::StderrCaptureFailed(err)) => {
            return Err(DriverError::OpencodeVersionStderrCapture(err));
        }
        ProbeOutcome::Clean(spawn::CleanVersionProbe::Halted(reason)) => {
            return Err(DriverError::OpencodeVersionProbeHalted(reason));
        }
        ProbeOutcome::Clean(spawn::CleanVersionProbe::Spawned { version, stderr }) => {
            crate::adapters::opencode::check_logs(stderr.bytes(), false)
                .map_err(|err| source.mask_opencode(err))?;
            if !matches!(stderr.end(), StderrEnd::Eof) {
                return Err(DriverError::OpencodeVersionStderr);
            }
            version
        }
    };
    let Some(observed) = observed else {
        return Ok(None);
    };
    let (verdict, incompatible) =
        assess_harness_versions(&observed, measured.iter().map(String::as_str));
    if verdict == VersionCompatibility::Incompatible {
        return Err(DriverError::IncompatibleHarnessVersion {
            harness: req.harness,
            observed: source.mask_text(&observed),
            measured: source.mask_text(&incompatible.join(", ")),
        });
    }
    Ok(Some(observed))
}

#[cfg(test)]
mod tests;
