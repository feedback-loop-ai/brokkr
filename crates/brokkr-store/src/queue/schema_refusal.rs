//! Typed schema-drift and constraint-violation payloads carried by
//! [`super::refusal::QueueRefusal`] (decision 0071 ruling 3, decision 0106
//! slice 0106c1, #1035).

/// How a judged queue table's stored `sqlite_schema` departed from its
/// canonical objects (decision 0106 slice 0106c1, #1035).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaDriftKind {
    Missing,
    Changed,
    Extra,
}

/// The kind of `sqlite_schema` object a [`QueueSchemaDrift`] names (decision
/// 0071 ruling 3, decision 0106 slice 0106c1, #1035).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaObjectKind {
    Table,
    Index,
    Trigger,
}

impl SchemaObjectKind {
    /// The `sqlite_schema.type` word this kind names.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::Index => "index",
            Self::Trigger => "trigger",
        }
    }
}

impl std::fmt::Display for SchemaObjectKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One non-canonical object found in `sqlite_schema` for a judged queue table
/// (decision 0106 slice 0106c1, #1035), boxed so [`super::refusal::QueueRefusal`]
/// stays small.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueSchemaDrift {
    pub table: &'static str,
    pub kind: SchemaObjectKind,
    pub object: String,
    pub drift: SchemaDriftKind,
}

impl std::fmt::Display for QueueSchemaDrift {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.drift {
            SchemaDriftKind::Missing => write!(
                f,
                "the journal's {} schema is missing {} '{}' (no such {}: {})",
                self.table, self.kind, self.object, self.kind, self.object
            ),
            SchemaDriftKind::Changed => write!(
                f,
                "the journal's {} schema has changed {} '{}'",
                self.table, self.kind, self.object
            ),
            SchemaDriftKind::Extra => write!(
                f,
                "the journal's {} schema has unexpected {} '{}'",
                self.table, self.kind, self.object
            ),
        }
    }
}

/// A `NOT NULL` column on a judged queue table (decision 0071 ruling 3,
/// decision 0106 slice 0106c1, #1035).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotNullColumn {
    RunId,
    EventSeq,
    Site,
    Provider,
    Route,
    UntilAt,
    Reason,
    Rounds,
    RecordedAt,
    CommandId,
    EffectId,
    Probe,
    Operator,
    Kind,
}

impl NotNullColumn {
    /// The column's SQL name in the canonical schema.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::RunId => "run_id",
            Self::EventSeq => "event_seq",
            Self::Site => "site",
            Self::Provider => "provider",
            Self::Route => "route",
            Self::UntilAt => "until_at",
            Self::Reason => "reason",
            Self::Rounds => "rounds",
            Self::RecordedAt => "recorded_at",
            Self::CommandId => "command_id",
            Self::EffectId => "effect_id",
            Self::Probe => "probe",
            Self::Operator => "operator",
            Self::Kind => "kind",
        }
    }
}

impl std::fmt::Display for NotNullColumn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Define [`SchemaCheck`] with each variant paired directly with its canonical
/// SQL `CONSTRAINT` name in one table, so reordering or adding a variant cannot
/// drift from its name while [`SchemaCheck::as_str`] stays within decision 0071
/// ruling 4's cyclomatic-complexity ceiling of 15 (a 39-arm `match` would be
/// CC 40).
macro_rules! define_schema_checks {
    ($($(#[$meta:meta])* $variant:ident => $name:literal),+ $(,)?) => {
        /// A named `CHECK` constraint from the canonical DDL of `provider_cooldowns`,
        /// `provider_lifts`, or `provider_lift_probes` (decision 0071 ruling 3,
        /// decision 0106 slice 0106c1, #1035).
        #[repr(u8)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum SchemaCheck {
            $($(#[$meta])* $variant),+
        }

        impl SchemaCheck {
            const NAMES: &'static [&'static str] = &[$($name),+];
        }
    };
}

define_schema_checks! {
    ProviderNamed => "provider_named",
    RouteNamed => "route_named",
    UntilIsSeconds => "until_is_seconds",
    ReasonNamed => "reason_named",
    RetryAfterPositive => "retry_after_positive",
    RoundsWhole => "rounds_whole",
    RecordedIsSeconds => "recorded_is_seconds",
    UntilAfterRecord => "until_after_record",
    MaxPositive => "max_positive",
    HeldNamesItsMaximum => "held_names_its_maximum",
    LiftSeqPositive => "lift_seq_positive",
    LiftCommandNamed => "lift_command_named",
    LiftRunNamed => "lift_run_named",
    LiftEffectNamed => "lift_effect_named",
    LiftSiteIsText => "lift_site_is_text",
    LiftRoundsWhole => "lift_rounds_whole",
    LiftProbeNamed => "lift_probe_named",
    LiftProviderNamed => "lift_provider_named",
    LiftRouteNamed => "lift_route_named",
    LiftUntilIsSeconds => "lift_until_is_seconds",
    LiftOperatorNamed => "lift_operator_named",
    LiftReasonNamed => "lift_reason_named",
    LiftRecordedIsSeconds => "lift_recorded_is_seconds",
    LiftProbeSeqPositive => "lift_probe_seq_positive",
    LiftProbeKindNamed => "lift_probe_kind_named",
    LiftProbeTokenNamed => "lift_probe_token_named",
    LiftProbeLiftWhole => "lift_probe_lift_whole",
    LiftProbeRunNamed => "lift_probe_run_named",
    LiftProbeEffectNamed => "lift_probe_effect_named",
    LiftProbeSiteIsText => "lift_probe_site_is_text",
    LiftProbeRoundsWhole => "lift_probe_rounds_whole",
    LiftProbeProviderNamed => "lift_probe_provider_named",
    LiftProbeRouteNamed => "lift_probe_route_named",
    LiftProbeClearedWhole => "lift_probe_cleared_whole",
    LiftProbeStartedIsSeconds => "lift_probe_started_is_seconds",
    LiftProbeStartSeqWhole => "lift_probe_start_seq_whole",
    LiftProbeAnsweredIsSeconds => "lift_probe_answered_is_seconds",
    LiftProbeAnswerAfterStart => "lift_probe_answer_after_start",
    LiftProbeColumnsMatchKind => "lift_probe_columns_match_kind",
}

impl SchemaCheck {
    /// The `CONSTRAINT <name>` identifier in the canonical DDL.
    ///
    /// Indexed into the paired table emitted by `define_schema_checks!` to keep
    /// cyclomatic complexity at 1 (decision 0071 ruling 4 caps new functions at
    /// 15, which a 39-arm `match` would exceed).
    pub(crate) const fn as_str(self) -> &'static str {
        Self::NAMES[self as usize]
    }
}

impl std::fmt::Display for SchemaCheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A parent table referenced by a canonical `FOREIGN KEY` constraint on a
/// judged queue table (decision 0071 ruling 3, decision 0106 slice 0106c1,
/// #1035).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForeignKeyParent {
    Runs,
    Events,
    ProviderLifts,
    ProviderLiftProbes,
}

impl ForeignKeyParent {
    /// The parent table's SQL name.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Runs => "runs",
            Self::Events => "events",
            Self::ProviderLifts => "provider_lifts",
            Self::ProviderLiftProbes => "provider_lift_probes",
        }
    }
}

impl std::fmt::Display for ForeignKeyParent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Which canonical constraint a [`TableConstraintViolation`] names, or an
/// unmapped violation SQLite reported without a canonical constraint name
/// (decision 0071 ruling 3, decision 0106 slice 0106c1, #1035).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableConstraint {
    /// A canonical `NOT NULL` column constraint.
    NotNull(NotNullColumn),
    /// A canonical named `CHECK` constraint.
    Check(SchemaCheck),
    /// A canonical `FOREIGN KEY` constraint naming its parent table.
    ForeignKey(ForeignKeyParent),
    /// A violation SQLite reported without a canonical constraint name it maps
    /// to, carrying the table, the row's `seq` if known, and SQLite's message.
    Unmapped {
        table: &'static str,
        seq: Option<i64>,
        detail: String,
    },
}

impl std::fmt::Display for TableConstraint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotNull(column) => write!(f, "{column} NOT NULL"),
            Self::Check(check) => f.write_str(check.as_str()),
            Self::ForeignKey(parent) => write!(f, "foreign key to {parent}"),
            Self::Unmapped { detail, .. } => f.write_str(detail),
        }
    }
}

/// One SQLite constraint violation (`NOT NULL`, `CHECK`, or `FOREIGN KEY`)
/// reported on a judged queue table (decision 0106 slice 0106c1, #1035), boxed
/// so [`super::refusal::QueueRefusal`] stays small.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableConstraintViolation {
    pub table: &'static str,
    pub constraint: TableConstraint,
    pub seq: Option<i64>,
}

impl std::fmt::Display for TableConstraintViolation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.seq {
            Some(seq) => write!(
                f,
                "the journal's {} row {} violates {}",
                self.table, seq, self.constraint
            ),
            None => write!(
                f,
                "the journal's {} violates {}",
                self.table, self.constraint
            ),
        }
    }
}
