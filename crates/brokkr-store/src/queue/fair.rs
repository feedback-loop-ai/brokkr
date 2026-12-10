//! The queue's order across realms (decision 0152 ruling 4): every realm's
//! logical queue keeps its own order, priority first and then place, and
//! the realms take turns. Priority orders entries only within a realm, so
//! a batch of high-priority entries in one realm never starves another.
//!
//! A realm's turn comes by its latest claim: a realm never claimed from
//! goes first, then the one claimed from longest ago, and two that tie go
//! by their oldest waiting entry. Each realm then offers its next entry in
//! that order, round after round, and a realm with none left leaves the
//! walk. With one realm, or none mapped, this is decision 0068's order
//! exactly. [`turn_order`] is the rule, and [`Turns`] the one walk both the
//! SQLite listing and the PostgreSQL claim take.

use std::collections::{BTreeMap, VecDeque};
use std::convert::Infallible;

use crate::ports::After;
use crate::{EntryId, QueueEntry};

/// One realm's claim to a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealmTurn {
    /// The realm, `None` for the entries queued with no realm.
    pub realm: Option<String>,
    /// The mark of the realm's latest claim, any number a backend records
    /// its claims by in rising order; `None` for a realm never claimed from.
    pub last_claim: Option<i64>,
    /// The realm's oldest waiting entry.
    pub oldest: EntryId,
}

/// The realms in turn order: never claimed from first, then the one whose
/// latest claim is oldest, two that tie by their oldest waiting entry.
pub fn turn_order(mut realms: Vec<RealmTurn>) -> Vec<Option<String>> {
    realms.sort_by(|left, right| {
        (left.last_claim, left.oldest).cmp(&(right.last_claim, right.oldest))
    });
    realms.into_iter().map(|turn| turn.realm).collect()
}

/// A walk of the realms' queues by turns: the realm whose turn it is
/// offers its next entry after the last it offered, and goes to the back;
/// a realm with nothing more to offer leaves the walk.
#[derive(Debug)]
pub struct Turns {
    realms: VecDeque<(Option<String>, After)>,
}

impl Turns {
    /// A walk of `order`'s realms, none offered yet.
    pub fn new(order: Vec<Option<String>>) -> Turns {
        Turns {
            realms: order.into_iter().map(|realm| (realm, None)).collect(),
        }
    }

    /// The next entry in turn: `fetch` reads a realm's next entry after the
    /// place given, and `place` says where an entry stands, so the realm's
    /// next fetch starts after it.
    pub fn next<T, E>(
        &mut self,
        mut fetch: impl FnMut(Option<&str>, After) -> Result<Option<T>, E>,
        place: impl Fn(&T) -> (i64, EntryId),
    ) -> Result<Option<T>, E> {
        while let Some((realm, after)) = self.realms.pop_front() {
            if let Some(found) = fetch(realm.as_deref(), after)? {
                self.realms.push_back((realm, Some(place(&found))));
                return Ok(Some(found));
            }
        }
        Ok(None)
    }
}

/// `entries`, read in each realm's own order, in the queue's order: the
/// waiting ones (those with a place) by turns, each realm's latest claim
/// read from `last_claims`, and then the rest as they came.
pub fn dispatch_order(
    entries: Vec<QueueEntry>,
    last_claims: &BTreeMap<Option<String>, i64>,
) -> Vec<QueueEntry> {
    let (waiting, rest): (Vec<_>, Vec<_>) = entries
        .into_iter()
        .partition(|entry| entry.position.is_some());
    let mut queues: BTreeMap<Option<String>, (EntryId, VecDeque<QueueEntry>)> = BTreeMap::new();
    for entry in waiting {
        let (oldest, queue) = queues
            .entry(entry.realm.clone())
            .or_insert_with(|| (entry.id, VecDeque::new()));
        *oldest = (*oldest).min(entry.id);
        queue.push_back(entry);
    }
    let turns = queues
        .iter()
        .map(|(realm, (oldest, _))| RealmTurn {
            realm: realm.clone(),
            last_claim: last_claims.get(realm).copied(),
            oldest: *oldest,
        })
        .collect();
    let mut walk = Turns::new(turn_order(turns));
    let mut ordered = Vec::new();
    let mut pop = |realm: Option<&str>, _: After| {
        let queue = queues.get_mut(&realm.map(str::to_string));
        Ok::<_, Infallible>(queue.and_then(|(_, queue)| queue.pop_front()))
    };
    while let Ok(Some(entry)) = walk.next(&mut pop, |entry| (entry.priority, entry.id)) {
        ordered.push(entry);
    }
    ordered.extend(rest);
    ordered
}

#[cfg(test)]
mod tests;
