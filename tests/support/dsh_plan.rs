//! The DSH capability plan the suites of the capability grammar
//! (`brokkr-protocol`) and of the dsh driver (`brokkr-drivers`) launch
//! under. Each includer names `native_controls` at its crate root.

use serde_json::{json, Value};

use crate::native_controls::{managed, Controls, Overlay};

/// A known DSH plan holding exactly the web tools named on.
pub(crate) fn plan(fetch: bool, search: bool) -> Value {
    let mut held = Vec::new();
    let mut denied = Vec::new();
    let mut admits = serde_json::Map::new();
    let overlay = [Overlay::DshWebFetch(fetch), Overlay::DshWebSearch(search)];
    for (key, tool) in overlay.into_iter().zip(["web_fetch", "web_search"]) {
        if key.enabled() {
            held.push(key.capability());
            admits.insert(key.capability().into(), json!([tool]));
        } else {
            denied.push(key.capability());
        }
    }
    json!({"inventory": "known", "provider": "dsh", "harness": "dsh",
           "on": held, "off": denied, "admits": admits, "argv": [], "guards": [],
           "overlay": overlay})
}

/// The decoded plan with both tools off.
pub(crate) fn denied() -> Controls {
    managed(&json!({"native_controls": plan(false, false)}))
        .unwrap()
        .unwrap()
}
