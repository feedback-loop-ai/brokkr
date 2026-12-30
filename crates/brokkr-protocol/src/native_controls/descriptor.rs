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
use crate::adapter_data::{
    AdapterKind, ColdCommand, DeclaredRootRejoin, ServingShape, V7RejoinPolicy, MUSE_BINARY_FLAG,
    MUSE_LOCK_DEADLINE,
};

use super::grammar::{self, Grammar};

/// The provider row dsh's headless profile boots its agent on when the
/// pinned model names none. A patch overlay replaces the targeted row's
/// WHOLE config (dsh-base's own words), so the overlay that pins a
/// model must restate the provider or the boot loses it.
pub(crate) const DSH_DEFAULT_ROUTE: &str = "deepseek-official";

/// How a harness's final serving command (after its binary) is parsed by
/// [`Grammar::parse_final`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FinalArgvShape {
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
pub(super) enum CompositionKind {
    /// Reconciles tool include/allow/deny lists into the seat's argv
    /// (`claude`, `lanetally`).
    ToolLists,
    /// Parses and appends managed argv last; refuses tool selections
    /// (`codex`).
    ManagedArgv,
    /// Refuses raw argv controls and composes a typed DSH web overlay
    /// (`dsh`).
    DshOverlay,
    /// Refuses raw argv controls, tool-list flags and overlays (`exec`,
    /// `agy`). An `agy` seat reads its gate grant out-of-band from the
    /// decoded plan's held capabilities and admissions.
    ArgvFree,
    /// Carries controls as opaque driver input data without a modelled
    /// grammar (`qoder`, and unknown custom drivers).
    Opaque,
}

/// How a harness carries its engine-sealed MCP server set in its serving
/// command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum McpCarrier {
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

/// How a boxed seat is kept boxed: by a compiled hands fragment, or by a
/// launch its driver composes whole (decision 0115 ruling 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoxedLaunch {
    /// A compiled hands fragment keeps the seat boxed, and the harness's
    /// measured shapes admit what the fragment does not cover.
    Compiled,
    /// The driver composes the whole boxed launch, so no compiled fragment
    /// keeps an unmeasured boxed seat boxed.
    DriverComposed,
}

/// How a harness delivers a `Disposition::Selection` declared in an adapter
/// file (#1269).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SelectionDelivery {
    /// Delivered through CLI list flags declared in the adapter's top-level
    /// `selection` mapping (the default for every harness with a modelled CLI
    /// grammar, and every other harness that does not deliver selections
    /// out-of-band).
    ListFlags,
    /// Delivered out-of-band by the driver's own gate hook without CLI list
    /// flags (`agy`): only an ON selection whose `include` matches the entry's
    /// `tools` (with `allow` and `deny` empty) is valid, and a top-level
    /// `selection` flags mapping is refused.
    OutOfBandGate,
}

/// How [`super::delivered`] proves a final command delivers its plan's
/// capability denials.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DeliveryCheck {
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

/// The capability label and its stable journal step share one stem.
pub(crate) struct DriverNames {
    pub(crate) capability: &'static str,
    pub(crate) finished: &'static str,
}

macro_rules! driver_names {
    ($stem:literal) => {
        DriverNames {
            capability: $stem,
            finished: concat!($stem, "-session-finished"),
        }
    };
}

/// One built-in harness's pure-data descriptor, indexed exhaustively by
/// [`AdapterKind`] through [`of`].
pub(crate) struct HarnessDescriptor {
    pub(crate) kind: AdapterKind,
    pub(crate) command_name: &'static str,
    pub(crate) driver_names: DriverNames,
    pub(crate) checkpoint_harness: Option<&'static str>,
    pub(crate) requires_provisional_office: bool,
    pub(crate) serving_shape: Option<ServingShape>,
    pub(crate) cold_command: Option<ColdCommand>,
    pub(crate) kept_rejoin_standings: &'static [((&'static str, &'static str), &'static str)],
    pub(crate) v7_rejoin_policy: V7RejoinPolicy,
    pub(crate) declared_root_rejoin: DeclaredRootRejoin,
    pub(crate) carries_mcp_brokers: bool,
    pub(crate) has_model_mcp_surface: bool,
    pub(crate) boxed_launch: BoxedLaunch,
    pub(crate) transcript_kind: Option<TranscriptKind>,
    pub(crate) default_route: Option<&'static str>,
    pub(super) grammar: Option<&'static Grammar>,
    pub(super) final_argv: FinalArgvShape,
    pub(super) known_powers: &'static [&'static str],
    pub(super) composition: CompositionKind,
    pub(super) selection_delivery: SelectionDelivery,
    pub(super) mcp: McpCarrier,
    pub(super) delivery: DeliveryCheck,
    pub(super) sandbox_flag: Option<&'static str>,
    pub(crate) binary_flag: Option<&'static str>,
    pub(crate) lock_deadline_key: Option<&'static str>,
}

const CLAUDE_BASE: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Claude,
    command_name: "claude",
    driver_names: driver_names!("claude-code"),
    checkpoint_harness: None,
    requires_provisional_office: false,
    serving_shape: Some(ServingShape::Claude),
    cold_command: Some(ColdCommand::Claude),
    kept_rejoin_standings: &[],
    v7_rejoin_policy: V7RejoinPolicy::Open,
    declared_root_rejoin: DeclaredRootRejoin::AnyCoveringShape,
    carries_mcp_brokers: true,
    has_model_mcp_surface: true,
    boxed_launch: BoxedLaunch::Compiled,
    transcript_kind: Some(TranscriptKind::ClaudeSession),
    default_route: None,
    grammar: Some(&grammar::CLAUDE_GRAMMAR),
    final_argv: FinalArgvShape::Flat,
    known_powers: &["web-search", "web-fetch"],
    composition: CompositionKind::ToolLists,
    selection_delivery: SelectionDelivery::ListFlags,
    mcp: McpCarrier::ClaudeDocument,
    delivery: DeliveryCheck::ToolLists,
    sandbox_flag: None,
    binary_flag: None,
    lock_deadline_key: None,
};

static CLAUDE: HarnessDescriptor = CLAUDE_BASE;

static LANETALLY: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Lanetally,
    command_name: "lanetally",
    driver_names: driver_names!("claude-lanetally"),
    checkpoint_harness: Some(CLAUDE.command_name),
    serving_shape: Some(ServingShape::Claude),
    cold_command: Some(ColdCommand::Lanetally),
    grammar: Some(&grammar::LANETALLY_GRAMMAR),
    known_powers: &[],
    ..CLAUDE_BASE
};

static CODEX: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Codex,
    command_name: "codex",
    driver_names: driver_names!("codex"),
    checkpoint_harness: None,
    requires_provisional_office: false,
    serving_shape: Some(ServingShape::Codex),
    cold_command: Some(ColdCommand::Codex),
    kept_rejoin_standings: &[],
    v7_rejoin_policy: V7RejoinPolicy::StandingBound,
    declared_root_rejoin: DeclaredRootRejoin::AnyCoveringShape,
    carries_mcp_brokers: false,
    has_model_mcp_surface: true,
    boxed_launch: BoxedLaunch::Compiled,
    transcript_kind: Some(TranscriptKind::CodexThread),
    default_route: None,
    grammar: Some(&grammar::CODEX_GRAMMAR),
    final_argv: FinalArgvShape::CodexExec,
    known_powers: &["web-search"],
    composition: CompositionKind::ManagedArgv,
    selection_delivery: SelectionDelivery::ListFlags,
    mcp: McpCarrier::CodexConfig,
    delivery: DeliveryCheck::MeasuredOff,
    sandbox_flag: Some("--sandbox"),
    binary_flag: None,
    lock_deadline_key: None,
};

static DSH: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Dsh,
    command_name: "dsh",
    driver_names: driver_names!("deepseek-harness"),
    checkpoint_harness: Some("deepseek"),
    requires_provisional_office: false,
    serving_shape: Some(ServingShape::Dsh),
    cold_command: Some(ColdCommand::Dsh),
    kept_rejoin_standings: &[],
    v7_rejoin_policy: V7RejoinPolicy::Open,
    declared_root_rejoin: DeclaredRootRejoin::AnyCoveringShape,
    carries_mcp_brokers: false,
    has_model_mcp_surface: true,
    boxed_launch: BoxedLaunch::Compiled,
    transcript_kind: Some(TranscriptKind::DshSession),
    default_route: Some(DSH_DEFAULT_ROUTE),
    grammar: Some(&grammar::DSH_GRAMMAR),
    final_argv: FinalArgvShape::DshFixed,
    known_powers: &["web-search", "web-fetch"],
    composition: CompositionKind::DshOverlay,
    selection_delivery: SelectionDelivery::ListFlags,
    mcp: McpCarrier::DshOverlay,
    delivery: DeliveryCheck::None,
    sandbox_flag: None,
    binary_flag: None,
    lock_deadline_key: None,
};

/// Shared defaults for harnesses without a modelled native-control grammar.
const OPAQUE_BASE: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Exec,
    command_name: "",
    driver_names: driver_names!(""),
    checkpoint_harness: None,
    requires_provisional_office: false,
    serving_shape: None,
    cold_command: None,
    kept_rejoin_standings: &[],
    v7_rejoin_policy: V7RejoinPolicy::Closed,
    declared_root_rejoin: DeclaredRootRejoin::Closed,
    carries_mcp_brokers: false,
    has_model_mcp_surface: true,
    boxed_launch: BoxedLaunch::Compiled,
    transcript_kind: None,
    default_route: None,
    grammar: None,
    final_argv: FinalArgvShape::Flat,
    known_powers: &[],
    composition: CompositionKind::Opaque,
    selection_delivery: SelectionDelivery::ListFlags,
    mcp: McpCarrier::OutOfBand,
    delivery: DeliveryCheck::None,
    sandbox_flag: None,
    binary_flag: None,
    lock_deadline_key: None,
};

const PRINT_WORK_STANDINGS: &[((&str, &str), &str)] = &[
    (
        (brokkr_core::realms::NOT_APPLICABLE, "none"),
        "print-work-site",
    ),
    (
        (brokkr_core::realms::Boundary::Namespace.word(), "boxed"),
        "print-work-site-boxed",
    ),
];

const WORK_SITE_STANDINGS: &[((&str, &str), &str)] = &[
    ((brokkr_core::realms::NOT_APPLICABLE, "none"), "work-site"),
    (
        (brokkr_core::realms::Boundary::Namespace.word(), "boxed"),
        "work-site-boxed",
    ),
];

static QODER: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Qoder,
    command_name: "qoder",
    driver_names: driver_names!("qoder-cli"),
    serving_shape: Some(ServingShape::Qoder),
    kept_rejoin_standings: PRINT_WORK_STANDINGS,
    declared_root_rejoin: DeclaredRootRejoin::KeptStandingOnly,
    boxed_launch: BoxedLaunch::DriverComposed,
    ..OPAQUE_BASE
};

static OPENCODE: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Opencode,
    command_name: "opencode",
    driver_names: driver_names!("opencode-cli"),
    serving_shape: Some(ServingShape::Opencode),
    kept_rejoin_standings: WORK_SITE_STANDINGS,
    declared_root_rejoin: DeclaredRootRejoin::KeptStandingOnly,
    known_powers: &["web-fetch", "web-search"],
    ..OPAQUE_BASE
};

static AGY: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Agy,
    command_name: "agy",
    driver_names: driver_names!("agy-cli"),
    serving_shape: Some(ServingShape::Agy),
    declared_root_rejoin: DeclaredRootRejoin::MeasuredStandings,
    known_powers: &["web-search"],
    composition: CompositionKind::ArgvFree,
    selection_delivery: SelectionDelivery::OutOfBandGate,
    ..OPAQUE_BASE
};

static EXEC: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Exec,
    command_name: "exec",
    driver_names: driver_names!("exec"),
    v7_rejoin_policy: V7RejoinPolicy::Open,
    declared_root_rejoin: DeclaredRootRejoin::AnyCoveringShape,
    carries_mcp_brokers: true,
    has_model_mcp_surface: false,
    composition: CompositionKind::ArgvFree,
    ..OPAQUE_BASE
};

static PI: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Pi,
    command_name: "pi",
    driver_names: driver_names!("pi"),
    serving_shape: Some(ServingShape::Pi),
    kept_rejoin_standings: PRINT_WORK_STANDINGS,
    declared_root_rejoin: DeclaredRootRejoin::KeptStandingOnly,
    ..OPAQUE_BASE
};

static GROK: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Grok,
    command_name: "grok",
    driver_names: driver_names!("grok-cli"),
    requires_provisional_office: true,
    serving_shape: Some(ServingShape::Grok),
    kept_rejoin_standings: PRINT_WORK_STANDINGS,
    declared_root_rejoin: DeclaredRootRejoin::KeptStandingOnly,
    ..OPAQUE_BASE
};

static MUSE: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Muse,
    command_name: "muse",
    driver_names: driver_names!("muse-code"),
    serving_shape: Some(ServingShape::Muse),
    requires_provisional_office: true,
    boxed_launch: BoxedLaunch::DriverComposed,
    kept_rejoin_standings: WORK_SITE_STANDINGS,
    declared_root_rejoin: DeclaredRootRejoin::KeptStandingOnly,
    transcript_kind: Some(TranscriptKind::MuseSession),
    binary_flag: Some(MUSE_BINARY_FLAG),
    lock_deadline_key: Some(MUSE_LOCK_DEADLINE),
    ..OPAQUE_BASE
};

static VIBE: HarnessDescriptor = HarnessDescriptor {
    kind: AdapterKind::Vibe,
    command_name: "vibe",
    driver_names: driver_names!("vibe-cli"),
    serving_shape: Some(ServingShape::Vibe),
    kept_rejoin_standings: &[
        (
            (brokkr_core::realms::NOT_APPLICABLE, "none"),
            "vibe-work-site",
        ),
        (
            (brokkr_core::realms::Boundary::Namespace.word(), "boxed"),
            "vibe-work-site-boxed",
        ),
    ],
    declared_root_rejoin: DeclaredRootRejoin::KeptStandingOnly,
    transcript_kind: Some(TranscriptKind::VibeSession),
    ..OPAQUE_BASE
};

/// Every built-in harness descriptor, in [`AdapterKind`] declaration order.
pub(crate) static ALL: [&HarnessDescriptor; 12] = [
    &CLAUDE, &LANETALLY, &CODEX, &DSH, &QODER, &OPENCODE, &AGY, &EXEC, &PI, &GROK, &MUSE, &VIBE,
];

/// Total static lookup of the descriptor for `kind` (zero wildcards).
pub(crate) const fn of(kind: AdapterKind) -> &'static HarnessDescriptor {
    match kind {
        AdapterKind::Claude => &CLAUDE,
        AdapterKind::Lanetally => &LANETALLY,
        AdapterKind::Codex => &CODEX,
        AdapterKind::Dsh => &DSH,
        AdapterKind::Qoder => &QODER,
        AdapterKind::Opencode => &OPENCODE,
        AdapterKind::Agy => &AGY,
        AdapterKind::Exec => &EXEC,
        AdapterKind::Pi => &PI,
        AdapterKind::Grok => &GROK,
        AdapterKind::Muse => &MUSE,
        AdapterKind::Vibe => &VIBE,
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

/// Whether `harness`'s driver delivers an ON `selection` out-of-band without
/// CLI `selection` list flags (#1269).
pub(super) fn delivers_flagless_selection(harness: &str) -> bool {
    by_name(harness).is_some_and(|d| d.selection_delivery == SelectionDelivery::OutOfBandGate)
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
