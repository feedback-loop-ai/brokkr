//! OpenCode hands and the sealed standing required to rejoin with them.

use super::{bash_grants, check_composition, LaunchError, REJOIN};
use crate::adapters::{mcp, resume_gate::standing_markers};
use crate::drivers::{ArgvBuilder, LaunchContext};
use crate::native_controls::SealedBoundary;

pub(super) enum Hands<'a> {
    Native(Vec<&'a str>),
    Boxed(Vec<String>),
}

impl<'a> Hands<'a> {
    pub(super) fn plan(ctx: &LaunchContext<'a>) -> Result<(Self, bool), LaunchError> {
        let edge = mcp::Edge::new(ctx.input);
        let isolated = check_composition(ctx, &edge)?;
        let grants = bash_grants(&ctx.seat.passthrough)?;
        let hands = match mcp::boxed_hands("opencode", &edge, &isolated, ctx.workdir)? {
            Some((program, args)) => Self::Boxed(ArgvBuilder::new(program).args(args).build()),
            None => Self::Native(grants),
        };
        let Some(Ok(serving)) = edge.sealed() else {
            return Ok((hands, false));
        };
        let boundary = serving
            .dialect
            .stands
            .map_or(brokkr_core::realms::NOT_APPLICABLE, SealedBoundary::word);
        let mode = match hands {
            Self::Native(_) => "none",
            Self::Boxed(_) => "boxed",
        };
        let sealed = standing_markers(ctx.input) == Some((boundary, mode))
            && REJOIN
                .shape_for(ctx.input)
                .is_some_and(|shape| isolated.resumes_sealed("opencode", shape));
        Ok((hands, sealed))
    }
}
