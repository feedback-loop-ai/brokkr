//! Each invocation shape's sealed assessment read for the harness it would
//! serve (SI2), moved here from `mcp.rs`, which sits at its production
//! ceiling, when Codex's declared verdicts came to be read as every other
//! adapter's are (decision 0065 slice two, U9c2). Both readings take the
//! protocol's [`SealedIsolation`]: its methods until the drivers left that
//! crate (decision 0132 slice 2B).

use std::path::Path;

use super::{
    bound_hands, engine_executable, hands_transport, sealed_reach, Edge, Invocation, Isolated,
    McpRefusal, ServingShape, StrictCause,
};
use crate::hands::Sealed;
use crate::native_controls::{SealedAssessment, SealedIsolation, SealedServers, Transport};

/// Whether `provider` may be served its launch's shape under `isolation`:
/// cold, or where it is `offered` a rejoin, that rejoin's cold replacement
/// ([`admit`]), with the set this intent seals. dsh's hands ride its
/// overlay (#896), and an engine-only home was measured with the empty set
/// and with its one boxed hands server; any other set beside that home is
/// refused, because none is measured with it. The one admission a launch's
/// isolated configuration is built under ([`super::isolated`]) and a dsh
/// launch's home is decided by ([`crate::served_home::dsh_served`], #717).
pub(crate) fn admits(
    isolation: &SealedIsolation,
    provider: &'static str,
    offered: bool,
) -> Result<(), StrictCause> {
    let invocation = match offered {
        true => Invocation::Replacement,
        false => Invocation::Cold,
    };
    admit(isolation, provider, invocation)?;
    if ServingShape::of(provider) == Some(ServingShape::Dsh) {
        match isolation.servers {
            SealedServers::Empty | SealedServers::Hands => {}
            SealedServers::Brokered(_) | SealedServers::NoModelSurface => {
                return Err(StrictCause::Unmeasured {
                    provider: provider.into(),
                    shape: "hands".into(),
                });
            }
        }
    }
    Ok(())
}

/// Whether `provider` may be served as `invocation` under `isolation`: its
/// assessment must be measured, and the engine must build a qualified
/// mechanism for its harness: Claude's strict configuration, dsh's
/// engine-only home, Codex's isolation options and store-denying profile
/// (U9c2), Qoder's three-flag fragment (#1178), or Agy's engine HOME beside
/// a workspace that carries none of Agy's configuration (#1200).
/// A measured claim for a harness with none is missing evidence, never a
/// fallback. dsh's route is judged separately
/// ([`crate::served_home::dsh_served`]), once its model pin is read.
pub(super) fn admit(
    isolation: &SealedIsolation,
    provider: &'static str,
    invocation: Invocation<'_>,
) -> Result<(), StrictCause> {
    let (assessment, shape) = match invocation {
        Invocation::Cold => (&isolation.cold, "cold"),
        Invocation::Replacement => (&isolation.replacement, "replacement"),
        Invocation::Resume(shape) => (
            isolation
                .resume
                .get(shape)
                .unwrap_or(&SealedAssessment::Unmeasured),
            shape,
        ),
    };
    let unmeasured = || StrictCause::Unmeasured {
        provider: provider.into(),
        shape: shape.to_string(),
    };
    match assessment {
        SealedAssessment::Unsupported(reason) => {
            return Err(StrictCause::Unsupported {
                provider: provider.into(),
                reason: reason.clone(),
            })
        }
        SealedAssessment::Unmeasured => return Err(unmeasured()),
        SealedAssessment::Measured => {}
    }
    match ServingShape::of(provider) {
        Some(
            ServingShape::Claude
            | ServingShape::Codex
            | ServingShape::Dsh
            | ServingShape::Qoder
            | ServingShape::Opencode
            | ServingShape::Agy,
        ) => Ok(()),
        None => Err(unmeasured()),
    }
}

impl Isolated {
    /// The box's hands a launch is served from `edge`'s sealed inputs, bound
    /// to `brokkr`, `workdir` and the sealed `reach`: only where this
    /// admission passed with the hands set, which it proved to be the set
    /// those inputs declare, and none otherwise: a driver run by hand, an
    /// empty intent, or a shape the standing fence serves as before. The one
    /// home Qoder's set and Agy's read it from (#1178, #1200).
    pub(super) fn admitted_hands<'a>(
        &self,
        edge: &'a Edge<'_>,
        (brokkr, workdir): (&'a Path, &'a str),
        reach: &'a Sealed,
    ) -> Option<Transport<'a>> {
        let admitted = self.isolation.as_ref().map(|isolation| &isolation.servers);
        match (edge.sealed(), admitted) {
            (Some(Ok(sealed)), Some(SealedServers::Hands)) => {
                hands_transport(sealed, (brokkr, workdir), edge.input, reach)
            }
            _ => None,
        }
    }
}

/// The opencode hands command must bind an admitted set even while the
/// shared fence would let an unmeasured shape use its prior launch.
pub(crate) fn opencode_hands(
    edge: &Edge<'_>,
    isolated: &Isolated,
    workdir: &str,
) -> Result<Option<Vec<String>>, McpRefusal> {
    let boxed = edge
        .sealed()
        .and_then(|sealed| sealed.as_ref().ok())
        .filter(|sealed| sealed.isolation.servers == SealedServers::Hands);
    if let Some(sealed) = boxed {
        let brokkr = engine_executable();
        let reach = sealed_reach(edge.input);
        let hands = isolated.admitted_hands(edge, (&brokkr, workdir), &reach);
        let refusal = McpRefusal::NotSealed {
            provider: "opencode",
        };
        let (program, args) = bound_hands(edge.input, sealed, hands, refusal)?;
        return Ok(Some(
            crate::drivers::ArgvBuilder::new(program).args(args).build(),
        ));
    }
    if edge.input.get("hands").and_then(serde_json::Value::as_str) == Some("boxed") {
        return Err(McpRefusal::NotSealed {
            provider: "opencode",
        });
    }
    Ok(None)
}
