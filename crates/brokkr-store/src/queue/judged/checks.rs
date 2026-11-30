//! Canonical `NOT NULL` column lists and `CHECK` expression tables for
//! `provider_cooldowns`, `provider_lifts`, and `provider_lift_probes`
//! (decision 0106 slice 0106c1, #1035).

use crate::queue::refusal::{NotNullColumn, SchemaCheck};

pub(in crate::queue::judged) const COOLDOWN_NOT_NULLS: &[NotNullColumn] = &[
    NotNullColumn::RunId,
    NotNullColumn::EventSeq,
    NotNullColumn::Site,
    NotNullColumn::Provider,
    NotNullColumn::Route,
    NotNullColumn::UntilAt,
    NotNullColumn::Reason,
    NotNullColumn::Rounds,
    NotNullColumn::RecordedAt,
];

pub(in crate::queue::judged) const COOLDOWN_CHECKS_V4: &[(SchemaCheck, &str)] = &[
    (SchemaCheck::ProviderNamed, "length(provider) > 0"),
    (SchemaCheck::RouteNamed, "length(route) > 0"),
    (SchemaCheck::UntilIsSeconds, "typeof(until_at) = 'integer'"),
    (SchemaCheck::ReasonNamed, "length(reason) > 0"),
    (
        SchemaCheck::RetryAfterPositive,
        "retry_after_seconds IS NULL OR (typeof(retry_after_seconds) = 'integer' AND retry_after_seconds > 0)",
    ),
    (
        SchemaCheck::RoundsWhole,
        "typeof(rounds) = 'integer' AND rounds >= 1",
    ),
    (
        SchemaCheck::RecordedIsSeconds,
        "typeof(recorded_at) = 'integer'",
    ),
    (SchemaCheck::UntilAfterRecord, "until_at > recorded_at"),
];

pub(in crate::queue::judged) const COOLDOWN_CHECKS_V7: &[(SchemaCheck, &str)] = &[
    (
        SchemaCheck::MaxPositive,
        "max_seconds IS NULL OR (typeof(max_seconds) = 'integer' AND max_seconds > 0)",
    ),
    (
        SchemaCheck::HeldNamesItsMaximum,
        "(held IS NULL AND max_seconds IS NULL) OR (held IS 1 AND max_seconds IS NOT NULL)",
    ),
];

pub(in crate::queue::judged) const LIFT_NOT_NULLS: &[NotNullColumn] = &[
    NotNullColumn::CommandId,
    NotNullColumn::RunId,
    NotNullColumn::EffectId,
    NotNullColumn::Site,
    NotNullColumn::Rounds,
    NotNullColumn::Probe,
    NotNullColumn::Provider,
    NotNullColumn::Route,
    NotNullColumn::UntilAt,
    NotNullColumn::Operator,
    NotNullColumn::Reason,
    NotNullColumn::RecordedAt,
];

pub(in crate::queue::judged) const LIFT_CHECKS: &[(SchemaCheck, &str)] = &[
    (SchemaCheck::LiftSeqPositive, "seq >= 1"),
    (
        SchemaCheck::LiftCommandNamed,
        "typeof(command_id) = 'text' AND length(command_id) > 0",
    ),
    (
        SchemaCheck::LiftRunNamed,
        "typeof(run_id) = 'text' AND length(run_id) > 0",
    ),
    (
        SchemaCheck::LiftEffectNamed,
        "typeof(effect_id) = 'text' AND length(effect_id) > 0",
    ),
    (SchemaCheck::LiftSiteIsText, "typeof(site) = 'text'"),
    (
        SchemaCheck::LiftRoundsWhole,
        "typeof(rounds) = 'integer' AND rounds >= 1",
    ),
    (
        SchemaCheck::LiftProbeNamed,
        "typeof(probe) = 'text' AND length(probe) > 0",
    ),
    (
        SchemaCheck::LiftProviderNamed,
        "typeof(provider) = 'text' AND length(provider) > 0",
    ),
    (
        SchemaCheck::LiftRouteNamed,
        "typeof(route) = 'text' AND length(route) > 0",
    ),
    (
        SchemaCheck::LiftUntilIsSeconds,
        "typeof(until_at) = 'integer'",
    ),
    (
        SchemaCheck::LiftOperatorNamed,
        "typeof(operator) = 'text' AND length(operator) > 0",
    ),
    (
        SchemaCheck::LiftReasonNamed,
        "typeof(reason) = 'text' AND length(reason) > 0",
    ),
    (
        SchemaCheck::LiftRecordedIsSeconds,
        "typeof(recorded_at) = 'integer'",
    ),
];

pub(in crate::queue::judged) const PROBE_NOT_NULLS: &[NotNullColumn] = &[NotNullColumn::Kind];

pub(in crate::queue::judged) const PROBE_CHECKS: &[(SchemaCheck, &str)] = &[
    (SchemaCheck::LiftProbeSeqPositive, "seq >= 1"),
    (
        SchemaCheck::LiftProbeKindNamed,
        "typeof(kind) = 'text' AND kind IN ('start', 'answer')",
    ),
    (
        SchemaCheck::LiftProbeTokenNamed,
        "probe IS NULL OR (typeof(probe) = 'text' AND length(probe) > 0)",
    ),
    (
        SchemaCheck::LiftProbeLiftWhole,
        "lift IS NULL OR (typeof(lift) = 'integer' AND lift >= 1)",
    ),
    (
        SchemaCheck::LiftProbeRunNamed,
        "run_id IS NULL OR (typeof(run_id) = 'text' AND length(run_id) > 0)",
    ),
    (
        SchemaCheck::LiftProbeEffectNamed,
        "effect_id IS NULL OR (typeof(effect_id) = 'text' AND length(effect_id) > 0)",
    ),
    (
        SchemaCheck::LiftProbeSiteIsText,
        "site IS NULL OR typeof(site) = 'text'",
    ),
    (
        SchemaCheck::LiftProbeRoundsWhole,
        "rounds IS NULL OR (typeof(rounds) = 'integer' AND rounds >= 1)",
    ),
    (
        SchemaCheck::LiftProbeProviderNamed,
        "provider IS NULL OR (typeof(provider) = 'text' AND length(provider) > 0)",
    ),
    (
        SchemaCheck::LiftProbeRouteNamed,
        "route IS NULL OR (typeof(route) = 'text' AND length(route) > 0)",
    ),
    (
        SchemaCheck::LiftProbeClearedWhole,
        "cleared_through_seq IS NULL OR (typeof(cleared_through_seq) = 'integer' AND cleared_through_seq >= 0)",
    ),
    (
        SchemaCheck::LiftProbeStartedIsSeconds,
        "started_at IS NULL OR typeof(started_at) = 'integer'",
    ),
    (
        SchemaCheck::LiftProbeStartSeqWhole,
        "start_seq IS NULL OR (typeof(start_seq) = 'integer' AND start_seq >= 1)",
    ),
    (
        SchemaCheck::LiftProbeAnsweredIsSeconds,
        "answered_at IS NULL OR typeof(answered_at) = 'integer'",
    ),
    (
        SchemaCheck::LiftProbeAnswerAfterStart,
        "start_seq IS NULL OR start_seq < seq",
    ),
    (
        SchemaCheck::LiftProbeColumnsMatchKind,
        "(kind = 'start' AND probe IS NOT NULL AND run_id IS NOT NULL AND effect_id IS NOT NULL AND site IS NOT NULL AND rounds IS NOT NULL AND provider IS NOT NULL AND route IS NOT NULL AND cleared_through_seq IS NOT NULL AND started_at IS NOT NULL AND start_seq IS NULL AND answered_at IS NULL) OR (kind = 'answer' AND probe IS NULL AND lift IS NULL AND run_id IS NULL AND effect_id IS NULL AND site IS NULL AND rounds IS NULL AND provider IS NULL AND route IS NULL AND cleared_through_seq IS NULL AND started_at IS NULL AND start_seq IS NOT NULL AND answered_at IS NOT NULL)",
    ),
];
