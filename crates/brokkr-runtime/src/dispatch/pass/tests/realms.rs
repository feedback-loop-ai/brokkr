//! Per-realm turn order, demand sizing and wait-order reporting across a
//! dispatcher pass (decision 0152 ruling 4).

use super::*;

#[test]
fn the_dispatcher_uses_the_oldest_realms_turn_when_its_head_waits() {
    let (mut fixture, file, dispatcher, entries) = setup(1);
    let prerequisite = entries[0];
    let by = crate::admission::capacity::tests::BY;
    fixture
        .store
        .queue_command(prerequisite, brokkr_store::QueueCommand::Hold, by)
        .unwrap();
    let (beta, realms) = two_realms(&fixture.root);
    let wait = brokkr_store::Wait {
        entry: prerequisite,
        on: brokkr_store::WaitOn::Completed,
    };
    let blocked = queue_named_entry(
        &mut fixture.store,
        &fixture.root,
        &realms,
        None,
        "bundle",
        &[wait],
    );
    let ready = queue_named_entry(
        &mut fixture.store,
        &fixture.root,
        &realms,
        None,
        "bundle",
        &[],
    );
    let other = queue_named_entry(
        &mut fixture.store,
        &fixture.root,
        &realms,
        Some(&beta),
        "bundle",
        &[],
    );

    let passed = one_pass(&mut fixture.store, &dispatcher, &file).0;
    let started: Vec<_> = passed.started.iter().map(|started| started.entry).collect();
    assert_eq!(started, [ready]);
    assert_eq!(state(&fixture.store, other), EntryState::Queued);
    assert_eq!(
        passed
            .waits
            .iter()
            .find(|row| row.entry == blocked)
            .unwrap()
            .reasons,
        [Reason::NotStarted(wait)]
    );
}

fn two_realms(root: &Path) -> (std::path::PathBuf, serde_json::Value) {
    let beta = root.join("beta");
    std::fs::create_dir(&beta).unwrap();
    let realms = json!({
        "schema": "forge.realms/v7", "journal": "forge.db",
        "realms": [
            {"name": "alpha", "path": ".", "default_branch": "main"},
            {"name": "beta", "path": "beta", "default_branch": "main"}
        ]
    });
    (beta, realms)
}

fn cooled_head_pass(
    host_json: &serde_json::Value,
    machine: Option<&crate::admission::Machine<'_>>,
) -> (Passed, EntryId, EntryId, EntryId) {
    use crate::admission::capacity::tests::write_cooling;

    let (mut fixture, _, dispatcher, _) = setup(0);
    let file = fixture.declare(host_json);
    let (beta, realms) = two_realms(&fixture.root);
    fixture.seat("cloudy", "cloudy");
    fixture.copy_bundle("cloud");
    fixture.seat("one", "one");
    let store = &mut fixture.store;
    let head = queue_named_entry(store, &fixture.root, &realms, None, "bundle-cloud", &[]);
    let ready = queue_named_entry(store, &fixture.root, &realms, None, "bundle", &[]);
    let other = queue_named_entry(store, &fixture.root, &realms, Some(&beta), "bundle", &[]);
    let mut writer = Some(Store::open(store.path()).unwrap());
    let seams = Seams {
        stands: || {
            if let Some(mut writer) = writer.take() {
                write_cooling(&mut writer, "new-cooling");
            }
            Ok(())
        },
        claims: || true,
        spawn: spawned_one,
    };
    let probe = |_: &Path| Ok(1 << 40);
    let configured = crate::admission::Host {
        file: &file,
        temp: Path::new("/brokkr-test-temp"),
        free: &probe,
        machine,
    };
    let secrets = crate::places::host_secrets(Some(fixture.root.clone().into()), None).unwrap();
    let passed = pass_in(
        store,
        &dispatcher,
        &configured,
        OsString::new(),
        &secrets,
        seams,
        None,
    )
    .unwrap();
    (passed, head, ready, other)
}

#[test]
fn the_dispatcher_keeps_the_realms_turn_when_its_claim_recheck_refuses() {
    use crate::admission::capacity::{tests::route, Capacity};

    let host_json = ceilings(1, 1, json!({"cloud": route(1, "cloud")}));
    let (passed, head, ready, other) = cooled_head_pass(&host_json, None);
    let started: Vec<_> = passed.started.iter().map(|started| started.entry).collect();
    assert_eq!(started, [ready]);
    let refused: Vec<_> = passed.claims_refused.iter().map(|r| r.entry).collect();
    assert_eq!(refused, [head, other]);
    assert!(matches!(
        &passed.claims_refused[0].reason,
        Reason::Capacity(Capacity::CoolingDown { provider, route, .. })
            if provider == "beta" && route == "cloud"
    ));
}

#[test]
fn the_dispatcher_gives_a_realms_successor_the_room_a_refused_head_leaves() {
    use crate::admission::capacity::tests::route;
    use crate::admission::demand::{Driven, Measurement};
    use crate::admission::{Available, Machine};
    use brokkr_protocol::process::usage::MemoryPressure;

    let measured = |slots: u32, memory_bytes: u64| {
        let mut host_json = ceilings(slots, slots, json!({"cloud": route(1, "cloud")}));
        host_json["schema"] = json!("forge.host/v5");
        host_json["demand"] = json!({"recipes": {"fixture": {
            "peak_memory_bytes": 800_000_000u64,
            "peak_load_millicores": 500u64
        }}});
        let measure = |_: &[Driven<'_>]| Measurement::Measured {
            machine: Available {
                memory_bytes,
                memory_total: 4_000_000_000,
                idle_millicores: 4_000,
                cores_millicores: 4_000,
            },
            pressure: MemoryPressure::Normal,
            runs: Vec::new(),
        };
        let machine = Machine::with(&[], &measure);
        cooled_head_pass(&host_json, Some(&machine))
    };

    let (passed, head, ready, other) = measured(1, 2_000_000_000);
    let started: Vec<_> = passed.started.iter().map(|s| s.entry).collect();
    assert_eq!(started, [ready]);
    let refused: Vec<_> = passed.claims_refused.iter().map(|r| r.entry).collect();
    assert_eq!(refused, [head, other]);

    let (tight, _, ready, other) = measured(2, 1_200_000_000);
    assert_eq!(
        tight.started.iter().map(|s| s.entry).collect::<Vec<_>>(),
        [ready]
    );
    assert_eq!(tight.waits.len(), 1);
    assert_eq!(tight.waits[0].entry, other);
    assert!(matches!(
        tight.waits[0].reasons.as_slice(),
        [Reason::Demand(_)]
    ));
}

fn add_heavy_bundle(fixture: &Fixture) {
    fixture.copy_bundle("heavy");
    let heavy_bundle = fixture.root.join("bundle-heavy/bundle.json");
    let heavy_json = std::fs::read_to_string(&heavy_bundle)
        .unwrap()
        .replace("\"fixture\"", "\"heavy\"");
    std::fs::write(&heavy_bundle, heavy_json).unwrap();
}

fn run_measured_pass(fixture: &mut Fixture, dispatcher: &Dispatcher, allow_claims: bool) -> Passed {
    use crate::admission::demand::{Driven, Measurement};
    use crate::admission::{Available, Machine};
    use brokkr_protocol::process::usage::MemoryPressure;

    let measure = |_: &[Driven<'_>]| Measurement::Measured {
        machine: Available {
            memory_bytes: 1_200_000_000,
            memory_total: 4_000_000_000,
            idle_millicores: 4_000,
            cores_millicores: 4_000,
        },
        pressure: MemoryPressure::Normal,
        runs: Vec::new(),
    };
    let machine = Machine::with(&[], &measure);
    let probe = |_: &Path| Ok(1 << 40);
    let mut host_json = ceilings(4, 4, json!({}));
    host_json["schema"] = json!("forge.host/v5");
    host_json["demand"] = json!({"recipes": {
        "fixture": {"peak_memory_bytes": 800_000_000u64, "peak_load_millicores": 500u64},
        "heavy": {"peak_memory_bytes": 1_500_000_000u64, "peak_load_millicores": 500u64}
    }});
    let file = fixture.declare(&host_json);
    let configured = crate::admission::Host {
        file: &file,
        temp: Path::new("/brokkr-test-temp"),
        free: &probe,
        machine: Some(&machine),
    };
    let secrets = crate::places::host_secrets(Some(fixture.root.clone().into()), None).unwrap();
    pass_in(
        &mut fixture.store,
        dispatcher,
        &configured,
        OsString::new(),
        &secrets,
        Seams {
            stands: || Ok(()),
            claims: move || allow_claims,
            spawn: spawned_one,
        },
        None,
    )
    .unwrap()
}

#[test]
fn the_dispatcher_reports_demand_waits_in_queue_order() {
    use crate::admission::capacity::tests::BY;
    use brokkr_store::{QueueCommand, Wait, WaitOn};

    let (mut fixture, _, dispatcher, _) = setup(0);
    let (beta, realms) = two_realms(&fixture.root);
    add_heavy_bundle(&fixture);
    let e1 = queue_named_entry(
        &mut fixture.store,
        &fixture.root,
        &realms,
        None,
        "bundle",
        &[],
    );
    fixture
        .store
        .queue_command(e1, QueueCommand::Hold, BY)
        .unwrap();
    let e2 = queue_named_entry(
        &mut fixture.store,
        &fixture.root,
        &realms,
        None,
        "bundle-heavy",
        &[],
    );
    let e3 = queue_named_entry(
        &mut fixture.store,
        &fixture.root,
        &realms,
        Some(&beta),
        "bundle-heavy",
        &[],
    );
    let wait = Wait {
        entry: e1,
        on: WaitOn::Completed,
    };
    let e4 = queue_named_entry(
        &mut fixture.store,
        &fixture.root,
        &realms,
        Some(&beta),
        "bundle",
        &[wait],
    );
    let listed: Vec<_> = fixture
        .store
        .queue_list()
        .unwrap()
        .into_iter()
        .map(|entry| entry.id)
        .collect();
    assert_eq!(listed, [e1, e3, e2, e4]);

    let passed = run_measured_pass(&mut fixture, &dispatcher, true);
    assert!(passed.started.is_empty());
    assert_eq!(passed.held_entries, 1);
    assert_eq!(
        passed.waits.iter().map(|w| w.entry).collect::<Vec<_>>(),
        [e3, e2, e4]
    );
    assert_eq!(passed.waiting(), 3);
    assert!(matches!(
        passed.waits[0].reasons.as_slice(),
        [Reason::Demand(_)]
    ));
    assert!(matches!(
        passed.waits[1].reasons.as_slice(),
        [Reason::Demand(_)]
    ));
    assert!(matches!(
        passed.waits[2].reasons.as_slice(),
        [Reason::NotStarted(w)] if *w == wait
    ));
}

#[test]
fn the_dispatcher_reports_later_demand_waits_after_stop() {
    let (mut fixture, _, dispatcher, _) = setup(0);
    let (beta, realms) = two_realms(&fixture.root);
    add_heavy_bundle(&fixture);
    let _s1 = queue_named_entry(
        &mut fixture.store,
        &fixture.root,
        &realms,
        None,
        "bundle",
        &[],
    );
    let _s2 = queue_named_entry(
        &mut fixture.store,
        &fixture.root,
        &realms,
        None,
        "bundle",
        &[],
    );
    let s3 = queue_named_entry(
        &mut fixture.store,
        &fixture.root,
        &realms,
        Some(&beta),
        "bundle-heavy",
        &[],
    );

    let stopped = run_measured_pass(&mut fixture, &dispatcher, false);
    assert!(stopped.started.is_empty());
    assert_eq!(stopped.waiting(), 1);
    assert_eq!(stopped.waits[0].entry, s3);
    assert!(matches!(
        stopped.waits[0].reasons.as_slice(),
        [Reason::Demand(_)]
    ));
}
