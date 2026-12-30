//! Dispatch-time gate-read freshness checks and abort helpers on [`Engine`]
//! (decision 0109; decision 0154; #1088 Slice 1).

use brokkr_core::envelope::EventType;
use brokkr_hands::hands::GitPinError;

use super::GateReadDispatchRefusal;
use crate::engine::{heads, payloads, Engine, EngineError};

fn format_observed_head(head: Option<&str>) -> String {
    head.unwrap_or("<unreadable>").to_string()
}

impl Engine {
    pub(in crate::engine) fn abort_gate_read_ids(
        &mut self,
        effect_id: &str,
        attempt_id: &str,
        reason: &str,
    ) -> Result<(), EngineError> {
        self.attempt.spans.abandon();
        self.attempt.active_gate_read = None;
        let payload = payloads::effect_indeterminate(effect_id, attempt_id, reason);
        self.append(
            EventType::EffectIndeterminate,
            payload,
            Some(attempt_id.to_string()),
        )?;
        Ok(())
    }

    pub(in crate::engine) fn verify_delta_dispatch_head(
        &self,
        plan: &brokkr_core::gate_read::GateReadPlan,
    ) -> Result<(), GateReadDispatchRefusal> {
        let brokkr_core::gate_read::GateReadPlan::Delta { current_head, .. } = plan else {
            return Ok(());
        };
        let unread = |error| GateReadDispatchRefusal::Unread {
            planned: current_head.clone(),
            source: Box::new(error),
        };
        let live = self.heads.observe(&self.repo).map_err(unread)?;
        if live.as_deref() != Some(current_head.as_str()) {
            return Err(GateReadDispatchRefusal::HeadMoved {
                planned: current_head.clone(),
                observed: format_observed_head(live.as_deref()),
            });
        }
        let clean = super::worktree_clean(&self.repo, super::GitTrust::for_bundle(&self.bundle))
            .map_err(|cause| unread(GitPinError::unanswered(&self.repo, cause)))?;
        if !clean {
            return Err(GateReadDispatchRefusal::WorktreeDirty {
                planned: current_head.clone(),
            });
        }
        Ok(())
    }

    pub(in crate::engine) fn observe_active_gate_read_cleanliness(&mut self) {
        if let Some(active) = &mut self.attempt.active_gate_read {
            let trust = super::GitTrust::for_bundle(&self.bundle);
            let clean = super::worktree_clean(&self.repo, trust);
            active.worktree_dirty |= clean != Ok(true);
            active.unread = clean.err();
        }
    }

    pub(in crate::engine) fn verify_armed_delta_head(
        &self,
        span: heads::Span,
    ) -> Result<(), GateReadDispatchRefusal> {
        let Some(active) = &self.attempt.active_gate_read else {
            return Ok(());
        };
        let Some(planned) = active.planned_delta_head.as_deref() else {
            return Ok(());
        };
        if let Some(armed) = self.attempt.spans.start_head(span) {
            if armed != Some(planned) {
                return Err(GateReadDispatchRefusal::ArmedHeadMoved {
                    planned: planned.to_string(),
                    observed: format_observed_head(armed),
                });
            }
        }
        if let Some(cause) = &active.unread {
            return Err(GateReadDispatchRefusal::Unread {
                planned: planned.to_string(),
                source: Box::new(GitPinError::unanswered(&self.repo, cause.clone())),
            });
        }
        if active.worktree_dirty {
            return Err(GateReadDispatchRefusal::WorktreeDirty {
                planned: planned.to_string(),
            });
        }
        Ok(())
    }
}
