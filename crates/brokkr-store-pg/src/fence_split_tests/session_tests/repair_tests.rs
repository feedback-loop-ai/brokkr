//! Only a verified rebuild of the owning projection can repair a split append.

use super::*;
use brokkr_core::envelope::EventEnvelope;

fn split_pair(store: &PgStore) -> (EventEnvelope, EventEnvelope) {
    let first = seed_projected(store, RUN);
    let second = phase_after(&first);
    (first, second)
}

fn fail_projection(
    store: &PgStore,
    first: &EventEnvelope,
    second: &EventEnvelope,
) -> Result<(), StoreError> {
    append_stale(store, RUN, &first.event_hash, second)?;
    let mut damaged = second.clone();
    damaged.event_hash.clear();
    assert!(matches!(
        store.apply_envelopes(RUN, None, &[damaged]),
        Err(StoreError::Chain(ChainError::BadHash { seq: 2 }))
    ));
    Ok(())
}

#[test]
fn split_reindex_repairs_a_failed_projection_through_the_committed_tip() {
    let (_events, coord, store) = separate_event_store();
    check_split_repair(&store, &coord);
}

#[test]
fn direct_reindex_repairs_only_the_owning_split_projection() {
    let [events, coord] = std::array::from_fn(|_| MockPgServer::start());
    let store =
        PgStore::connect_split(&events.config(), &events.config(), &coord.config()).unwrap();
    check_split_repair(&store, &events);
}

fn check_split_repair(store: &PgStore, projection: &MockPgServer) {
    let (_remote, stale, _) = projected_run();
    seed_projected(&stale, OTHER);
    let journal = Journal::new(store, store, store).unwrap();
    let (first, second) = split_pair(store);
    let result = checked_fence(store, RUN, || {
        fail_projection(store, &first, &second)?;
        assert_eq!(journal.reindex()?, 2);
        assert!(matches!(store.rebuild_from(&stale),
                Err(StoreError::DivergentEventLog { run_id }) if run_id == RUN));
        Ok(second.clone())
    });
    assert_eq!(result.unwrap().event_hash, second.event_hash);
    assert_eq!(projection.db.lock().unwrap().kept_runs[RUN].1, 2);
    assert_eq!(
        store.list_projected_headers().unwrap()[0].1.head_hash,
        second.event_hash
    );
}

#[test]
fn independent_rebuild_cannot_clear_a_failed_split_projection() {
    let (_events, _coord, store) = separate_event_store();
    let (_remote, independent, _) = projected_run();
    let (first, second) = split_pair(&store);
    let result = checked_fence(&store, RUN, || {
        fail_projection(&store, &first, &second)?;
        assert_eq!(independent.rebuild_from(&store)?, 2);
        Ok(second.clone())
    });
    assert!(
        matches!(result, Err(StoreError::FencedAppendLanded { envelope, .. })
        if envelope.event_hash == second.event_hash)
    );
    assert_eq!(
        store.list_projected_headers().unwrap()[0].1.head_hash,
        first.event_hash
    );
}
