use super::*;
use crate::analytics::facts::{ParkFact, RunFacts, SiteFact, SpendFact};

struct RecipeFixture {
    runs: Vec<RunFacts>,
    sites: Vec<SiteFact>,
}

impl FactSource for RecipeFixture {
    fn runs(&self, _visit: &mut dyn FnMut(RunFacts)) {}
    fn runs_in(&self, _order: RunOrder, visit: &mut dyn FnMut(RunFacts)) {
        for run in &self.runs {
            visit(run.clone());
        }
    }
    fn durations(&self, _visit: &mut dyn FnMut(&str, i64)) {}
    fn parks(&self, _visit: &mut dyn FnMut(ParkFact)) {}
    fn spends(&self, _visit: &mut dyn FnMut(SpendFact)) {}
    fn sites_in(&self, _order: SiteOrder, visit: &mut dyn FnMut(SiteFact)) {
        for site in &self.sites {
            visit(site.clone());
        }
    }
}

fn open_run() -> RunFacts {
    RunFacts {
        realm: "brokkr".into(),
        recipe: Some("self".into()),
        open: true,
        ..RunFacts::default()
    }
}

fn site(usage: TokenUsage) -> SiteFact {
    SiteFact {
        realm: "brokkr".into(),
        recipe: Some("self".into()),
        open: true,
        ended: None,
        at: 100,
        provider: "anthropic".into(),
        model: Some("claude-opus-5-5".into()),
        reported: false,
        usage: Some(usage),
    }
}

#[test]
fn recipe_row_averages_site_counters_including_cache_writes_into_token_cells() {
    let source = RecipeFixture {
        runs: vec![open_run(), open_run()],
        sites: vec![
            site(TokenUsage {
                input_tokens: Some(400),
                output_tokens: Some(100),
                cache_read_tokens: Some(200),
                cache_write_tokens: Some(100),
                cache_write_5m_tokens: Some(100),
                ..TokenUsage::default()
            }),
            site(TokenUsage {
                input_tokens: Some(400),
                output_tokens: Some(100),
                cache_read_tokens: Some(600),
                cache_write_tokens: Some(700),
                cache_write_1h_tokens: Some(700),
                ..TokenUsage::default()
            }),
        ],
    };
    let (rows, more) = recipe_rows(&source, Window { from: 0, to: 1_000 });
    assert_eq!(more, 0);
    assert_eq!(rows.len(), 1);
    let tokens = &rows[0].tokens_per_run;
    // Per run: input=400, output=100 -> total=500; cache_read=400 over (400+400)=50.0%.
    assert_eq!(tokens.total.text, "500 tok");
    assert_eq!(tokens.input.text, "400");
    assert_eq!(tokens.output.text, "100");
    assert_eq!(tokens.cache_hit.text, "50.0%");
}

#[test]
fn recipe_row_saturates_cache_write_overflow_cleanly_in_cache_hit() {
    let half = i64::MAX as u64;
    let source = RecipeFixture {
        runs: vec![open_run()],
        sites: vec![
            site(TokenUsage {
                input_tokens: Some(400),
                output_tokens: Some(100),
                cache_read_tokens: Some(400),
                cache_write_tokens: Some(half),
                ..TokenUsage::default()
            }),
            site(TokenUsage {
                cache_write_tokens: Some(half),
                ..TokenUsage::default()
            }),
            site(TokenUsage {
                cache_write_tokens: Some(10),
                ..TokenUsage::default()
            }),
        ],
    };
    let (rows, _) = recipe_rows(&source, Window { from: 0, to: 1_000 });
    assert_eq!(rows[0].tokens_per_run.total.text, "500 tok");
    assert_eq!(rows[0].tokens_per_run.cache_hit.text, "0.0%");
}
