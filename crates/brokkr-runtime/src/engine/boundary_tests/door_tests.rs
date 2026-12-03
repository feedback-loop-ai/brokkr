//! The judge's door: the last message. Moved here from `boundary_tests.rs`
//! (decision 0065 slice two, U1g2), its fixtures' paths one module deeper.

use super::*;

fn argv_tokens(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_string()).collect()
}

/// Under `harness` with a `last-message` door the seat's final message
/// reaches the engine as the result file the harness writes; a final
/// message that is not the bare object is a missing result exactly as a
/// malformed file is. The driver reads the file as today under both
/// doors, which the codex driver's own tests prove; here the composed
/// argv names the path and the input names the door.
#[test]
fn a_harness_gate_on_a_last_message_door_names_its_result_path() {
    let (_dir, mut engine) = super::super::tests::engine(single_body(vec!["driver".into()]));
    engine.boundary = Boundary::Harness;
    super::super::tests::set_site_hands(&mut engine.bundle, "work", HandsSpec::default());
    let codex = candidate("codex", CODEX_FRAGMENT.to_vec(), codex_harness());
    let spawn = engine.compose(
        "attempt",
        true,
        codex.argv.clone(),
        Some(&HandsSpec::default()),
        Some(&codex),
        "/r/p.json",
    );
    assert_eq!(
        &spawn.argv[spawn.argv.len() - 2..],
        ["--output-last-message", "/r/p.json"]
    );
    assert_eq!(spawn.env, SpawnEnv::Inherit);
    let mut input = json!({"result_path": "/r/p.json"});
    engine.mark_hands("work", &mut input);
    engine.marks().door("work", true, Some(&codex), &mut input);
    assert_eq!(input["result_delivery"], "last-message");
}

/// Spawn-time defense-in-depth (#1481): a hand-constructed candidate whose
/// opening `driver` template segment reads as `Raw` while its flattened
/// composed command reads as a built-in driver is refused by `compose_site`
/// before any driver spawns.
#[test]
fn compose_site_refuses_candidate_whose_template_and_command_dispatch_differ() {
    let mut smuggled = candidate("smuggle", vec![], HarnessHands::default());
    let segments = vec![
        Segment::new(Origin::Template, &argv_tokens(&["/bin/brokkr", "driver"])),
        Segment::new(Origin::Template, &argv_tokens(&["exec", "true"])),
    ];
    smuggled.argv = argv_tokens(&["/bin/brokkr", "driver", "exec", "true"]);
    if let Lowering::Composed(composition) = &mut smuggled.lowering {
        composition.segments = segments;
    }
    let spawn = compose_site(
        BuiltBoundary::Open,
        SeatClass::Work,
        smuggled.argv.clone(),
        None,
        Some(&smuggled),
        Path::new("/work"),
        (&ENGINE, Path::new("/artifacts"), None),
        &[],
        "/r/p.json",
        None,
    );
    assert_eq!(
        spawn.refusal.as_deref(),
        Some(
            "dispatch refused: composed command reads as driver 'exec' while \
             adapter driver template reads as raw command"
        )
    );
}

/// Spawn-time defense-in-depth (#1481): under `namespace`, if `Transport::expand`
/// rewrites a placeholder inside the driver kind token so `Dispatch::of` changes,
/// `boxed_spawn` refuses before launching.
#[test]
fn boxed_spawn_refuses_when_hands_transport_expansion_alters_dispatch_kind() {
    let command = argv_tokens(&["/bin/brokkr", "driver", "{hands_mcp_json}"]);
    let spawn = compose_site(
        BuiltBoundary::Namespace,
        SeatClass::Work,
        command,
        Some(&HandsSpec::default()),
        None,
        Path::new("/work"),
        boxed_a(),
        &[],
        "/r/p.json",
        None,
    );
    let refusal = spawn.refusal.expect("hands transport drift must refuse");
    assert!(
        refusal.starts_with(
            "dispatch refused: hands transport expansion changed the command's driver reading \
             from driver '{hands_mcp_json}' to driver '"
        ),
        "{refusal}"
    );
}

/// Spawn-time defense-in-depth (#1481): a hand-constructed candidate carrying
/// no segments at all is refused fail-closed with `ComposedDispatchError::Empty`
/// rather than silently admitted.
#[test]
fn admit_composed_dispatch_refuses_empty_and_drifting_segments_with_typed_error() {
    use crate::argv::DispatchKind;
    use crate::engine::boxed::{admit_composed_dispatch, ComposedDispatchError};

    assert_eq!(
        admit_composed_dispatch(&[], &[]),
        Err(ComposedDispatchError::Empty)
    );
    let drifting = vec![
        Segment::new(Origin::Template, &argv_tokens(&["/bin/brokkr", "driver"])),
        Segment::new(Origin::Template, &argv_tokens(&["exec", "true"])),
    ];
    assert_eq!(
        admit_composed_dispatch(
            &drifting,
            &argv_tokens(&["/bin/brokkr", "driver", "exec", "true"])
        ),
        Err(ComposedDispatchError::Drift {
            declared: DispatchKind::Raw,
            composed: DispatchKind::Driver("exec".into()),
        })
    );

    let mut empty = candidate("empty", vec![], HarnessHands::default());
    empty.argv = Vec::new();
    if let Lowering::Composed(composition) = &mut empty.lowering {
        composition.segments = Vec::new();
    }
    let spawn = compose_site(
        BuiltBoundary::Open,
        SeatClass::Work,
        Vec::new(),
        None,
        Some(&empty),
        Path::new("/work"),
        (&ENGINE, Path::new("/artifacts"), None),
        &[],
        "/r/p.json",
        None,
    );
    assert_eq!(
        spawn.refusal.as_deref(),
        Some(ComposedDispatchError::Empty.to_string().as_str())
    );
}
