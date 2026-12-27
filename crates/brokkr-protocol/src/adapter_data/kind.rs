//! The built-in adapter kinds: `brokkr driver <word>`, one kind per word.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdapterKind {
    Claude,
    Lanetally,
    Codex,
    Dsh,
    /// Qoder CLI, a provisional harness at level 1 (#1178; decision 0075):
    /// unboxed, never a gate, and never resumed.
    Qoder,
    /// A provisional harness with unboxed resume and boxed hands.
    Opencode,
    /// Antigravity CLI, a trusted harness (#1200; decision 0075): unboxed,
    /// except where its site boxes its hands (level 3, #1224). An unboxed or
    /// boxed work seat rejoins the conversation it kept when the engine offers
    /// it (#1227 slices 3 and 4, #1492, rules R5 and R6).
    Agy,
    Exec,
    /// A provisional harness with unboxed resume and boxed hands (#1649).
    Pi,
    /// Grok Build, a provisional harness with unboxed kept sessions and boxed hands (#1680, #1681).
    Grok,
    /// Muse Code, a provisional level-one harness (#1682).
    Muse,
    /// Mistral Vibe, a provisional harness with unboxed resume and boxed hands (#1743).
    Vibe,
}

impl AdapterKind {
    pub fn parse(name: &str) -> Option<AdapterKind> {
        crate::native_controls::descriptor::ALL
            .iter()
            .find(|entry| entry.command_name == name)
            .map(|entry| entry.kind)
    }

    /// Every built-in kind, in descriptor order.
    pub const ALL: &[Self] = &{
        use crate::native_controls::descriptor::ALL;
        let mut kinds = [Self::Exec; ALL.len()];
        let mut index = 0;
        while index < ALL.len() {
            kinds[index] = ALL[index].kind;
            index += 1;
        }
        kinds
    };

    /// Whether this driver uses the engine's keyed tree to keep its sessions.
    pub fn keeps_sessions_in_engine_tree(self) -> bool {
        self.kept_rejoin_standing().is_some()
    }

    /// Whether this driver reads the engine watchdog's absolute monotonic
    /// deadline (`ATTEMPT_DEADLINE_MONO_MS`) from `Start.input` so its bounded
    /// subcommands share one deadline instant with the watchdog.
    pub const fn receives_attempt_deadline(self) -> bool {
        matches!(self, Self::Opencode)
    }

    /// The measured boundary and hands, paired with the shape for rejoining a kept root.
    pub const fn kept_rejoin_standing(
        self,
    ) -> Option<((&'static str, &'static str), &'static str)> {
        match crate::native_controls::descriptor::of(self)
            .kept_rejoin_standings
            .first()
        {
            Some(&standing) => Some(standing),
            None => None,
        }
    }

    /// Every measured boundary-and-hands standing paired with the shape for
    /// rejoining a kept root. A harness that keeps sessions at more than one
    /// standing (Qoder, unboxed and boxed) lists each here; the first is
    /// [`Self::kept_rejoin_standing`].
    pub const fn kept_rejoin_standings(
        self,
    ) -> &'static [((&'static str, &'static str), &'static str)] {
        crate::native_controls::descriptor::of(self).kept_rejoin_standings
    }

    /// Whether this harness serves only offices admitted to the provisional tier.
    pub fn requires_provisional_office(self) -> bool {
        crate::native_controls::descriptor::of(self).requires_provisional_office
    }

    /// Whether this driver keeps v7's open rejoin roads, binds them to
    /// measured standings, or closes them.
    pub const fn v7_rejoin_policy(self) -> V7RejoinPolicy {
        crate::native_controls::descriptor::of(self).v7_rejoin_policy
    }

    /// How this driver may rejoin its adapter's declared `root_session`.
    pub const fn declared_root_rejoin(self) -> DeclaredRootRejoin {
        crate::native_controls::descriptor::of(self).declared_root_rejoin
    }

    /// Whether this driver's MCP carriage carries brokered server sets.
    pub const fn carries_mcp_brokers(self) -> bool {
        crate::native_controls::descriptor::of(self).carries_mcp_brokers
    }

    /// Whether this driver exposes a model MCP surface.
    pub const fn has_model_mcp_surface(self) -> bool {
        crate::native_controls::descriptor::of(self).has_model_mcp_surface
    }

    /// Whether this driver composes its boxed launch whole, with no compiled
    /// fragment to keep an unmeasured boxed seat boxed (decision 0115 ruling 7).
    pub const fn composes_boxed_launch_whole(self) -> bool {
        matches!(
            crate::native_controls::descriptor::of(self).boxed_launch,
            crate::native_controls::descriptor::BoxedLaunch::DriverComposed
        )
    }

    /// Driver argument flag that carries the adapter's declared binary, if any.
    pub fn binary_flag(self) -> Option<&'static str> {
        crate::native_controls::descriptor::of(self).binary_flag
    }

    /// Driver input key carrying the login-lock deadline in Unix milliseconds, if any.
    pub fn lock_deadline_key(self) -> Option<&'static str> {
        crate::native_controls::descriptor::of(self).lock_deadline_key
    }

    /// The word `brokkr driver <word>` names this kind by.
    pub fn command_name(self) -> &'static str {
        crate::native_controls::descriptor::of(self).command_name
    }

    /// The built-in capability label, before any host display override.
    pub fn capability_name(self) -> &'static str {
        crate::native_controls::descriptor::of(self)
            .driver_names
            .capability
    }

    /// The finish step written to journals, independent of host configuration.
    pub fn session_finished(self) -> &'static str {
        crate::native_controls::descriptor::of(self)
            .driver_names
            .finished
    }

    /// The harness identity carried by checkpoint metadata.
    pub fn checkpoint_harness(self) -> &'static str {
        let descriptor = crate::native_controls::descriptor::of(self);
        descriptor
            .checkpoint_harness
            .unwrap_or(descriptor.command_name)
    }
}

/// Whether a built-in harness keeps v7's open rejoin roads, binds them to
/// measured standings, or closes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum V7RejoinPolicy {
    Open,
    Closed,
    StandingBound,
}

/// How a built-in harness may rejoin its adapter's declared `root_session`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclaredRootRejoin {
    /// Never offered a declared root.
    Closed,
    /// Offered only at the engine-kept standing declared on the descriptor.
    KeptStandingOnly,
    /// Offered at a standing paired in the measured standing table when no kept standing applies.
    MeasuredStandings,
    /// Offered for any named `supported` shape that covers the site.
    AnyCoveringShape,
}
