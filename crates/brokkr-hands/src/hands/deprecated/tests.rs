//! The name the hands held until 0.16.2 still answers, until 0.17.0
//! removes it: the document it writes is written out here, and the builder
//! it forwards to is held to the same shape beside itself.

use std::path::Path;

use crate::hands::{seal, serve_args, GitFacts, HandsSpec};

#[test]
#[expect(deprecated, reason = "the test calls the deprecated name on purpose")]
fn the_deprecated_hands_name_forwards_to_the_one_builder() {
    let spec = HandsSpec::parse(&serde_json::json!({"kind": "workspace"})).unwrap();
    let (work, artifacts) = (Path::new("/work"), Path::new("/state/artifacts"));
    let reach = seal(&spec, Path::new("/home"), work, &GitFacts::default(), None);
    let brokkr = Path::new("/usr/local/bin/brokkr");
    let old = crate::hands::mcp_config(brokkr, work, artifacts, &reach, &spec);
    let args = serve_args(work, artifacts, &reach, &spec);
    assert_eq!(
        old,
        serde_json::json!({"mcpServers": {"brokkr": {
            "command": "/usr/local/bin/brokkr",
            "args": args,
        }}})
    );
}
