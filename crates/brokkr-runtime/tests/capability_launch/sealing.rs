//! Typed launch-record sealing helpers shared across `capability_launch`
//! tests (#353, #1518).

use brokkr_runtime::bundle::SiteFacts;
use brokkr_runtime::capabilities::Outcome;
use brokkr_runtime::engine::{expected_state, ExpectedStateRefusal, SealRefusal, SiteSpawn};
use brokkr_runtime::Candidate;

/// Either refusal along the two-step seal path (`expected_state` then `seal`).
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum SealStepError {
    #[error(transparent)]
    Expected(#[from] ExpectedStateRefusal),
    #[error(transparent)]
    Seal(#[from] SealRefusal),
}

/// Construct `expected_state` and seal `spawn`, preserving the typed refusal.
pub(super) fn seal_expected(
    spawn: &mut SiteSpawn,
    outcome: &Outcome,
    link: Option<&Candidate>,
    facts: Option<&SiteFacts>,
) -> Result<(), SealStepError> {
    let expected = expected_state(outcome, link, facts)?;
    spawn.seal(expected)?;
    Ok(())
}
