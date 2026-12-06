use super::*;
use crate::analytics::facts::{ParkFact, RunFacts, SiteFact, SpendFact};
use crate::meter::sum_usage;

struct FourSiteOverflow {
    sites: Vec<SiteFact>,
}

impl FactSource for FourSiteOverflow {
    fn runs(&self, _visit: &mut dyn FnMut(RunFacts)) {}
    fn runs_in(&self, _order: RunOrder, _visit: &mut dyn FnMut(RunFacts)) {}
    fn durations(&self, _visit: &mut dyn FnMut(&str, i64)) {}
    fn parks(&self, _visit: &mut dyn FnMut(ParkFact)) {}
    fn spends(&self, _visit: &mut dyn FnMut(SpendFact)) {}
    fn sites_in(&self, _order: SiteOrder, visit: &mut dyn FnMut(SiteFact)) {
        for site in &self.sites {
            visit(site.clone());
        }
    }
}

fn site_with_writes(write: u64, t5m: Option<u64>, t1h: Option<u64>) -> SiteFact {
    SiteFact {
        realm: "brokkr".into(),
        recipe: Some("self".into()),
        open: true,
        ended: None,
        at: 100,
        provider: "anthropic".into(),
        model: Some("claude-opus-5-5".into()),
        reported: false,
        usage: Some(TokenUsage {
            cache_write_tokens: Some(write),
            cache_write_5m_tokens: t5m,
            cache_write_1h_tokens: t1h,
            ..TokenUsage::default()
        }),
    }
}

fn assert_sites_overflow_matches_one_shot(sites: Vec<SiteFact>) {
    let one_shot = sum_usage(sites.iter().filter_map(|s| s.usage.clone())).unwrap();
    let source = FourSiteOverflow { sites };
    let key = ("brokkr".to_string(), "self".to_string());
    let mut kept = vec![(key.clone(), Retained::default())];
    let index = BTreeMap::from([(key, 0)]);
    add_sites(&source, Window { from: 0, to: 1_000 }, &mut kept, &index);
    let folded = finish_usage(kept.pop().unwrap().1.usage).unwrap();
    assert_eq!(folded.cache_write_tokens, Some(u64::MAX));
    assert_eq!(folded.cache_write_5m_tokens, None);
    assert_eq!(folded.cache_write_1h_tokens, None);
    assert_eq!(folded, one_shot);
}

#[test]
fn recipe_sites_four_term_tier_overflow_matches_one_shot_sum_usage() {
    let half = i64::MAX as u64;
    assert_sites_overflow_matches_one_shot(vec![
        site_with_writes(half, Some(half), None),
        site_with_writes(half, Some(half), None),
        site_with_writes(2, None, Some(2)),
        site_with_writes(5, None, Some(5)),
    ]);
}

#[test]
fn recipe_sites_finalized_saturated_site_plus_later_site_does_not_repopulate_tiers() {
    // Site 1 already finalized at u64::MAX with tiers cleared (as metered.rs
    // yields after site 1 overflowed); site 2 adds 1h=5. Folding must not
    // repopulate cache_write_1h_tokens.
    assert_sites_overflow_matches_one_shot(vec![
        site_with_writes(u64::MAX, None, None),
        site_with_writes(5, None, Some(5)),
    ]);
}
