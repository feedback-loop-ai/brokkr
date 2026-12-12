//! The measured offer and version checks shared by kept-session drivers.

use std::{error::Error as StdError, path::PathBuf};

use brokkr_protocol::{DeclaredTranscriptKind, InvalidDeclaredRootSessionKind};
use serde_json::Value;
use thiserror::Error;

use crate::adapters::originating_harness_version;
use crate::adapters::resume_gate::{resume_gate, standing_markers, ResumeGate};
use crate::adapters::step::{Emitted, Step};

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
            Self::InstanceChanged(_) | Self::Directory { .. } => "instance-changed",
        }
    }
}

pub(crate) struct Rule {
    pub(crate) kind: DeclaredTranscriptKind,
    pub(crate) standing: ((&'static str, &'static str), &'static str),
    pub(crate) version: &'static str,
}

impl Rule {
    pub(crate) fn assess(
        &self,
        input: &Value,
        transcript: bool,
        isolated: bool,
    ) -> Result<Result<(), Decline>, InvalidDeclaredRootSessionKind> {
        let (standing, shape) = self.standing;
        let root =
            DeclaredTranscriptKind::read_root_session_from(input)?.as_ref() == Some(&self.kind);
        let assessment = if !transcript || !root {
            Err(Decline::Unsupported)
        } else if !isolated || standing_markers(input) != Some(standing) {
            Err(Decline::Restrictions)
        } else {
            match resume_gate(input, shape) {
                ResumeGate::Enabled { applies_to } => self.exact_version(Some(&applies_to)),
                ResumeGate::Disabled(token) => Err(Decline::Gate(token)),
            }
        };
        Ok(assessment)
    }

    pub(crate) fn offer(
        &self,
        input: &Value,
        assessment: Result<(), Decline>,
    ) -> Result<(), Decline> {
        assessment?;
        self.exact_version(originating_harness_version(input))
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
