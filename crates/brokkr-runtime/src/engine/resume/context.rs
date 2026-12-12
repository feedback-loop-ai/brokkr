//! The private start context and resume assessment handed to one site's
//! driver (proposed decision 0056 ruling 5; design D5 and D6; decision 0075
//! addendum of 2026-12-01, rule R5).

use serde_json::{json, Map, Value};

use crate::agents::kinds::SeatKinds;
use crate::agents::Candidate;
use crate::bundle::SiteFacts;

use super::{OriginatingRoot, ResumeTarget};

/// The engine's binding of a seat's single `--patch` value to the
/// compiled bundle (design D6 mechanism 1; AS3): the argv value the seat
/// spawns and the compiled manifest's recorded digest of the leaf-layer
/// `files` member it names. The engine computes it where it builds the
/// private start context, at both `start_context` call sites, and never
/// from a hash of the file the value resolves to — so a member edited
/// since compilation still travels with the manifest's digest and the
/// adapter's required hash comparison is what refuses its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::engine) struct RouteOverlay {
    pub(in crate::engine) value: String,
    pub(in crate::engine) digest: String,
}

/// Select the resume assessment for one site.
///
/// An agent-resolved site carries its assessment on the selected candidate;
/// an inline driver-bearing site carries the adapter's own, read at compile
/// time where the adapters were opened (proposed decision 0056 ruling 5).
/// A site no adapter answers for keeps the null the driver reads as
/// unmeasured, never as implicit support; the shipped inline Codex work seat
/// is the preserved rejoin and its adapter does answer.
///
/// [`SeatKinds::rejoin_assessment`] then narrows any adapter that declares
/// `record_kinds.resume_shape` to its named `supported` shapes in one place
/// (decision 0075 addendum of 2026-12-01, rule R5; #1492); built-ins with no
/// `record_kinds` keep their full assessment.
pub(in crate::engine) fn site_assessment(
    kinds: &SeatKinds,
    candidate: Option<&Candidate>,
    facts: Option<&SiteFacts>,
) -> Value {
    kinds.rejoin_assessment(
        candidate
            .map(|candidate| candidate.resume.value())
            .or_else(|| facts.and_then(|facts| facts.inline_resume.clone()))
            .unwrap_or(Value::Null),
    )
}

/// The private start context an adapter reads beside its prompt: selected
/// resume assessment, originating root facts, owned target, route-overlay
/// binding, and declared record kinds. Rides `Start.input` under one key.
pub(in crate::engine) fn start_context(
    assessment: Value,
    originating: Option<&OriginatingRoot>,
    target: Option<&ResumeTarget>,
    route_overlay: Option<&RouteOverlay>,
    declared_transcript_kind: Option<&brokkr_protocol::DeclaredTranscriptKind>,
    declared_root_session_kind: Option<&brokkr_protocol::DeclaredTranscriptKind>,
) -> Value {
    let mut context = Map::new();
    context.insert("assessment".into(), assessment);
    if let Some(k) = declared_transcript_kind {
        k.write_into(&mut context);
    }
    if let Some(k) = declared_root_session_kind {
        k.write_root_session_into(&mut context);
    }
    let mut put = |k: &str, v: &str| {
        context.insert(k.into(), Value::String(v.to_string()));
    };
    if let Some(originating) = originating {
        if let Some(v) = &originating.harness_version {
            put("originating_harness_version", v);
        }
        if let Some(d) = &originating.wrapper_digest {
            put("originating_wrapper_digest", d);
        }
        if let Some(b) = &originating.boundary {
            put("originating_boundary", b.word());
        }
    }
    if let Some(target) = target {
        context.insert(
            "owned_target".into(),
            json!({
                "provider_id": target.provider_id,
                "persistence_locator": target.persistence_locator,
                "persistence_home": target.persistence_home,
            }),
        );
    }
    if let Some(binding) = route_overlay {
        context.insert(
            "route_overlay".into(),
            json!({
                "value": binding.value,
                "digest": binding.digest,
            }),
        );
    }
    Value::Object(context)
}
