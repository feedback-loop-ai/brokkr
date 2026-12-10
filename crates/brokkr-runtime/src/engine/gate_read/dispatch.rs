//! Dispatch-time gate-read freshness checks and abort helpers on [`Engine`]
//! (decision 0109; proposed decision 0149; #1088 Slice 1).

use brokkr_core::envelope::EventType;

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
        self.spans.abandon();
        self.active_gate_read = None;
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
        let live = self.heads.read(&self.repo);
        if live.as_deref() != Some(current_head.as_str()) {
            return Err(GateReadDispatchRefusal::HeadMoved {
                planned: current_head.clone(),
                observed: format_observed_head(live.as_deref()),
            });
        }
        if !super::is_worktree_clean(&self.repo, heads::safe_directory_scoped(&self.bundle)) {
            return Err(GateReadDispatchRefusal::WorktreeDirty {
                planned: current_head.clone(),
            });
        }
        Ok(())
    }

    pub(in crate::engine) fn observe_active_gate_read_cleanliness(&mut self) {
        if let Some(active) = &mut self.active_gate_read {
            active.worktree_dirty |=
                !super::is_worktree_clean(&self.repo, heads::safe_directory_scoped(&self.bundle));
        }
    }

    pub(in crate::engine) fn verify_armed_delta_head(
        &self,
        span: heads::Span,
    ) -> Result<(), GateReadDispatchRefusal> {
        let Some(active) = &self.active_gate_read else {
            return Ok(());
        };
        let Some(planned) = active.planned_delta_head.as_deref() else {
            return Ok(());
        };
        if let Some(armed) = self.spans.start_head(span) {
            if armed != Some(planned) {
                return Err(GateReadDispatchRefusal::ArmedHeadMoved {
                    planned: planned.to_string(),
                    observed: format_observed_head(armed),
                });
            }
        }
        if active.worktree_dirty {
            return Err(GateReadDispatchRefusal::WorktreeDirty {
                planned: planned.to_string(),
            });
        }
        Ok(())
    }
}
