//! Typed launch and turn-end errors for the Antigravity CLI driver (#1200,
//! #1224, #1227; decision 0071 ruling 8).

use std::path::PathBuf;

use thiserror::Error;

use super::fold::Failed;
use super::roots::DriverRoot;
use crate::adapters::mcp::McpRefusal;
use crate::adapters::spawn::{ConcludeError, Unstarted};
use crate::adapters::stream_turn::PLAIN_ID_LIMIT;
use crate::native_controls::SealedBoundary;
use crate::PreSessionRefusal;

/// Why a seat is not launched. Each names what was written, never a value
/// (AS3).
#[derive(Debug, Error)]
pub(crate) enum LaunchError {
    /// A seat binding one of [`OWNED`] would start agy under its own HOME,
    /// with the operator's servers, plugins and hooks (J1), walking up
    /// another `PWD` than the one the workspace check read (L2), or free to
    /// let agy replace the binary its facts were measured on.
    #[error(
        "refusing to invoke the agent CLI: the seat binds a secret named {0}, which the engine \
         owns for an agy seat (#1200)"
    )]
    Owned(&'static str),
    /// An option the driver does not admit, by its name up to its first
    /// `=` and never what follows (J6).
    #[error(
        "refusing to invoke the agent CLI: the seat's arguments carry '{0}', which brokkr \
         driver agy does not admit; an agy seat's arguments are --model, --effort and --allow, \
         each once (#1200)"
    )]
    Unadmitted(String),
    #[error(
        "refusing to invoke the agent CLI: the seat's arguments carry a value with no option \
         before it, which brokkr driver agy does not admit (#1200)"
    )]
    Positional,
    #[error("refusing to invoke the agent CLI: the seat's arguments carry '{0}' more than once")]
    Doubled(&'static str),
    #[error("refusing to invoke the agent CLI: the seat's arguments carry '{0}' with no value")]
    Valueless(&'static str),
    #[error(
        "refusing to invoke the agent CLI: the seat pins no model with --model; a provisional \
         seat pins its id (#1200)"
    )]
    Unpinned,
    /// The pin is not a plain model id ([`plain`]), so the words that name
    /// it could escape it past the mask. They name no byte of it (#1178 Z1).
    #[error(
        "refusing to invoke the agent CLI: the agy model pin is not a plain model id (1 to {} \
         characters: an ASCII letter or digit, then ASCII letters, digits, '.', '_' and '-')",
        PLAIN_ID_LIMIT
    )]
    Unplain,
    #[error(
        "refusing to invoke the agent CLI: the seat's --allow carries a rule that is neither \
         command(…) nor mcp(…), which agy would ignore without a word (#1200)"
    )]
    Unruled,
    /// A rule's target agy could read otherwise than the seat meant (J12).
    #[error(
        "refusing to invoke the agent CLI: the seat's --allow carries a rule whose target is \
         blank, has a blank at an end, or holds a control character or a parenthesis (#1200)"
    )]
    Untargeted,
    #[error(
        "refusing to invoke the agent CLI: the engine's HOME or executable for the agy seat has \
         a path that is not UTF-8, so nothing names it exactly (#1200)"
    )]
    Unnamed,
    /// A working directory that cannot be canonicalized, named as the seat
    /// gave it (K4).
    #[error(
        "refusing to invoke the agent CLI: the agy seat's working directory {0} cannot be \
         resolved: {1}"
    )]
    Unrooted(String, #[source] std::io::Error),
    /// A resolved working directory the child's `PWD` cannot name (L2).
    /// Nothing of the path is named: escaped, a bound value standing in it
    /// would no longer match the mask (#1200 U1).
    #[error(
        "refusing to invoke the agent CLI: the agy seat's working directory resolves to a path \
         that is not UTF-8, so the child's PWD cannot name it (#1200)"
    )]
    Untexted,
    /// A workspace that carries agy's own configuration (G6), in the
    /// working directory or a directory above it (L1, M6).
    #[error(
        "refusing to invoke the agent CLI: {} stands in the agy seat's working directory or a \
         directory above it, and brokkr driver agy refuses a seat there; remove it, or run the \
         seat elsewhere (#1200)",
        .0.display()
    )]
    Configured(PathBuf),
    /// A path of the walk that cannot be read is no absence (J8).
    #[error(
        "refusing to invoke the agent CLI: the agy seat's workspace path {} cannot be read, so \
         whether it carries agy's configuration is unknown: {} (#1200)",
        .0.display(),
        .1
    )]
    Unread(PathBuf, #[source] std::io::Error),
    /// A directory from the working directory to the filesystem root, or an
    /// `.agents` entry in one, is not a directory owned by the operator or
    /// root and writable by nobody else: another user could plant agy's
    /// configuration between the launch check and agy's start (#1217).
    #[error(
        "refusing to invoke the agent CLI: {} in the agy seat's workspace chain is not a \
         directory owned by the operator or root and writable by nobody else, so another user \
         could plant agy configuration before agy starts; tighten its permissions or run the seat \
         elsewhere (#1217)",
        .0.display()
    )]
    Unprotected(PathBuf),
    /// A root read from the driver's environment (`HOME` or the temporary
    /// directory) is relative. Nothing of the path is named: an environment
    /// value may not be UTF-8, and lossy rendering would carry a bound value
    /// standing in it past the mask (#1325, #1200 V1).
    #[error(
        "refusing to invoke the agent CLI: the driver's {0} is a relative path; set an absolute \
         path (#1325)"
    )]
    RelativeRoot(DriverRoot),
    #[error(
        "refusing to invoke the agent CLI: agy is signed out: run `agy` and sign in; \
         ~/.gemini/antigravity-cli/antigravity-oauth-token or antigravity-oauth-token-unified \
         (#1200, #1720)"
    )]
    SignedOut,
    /// The engine's HOME could not be made.
    #[error(
        "refusing to invoke the agent CLI: the engine's HOME for the agy seat was not made: {0}"
    )]
    Unhomed(#[source] std::io::Error),
    /// The engine HOME's session, which records its owner, was not made.
    #[error(
        "refusing to invoke the agent CLI: the engine's HOME for the agy seat was not made: \
         hands session: {0}"
    )]
    Unsessioned(#[source] std::io::Error),
    /// The engine HOME's session could not take its lock. Like every
    /// refusal below the temporary directory, it carries no path: one that
    /// is not UTF-8 renders lossily, and a bound value standing in it would
    /// no longer match the mask (#1200 V1).
    #[error(
        "refusing to invoke the agent CLI: the engine's HOME for the agy seat was not made: its \
         session's lock could not be taken: {0}"
    )]
    Unlocked(#[source] std::io::Error),
    /// The one parent of the engine's HOME directories, under the
    /// temporary directory, is not this user's alone (J5). It names no path
    /// (#1200 V1).
    #[error(
        "refusing to invoke the agent CLI: the parent of the engine's HOME directories under the \
         temporary directory is not a directory of this user's that nobody else may enter, so it \
         holds no engine HOME for the agy seat (#1200)"
    )]
    Unowned,
    /// A boxed seat granted a native tool: every native tool is switched
    /// off beside boxed hands, so the grant would do nothing, and it is
    /// refused rather than dropped (#1224). Its value is never named.
    #[error(
        "refusing to invoke the agent CLI: the seat's arguments carry '--allow', and an agy seat \
         whose hands are boxed takes no native grant: its gate switches off every native tool, \
         so the grant would do nothing (#1224)"
    )]
    BoxedGrant,
    /// The sealed inputs stand under a boundary that boxes the seat's
    /// hands, named by its word, and the box's hands were not served: the
    /// standing fence served the shape as before, or no hands were declared
    /// (#1224).
    #[error(
        "refusing to invoke the agent CLI: the agy seat stands under the {} boundary, which \
         boxes its hands, and the box's hands were not served, so agy would run with its native \
         tools; an agy seat under a boundary that boxes is boxed or refused (#1224)",
        .0.word()
    )]
    Unboxed(SealedBoundary),
    /// The sealed inputs stand under a boundary that boxes the seat's
    /// hands, and the launch's one MCP admission refused them, for the
    /// cause it states (#1224).
    #[error(
        "refusing to invoke the agent CLI: the agy seat stands under the {} boundary, which \
         boxes its hands, and the box's hands were not served: {}; an agy seat under a boundary \
         that boxes is boxed or refused (#1224)",
        .0.word(),
        .1
    )]
    Unserved(SealedBoundary, #[source] McpRefusal),
    /// The launch's one MCP admission refused it, in the words every
    /// driver states it with ([`McpRefusal::at_launch`]).
    #[error("{}", .0.at_launch())]
    Mcp(#[from] McpRefusal),
    /// `resume_context.declared_transcript_kind` was present with a value the
    /// driver cannot read as [`crate::DeclaredTranscriptKind`] (#1227 W6).
    #[error("refusing to invoke the agent CLI: {0}")]
    DeclaredTranscriptKind(#[source] crate::InvalidDeclaredTranscriptKind),
    /// `resume_context.declared_root_session_kind` was present with a value the
    /// driver cannot read as a declared root session kind (#1227).
    #[error("refusing to invoke the agent CLI: {0}")]
    DeclaredRootSessionKind(#[source] crate::InvalidDeclaredRootSessionKind),
    /// A capability plan admitted a tool other than `search_web` for an agy
    /// seat (#1269): only `search_web` can ever be added to the gate from a
    /// plan.
    #[error(
        "refusing to invoke the agent CLI: the capability plan admits tool '{0}' for an agy \
         seat, which brokkr driver agy does not place on its gate; only 'search_web' is \
         admitted through the gate (#1269)"
    )]
    UnadmittedTool(String),
    /// A capability plan admitted `search_web` under a capability other than
    /// `web-search`, or while `web-search` is not held (#1269): the gate lists
    /// `search_web` only when `web-search` is held and admits it.
    #[error(
        "refusing to invoke the agent CLI: the capability plan admits 'search_web' under \
         capability '{capability}' for an agy seat, which brokkr driver agy places on its gate \
         only when 'web-search' is held and admits it (#1269)"
    )]
    UnheldWebSearchAdmission { capability: String },
    /// A capability plan held `web-search` for an agy seat without admitting
    /// `search_web` (#1269): the gate never widens without an admitted tool.
    #[error(
        "refusing to invoke the agent CLI: the capability plan holds 'web-search' for an agy \
         seat without admitting 'search_web', which brokkr driver agy refuses rather than \
         dropping (#1269)"
    )]
    UnadmittedWebSearch,
}

/// How a seat ended with no invocation, typed until [`drive`] renders it
/// once (#1178 T4): its launch refused, agy not started or not waited on,
/// its turn failed, a refusal behind work already done, or a shared
/// helper's own error, which arrives rendered at its own boundary and is
/// the one end that does (K10).
#[derive(Debug, Error)]
pub(crate) enum Ended {
    #[error(transparent)]
    Launch(#[from] LaunchError),
    #[error(transparent)]
    Unstarted(#[from] Unstarted),
    #[error(transparent)]
    Concluded(#[from] ConcludeError),
    #[error(transparent)]
    Failed(#[from] Failed),
    #[error("{}", .0.words())]
    Late(PreSessionRefusal),
    #[error("{0}")]
    Driver(String),
}

/// The shared driver's helpers end in their own words.
impl From<String> for Ended {
    fn from(words: String) -> Ended {
        Ended::Driver(words)
    }
}
