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
    pub const fn as_str(self) -> &'static str {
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
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotNullColumn {
    RunId = 0,
    EventSeq = 1,
    Site = 2,
    Provider = 3,
    Route = 4,
    UntilAt = 5,
    Reason = 6,
    Rounds = 7,
    RecordedAt = 8,
    CommandId = 9,
    EffectId = 10,
    Probe = 11,
    Operator = 12,
    Kind = 13,
}

impl NotNullColumn {
    const NAMES: [&'static str; 14] = [
        "run_id",
        "event_seq",
        "site",
        "provider",
        "route",
        "until_at",
        "reason",
        "rounds",
        "recorded_at",
        "command_id",
        "effect_id",
        "probe",
        "operator",
        "kind",
    ];

    /// The column's SQL name in the canonical schema.
    pub const fn as_str(self) -> &'static str {
        Self::NAMES[self as usize]
    }
}

impl std::fmt::Display for NotNullColumn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A named `CHECK` constraint from the canonical DDL of `provider_cooldowns`,
/// `provider_lifts`, or `provider_lift_probes` (decision 0071 ruling 3,
/// decision 0106 slice 0106c1, #1035).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaCheck {
    ProviderNamed = 0,
    RouteNamed = 1,
    UntilIsSeconds = 2,
    ReasonNamed = 3,
    RetryAfterPositive = 4,
    RoundsWhole = 5,
    RecordedIsSeconds = 6,
    UntilAfterRecord = 7,
    MaxPositive = 8,
    HeldNamesItsMaximum = 9,
    LiftSeqPositive = 10,
    LiftCommandNamed = 11,
    LiftRunNamed = 12,
    LiftEffectNamed = 13,
    LiftSiteIsText = 14,
    LiftRoundsWhole = 15,
    LiftProbeNamed = 16,
    LiftProviderNamed = 17,
    LiftRouteNamed = 18,
    LiftUntilIsSeconds = 19,
    LiftOperatorNamed = 20,
    LiftReasonNamed = 21,
    LiftRecordedIsSeconds = 22,
    LiftProbeSeqPositive = 23,
    LiftProbeKindNamed = 24,
    LiftProbeTokenNamed = 25,
    LiftProbeLiftWhole = 26,
    LiftProbeRunNamed = 27,
    LiftProbeEffectNamed = 28,
    LiftProbeSiteIsText = 29,
    LiftProbeRoundsWhole = 30,
    LiftProbeProviderNamed = 31,
    LiftProbeRouteNamed = 32,
    LiftProbeClearedWhole = 33,
    LiftProbeStartedIsSeconds = 34,
    LiftProbeStartSeqWhole = 35,
    LiftProbeAnsweredIsSeconds = 36,
    LiftProbeAnswerAfterStart = 37,
    LiftProbeColumnsMatchKind = 38,
}

impl SchemaCheck {
    const NAMES: [&'static str; 39] = [
        "provider_named",
        "route_named",
        "until_is_seconds",
        "reason_named",
        "retry_after_positive",
        "rounds_whole",
        "recorded_is_seconds",
        "until_after_record",
        "max_positive",
        "held_names_its_maximum",
        "lift_seq_positive",
        "lift_command_named",
        "lift_run_named",
        "lift_effect_named",
        "lift_site_is_text",
        "lift_rounds_whole",
        "lift_probe_named",
        "lift_provider_named",
        "lift_route_named",
        "lift_until_is_seconds",
        "lift_operator_named",
        "lift_reason_named",
        "lift_recorded_is_seconds",
        "lift_probe_seq_positive",
        "lift_probe_kind_named",
        "lift_probe_token_named",
        "lift_probe_lift_whole",
        "lift_probe_run_named",
        "lift_probe_effect_named",
        "lift_probe_site_is_text",
        "lift_probe_rounds_whole",
        "lift_probe_provider_named",
        "lift_probe_route_named",
        "lift_probe_cleared_whole",
        "lift_probe_started_is_seconds",
        "lift_probe_start_seq_whole",
        "lift_probe_answered_is_seconds",
        "lift_probe_answer_after_start",
        "lift_probe_columns_match_kind",
    ];

    /// The `CONSTRAINT <name>` identifier in the canonical DDL.
    pub const fn as_str(self) -> &'static str {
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
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForeignKeyParent {
    Runs = 0,
    Events = 1,
    ProviderLifts = 2,
    ProviderLiftProbes = 3,
}

impl ForeignKeyParent {
    const NAMES: [&'static str; 4] = ["runs", "events", "provider_lifts", "provider_lift_probes"];

    /// The parent table's SQL name.
    pub const fn as_str(self) -> &'static str {
        Self::NAMES[self as usize]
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
