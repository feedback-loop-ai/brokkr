//! Qoder launch refusal vocabulary: every reason a seat's argv is not
//! launched, each naming what was written and never a value (AS3).

use thiserror::Error;

use super::super::mcp::McpRefusal;

/// Why a seat's argv is not launched. Each names what was written, never a
/// value (AS3).
#[derive(Debug, Error)]
pub(crate) enum LaunchError {
    #[error(
        "refusing to invoke the agent CLI: the seat's arguments carry '{0}', which brokkr \
         driver qoder does not admit; a qoder seat's arguments are -m, --reasoning-effort \
         and --allowed-tools, each once (#1178)"
    )]
    Unadmitted(String),
    #[error(
        "refusing to invoke the agent CLI: the seat's arguments carry a value with no option \
         before it, which brokkr driver qoder does not admit (#1178)"
    )]
    Positional,
    #[error("refusing to invoke the agent CLI: the seat's arguments carry '{0}' more than once")]
    Doubled(&'static str),
    #[error("refusing to invoke the agent CLI: the seat's arguments carry '{0}' with no value")]
    Valueless(&'static str),
    /// A boxed seat's own tool grant: its launch holds no tool of Qoder's
    /// own, so the grant names a tool that does not exist, and it is
    /// refused rather than dropped (C4). The words name the control, never
    /// its value.
    #[error(
        "refusing to invoke the agent CLI: the seat's arguments carry '--allowed-tools', and a \
         qoder seat whose hands are boxed holds no tool of Qoder's own to grant: its one grant \
         is the engine's workspace tool (#1235)"
    )]
    BoxedGrant,
    #[error(
        "refusing to invoke the agent CLI: the seat pins no model with -m, and Qoder serves a \
         model of its own choosing when none is named; a provisional seat pins its id (#1178)"
    )]
    Unpinned,
    /// The pin is not a [`ModelPin`]. The words name no byte of it (Z1).
    #[error(
        "refusing to invoke the agent CLI: the qoder model pin is not a plain model id (an \
         ASCII letter or digit, then ASCII letters, digits, '.', '_' and '-')"
    )]
    Unplain,
    #[error(
        "refusing to invoke the agent CLI: a qoder seat is offered a resume only under the \
             engine-owned kept config root"
    )]
    ResumeRoot,
    #[error("refusing to invoke the agent CLI: the qoder kept session address is not valid")]
    Target,
    #[error(
        "refusing to invoke the agent CLI: the qoder seat declares an unreadable transcript \
             or root kind"
    )]
    Declaration,
    #[error("refusing to invoke the agent CLI: qoder could not open the kept session home: {0}")]
    KeptSite(#[source] std::io::Error),
    #[error("refusing to invoke the agent CLI: the qoder kept config root could not be staged: {}",
            .0.kind())]
    Auth(#[source] std::io::Error),
    #[error(transparent)]
    Protected(#[from] brokkr_hands::protected::Unprotected),
    #[error(
        "refusing to invoke the agent CLI: the engine's MCP file for the qoder seat has a path \
         that is not UTF-8, so no argument names it exactly (#1178)"
    )]
    Unnamed,
    /// The engine's MCP file could not be written. Its words are fixed and
    /// the error's kind: the error's own text names the temporary path,
    /// which comes from the environment (Y2). The error stays its source.
    #[error(
        "refusing to invoke the agent CLI: the engine's MCP file for the qoder seat was not \
         written: {}",
        .0.kind()
    )]
    Unstaged(#[source] std::io::Error),
    /// The launch's one MCP admission refused it, in the words every
    /// driver states it with ([`McpRefusal::at_launch`]).
    #[error("{}", .0.at_launch())]
    Mcp(#[from] McpRefusal),
}
