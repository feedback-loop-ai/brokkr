//! Exhaustive contract tests for the single per-harness descriptor table
//! (decision 0133 ruling 6).

use std::collections::BTreeSet;

use crate::adapter_data::transcript_kind::Kind as TranscriptKind;
use crate::adapter_data::{
    driver_kind, AdapterKind, ColdCommand, DeclaredRootRejoin, ServingShape, V7RejoinPolicy,
};
use crate::native_controls::{delivers_flagless_selection, grammar, known_powers};

use super::{
    by_name, composition, delivery, final_argv, mcp_carrier, of, sandbox_flag, supports_tool_lists,
    BoxedLaunch, CompositionKind, DeliveryCheck, FinalArgvShape, McpCarrier, SelectionDelivery,
    ALL, DSH_DEFAULT_ROUTE,
};

struct Expected {
    kind: AdapterKind,
    name: &'static str,
    shape: Option<ServingShape>,
    cold: Option<ColdCommand>,
    transcript: Option<TranscriptKind>,
    route: Option<&'static str>,
    argv_shape: FinalArgvShape,
    powers: &'static [&'static str],
    comp: CompositionKind,
    selection: SelectionDelivery,
    mcp: McpCarrier,
    deliv: DeliveryCheck,
    v7_rejoin: V7RejoinPolicy,
    declared_root: DeclaredRootRejoin,
    mcp_brokers: bool,
    model_mcp: bool,
    boxed_launch: BoxedLaunch,
    sandbox: Option<&'static str>,
}

const OPAQUE_EXPECTED: Expected = Expected {
    kind: AdapterKind::Exec,
    name: "",
    shape: None,
    cold: None,
    transcript: None,
    route: None,
    argv_shape: FinalArgvShape::Flat,
    powers: &[],
    comp: CompositionKind::Opaque,
    selection: SelectionDelivery::ListFlags,
    mcp: McpCarrier::OutOfBand,
    deliv: DeliveryCheck::None,
    v7_rejoin: V7RejoinPolicy::Closed,
    declared_root: DeclaredRootRejoin::Closed,
    mcp_brokers: false,
    model_mcp: true,
    boxed_launch: BoxedLaunch::Compiled,
    sandbox: None,
};

const EXPECTED: [Expected; 12] = [
    Expected {
        kind: AdapterKind::Claude,
        name: "claude",
        v7_rejoin: V7RejoinPolicy::Open,
        declared_root: DeclaredRootRejoin::AnyCoveringShape,
        mcp_brokers: true,
        shape: Some(ServingShape::Claude),
        cold: Some(ColdCommand::Claude),
        transcript: Some(TranscriptKind::ClaudeSession),
        powers: &["web-search", "web-fetch"],
        comp: CompositionKind::ToolLists,
        mcp: McpCarrier::ClaudeDocument,
        deliv: DeliveryCheck::ToolLists,
        ..OPAQUE_EXPECTED
    },
    Expected {
        kind: AdapterKind::Lanetally,
        name: "lanetally",
        v7_rejoin: V7RejoinPolicy::Open,
        declared_root: DeclaredRootRejoin::AnyCoveringShape,
        mcp_brokers: true,
        shape: Some(ServingShape::Claude),
        cold: Some(ColdCommand::Lanetally),
        transcript: Some(TranscriptKind::ClaudeSession),
        comp: CompositionKind::ToolLists,
        mcp: McpCarrier::ClaudeDocument,
        deliv: DeliveryCheck::ToolLists,
        ..OPAQUE_EXPECTED
    },
    Expected {
        kind: AdapterKind::Codex,
        name: "codex",
        v7_rejoin: V7RejoinPolicy::StandingBound,
        declared_root: DeclaredRootRejoin::AnyCoveringShape,
        shape: Some(ServingShape::Codex),
        cold: Some(ColdCommand::Codex),
        transcript: Some(TranscriptKind::CodexThread),
        argv_shape: FinalArgvShape::CodexExec,
        powers: &["web-search"],
        comp: CompositionKind::ManagedArgv,
        mcp: McpCarrier::CodexConfig,
        deliv: DeliveryCheck::MeasuredOff,
        sandbox: Some("--sandbox"),
        ..OPAQUE_EXPECTED
    },
    Expected {
        kind: AdapterKind::Dsh,
        name: "dsh",
        v7_rejoin: V7RejoinPolicy::Open,
        declared_root: DeclaredRootRejoin::AnyCoveringShape,
        shape: Some(ServingShape::Dsh),
        cold: Some(ColdCommand::Dsh),
        transcript: Some(TranscriptKind::DshSession),
        route: Some(DSH_DEFAULT_ROUTE),
        argv_shape: FinalArgvShape::DshFixed,
        powers: &["web-search", "web-fetch"],
        comp: CompositionKind::DshOverlay,
        mcp: McpCarrier::DshOverlay,
        ..OPAQUE_EXPECTED
    },
    Expected {
        kind: AdapterKind::Qoder,
        name: "qoder",
        declared_root: DeclaredRootRejoin::KeptStandingOnly,
        shape: Some(ServingShape::Qoder),
        boxed_launch: BoxedLaunch::DriverComposed,
        ..OPAQUE_EXPECTED
    },
    Expected {
        kind: AdapterKind::Opencode,
        name: "opencode",
        declared_root: DeclaredRootRejoin::KeptStandingOnly,
        shape: Some(ServingShape::Opencode),
        powers: &["web-fetch", "web-search"],
        ..OPAQUE_EXPECTED
    },
    Expected {
        kind: AdapterKind::Agy,
        name: "agy",
        declared_root: DeclaredRootRejoin::MeasuredStandings,
        shape: Some(ServingShape::Agy),
        powers: &["web-search"],
        comp: CompositionKind::ArgvFree,
        selection: SelectionDelivery::OutOfBandGate,
        ..OPAQUE_EXPECTED
    },
    Expected {
        kind: AdapterKind::Exec,
        name: "exec",
        v7_rejoin: V7RejoinPolicy::Open,
        declared_root: DeclaredRootRejoin::AnyCoveringShape,
        mcp_brokers: true,
        model_mcp: false,
        comp: CompositionKind::ArgvFree,
        ..OPAQUE_EXPECTED
    },
    Expected {
        kind: AdapterKind::Pi,
        name: "pi",
        declared_root: DeclaredRootRejoin::KeptStandingOnly,
        shape: Some(ServingShape::Pi),
        ..OPAQUE_EXPECTED
    },
    Expected {
        kind: AdapterKind::Grok,
        name: "grok",
        declared_root: DeclaredRootRejoin::KeptStandingOnly,
        shape: Some(ServingShape::Grok),
        ..OPAQUE_EXPECTED
    },
    Expected {
        kind: AdapterKind::Muse,
        boxed_launch: BoxedLaunch::DriverComposed,
        name: "muse",
        shape: Some(ServingShape::Muse),
        declared_root: DeclaredRootRejoin::KeptStandingOnly,
        transcript: Some(TranscriptKind::MuseSession),
        ..OPAQUE_EXPECTED
    },
    Expected {
        kind: AdapterKind::Vibe,
        name: "vibe",
        declared_root: DeclaredRootRejoin::KeptStandingOnly,
        shape: Some(ServingShape::Vibe),
        transcript: Some(TranscriptKind::VibeSession),
        ..OPAQUE_EXPECTED
    },
];

#[test]
fn descriptor_table_matches_every_adapter_kind_uniquely_and_in_order() {
    let from_kinds: Vec<AdapterKind> = AdapterKind::ALL.to_vec();
    let from_table: Vec<AdapterKind> = ALL.iter().map(|d| d.kind).collect();
    assert_eq!(from_table, from_kinds);

    let mut names = BTreeSet::new();
    for &kind in AdapterKind::ALL {
        let entry = of(kind);
        assert_eq!(entry.kind, kind);
        let mut standings = BTreeSet::new();
        for &(standing, _) in entry.kept_rejoin_standings {
            assert!(standings.insert(standing), "ambiguous rejoin for {kind:?}");
        }
        assert!(
            names.insert(entry.command_name),
            "duplicate command_name '{}'",
            entry.command_name
        );
        assert_eq!(kind.command_name(), entry.command_name);
        assert_eq!(
            kind.requires_provisional_office(),
            matches!(kind, AdapterKind::Grok | AdapterKind::Muse)
        );
        assert_eq!(AdapterKind::parse(entry.command_name), Some(kind));
        assert_eq!(by_name(entry.command_name).map(|d| d.kind), Some(kind));
    }
    assert_eq!(AdapterKind::parse("<custom>"), None);
    assert!(by_name("<custom>").is_none());
}

#[test]
fn descriptor_grammars_agree_exactly_with_grammar_tables() {
    let mut from_descriptors: Vec<&str> = ALL
        .iter()
        .filter_map(|d| d.grammar.map(|g| g.harness))
        .collect();
    from_descriptors.sort_unstable();

    let mut from_tables: Vec<&str> = grammar::TABLES.iter().map(|g| g.harness).collect();
    from_tables.sort_unstable();

    assert_eq!(from_descriptors, from_tables);

    for &kind in AdapterKind::ALL {
        let entry = of(kind);
        let lookup = grammar::grammar(entry.command_name);
        assert_eq!(lookup.map(|g| g.harness), entry.grammar.map(|g| g.harness));
        if let Some(table) = entry.grammar {
            assert_eq!(table.harness, entry.command_name);
            assert!(
                entry.serving_shape.is_some(),
                "modelled grammar '{}' must carry a serving shape",
                entry.command_name
            );
        }
    }
    assert!(grammar::grammar("<custom>").is_none());
}

#[test]
fn every_adapter_kind_carries_its_exact_descriptor_facts() {
    for e in &EXPECTED {
        let d = of(e.kind);
        assert_eq!(d.command_name, e.name, "{:?}", e.kind);
        assert_eq!(d.serving_shape, e.shape, "{:?}", e.kind);
        assert_eq!(ServingShape::of(e.name), e.shape, "{:?}", e.kind);
        assert_eq!(d.cold_command, e.cold, "{:?}", e.kind);
        assert_eq!(ColdCommand::of(e.kind), e.cold, "{:?}", e.kind);
        assert_eq!(d.transcript_kind, e.transcript, "{:?}", e.kind);
        assert_eq!(
            driver_kind(e.kind),
            e.transcript.map(TranscriptKind::label),
            "{:?}",
            e.kind
        );
        assert_eq!(d.default_route, e.route, "{:?}", e.kind);
        assert_eq!(final_argv(e.name), e.argv_shape, "{:?}", e.kind);
        assert_eq!(known_powers(e.name), e.powers, "{:?}", e.kind);
        assert_eq!(composition(e.name), e.comp, "{:?}", e.kind);
        assert_eq!(mcp_carrier(e.name), e.mcp, "{:?}", e.kind);
        assert_eq!(delivery(e.name), e.deliv, "{:?}", e.kind);
        assert_eq!(sandbox_flag(e.name), e.sandbox, "{:?}", e.kind);
        assert_eq!(
            supports_tool_lists(e.name),
            e.comp == CompositionKind::ToolLists,
            "{:?}",
            e.kind
        );
        assert_eq!(d.v7_rejoin_policy, e.v7_rejoin, "{:?}", e.kind);
        assert_eq!(e.kind.v7_rejoin_policy(), e.v7_rejoin, "{:?}", e.kind);
        assert_eq!(d.declared_root_rejoin, e.declared_root, "{:?}", e.kind);
        assert_eq!(
            e.kind.declared_root_rejoin(),
            e.declared_root,
            "{:?}",
            e.kind
        );
        assert_eq!(d.carries_mcp_brokers, e.mcp_brokers, "{:?}", e.kind);
        assert_eq!(e.kind.carries_mcp_brokers(), e.mcp_brokers, "{:?}", e.kind);
        assert_eq!(d.has_model_mcp_surface, e.model_mcp, "{:?}", e.kind);
        assert_eq!(e.kind.has_model_mcp_surface(), e.model_mcp, "{:?}", e.kind);
        assert_eq!(d.boxed_launch, e.boxed_launch, "{:?}", e.kind);
        assert_eq!(
            e.kind.composes_boxed_launch_whole(),
            e.boxed_launch == BoxedLaunch::DriverComposed,
            "{:?}",
            e.kind
        );
        assert_eq!(d.selection_delivery, e.selection, "{:?}", e.kind);
        assert_eq!(
            delivers_flagless_selection(e.name),
            e.selection == SelectionDelivery::OutOfBandGate,
            "{:?}",
            e.kind
        );
    }
}

#[test]
fn unknown_harness_name_falls_back_to_opaque_defaults() {
    assert_eq!(ServingShape::of("<custom>"), None);
    assert_eq!(known_powers("<custom>"), &[] as &[&str]);
    assert!(!supports_tool_lists("<custom>"));
    assert!(!delivers_flagless_selection("<custom>"));
    assert_eq!(sandbox_flag("<custom>"), None);
    assert_eq!(composition("<custom>"), CompositionKind::Opaque);
    assert_eq!(mcp_carrier("<custom>"), McpCarrier::OutOfBand);
    assert_eq!(delivery("<custom>"), DeliveryCheck::None);
    assert_eq!(final_argv("<custom>"), FinalArgvShape::Flat);
}

#[test]
fn descriptor_provisional_binary_and_lock_fields_match_each_kind() {
    for &kind in AdapterKind::ALL {
        let is_muse = kind == AdapterKind::Muse;
        let is_provisional = matches!(kind, AdapterKind::Grok | AdapterKind::Muse);
        assert_eq!(
            kind.requires_provisional_office(),
            is_provisional,
            "{kind:?}"
        );
        assert_eq!(
            kind.binary_flag(),
            is_muse.then_some(crate::adapter_data::MUSE_BINARY_FLAG),
            "{kind:?}"
        );
        assert_eq!(
            kind.lock_deadline_key(),
            is_muse.then_some(crate::adapter_data::MUSE_LOCK_DEADLINE),
            "{kind:?}"
        );
    }
}
