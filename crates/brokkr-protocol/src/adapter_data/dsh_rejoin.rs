//! Authoritative site standings and stream modes for a `dsh` rejoin
//! (proposed decision 0056 addendum of 2026-12-08; decision 0132 ruling 8).

use brokkr_core::realms::Boundary;

/// The recorded boundary of a resume origin, including a site without hands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumeBoundary {
    /// A site with a recorded boundary.
    Bounded(Boundary),
    /// A site without a boundary.
    NoHands,
}

impl ResumeBoundary {
    /// Read a recorded boundary word. Unknown words supply no evidence.
    pub fn from_recorded(word: &str) -> Option<Self> {
        Boundary::from_recorded(word).map(|site| match site {
            Some(boundary) => Self::Bounded(boundary),
            None => Self::NoHands,
        })
    }

    /// The word carried on the wire and in the journal.
    pub const fn word(self) -> &'static str {
        match self {
            Self::Bounded(boundary) => boundary.word(),
            Self::NoHands => brokkr_core::realms::NOT_APPLICABLE,
        }
    }
}

/// The closed set of site standings measured for a `dsh` rejoin through the
/// driver, each paired with its exact `(boundary, hands)` standing and
/// `adapters/dsh.json` resume shape name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DshRejoinStanding {
    /// Boxed work seat on Linux namespace (`("namespace", "boxed")` -> `"headless-boxed"`).
    HeadlessBoxedNamespace,
    /// Unboxed work seat (`("not applicable", "none")` -> `"headless-work"`).
    HeadlessWork,
}

impl DshRejoinStanding {
    /// The boundary word this standing requires.
    pub const fn boundary(self) -> &'static str {
        self.resume_boundary().word()
    }

    /// The typed boundary evidence this standing requires.
    pub const fn resume_boundary(self) -> ResumeBoundary {
        match self {
            Self::HeadlessBoxedNamespace => ResumeBoundary::Bounded(Boundary::Namespace),
            Self::HeadlessWork => ResumeBoundary::NoHands,
        }
    }

    /// The hands word this standing requires.
    pub const fn hands(self) -> &'static str {
        match self {
            Self::HeadlessBoxedNamespace => "boxed",
            Self::HeadlessWork => "none",
        }
    }

    /// The resume shape name paired with this standing in `adapters/dsh.json`.
    pub const fn shape(self) -> &'static str {
        match self {
            Self::HeadlessBoxedNamespace => "headless-boxed",
            Self::HeadlessWork => "headless-work",
        }
    }

    /// Look up the listed standing matching `(boundary, hands)`, or `None`
    /// when the pair is unlisted.
    pub fn parse(boundary: &str, hands: &str) -> Option<Self> {
        DSH_REJOIN_STANDINGS
            .iter()
            .copied()
            .find(|standing| standing.boundary() == boundary && standing.hands() == hands)
    }
}

/// Every listed DSH rejoin standing, in canonical order. Owned here in pure
/// data so both driver gates and tests read one home (decision 0071 ruling 5).
pub const DSH_REJOIN_STANDINGS: [DshRejoinStanding; 2] = [
    DshRejoinStanding::HeadlessBoxedNamespace,
    DshRejoinStanding::HeadlessWork,
];

/// How a qualified DSH launch streams stdout and builds its serving command.
///
/// The two modes never overlap:
/// - `LegacyPlugin` is selected when `identity.wrapper_digest` is declared
///   (`0.1.5-rc.1` `extensions/dsh/plugin-cli-session/`).
/// - `NativeJson` is selected only when `identity.wrapper_digest` is absent
///   and the launch runs in a fresh empty engine-only `DSH_HOME` (`0.2.2-rc.5`
///   native `--json --session-id` resume).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DshStreamMode {
    /// Legacy `0.1.5-rc.1` plugin route: `--output-format stream-json --new|--session <id>`.
    LegacyPlugin,
    /// Native `0.2.2-rc.5` headless JSON route: `--json [--session-id <id>]`
    /// plus `--approval-policy never` (preserving inherited `DSH_PERMISSION_MODE`
    /// per decision 0054 ruling 2 rather than overriding `--permission-mode`).
    NativeJson(DshRejoinStanding),
}

/// The single shared session-identifier grammar for DSH serving commands and
/// seat-record v5: 1–80 ASCII characters, alphanumeric first, then ASCII
/// alphanumerics, underscores, and hyphens (decision 0071 ruling 5).
pub fn plain_dsh_session_id(id: &str) -> bool {
    let mut characters = id.chars();
    matches!(characters.next(), Some(first) if first.is_ascii_alphanumeric())
        && id.len() <= 80
        && characters.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}
