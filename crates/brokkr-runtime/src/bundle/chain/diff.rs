//! Chain-specific manifest diff diagnostics for `Engine::resumed`
//! (decision 0136 ruling 10).

use brokkr_core::chain::ChainManifestRecord;
use serde_json::Value;

/// Describe the first chain composition difference between a pinned manifest
/// and a recompiled manifest, or `None` when both agree (or neither is a chain).
pub(crate) fn manifest_diff(pinned: &Value, current: &Value) -> Option<String> {
    match (pinned.get("chain"), current.get("chain")) {
        (Some(_), None) => Some(
            "chain differs: the run pinned an ordered chain and the bundle compiled as a \
             standalone recipe"
                .to_string(),
        ),
        (None, Some(_)) => Some(
            "chain differs: the run pinned a standalone recipe and the bundle compiled as an \
             ordered chain"
                .to_string(),
        ),
        (Some(was), Some(now)) if was != now => Some(describe_chain_diff(was, now)),
        _ => None,
    }
}

fn describe_chain_diff(was: &Value, now: &Value) -> String {
    let (Ok(was_rec), Ok(now_rec)) = (
        serde_json::from_value::<ChainManifestRecord>(was.clone()),
        serde_json::from_value::<ChainManifestRecord>(now.clone()),
    ) else {
        return "chain differs: pinned chain metadata no longer matches the compiled chain"
            .to_string();
    };
    let was_ids: Vec<&str> = was_rec.stages.iter().map(|s| s.id.as_str()).collect();
    let now_ids: Vec<&str> = now_rec.stages.iter().map(|s| s.id.as_str()).collect();
    if was_ids != now_ids {
        return format!(
            "chain differs: stages changed from [{}] to [{}]",
            was_ids.join(" -> "),
            now_ids.join(" -> ")
        );
    }
    for (prev, cur) in was_rec.stages.iter().zip(&now_rec.stages) {
        if let Some(diff) = describe_stage_diff(prev, cur) {
            return diff;
        }
    }
    if was_rec.outline != now_rec.outline {
        return "chain differs: resolved chain outline changed".to_string();
    }
    "chain differs: pinned chain metadata no longer matches the compiled chain".to_string()
}

fn describe_stage_diff(
    prev: &brokkr_core::chain::ChainStageRecord,
    cur: &brokkr_core::chain::ChainStageRecord,
) -> Option<String> {
    if prev.recipe != cur.recipe {
        return Some(format!(
            "chain differs: stage '{}' recipe changed from '{}' to '{}'",
            prev.id, prev.recipe, cur.recipe
        ));
    }
    if prev.continue_on != cur.continue_on {
        return Some(format!(
            "chain differs: stage '{}' continue_on changed from {} to {}",
            prev.id,
            format_opt(prev.continue_on.as_deref()),
            format_opt(cur.continue_on.as_deref()),
        ));
    }
    if prev.base_recipe_digest != cur.base_recipe_digest {
        return Some(format!(
            "chain differs: stage '{}' (recipe '{}') base recipe changed on disk",
            prev.id, prev.recipe
        ));
    }
    if prev.crew_digest != cur.crew_digest || prev.crew_name != cur.crew_name {
        return Some(format!(
            "chain differs: stage '{}' bound crew changed (was {}, now {})",
            prev.id,
            prev.crew_name.as_deref().unwrap_or("<none>"),
            cur.crew_name.as_deref().unwrap_or("<none>")
        ));
    }
    if prev.stage_digest != cur.stage_digest {
        return Some(format!(
            "chain differs: stage '{}' (recipe '{}') compiled stage digest changed",
            prev.id, prev.recipe
        ));
    }
    None
}

fn format_opt(value: Option<&str>) -> String {
    match value {
        Some(v) => format!("'{v}'"),
        None => "<none>".to_string(),
    }
}
