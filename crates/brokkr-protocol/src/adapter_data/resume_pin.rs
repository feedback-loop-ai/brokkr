//! Which harness versions may rejoin a session under one resume shape
//! (decision 0056 ruling 5 and its addendum of 2026-12-23; #1240).
//!
//! The one rule both the shared driver qualifier and the `agy` planner ask,
//! so the exact match and the semver range are written once (decision 0071
//! ruling 5).

use std::fmt;

/// A resume shape's measured identity, as the version check reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumePin {
    /// The version the shape's measurement applies to.
    pub applies_to: String,
    /// Whether the shape declares that a later release of the same major
    /// version may rejoin too. It promises nothing for major `0`, a
    /// prerelease or a version that is not a plain `major.minor.patch`.
    pub semver_compatible: bool,
}

/// What a [`ResumePin`] says about one rejoin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumeVersion {
    /// The installed CLI is the measured version, and so is the one the root
    /// was opened under where the offer names it.
    Measured,
    /// Both versions are inside the declared semver range, and at least one
    /// of them was never measured.
    Compatible(UnmeasuredResume),
    /// A version is outside the range, unreadable or missing.
    Unverified,
}

/// The versions of a rejoin that stands on semver and not on a measurement.
/// Its text is the note the journal carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmeasuredResume {
    observed: String,
    applies_to: String,
    originating: String,
}

impl fmt::Display for UnmeasuredResume {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "unmeasured harness {} (measured {}, root {})",
            self.observed, self.applies_to, self.originating
        )
    }
}

impl ResumePin {
    /// Judge a rejoin of a root opened under `originating` by a CLI that
    /// reports `observed`. An offer that names no opening version is taken
    /// only by the measured version itself, since nothing places its root in
    /// the range.
    pub fn judge(&self, observed: &str, originating: Option<&str>) -> ResumeVersion {
        let measured = observed == self.applies_to;
        let Some(originating) = originating else {
            return match measured {
                true => ResumeVersion::Measured,
                false => ResumeVersion::Unverified,
            };
        };
        if measured && originating == observed {
            return ResumeVersion::Measured;
        }
        if !self.admits(observed) || !self.admits(originating) {
            return ResumeVersion::Unverified;
        }
        ResumeVersion::Compatible(UnmeasuredResume {
            observed: observed.to_string(),
            applies_to: self.applies_to.clone(),
            originating: originating.to_string(),
        })
    }

    fn admits(&self, version: &str) -> bool {
        version == self.applies_to
            || (self.semver_compatible && same_major_or_later(version, &self.applies_to))
    }
}

/// Whether `version` is a release of `measured`'s major version, 1 or above,
/// and no older than it.
fn same_major_or_later(version: &str, measured: &str) -> bool {
    match (stable_release(version), stable_release(measured)) {
        (Some(version), Some(measured)) => version[0] == measured[0] && version >= measured,
        _ => false,
    }
}

/// `version` as `[major, minor, patch]` where semver promises compatibility
/// for it: exactly three numbers as semver writes them, the first not zero,
/// and no prerelease or build suffix.
fn stable_release(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.split('.').map(release_number);
    let release = [parts.next()??, parts.next()??, parts.next()??];
    (parts.next().is_none() && release[0] > 0).then_some(release)
}

fn release_number(part: &str) -> Option<u64> {
    let canonical = part == "0" || !part.starts_with('0');
    (canonical && part.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| part.parse().ok())
        .flatten()
}

#[cfg(test)]
mod tests;
