use serde_json::{json, Value};

#[test]
fn the_console_palette_paints_every_view_state_and_badge_class() {
    let palette: Value = serde_json::from_str(&super::palette()).unwrap();
    assert_eq!(
        palette["nodes"],
        json!({
            "": "in-active",
            "active": "in-active",
            "failed": "on-halt",
            "finished": "on-phosphor",
            "indeterminate": "on-park",
        })
    );
    assert_eq!(
        palette["badges"],
        json!({
            "": "",
            "awaiting_operator": "awaiting_operator",
            "completed": "completed",
            "running": "running",
            "stopped": "stopped",
        })
    );
}
