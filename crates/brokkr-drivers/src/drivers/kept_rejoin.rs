//! The measured offer and version checks shared by kept-session drivers.

use std::{error::Error as StdError, path::PathBuf};

use brokkr_protocol::{DeclaredTranscriptKind, InvalidDeclaredRootSessionKind};
use serde_json::{Map, Value};
use thiserror::Error;

use brokkr_protocol::adapter_data::AdapterKind;

use crate::adapters::resume_gate::{resume_gate, standing_markers, ResumeGate};
use crate::adapters::row::Ident;
use crate::adapters::step::{Emitted, Step};
use crate::adapters::{originating_harness_version, probe, LaunchHold, LaunchPlan, RootSession};
use crate::secret::BoundSecret;
use crate::transcript::Transcript;

#[derive(Debug, Error)]
pub(crate) enum Decline {
    #[error("{}", self.token())]
    Unsupported,
    #[error("{}", self.token())]
    Restrictions,
    #[error("{}", self.token())]
    Version,
    #[error("{}", self.token())]
    Gate(&'static str),
    #[error("{}", self.token())]
    MissingHome,
    #[error("{token}: {0}", token = self.token())]
    InstanceChanged(#[source] Box<dyn StdError + Send + Sync>),
    #[error("{}: kept directory '{}' differs from attempt working directory '{}'", self.token(), .kept.display(), .attempt.display())]
    Directory { kept: PathBuf, attempt: PathBuf },
}

impl Decline {
    pub(crate) fn instance_changed(error: impl StdError + Send + Sync + 'static) -> Self {
        Self::InstanceChanged(Box::new(error))
    }

    pub(crate) fn token(&self) -> &'static str {
        match self {
            Self::Unsupported => "unsupported-resume",
            Self::Restrictions => "restrictions-unavailable",
            Self::Version => "unverified-harness",
            Self::Gate(token) => token,
            Self::MissingHome | Self::InstanceChanged(_) | Self::Directory { .. } => {
                "instance-changed"
            }
        }
    }
}

pub(crate) struct Rule {
    pub(crate) kind: DeclaredTranscriptKind,
    pub(crate) standing: ((&'static str, &'static str), &'static str),
    pub(crate) standings: &'static [((&'static str, &'static str), &'static str)],
    pub(crate) version: &'static str,
}

impl Rule {
    pub(crate) const fn kept(
        driver: AdapterKind,
        kind: DeclaredTranscriptKind,
        version: &'static str,
    ) -> Self {
        let Some(standing) = driver.kept_rejoin_standing() else {
            panic!("missing kept rejoin standing");
        };
        Self {
            kind,
            standing,
            standings: driver.kept_rejoin_standings(),
            version,
        }
    }

    /// The resume shape paired with this invocation's `(boundary, hands)`
    /// standing, or `None` when the standing is not one this driver keeps.
    pub(crate) fn shape_for(&self, input: &Value) -> Option<&'static str> {
        let (boundary, hands) = standing_markers(input)?;
        self.standings
            .iter()
            .find(|&&((b, h), _)| (b, h) == (boundary, hands))
            .map(|&(_, shape)| shape)
    }

    pub(crate) fn assess<H>(
        &self,
        input: &Value,
        transcript: bool,
        isolated: bool,
        home: Option<H>,
    ) -> Result<Result<H, Decline>, InvalidDeclaredRootSessionKind> {
        let root =
            DeclaredTranscriptKind::read_root_session_from(input)?.as_ref() == Some(&self.kind);
        let shape = self.shape_for(input);
        let assessment = if !transcript || !root {
            Err(Decline::Unsupported)
        } else if !isolated || shape.is_none() {
            Err(Decline::Restrictions)
        } else if let Some(home) = home {
            match resume_gate(input, shape.expect("checked above")) {
                ResumeGate::Enabled { applies_to } => {
                    self.exact_version(Some(&applies_to)).map(|()| home)
                }
                ResumeGate::Disabled(token) => Err(Decline::Gate(token)),
            }
        } else {
            Err(Decline::MissingHome)
        };
        Ok(assessment)
    }

    pub(crate) fn offer<H>(
        &self,
        input: &Value,
        assessment: Result<H, Decline>,
    ) -> Result<H, Decline> {
        let home = assessment?;
        self.exact_version(originating_harness_version(input))?;
        Ok(home)
    }

    pub(crate) fn observed(
        &self,
        qualified: bool,
        observed: Option<String>,
    ) -> Result<String, Decline> {
        let version = observed.filter(|_| qualified).ok_or(Decline::Version)?;
        self.exact_version(Some(&version))?;
        Ok(version)
    }

    fn exact_version(&self, version: Option<&str>) -> Result<(), Decline> {
        (version == Some(self.version))
            .then_some(())
            .ok_or(Decline::Version)
    }
}

/// Clear the offer using the same lossless root record for either driver.
pub(crate) fn checked_retraction<E>(
    driver: AdapterKind,
    kind: &'static str,
    id: &str,
    version: &str,
    bindings: &[BoundSecret],
    masked: E,
) -> Result<Emitted, E> {
    let row = RootSession::new(kind, id.to_owned(), version.to_owned(), true).retract();
    if masks(driver, &row, bindings) {
        return Err(masked);
    }
    Ok(row)
}

/// Build and verify a cold-decline launch row without emitting it so callers
/// can prove before spawn that the decline token publishes unmasked.
pub(crate) fn checked_decline<E>(
    driver: AdapterKind,
    kind: &'static str,
    reason: &Decline,
    bindings: &[BoundSecret],
    masked: E,
) -> Result<Emitted, E> {
    let plan = LaunchPlan::cold(Vec::new(), kind, Some(reason.token()));
    let hold = LaunchHold::new(driver.command_name(), plan);
    let row = hold.build_launch_row(false, None, None);
    if masks(driver, &row, bindings) {
        return Err(masked);
    }
    Ok(row)
}

pub(crate) fn publish_decline<E>(
    driver: AdapterKind,
    kind: &'static str,
    reason: Option<&Decline>,
    bindings: &[BoundSecret],
    mut emit: impl FnMut(&Emitted),
    masked: E,
) -> Result<(), E> {
    let Some(reason) = reason else {
        return Ok(());
    };
    let row = checked_decline(driver, kind, reason, bindings, masked)?;
    emit(&row);
    Ok(())
}

pub(crate) fn masks(driver: AdapterKind, row: &Emitted, bindings: &[BoundSecret]) -> bool {
    probe::seat_row(driver, bindings, &row.row) != probe::seat_row(driver, &[], &row.row)
}

/// Report whether a turn already published its launch, so a failed cold
/// replacement can publish the decline once even without a session row.
pub(crate) fn track_launch<T>(
    emit: &mut dyn FnMut(&Emitted),
    run: impl FnOnce(&mut dyn FnMut(&Emitted)) -> T,
) -> (T, bool) {
    let mut started = false;
    let outcome = run(&mut |event| {
        started |= event.step == Step::HarnessStarted;
        emit(event);
    });
    (outcome, started)
}

/// Publish one confirmed launch and its transcript row through the shared
/// keep boundary, so every kept driver settles the two in one order.
pub(crate) fn settle_launch(
    hold: &mut LaunchHold,
    transcript: &mut Transcript,
    root: Option<RootSession>,
    address: Option<serde_json::Value>,
    id: &str,
    session_meta: &mut Map<String, serde_json::Value>,
    emit: &mut dyn FnMut(&Emitted),
) {
    hold.confirm_deferred(&Ident::from_offered(id));
    hold.publish_settled(root, address, &mut |row| emit(row));
    transcript.finish(session_meta, &mut |row| emit(row));
}
