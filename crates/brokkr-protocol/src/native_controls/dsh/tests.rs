use serde_json::json;

use super::*;

// The DSH plan fixtures, shared with the drivers' suites.
#[path = "../../../../../tests/support/dsh_plan.rs"]
mod plans;
pub(crate) use plans::denied;

#[test]
fn only_a_complete_consistent_dsh_overlay_composes() {
    use crate::native_controls::compose_for_provider;

    for overlay in [
        vec![],
        vec![Overlay::DshWebSearch(false); 2],
        vec![Overlay::DshWebFetch(true), Overlay::DshWebSearch(false)],
    ] {
        let controls = Controls {
            overlay,
            ..denied()
        };
        assert_eq!(
            compose_for_provider("dsh", &[], &[], &controls),
            Err(unanswered())
        );
    }
    assert_eq!(
        compose_for_provider("exec", &[], &[], &denied()),
        Err(unconsumed("exec", "a DSH overlay"))
    );
}

#[test]
fn an_overlay_with_an_unknown_key_is_refused_at_the_plan_edge() {
    let raw = json!([{"web-search-deepseek": true}]);
    assert_eq!(
        decode(Some(&raw)).unwrap_err().classify(),
        serde_json::error::Category::Data
    );
}
