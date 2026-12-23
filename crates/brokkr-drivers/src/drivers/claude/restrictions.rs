//! What a boxed Claude rejoin must show before any of it counts, where its
//! installed version was never measured (decision 0056 addendum of
//! 2026-12-23).
//!
//! The rejoin re-passes the box's `--tools`, `--strict-mcp-config` and
//! `--mcp-config`, and semver does not promise that a later release still
//! applies them beside `--resume`. Every measured boxed rejoin lists the
//! engine's server alone in `system/init`, and no tool but that server's and
//! the ones the launch named
//! (`docs/evidence/adapters/claude-resume-2-1-336.md`, section 2). The driver
//! holds an unmeasured release to the same row, ahead of any model turn.

use thiserror::Error;

use super::claude_launch_standing;
use crate::adapter_data::ClaudeRejoinStanding;
use crate::adapters::refusal::bounded_wire_line;
use crate::adapters::row::Row;
use crate::adapters::{mcp, placed, LaunchPlan, DEFAULT_WORKSPACE_TOOL};
use crate::hands::SERVER_NAME;

/// How much of a name Claude wrote the refusal quotes.
const NAME_LIMIT: usize = 80;

/// Why a rejoin was stopped. Each name is masked and bounded.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum RestrictionDrift {
    #[error(
        "the resumed session's init does not list its tools and MCP servers as every measured \
         boxed rejoin does, so nothing shows the box's restrictions hold"
    )]
    Unread,
    #[error("the resumed session's init does not list the engine's MCP server '{SERVER_NAME}'")]
    Unserved,
    #[error(
        "the resumed session's init lists the MCP server '{name}' beside the engine's \
         '{SERVER_NAME}'"
    )]
    Server { name: String },
    #[error(
        "the resumed session's init lists the tool '{name}', which the boxed seat does not hold"
    )]
    Tool { name: String },
    #[error("the resumed session began a turn before any init showed the box's restrictions hold")]
    Unshown,
}

/// The check one boxed rejoin on an unmeasured version is held to.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct BoxedRestrictions {
    /// Every tool the launch gave the seat.
    held: Vec<String>,
    /// Whether an init has shown the restrictions hold.
    shown: bool,
}

impl BoxedRestrictions {
    /// The check `plan` is held to, or `None` where it is not a rejoin on an
    /// unmeasured version or its hands are not boxed. A launch whose argv
    /// does not read names no native tool, so its seat holds none.
    pub(super) fn of(
        provider: &str,
        plan: &LaunchPlan,
        edge: &mcp::Edge<'_>,
    ) -> Option<BoxedRestrictions> {
        plan.unmeasured.as_ref()?;
        match claude_launch_standing(edge)? {
            ClaudeRejoinStanding::Unboxed => return None,
            ClaudeRejoinStanding::BoxedNamespace
            | ClaudeRejoinStanding::BoxedSeatbelt
            | ClaudeRejoinStanding::BoxedContainer => {}
        }
        let command = placed(provider, &plan.command[1..]);
        let held = command
            .iter()
            .flat_map(|command| &command.nodes)
            .filter(|node| node.name() == "--tools")
            .flat_map(|node| &node.values)
            .flat_map(|value| value.split(','))
            .map(|tool| tool.trim().to_string())
            .chain([DEFAULT_WORKSPACE_TOOL.to_string()])
            .collect();
        Some(BoxedRestrictions { held, shown: false })
    }

    /// Read one stream row: every init must show the restrictions, and no
    /// turn may begin before one has.
    pub(super) fn check(&mut self, row: &Row<'_>) -> Result<(), RestrictionDrift> {
        if row.is_init() {
            self.init(row)?;
            self.shown = true;
        } else if !self.shown && row.is("/type", "assistant") {
            return Err(RestrictionDrift::Unshown);
        }
        Ok(())
    }

    fn init(&self, row: &Row<'_>) -> Result<(), RestrictionDrift> {
        let unread = || RestrictionDrift::Unread;
        let mut served = false;
        for server in row.items("/mcp_servers").ok_or_else(unread)? {
            let name = server.text("/name").ok_or_else(unread)?;
            if !server.is("/name", SERVER_NAME) {
                let name = bounded_wire_line(&name, NAME_LIMIT);
                return Err(RestrictionDrift::Server { name });
            }
            served = true;
        }
        if !served {
            return Err(RestrictionDrift::Unserved);
        }
        for tool in row.items("/tools").ok_or_else(unread)? {
            let name = tool.text("").ok_or_else(unread)?;
            if !self.held.iter().any(|held| tool.is("", held)) {
                let name = bounded_wire_line(&name, NAME_LIMIT);
                return Err(RestrictionDrift::Tool { name });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
