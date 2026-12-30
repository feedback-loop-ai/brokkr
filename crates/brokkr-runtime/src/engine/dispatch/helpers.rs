//! Dispatch formatting helpers kept beside `engine/dispatch.rs`.

use brokkr_protocol::native_controls::Origin;

use super::super::SiteSpawn;
use crate::bundle::{Bundle, ExecutableBody, Invocation};

/// Decision 0048's walk refusal, worded for the spawn it refused (#832).
/// Under a boxed boundary the engine composes no unboxed exec dispatch with
/// hands, so a spawn there led by a `hands` segment, the box's own prefix
/// as composition carried it, is boxed; every other one, a hands-less site
/// in a boxed realm among them, is unboxed and keeps 0048's own text.
pub(super) fn rewalk_refusal(
    bundle: &Bundle,
    spawn: &SiteSpawn,
    (layer, key): (String, String),
) -> String {
    let led = spawn.segments.first().map(|segment| segment.origin);
    match bundle.boundary.is_boxed() && led == Some(Origin::Hands) {
        true => format!(
            "boxed exec dispatch refused: layer '{layer}' moved since the compile ({key}); the \
             bytes a gate runs must be the bytes its digest names (decision 0046 ruling 4, \
             decision 0048, #832)"
        ),
        false => format!(
            "unboxed exec dispatch refused: layer '{layer}' moved since the compile ({key}); \
             the bytes an unboxed gate runs must be the bytes its digest names (decision 0046 ruling 4)"
        ),
    }
}

/// The attempt's `driver` label, as every consumer displays it.
pub(super) fn driver_label(body: ExecutableBody<'_>) -> String {
    match body {
        ExecutableBody::Invocation(Invocation::Single { command, .. }) => command[0].clone(),
        ExecutableBody::Invocation(Invocation::Panel { members, aggregate }) => {
            format!("panel[{}]:{}", members.len(), aggregate.input_word())
        }
        ExecutableBody::Sequence { steps } => format!("sequence[{}]", steps.len()),
    }
}
