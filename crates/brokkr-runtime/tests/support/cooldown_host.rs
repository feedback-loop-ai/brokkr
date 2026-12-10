use serde_json::{json, Value};

pub(crate) fn claude_first_host(schema: &str) -> Value {
    json!({
        "schema": schema,
        "providers": {
            "claude": {"ceiling": 4, "routes": {"first": {"ceiling": 4, "class": "cloud"}}}
        },
        "floors": [{"floor_bytes": 1, "path": "/"}],
        "boxed_builds": {"ceiling": 1}
    })
}
