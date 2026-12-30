//! The crashed cool-down probe's recovery refusals (decision 0103 ruling 4,
//! fix round 430s4c6): the admission lock, the reservation and its seal each
//! park with the cleanup refusal naming where the probe stands, never as a
//! pass over a reservation whose processes are not proven settled.

use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use super::*;
use crate::engine::broker::admission::probe::{settle_orphaned, Held, Recovery, Unproven};
use crate::engine::broker::settlement::Driver;
use crate::lock_file::Unopened;

/// A wait the cleanup refusal names.
fn wait() -> brokkr_core::ProviderWait {
    brokkr_core::ProviderWait {
        site: None,
        provider: "claude".into(),
        route: "first".into(),
        words: "rate_limit".into(),
        retry_after_seconds: None,
        seconds: 1,
        until: OffsetDateTime::parse("2026-11-01T00:00:01Z", &Rfc3339).unwrap(),
        rounds: 1,
        held: None,
    }
}

/// A run's one standing attempt `a1` on `work`, no journal event naming it:
/// the probe's reservation, and the worktree's key.
fn planted(host: &Host, work: &Path, run: &str) -> (String, PathBuf) {
    let held = host.admit(&open(work, [run, "a1"])).unwrap();
    drop(held);
    let repo = canonical::sha256_bytes(work.as_os_str().as_bytes());
    (repo, host.reservation(work, run))
}

/// The reservation at `at` with a settled driver at its one site, as a
/// crashed probe leaves it: its attempt proven settled by its own driver.
fn settled_orphan(at: &Path) {
    let mut held: Reservation = serde_json::from_slice(&std::fs::read(at).unwrap()).unwrap();
    let driver = Driver {
        site: "work".into(),
        begun: None,
        cleanup: Witnessed::Settled,
        group: None,
    };
    held.attempts.get_mut("a1").unwrap().drivers.push(driver);
    std::fs::write(at, serde_json::to_vec(&held).unwrap()).unwrap();
}

/// The release `settle_orphaned` parks with for the run `run-a` of `repo`
/// when its seal cannot commit.
fn unsealed(host: &Host, repo: &str) -> Recovery {
    settle_orphaned(
        &host.root,
        [repo, "run-a"],
        "work",
        &[],
        &[wait()],
        unhurried(),
    )
    .expect_err("a seal that could not commit was passed over")
}

/// Ruling 4's cleanup refusal is said once: the probe, the reservation's
/// attempt, why it is not proven settled, and that nothing may start.
#[test]
fn a_cleanup_refusal_names_the_reservation_the_attempt_and_the_cause() {
    let refused = Recovery {
        provider: Some("claude".into()),
        route: Some("first".into()),
        held: Box::new(Held::Unsettled {
            at: PathBuf::from("/protected/run-a/reservation.json"),
            attempt: "a1".into(),
            why: Unproven::Driver("'work', 'work:chore'".into()),
        }),
    };
    assert_eq!(
        refused.to_string(),
        "the cool-down probe for claude/first did not prove its process tree gone, so it is a \
         cleanup failure: the reservation at /protected/run-a/reservation.json names attempt \
         'a1', and its driver at site 'work', 'work:chore' is not sealed Settled; no probe or \
         retry may start until it is proven settled"
    );
}

/// The lock a recovery must take is held past its deadline: the cleanup
/// refusal names the reservation and says it cannot be read.
#[test]
fn a_lock_that_cannot_be_taken_parks_naming_the_reservation() {
    let host = Host::new();
    let work = host.worktree("work");
    let (repo, at) = planted(&host, &work, "run-a");
    let _held = taken(&host.root().join(LOCK));
    let deadline = Instant::now() + Duration::from_millis(50);
    let refused = settle_orphaned(
        &host.root,
        [&repo, "run-a"],
        "work",
        &[],
        &[wait()],
        deadline,
    )
    .expect_err("a held lock was passed over");
    assert!(
        matches!(refused.held.as_ref(), Held::Unreadable { .. }),
        "{refused:?}"
    );
    let said = refused.to_string();
    assert!(
        said.contains("did not prove its process tree gone"),
        "{said}"
    );
    assert!(said.contains("cannot be read"), "{said}");
    assert!(said.contains(&at.display().to_string()), "{said}");
}

/// A reservation that does not read is no reservation: the cleanup refusal
/// names where it stands, never as no probe.
#[test]
fn a_reservation_that_does_not_read_parks_naming_where_it_stands() {
    let host = Host::new();
    let work = host.worktree("work");
    let (repo, at) = planted(&host, &work, "run-a");
    std::fs::write(&at, "not a reservation").unwrap();
    let refused = settle_orphaned(
        &host.root,
        [&repo, "run-a"],
        "work",
        &[],
        &[wait()],
        unhurried(),
    )
    .expect_err("a malformed reservation was passed over");
    assert!(
        matches!(refused.held.as_ref(), Held::Unreadable { .. }),
        "{refused:?}"
    );
    let said = refused.to_string();
    assert!(said.contains("cannot be read"), "{said}");
    assert!(said.contains(&at.display().to_string()), "{said}");
}

/// The release `settle_orphaned` parks with for a proven orphan whose seal
/// meets `armed`, its attempt named: the host, where the reservation
/// stands, and the refusal.
fn parked(armed: Late) -> (Host, PathBuf, Recovery) {
    let host = Host::new();
    let work = host.worktree("work");
    let (repo, at) = planted(&host, &work, "run-a");
    settled_orphan(&at);
    LATE.set(Some(armed));
    let refused = unsealed(&host, &repo);
    assert!(
        matches!(refused.held.as_ref(), Held::Unsealed { attempt, .. } if attempt == "a1"),
        "{refused:?}"
    );
    (host, at, refused)
}

/// A proven orphan's release whose seal cannot commit parks naming the
/// attempt, so a later run never reads a release that did not stand.
#[test]
fn a_release_that_cannot_be_sealed_parks_naming_the_attempt() {
    let (_host, _at, refused) = parked(Late::FailCommitted);
    let said = refused.to_string();
    assert!(said.contains("'a1'"), "{said}");
}

/// A worktree that does not resolve has no reservation to find: the cleanup
/// refusal says so and no probe follows. The root is protected; only the
/// key cannot be taken.
#[test]
fn a_worktree_that_does_not_resolve_parks_without_a_reservation() {
    let host = Host::new();
    let _home = Coordinated::at(&host.home);
    let (_dir, engine) = engine(single_body(vec!["unused".into()]));
    std::fs::remove_dir_all(worktree(&engine)).unwrap();
    let observed = observed().expect("a coordinated host");
    let refused = engine
        .recovered_probe("work", &[], &[wait()], &observed)
        .expect_err("a vanished worktree found a reservation");
    assert!(
        matches!(refused.held.as_ref(), Held::Unlocated(_)),
        "{refused:?}"
    );
    let said = refused.to_string();
    assert!(said.contains("cannot be located"), "{said}");
}

/// An engine whose worktree's reservation holds one standing attempt `a1`
/// that no journal event names, as a crashed cool-down probe's does: the
/// engine's own directory, the engine, and its canonical worktree.
pub(super) fn crashed_probe(host: &Host) -> (tempfile::TempDir, Engine, PathBuf) {
    let (dir, mut engine) = engine(single_body(vec!["unused".into()]));
    let work = worktree(&engine);
    let [_, _] = lease(host, &mut engine, "a1", Protects::Nothing);
    drop(engine.attempt.held.take());
    (dir, engine, work)
}

/// The probe admission for a new attempt `a2` of `engine`'s run, under the
/// host `observed`: the one call the two "leaves the admission its own
/// refusal" tests share.
fn probe_admission(engine: &mut Engine, observed: &Observed) -> Result<(), Unadmitted> {
    let events = engine.store.load(&engine.run_id).unwrap();
    let body = single_body(vec!["unused".into()]);
    let (selected, _) = body.selected(None).unwrap();
    engine
        .admit_for_probe(
            &events,
            ["a2", "work"],
            (selected, false),
            &Selection::new(),
            (Instant::now(), Duration::from_secs(5)),
            observed,
        )
        .map(drop)
}

/// The probe's own admission still fails closed where the recovery could
/// not check: a lock that is not this user's own single file leaves
/// `orphan_at` nothing, and the admission itself refuses by the lock's
/// name. The attempt it would admit is never sealed.
#[test]
fn an_invalid_lock_leaves_the_probe_admission_its_own_refusal() {
    let host = Host::new();
    let _home = Coordinated::at(&host.home);
    let (_dir, mut engine, _work) = crashed_probe(&host);
    std::fs::hard_link(host.root().join(LOCK), host.dir.path().join("second-link")).unwrap();
    let observed = observed().expect("a coordinated host");
    assert_eq!(
        probe_admission(&mut engine, &observed),
        Err(Unadmitted::Identity(Unknown::Lock(Unopened::Links(2))))
    );
}

/// A worktree that no longer resolves leaves `orphan_at` nothing to find,
/// and the admission that follows refuses by the worktree's own name: no
/// second probe is admitted over a reservation it could not read.
#[test]
fn a_vanished_worktree_leaves_the_probe_admission_its_own_refusal() {
    let host = Host::new();
    let _home = Coordinated::at(&host.home);
    let (_dir, mut engine, work) = crashed_probe(&host);
    std::fs::remove_dir_all(&work).unwrap();
    let observed = observed().expect("a coordinated host");
    assert_eq!(
        probe_admission(&mut engine, &observed),
        Err(Unadmitted::Identity(Unknown::Worktree))
    );
}

/// A wait at `site` the cleanup refusal may name.
#[cfg(target_os = "linux")]
fn wait_at(site: &str, provider: &str, route: &str) -> brokkr_core::ProviderWait {
    let mut named = wait();
    named.site = Some(site.into());
    named.provider = provider.into();
    named.route = route.into();
    named
}

/// The reservation `run` of `work` with one standing attempt `a1` whose
/// drivers are `sites`, each not proven settled: the crashed probe a cleanup
/// refusal names.
#[cfg(target_os = "linux")]
fn standing_with(host: &Host, work: &Path, run: &str, sites: &[&str]) -> (String, PathBuf) {
    let (repo, at) = planted(host, work, run);
    let mut held: Reservation = serde_json::from_slice(&std::fs::read(&at).unwrap()).unwrap();
    let reserved = held.attempts.get_mut("a1").unwrap();
    for site in sites {
        reserved.drivers.push(Driver {
            site: (*site).into(),
            begun: None,
            cleanup: Witnessed::Settling,
            group: None,
        });
    }
    std::fs::write(&at, serde_json::to_vec(&held).unwrap()).unwrap();
    (repo, at)
}

/// The chief's colon-member case: `b` and `x:b` both suffix-match the
/// reserved driver `work:x:b` under the old rule, and the cleanup refusal
/// then named claude/first — the wrong member's provider and route. Exact
/// member identity names codex/second, the route the reserved driver ran.
#[cfg(target_os = "linux")]
#[test]
fn chief_colon_member_cleanup_names_the_reserved_route() {
    let host = Host::new();
    let work = host.worktree("work");
    let (repo, _at) = standing_with(&host, &work, "run-a", &["work:x:b"]);
    let waits = [
        wait_at("b", "claude", "first"),
        wait_at("x:b", "codex", "second"),
    ];
    let refused = settle_orphaned(
        &host.root,
        [&repo, "run-a"],
        "work",
        &[],
        &waits,
        unhurried(),
    )
    .expect_err("an unsettled driver was passed over");
    assert_eq!(refused.provider.as_deref(), Some("codex"), "{refused:?}");
    assert_eq!(refused.route.as_deref(), Some("second"), "{refused:?}");
    assert!(refused.to_string().contains("codex/second"), "{refused}");
}

/// The chief's site-less case: a single seat's site-less wait is `<seat>`
/// alone, so it never names the unrelated reserved driver `work:x:b`; the
/// cleanup refusal stays neutral instead of borrowing claude/first.
#[cfg(target_os = "linux")]
#[test]
fn chief_siteless_wait_does_not_name_an_unrelated_reserved_route() {
    uncased_cleanup("work:x:b", &[wait()]);
}

/// The cleanup refusal of a run whose one standing driver is
/// `driver_site`, read against `waits`.
#[cfg(target_os = "linux")]
fn cased_cleanup(label: &str, driver_site: &str, waits: &[brokkr_core::ProviderWait]) {
    let host = Host::new();
    let work = host.worktree("work");
    let (repo, _at) = standing_with(&host, &work, "run-a", &[driver_site]);
    let refused = settle_orphaned(&host.root, [&repo, "run-a"], label, &[], waits, unhurried())
        .expect_err("an unsettled driver was passed over");
    assert_eq!(refused.provider.as_deref(), Some("claude"), "{refused:?}");
    assert_eq!(refused.route.as_deref(), Some("first"), "{refused:?}");
    assert!(refused.to_string().contains("claude/first"), "{refused}");
}

/// A selector-cased single seat's site-less wait still names its own
/// reserved route: the driver is `work:fast`, and the wait is `<seat>`'s.
#[cfg(target_os = "linux")]
#[test]
fn a_cased_seats_siteless_wait_names_its_reserved_route() {
    cased_cleanup("work:fast", "work:fast", &[wait()]);
}

/// A selector-cased single step's wait still names its own reserved route:
/// the driver is `work:fast:draft`, and the wait is `draft`'s.
#[cfg(target_os = "linux")]
#[test]
fn a_cased_steps_wait_names_its_reserved_route() {
    cased_cleanup(
        "work:fast",
        "work:fast:draft",
        &[wait_at("draft", "claude", "first")],
    );
}

/// The cleanup refusal of an uncased seat whose one standing driver is
/// `driver_site`, read against `waits`: nothing matches, so the refusal
/// stays neutral rather than borrowing a route.
#[cfg(target_os = "linux")]
fn uncased_cleanup(driver_site: &str, waits: &[brokkr_core::ProviderWait]) {
    let host = Host::new();
    let work = host.worktree("work");
    let (repo, _at) = standing_with(&host, &work, "run-a", &[driver_site]);
    let refused = settle_orphaned(
        &host.root,
        [&repo, "run-a"],
        "work",
        &[],
        waits,
        unhurried(),
    )
    .expect_err("an unsettled driver was passed over");
    assert_eq!(refused.provider, None, "{refused:?}");
    assert_eq!(refused.route, None, "{refused:?}");
    let said = refused.to_string();
    assert!(
        said.contains("a cool-down probe did not prove its process tree gone"),
        "{said}"
    );
    assert!(!said.contains("claude/first"), "{said}");
}

/// The chief's first case: an uncased seat's wait at `draft` does not name
/// a driver at `work:review:draft`, where `review` is a step segment, not
/// a selector case. The cleanup refusal stays neutral.
#[cfg(target_os = "linux")]
#[test]
fn chief_uncased_seat_does_not_name_a_wait_beyond_its_label() {
    uncased_cleanup("work:review:draft", &[wait_at("draft", "claude", "first")]);
}

/// The chief's second case: an uncased seat's site-less wait does not name
/// a driver at `work:b`; the refusal stays neutral instead of borrowing
/// claude/first.
#[cfg(target_os = "linux")]
#[test]
fn chief_uncased_seat_siteless_wait_does_not_name_a_cased_driver() {
    uncased_cleanup("work:b", &[wait()]);
}

/// #440 fix round 440d6 (decision 0108 ruling 3): a crashed probe's release
/// reseals the reservation it read. Removed at the seal, the record is
/// refused and never made again.
#[test]
fn a_probes_release_never_writes_back_a_reservation_removed_at_its_seal() {
    let (_host, at, refused) = parked(Late::Remove);
    assert!(
        matches!(
            refused.held.as_ref(),
            Held::Unsealed {
                attempt,
                source: Unknown::Unsealed,
                ..
            } if attempt == "a1"
        ),
        "{refused:?}"
    );
    assert!(!at.exists(), "the release wrote nothing back");
}
