//! The realms take turns, each keeping its own order (decision 0152
//! ruling 4).

use std::collections::BTreeMap;

use super::*;
use crate::EntryState;

fn turn(realm: Option<&str>, last_claim: Option<i64>, oldest: i64) -> RealmTurn {
    RealmTurn {
        realm: realm.map(str::to_string),
        last_claim,
        oldest: EntryId(oldest),
    }
}

fn names(order: &[Option<String>]) -> Vec<Option<&str>> {
    order.iter().map(Option::as_deref).collect()
}

#[test]
fn a_realm_never_claimed_from_goes_first_then_the_longest_since_then_the_oldest() {
    let order = turn_order(vec![
        turn(Some("recent"), Some(9), 1),
        turn(Some("young"), None, 7),
        turn(Some("stale"), Some(3), 8),
        turn(None, None, 4),
    ]);
    assert_eq!(
        names(&order),
        [None, Some("young"), Some("stale"), Some("recent")]
    );
}

fn entry(id: i64, realm: Option<&str>, priority: i64, position: Option<u32>) -> QueueEntry {
    let state = match position {
        Some(_) => EntryState::Queued,
        None => EntryState::Launching,
    };
    QueueEntry::new(
        EntryId(id),
        position,
        state,
        priority,
        Vec::new(),
        format!("launch {id}"),
        "2026-12-10T00:00:00Z".into(),
    )
    .with_realm(realm.map(str::to_string))
}

fn ids(entries: &[QueueEntry]) -> Vec<i64> {
    entries.iter().map(|entry| entry.id.0).collect()
}

#[test]
fn a_high_priority_batch_in_one_realm_takes_turns_with_every_other_realm() {
    // Read in each realm's order: alpha's batch first by its priority.
    let read = vec![
        entry(1, Some("alpha"), 9, Some(1)),
        entry(2, Some("alpha"), 9, Some(2)),
        entry(3, Some("alpha"), 9, Some(3)),
        entry(5, Some("beta"), 0, Some(1)),
        entry(4, None, 0, Some(1)),
        entry(6, None, 0, None),
    ];
    let unclaimed = dispatch_order(read.clone(), &BTreeMap::new());
    assert_eq!(ids(&unclaimed), [1, 4, 5, 2, 3, 6]);

    let claimed = BTreeMap::from([(Some("alpha".to_string()), 12), (None, 11)]);
    assert_eq!(ids(&dispatch_order(read, &claimed)), [5, 4, 1, 2, 3, 6]);
}

#[test]
fn one_realm_keeps_its_own_order_exactly() {
    let read = vec![
        entry(3, Some("solo"), 2, Some(1)),
        entry(1, Some("solo"), 0, Some(2)),
        entry(2, Some("solo"), 0, Some(3)),
    ];
    assert_eq!(ids(&dispatch_order(read, &BTreeMap::new())), [3, 1, 2]);
}

#[test]
fn a_walk_fetches_each_realm_after_the_last_it_offered_and_drops_an_empty_one() {
    let mut walk = Turns::new(vec![Some("a".into()), None]);
    let mut asked = Vec::new();
    let mut fetch = |realm: Option<&str>, after: After| {
        asked.push((realm.map(str::to_string), after));
        let next = match (realm, after) {
            (Some(_), None) => Some((4, EntryId(1))),
            (None, None) => Some((0, EntryId(2))),
            (None, Some((_, EntryId(2)))) => Some((0, EntryId(3))),
            (_, Some(_)) => None,
        };
        Ok::<_, &str>(next)
    };
    let mut offered = Vec::new();
    while let Some(found) = walk.next(&mut fetch, |found| *found).unwrap() {
        offered.push(found.1 .0);
    }
    assert_eq!(offered, [1, 2, 3]);
    assert_eq!(
        asked,
        [
            (Some("a".to_string()), None),
            (None, None),
            (Some("a".to_string()), Some((4, EntryId(1)))),
            (None, Some((0, EntryId(2)))),
            (None, Some((0, EntryId(3)))),
        ]
    );
    let mut failing = |_: Option<&str>, _: After| Err::<Option<(i64, EntryId)>, _>("refused");
    let mut walk = Turns::new(vec![None]);
    assert_eq!(walk.next(&mut failing, |found| *found), Err("refused"));
}
