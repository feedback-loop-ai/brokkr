//! Single exhaustive per-harness descriptor table keyed by [`AdapterKind`]
//! (decision 0133 ruling 6).
//!
//! Pure data only: every built-in harness's command name, serving shape,
//! cold-command reading, default transcript kind, default route, CLI option
//! grammar, final-command argv shape, known native powers, composition mode,
//! MCP carrier shape, delivery check, and bounded sandbox flag lives here
//! once. `brokkr-protocol::adapter_data` and every submodule of
//! `brokkr-protocol::native_controls` read from this table instead of
//! maintaining parallel ad-hoc string switches.

use crate::adapter_data::transcript_kind::Kind as TranscriptKind;
use crate::adapter_data::{AdapterKind, ColdCommand, ServingShape};

use super::grammar::{self, Grammar};

/// The provider row dsh's headless profile boots its agent on when the
/// pinned model names none. A patch overlay replaces the targeted row's
/// WHOLE config (dsh-base's own words), so the overlay that pins a
/// model must restate the provider or the boot loses it.
pub(crate) const DSH_DEFAULT_ROUTE: &str = "deepseek-official";

/// How a harness's final serving command (after its binary) is parsed by
/// [`Grammar::parse_final`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FinalArgvShape {
    /// Flat option list parsed whole by [`Grammar::parse`].
    Flat,
    /// Codex's `exec` / `exec resume ... <session> -` subcommand grammar.
    CodexExec,
    /// DSH's fixed-position headless serving command.
    DshFixed,
}

/// How [`super::compose_bound`] composes a seat's native controls for a
/// harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompositionKind {
    /// Reconciles tool include/allow/deny lists into the seat's argv
    /// (`claude`, `lanetally`).
    ToolLists,
    /// Parses and appends managed argv last; refuses tool selections
    /// (`codex`).
    ManagedArgv,
    /// Refuses raw argv controls and composes a typed DSH web overlay
    /// (`dsh`).
    DshOverlay,
    /// Refuses raw argv controls and carries no overlay (`exec`).
    ArgvFree,
    /// Carries controls as opaque driver input data without a modelled
    /// grammar (`qoder`, `agy`, and unknown custom drivers).
    Opaque,
}

/// How a harness carries its engine-sealed MCP server set in its serving
/// command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum McpCarrier {
    /// `--strict-mcp-config` beside an inline JSON `--mcp-config` document
    /// (`claude`, `lanetally`).
    ClaudeDocument,
    /// `--config mcp_servers.<name>.*` TOML assignments beside a sandbox
    /// class or permission profile (`codex`).
    CodexConfig,
    /// Staged overlay and engine-only home rather than CLI MCP flags (`dsh`).
    DshOverlay,
    /// No CLI MCP carrier checked by `native_controls::mcp` (`qoder`,
    /// `agy`, `exec`, and unknown custom drivers).
    OutOfBand,
}

/// How [`super::delivered`] proves a final command delivers its plan's
/// capability denials.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeliveryCheck {
    /// Every denied capability carries its measured OFF in the command
    /// state (`codex`).
    MeasuredOff,
    /// Every guarded tool of a held capability is excluded or denied by
    /// the final command's tool lists (`claude`, `lanetally`).
    ToolLists,
    /// Delivery is not judged from CLI argv state (`dsh`, `qoder`, `agy`,
    /// `exec`, and unknown custom drivers).
    None,
}

/// One built-in harness's pure-data descriptor, indexed exhaustively by
/// [`AdapterKind`] through [`of`].
pub(crate) struct HarnessDescriptor {
    pub(crate) kind: AdapterKind,
    pub(crate) command_name: &'static str,
    pub(crate) serving_shape: Option<ServingShape>,
    pub(crate) cold_command: Option<ColdCommand>,
    pub(crate) transcript_kind: Option<TranscriptKind>,
    pub(crate) default_route: Option<&'static str>,
    pub(crate) grammar: Option<&'static Grammar>,
    pub(crate) final_argv: FinalArgvShape,
    pub(crate) known_powers: &'static [&'static str],
    pub(crate) composition: CompositionKind,
    pub(crate) mcp: McpCarrier,
    pub(crate) delivery: DeliveryCheck,
    pub(crate) sandbox_flag: Option<&'static str>,
}

static CLAUDE: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Claude,
    command_name: "claude",
    serving_shape: Some(ServingShape::Claude),
    cold_command: Some(ColdCommand::Claude),
    transcript_kind: Some(TranscriptKind::ClaudeSession),
    default_route: None,
    grammar: Some(&grammar::CLAUDE_GRAMMAR),
    final_argv: FinalArgvShape::Flat,
    known_powers: &["web-search", "web-fetch"],
    composition: CompositionKind::ToolLists,
    mcp: McpCarrier::ClaudeDocument,
    delivery: DeliveryCheck::ToolLists,
    sandbox_flag: None,
};

static LANETALLY: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Lanetally,
    command_name: "lanetally",
    serving_shape: Some(ServingShape::Claude),
    cold_command: Some(ColdCommand::Lanetally),
    transcript_kind: Some(TranscriptKind::ClaudeSession),
    default_route: None,
    grammar: Some(&grammar::LANETALLY_GRAMMAR),
    final_argv: FinalArgvShape::Flat,
    known_powers: &[],
    composition: CompositionKind::ToolLists,
    mcp: McpCarrier::ClaudeDocument,
    delivery: DeliveryCheck::ToolLists,
    sandbox_flag: None,
};

static CODEX: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Codex,
    command_name: "codex",
    serving_shape: Some(ServingShape::Codex),
    cold_command: Some(ColdCommand::Codex),
    transcript_kind: Some(TranscriptKind::CodexThread),
    default_route: None,
    grammar: Some(&grammar::CODEX_GRAMMAR),
    final_argv: FinalArgvShape::CodexExec,
    known_powers: &["web-search"],
    composition: CompositionKind::ManagedArgv,
    mcp: McpCarrier::CodexConfig,
    delivery: DeliveryCheck::MeasuredOff,
    sandbox_flag: Some("--sandbox"),
};

static DSH: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Dsh,
    command_name: "dsh",
    serving_shape: Some(ServingShape::Dsh),
    cold_command: Some(ColdCommand::Dsh),
    transcript_kind: Some(TranscriptKind::DshSession),
    default_route: Some(DSH_DEFAULT_ROUTE),
    grammar: Some(&grammar::DSH_GRAMMAR),
    final_argv: FinalArgvShape::DshFixed,
    known_powers: &["web-search", "web-fetch"],
    composition: CompositionKind::DshOverlay,
    mcp: McpCarrier::DshOverlay,
    delivery: DeliveryCheck::None,
    sandbox_flag: None,
};

static QODER: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Qoder,
    command_name: "qoder",
    serving_shape: Some(ServingShape::Qoder),
    cold_command: None,
    transcript_kind: None,
    default_route: None,
    grammar: None,
    final_argv: FinalArgvShape::Flat,
    known_powers: &[],
    composition: CompositionKind::Opaque,
    mcp: McpCarrier::OutOfBand,
    delivery: DeliveryCheck::None,
    sandbox_flag: None,
};

static AGY: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Agy,
    command_name: "agy",
    serving_shape: Some(ServingShape::Agy),
    cold_command: None,
    transcript_kind: None,
    default_route: None,
    grammar: None,
    final_argv: FinalArgvShape::Flat,
    known_powers: &[],
    composition: CompositionKind::Opaque,
    mcp: McpCarrier::OutOfBand,
    delivery: DeliveryCheck::None,
    sandbox_flag: None,
};

static EXEC: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Exec,
    command_name: "exec",
    serving_shape: None,
    cold_command: None,
    transcript_kind: None,
    default_route: None,
    grammar: None,
    final_argv: FinalArgvShape::Flat,
    known_powers: &[],
    composition: CompositionKind::ArgvFree,
    mcp: McpCarrier::OutOfBand,
    delivery: DeliveryCheck::None,
    sandbox_flag: None,
};

/// Every built-in harness descriptor, in [`AdapterKind`] declaration order.
pub(crate) static ALL: [&HarnessDescriptor; 7] =
    [&CLAUDE, &LANETALLY, &CODEX, &DSH, &QODER, &AGY, &EXEC];

/// Total static lookup of the descriptor for `kind` (zero wildcards).
pub(crate) const fn of(kind: AdapterKind) -> &'static HarnessDescriptor {
    match kind {
        AdapterKind::Claude => &CLAUDE,
        AdapterKind::Lanetally => &LANETALLY,
        AdapterKind::Codex => &CODEX,
        AdapterKind::Dsh => &DSH,
        AdapterKind::Qoder => &QODER,
        AdapterKind::Agy => &AGY,
        AdapterKind::Exec => &EXEC,
    }
}

/// Look up a built-in harness descriptor by its wire / driver command name.
pub(crate) fn by_name(harness: &str) -> Option<&'static HarnessDescriptor> {
    AdapterKind::parse(harness).map(of)
}

/// Whether `harness` composes and checks tool include/allow/deny lists.
pub(super) fn supports_tool_lists(harness: &str) -> bool {
    by_name(harness).is_some_and(|d| d.composition == CompositionKind::ToolLists)
}

/// The bounded sandbox-class option flag for `harness`, if any.
pub(super) fn sandbox_flag(harness: &str) -> Option<&'static str> {
    by_name(harness)?.sandbox_flag
}

/// How [`super::compose_bound`] composes controls for `harness`.
pub(super) fn composition(harness: &str) -> CompositionKind {
    by_name(harness).map_or(CompositionKind::Opaque, |d| d.composition)
}

/// How `native_controls::mcp` reads and checks MCP servers for `harness`.
pub(super) fn mcp_carrier(harness: &str) -> McpCarrier {
    by_name(harness).map_or(McpCarrier::OutOfBand, |d| d.mcp)
}

/// How [`super::delivered`] proves capability denial delivery for `harness`.
pub(super) fn delivery(harness: &str) -> DeliveryCheck {
    by_name(harness).map_or(DeliveryCheck::None, |d| d.delivery)
}

/// How [`Grammar::parse_final`] parses the final serving command for `harness`.
pub(super) fn final_argv(harness: &str) -> FinalArgvShape {
    by_name(harness).map_or(FinalArgvShape::Flat, |d| d.final_argv)
}

#[cfg(test)]
mod tests;
