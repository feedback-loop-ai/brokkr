//! Whether the installed harness may rejoin an offered root, decided once per
//! invocation (decision 0056 ruling 5).

use super::{spawn, ResumeGate};
use crate::adapter_data::{ResumeVersion, UnmeasuredResume};
use crate::secret::BoundSecret;

const UNVERIFIED: &str = "unverified-harness";

/// What this invocation observed about its own harness, and whether
/// that observation lets it rejoin.
pub(crate) struct Qualification {
    /// The version actually observed, recorded on a confirmed root so a
    /// later invocation has something to compare against. Absent where
    /// no probe ran or the probe answered nothing readable.
    pub(crate) observed: Option<String>,
    /// The bounded reason resume is off for this invocation, or `None`
    /// when it is on.
    pub(crate) refusal: Option<&'static str>,
    /// The versions a rejoin stands on where semver admits it and no
    /// measurement does.
    pub(crate) unmeasured: Option<UnmeasuredResume>,
}

impl Qualification {
    fn refused(observed: Option<String>, refusal: &'static str) -> Self {
        Self {
            observed,
            refusal: Some(refusal),
            unmeasured: None,
        }
    }
}

/// Qualify one invocation against its assessment and the installed CLI.
///
/// The probe runs only where the gate is already open, which is what
/// keeps an unmeasured shape's cold invocation spawning exactly what it
/// spawned before this ruling. The observed version and the one the
/// ORIGINATING root was opened under are judged by the shape's
/// [`crate::adapter_data::ResumePin`]: missing, unreadable or outside what the
/// shape declares disables resume.
pub(crate) fn qualify(
    gate: &ResumeGate,
    probe: &[String],
    originating: Option<&str>,
    (workdir, bindings): (&str, &[BoundSecret]),
) -> Qualification {
    let pin = match gate {
        ResumeGate::Disabled(reason) => return Qualification::refused(None, reason),
        ResumeGate::Enabled { pin } => pin,
    };
    let probe_dir = probe
        .first()
        .map_or(workdir, |bin| spawn::planning_probe_workdir(bin, workdir));
    let Some(observed) = spawn::observed_version_in(probe, probe_dir, &[], bindings) else {
        return Qualification::refused(None, UNVERIFIED);
    };
    let unmeasured = match pin.judge(&observed, originating) {
        ResumeVersion::Unverified => return Qualification::refused(Some(observed), UNVERIFIED),
        ResumeVersion::Measured => None,
        ResumeVersion::Compatible(versions) => Some(versions),
    };
    Qualification {
        observed: Some(observed),
        refusal: None,
        unmeasured,
    }
}
