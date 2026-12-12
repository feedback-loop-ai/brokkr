//! The realm a launch selected, read once (decision 0152 rulings 1 and 2).

use serde_json::json;

use super::realm_of_payload;

#[test]
fn a_launch_selects_the_realm_its_pin_names_and_no_other() {
    let read = |launch: serde_json::Value| realm_of_payload(&launch.to_string()).unwrap();
    let pinned = json!({"realm": "alpha", "source": "realms.json", "digest": "d"});
    let launch = |map| json!({"encoding": "v1", "feature": "f", "map": map});
    assert_eq!(
        read(launch(json!({"ambient": pinned}))).as_deref(),
        Some("alpha")
    );
    assert_eq!(
        read(launch(json!({"named": pinned}))).as_deref(),
        Some("alpha")
    );
    assert_eq!(read(launch(json!({"named": {"realm": null}}))), None);
    assert_eq!(read(launch(json!("unmapped"))), None);
    assert_eq!(read(launch(json!({"named": {"realm": 42}}))), None);
    assert_eq!(read(json!({"feature": "no map"})), None);
    assert_eq!(realm_of_payload("launch 1"), Ok(None));
}
