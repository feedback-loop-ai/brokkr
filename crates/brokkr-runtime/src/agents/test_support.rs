//! Fixtures of the agent library's types that this crate's tests share.

use super::{Candidate, HarnessHands, Lowering};

impl Candidate {
    /// Minimal `Candidate` stub for unit tests (shared so test modules do not
    /// duplicate the full struct literal).
    pub(crate) fn test_stub(
        agent: &str,
        provider: &str,
        model: &str,
        effort: Option<&str>,
        argv: Vec<String>,
    ) -> Self {
        Self {
            agent: agent.into(),
            model: model.into(),
            effort: effort.map(str::to_string),
            provider: provider.into(),
            argv,
            hands_fragment: Vec::new(),
            harness: HarnessHands::default(),
            resume: Default::default(),
            lowering: Lowering::Unavailable,
            hands_notice: None,
            route_overlay: None,
            route_credential: None,
        }
    }
}
