//! The pure data about the built-in adapters and their transcripts that the
//! lower layers and the engine read (decision 0132 ruling 8): the adapter
//! kinds, the route each serves on and the serving shapes; the hands notice
//! and the access carrier; the strict-MCP cause and the harness
//! authentication declaration; the route-credential delivery rule and the
//! server set sealed serving inputs declare; the tool-call observation and
//! the transcript kinds. Nothing here launches a harness or reads its output.
//! `brokkr-drivers`' `adapters` does that, reads these, and re-exports the
//! names its callers use, as the crate root does the transcript kinds.

mod capability_calls;
mod cold_command;
mod driver_argv;
mod dsh_rejoin;
mod kind;
mod mcp;
mod notice;
mod resume_pin;
mod route;
mod route_credential;
mod serving_shape;
pub(crate) mod transcript_kind;
mod version;

pub use capability_calls::{Format, Observation, Tool, OBSERVATION_KEY};
pub use cold_command::ColdCommand;
pub use driver_argv::{DriverDispatch, DRIVER_ESCAPE, DRIVER_VERB};
pub use dsh_rejoin::{
    plain_dsh_session_id, DshRejoinStanding, DshStreamMode, ResumeBoundary, DSH_REJOIN_STANDINGS,
};
pub use kind::{AdapterKind, DeclaredRootRejoin, V7RejoinPolicy};
pub use mcp::{harness_auth, HarnessAuthError, StrictCause};
pub use notice::{
    tool_identifier, HandsNotice, NoticeRefusal, ToolIdentifierRefusal, ACCESS,
    TOOL_IDENTIFIER_LIMIT,
};
pub use resume_pin::{ResumePin, ResumeVersion, UnmeasuredResume};
pub(crate) use route::route_form;
pub use route::{
    dsh_route, split_route, BoxedRoute, OPENCODE_ULTRA_BOXING, OPENCODE_ULTRA_ROUTE,
    PI_ULTRA_BOXING, PI_ULTRA_ROUTE,
};
pub use route_credential::{
    route_credential_delivery, sealed_servers, NotDeliveredReason, RouteCredentialDelivery,
    ROUTE_CREDENTIAL,
};
pub use serving_shape::ServingShape;
pub use transcript_kind::{
    driver_kind, driver_kinds, Kind as TranscriptKind, AGY_CONVERSATIONS_DIR, DSH_ENTRY_PREFIX,
    DSH_HOMES_DIR,
};
pub use version::{
    assess_harness_versions, compare_harness_version, compare_version_floor, is_plain_version,
    parse_observed_version, recordable_version, ObservedVersionReader, VersionCompatibility,
    VersionFloor,
};

use crate::native_controls::SealedBoundary;

/// The site standings measured for an `agy` rejoin through the driver, each
/// paired as `((boundary, hands), resume_shape)`: the unboxed work seat
/// (`not applicable`, `none`) with `stream-work-site` (#1227 slice 3,
/// decision 0075 addenda of 2026-11-29 and 2026-12-01), and the boxed work
/// seat (`namespace`, `boxed`) with `stream-work-site-boxed` (#1492, #1227
/// slice 4, decision 0075 addendum of 2026-12-01). Owned here in pure data
/// (decision 0132 ruling 8) as the one home of both the standings and their
/// shape names: `brokkr-runtime` offers an agy seat its declared root only
/// for a pair listed here (R5), and `brokkr-drivers` rejoins only an input
/// stating a listed standing against its paired shape (R6). R6 continues to
/// guard a wrapped seat (a custom command that itself invokes
/// `brokkr driver agy`), while alternate `brokkr driver` spellings such as
/// `driver -- agy` no longer run the `agy` driver and are refused before
/// launch (#1481).
pub const AGY_REJOIN_STANDINGS: [((&str, &str), &str); 2] = [
    (
        (brokkr_core::realms::NOT_APPLICABLE, "none"),
        "stream-work-site",
    ),
    (
        (brokkr_core::realms::Boundary::Namespace.word(), "boxed"),
        "stream-work-site-boxed",
    ),
];

/// Private start input for Vibe's per-attempt launch tree (decision 0177).
pub const VIBE_STAGE_ROOT: &str = "vibe_stage_root";

/// Private driver input carrying the engine-owned home for this site's kept sessions.
pub const KEPT_SESSION_HOME: &str = "kept_session_home";

/// Private driver input carrying the engine-verified text of `<workdir>/AGENTS.md`
/// for every harness (decision 0181).
pub const AGENTS_MD_TEXT: &str = "agents_md_text";

/// Private driver input carrying the engine watchdog's absolute monotonic
/// deadline in milliseconds (`CLOCK_MONOTONIC`), delivered only to the
/// `opencode` driver in `Start.input` so its bounded subcommands share the
/// exact kill instant the watchdog armed with.
pub const ATTEMPT_DEADLINE_MONO_MS: &str = "attempt_deadline_mono_ms";

/// Private driver argument carrying the executable declared by a Muse adapter.
pub const MUSE_BINARY_FLAG: &str = "--brokkr-muse-bin";

/// Private input carrying the latest time to acquire Muse’s login lock, in Unix milliseconds.
pub const MUSE_LOCK_DEADLINE: &str = "muse_lock_deadline";

/// The four site standings recognized for a `claude` rejoin through the driver
/// (#226; decision 0056 addendum; decision 0075 rule R6).
///
/// Modeling the closed set as an enum (decision 0071 rulings 2 and 3) makes
/// impossible `(boundary, hands)` pairs unrepresentable: each boxing boundary
/// pairs only with `"boxed"` and `"boxed-workspace"`, and unboxed
/// (`"not applicable"`) pairs only with `"none"` and `"work-site"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaudeRejoinStanding {
    /// Boxed work site under Brokkr's Linux user namespace
    /// (`namespace` / `boxed` -> `boxed-workspace`).
    BoxedNamespace,
    /// Boxed work site under macOS Seatbelt
    /// (`seatbelt` / `boxed` -> `boxed-workspace`).
    BoxedSeatbelt,
    /// Boxed work site in a pinned container
    /// (`container` / `boxed` -> `boxed-workspace`).
    BoxedContainer,
    /// Unboxed work site with no Brokkr hands
    /// (`not applicable` / `none` -> `work-site`).
    Unboxed,
}

impl ClaudeRejoinStanding {
    /// The wire boundary word paired with this standing.
    pub const fn boundary_word(self) -> &'static str {
        match self {
            Self::BoxedNamespace => brokkr_core::realms::Boundary::Namespace.word(),
            Self::BoxedSeatbelt => brokkr_core::realms::Boundary::Seatbelt.word(),
            Self::BoxedContainer => brokkr_core::realms::Boundary::Container.word(),
            Self::Unboxed => brokkr_core::realms::NOT_APPLICABLE,
        }
    }

    /// The wire hands word paired with this standing.
    pub const fn hands_word(self) -> &'static str {
        match self {
            Self::BoxedNamespace | Self::BoxedSeatbelt | Self::BoxedContainer => "boxed",
            Self::Unboxed => "none",
        }
    }

    /// The Claude resume shape name paired with this standing.
    pub const fn resume_shape(self) -> &'static str {
        match self {
            Self::BoxedNamespace | Self::BoxedSeatbelt | Self::BoxedContainer => "boxed-workspace",
            Self::Unboxed => "work-site",
        }
    }

    /// The boxed Claude rejoin standing for `boundary`, or `None` when
    /// `boundary` builds no Brokkr box (`harness`, `open`).
    pub const fn boxed(boundary: SealedBoundary) -> Option<Self> {
        match boundary {
            SealedBoundary::Namespace => Some(Self::BoxedNamespace),
            SealedBoundary::Seatbelt => Some(Self::BoxedSeatbelt),
            SealedBoundary::Container => Some(Self::BoxedContainer),
            SealedBoundary::Harness | SealedBoundary::Open => None,
        }
    }

    /// Parse a driver input's `(boundary, hands)` wire markers into a
    /// recognized Claude rejoin standing, or `None` when the pair is not listed.
    pub fn parse(boundary: &str, hands: &str) -> Option<Self> {
        CLAUDE_REJOIN_STANDINGS
            .into_iter()
            .find(|standing| standing.boundary_word() == boundary && standing.hands_word() == hands)
    }
}

/// The site standings recognized for a `claude` rejoin through the driver: the
/// three boxed work standings (`namespace`, `seatbelt`, `container` with
/// `boxed`) paired with `boxed-workspace`, and the unboxed work standing
/// (`not applicable` with `none`) paired with `work-site` (#226; decision 0056
/// addendum; decision 0075 rule R6). Owned here in pure data (decision 0132
/// ruling 8) as the one home of both the standings and their shape names:
/// `brokkr-drivers` parses a resume offer's `(boundary, hands)` standing into
/// [`ClaudeRejoinStanding`] and binds it directly to the launch's actual sealed
/// hands mode.
pub const CLAUDE_REJOIN_STANDINGS: [ClaudeRejoinStanding; 4] = [
    ClaudeRejoinStanding::BoxedNamespace,
    ClaudeRejoinStanding::BoxedSeatbelt,
    ClaudeRejoinStanding::BoxedContainer,
    ClaudeRejoinStanding::Unboxed,
];

/// The site standings measured for a `codex` rejoin through the driver:
/// the harnessed work site (`harness`, `none`) and inline work site
/// (`not applicable`, `none`) paired with `work-site`, and the boxed
/// namespace work site (`namespace`, `boxed`) paired with `boxed-workspace`
/// (proposed decision 0056 addendum of 2026-12-08). Owned here in pure data
/// (decision 0132 ruling 8) as the one home of both the standings and their
/// shape names: `brokkr-runtime` offers a Codex work seat its root only for
/// a standing listed here, and `brokkr-drivers` rejoins only an input stating
/// a listed standing against its paired shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CodexRejoinStanding {
    WorkSiteHarness,
    WorkSiteInline,
    BoxedNamespace,
}

impl CodexRejoinStanding {
    /// The `boundary` marker word this standing requires.
    const fn boundary(self) -> &'static str {
        match self {
            Self::WorkSiteHarness => brokkr_core::realms::Boundary::Harness.word(),
            Self::WorkSiteInline => brokkr_core::realms::NOT_APPLICABLE,
            Self::BoxedNamespace => brokkr_core::realms::Boundary::Namespace.word(),
        }
    }

    /// The `hands` marker word this standing requires.
    const fn hands(self) -> &'static str {
        match self {
            Self::WorkSiteHarness | Self::WorkSiteInline => "none",
            Self::BoxedNamespace => "boxed",
        }
    }

    /// The resume shape name paired with this standing.
    pub const fn shape(self) -> &'static str {
        match self {
            Self::WorkSiteHarness | Self::WorkSiteInline => "work-site",
            Self::BoxedNamespace => "boxed-workspace",
        }
    }

    /// Look up the listed standing for `(boundary, hands)`, or `None` when
    /// unlisted.
    pub fn lookup(boundary: &str, hands: &str) -> Option<Self> {
        CODEX_REJOIN_STANDINGS
            .iter()
            .copied()
            .find(|standing| standing.boundary() == boundary && standing.hands() == hands)
    }
}

/// Every listed [`CodexRejoinStanding`], in one authoritative table.
const CODEX_REJOIN_STANDINGS: [CodexRejoinStanding; 3] = [
    CodexRejoinStanding::WorkSiteHarness,
    CodexRejoinStanding::WorkSiteInline,
    CodexRejoinStanding::BoxedNamespace,
];

/// Claude's session selectors that stand alone, taking no value. The Claude
/// launch refuses them beside the ones that take one, and the capability
/// grammar reads a switch among them as a selector too (rebuild unit 13,
/// review F4).
pub const CLAUDE_SELECTORS_BARE: [&str; 8] = [
    "-c",
    "--continue",
    "--fork-session",
    "--bg",
    "--background",
    "--cloud",
    "-w",
    "--worktree",
];

/// The seat class word that rejoin offers and resume gates ask about
/// (`"work"`). Held once here beside [`resume_shape_covers`] so both the
/// engine's offer (`brokkr-runtime`) and the drivers' `resume_gate`
/// (`brokkr-drivers`) ask about the same class (decision 0071 ruling 5).
pub const REJOIN_SEAT_CLASS: &str = "work";

/// Whether a resume shape's declared `(classes, boundaries, hands)` covers a
/// site standing at `(class, boundary, hands)`: `class` among `classes`,
/// `boundary` among `boundaries`, and `shape_hands == Some(hands)`.
///
/// Owned here in pure data (decision 0132 ruling 8) as the one statement of
/// covering called by both the engine's offer (`brokkr-runtime`) and the
/// drivers' `resume_gate` (`brokkr-drivers`), so neither can check a subset of
/// the three members.
pub fn resume_shape_covers(
    classes: &[&str],
    boundaries: &[&str],
    shape_hands: Option<&str>,
    class: &str,
    boundary: &str,
    hands: &str,
) -> bool {
    classes.contains(&class) && boundaries.contains(&boundary) && shape_hands == Some(hands)
}

#[cfg(test)]
mod tests;
