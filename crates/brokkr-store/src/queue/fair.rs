//! The queue's order across realms (decision 0152 ruling 4): every realm's
//! logical queue keeps its own order, priority first and then place, and
//! the realms take turns. Priority orders entries only within a realm, so
//! a batch of high-priority entries in one realm never starves another.
//!
//! A realm's turn comes by its latest claim: a realm never claimed from
//! goes first, then the one claimed from longest ago, and two that tie go
//! by their oldest waiting entry. Listings interleave the next entry from
//! each realm. Claims walk past deferred entries within the realm's turn.
//! A realm with none left leaves the walk. With one realm, or none mapped,
//! this is decision 0068's order exactly. [`turn_order`] and [`Turns`] share
//! the rule across the backends.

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
/// offers its next entry after the last it offered. Listings advance to
/// the next realm after each entry. Claims advance after admission or when
/// the realm has no more candidates.
#[derive(Debug)]
pub struct Turns {
    realms: VecDeque<(Option<String>, After)>,
    order: Order,
}

#[derive(Debug)]
enum Order {
    List,
    Claim,
}

impl Turns {
    /// A walk of `order`'s realms, none offered yet.
    pub fn new(order: Vec<Option<String>>) -> Turns {
        Self::with_order(order, Order::List)
    }

    /// A claim walks past deferred entries in a realm before offering
    /// another realm its turn. The first admission ends the walk.
    pub fn for_claim(order: Vec<Option<String>>) -> Turns {
        Self::with_order(order, Order::Claim)
    }

    fn with_order(realms: Vec<Option<String>>, order: Order) -> Turns {
        Turns {
            realms: realms.into_iter().map(|realm| (realm, None)).collect(),
            order,
        }
    }

    /// End the current realm's turn after an accepted entry, so the next
    /// available realm gets a turn. Call after a successful `next` in a
    /// claim walk, which keeps the current realm at the front.
    pub fn finish_turn(&mut self) {
        self.realms.rotate_left(1);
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
                let next = (realm, Some(place(&found)));
                match self.order {
                    Order::List => self.realms.push_back(next),
                    Order::Claim => self.realms.push_front(next),
                }
                return Ok(Some(found));
            }
        }
        Ok(None)
    }
}

type ClaimMarks = BTreeMap<Option<String>, i64>;
pub(super) type OrderEntries = fn(Vec<QueueEntry>, &ClaimMarks) -> Vec<QueueEntry>;

/// Waiting entries by turns, then the rest as they came. Each realm's
/// latest claim is read from `last_claims`.
pub fn dispatch_order(
    entries: Vec<QueueEntry>,
    last_claims: &BTreeMap<Option<String>, i64>,
) -> Vec<QueueEntry> {
    ordered(entries, last_claims, Turns::new)
}

/// Offer every waiting entry of a realm within its turn for one claim.
pub(super) fn claim_order(entries: Vec<QueueEntry>, last_claims: &ClaimMarks) -> Vec<QueueEntry> {
    ordered(entries, last_claims, Turns::for_claim)
}

fn ordered(
    entries: Vec<QueueEntry>,
    last_claims: &ClaimMarks,
    walk: fn(Vec<Option<String>>) -> Turns,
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
    let mut walk = walk(turn_order(turns));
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
