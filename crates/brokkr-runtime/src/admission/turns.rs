//! A pass's finite set of candidates, grouped for the shared realm walk.

use std::collections::{BTreeMap, VecDeque};
use std::convert::Infallible;

use brokkr_store::{EntryId, Turns};

pub(crate) struct TurnQueue<T> {
    turns: Turns,
    candidates: BTreeMap<Option<String>, VecDeque<T>>,
}

impl<T> TurnQueue<T> {
    /// Each realm's first appearance determines its first turn, even
    /// when its first entry was already ruled out.
    pub(crate) fn new(entries: impl IntoIterator<Item = (Option<String>, Option<T>)>) -> Self {
        let mut candidates = BTreeMap::<_, VecDeque<_>>::new();
        let mut order = Vec::new();
        for (realm, entry) in entries {
            let in_realm = candidates.entry(realm.clone()).or_insert_with(|| {
                order.push(realm);
                VecDeque::new()
            });
            in_realm.extend(entry);
        }
        Self {
            turns: Turns::for_claim(order),
            candidates,
        }
    }

    pub(crate) fn next(&mut self, place: impl Fn(&T) -> (i64, EntryId)) -> Option<T> {
        let fetch = |realm: Option<&str>, _| {
            let realm = realm.map(str::to_string);
            Ok::<_, Infallible>(self.candidates.get_mut(&realm).unwrap().pop_front())
        };
        let Ok(next) = self.turns.next(fetch, place);
        next
    }

    pub(crate) fn finish_turn(&mut self) {
        self.turns.finish_turn();
    }
}
