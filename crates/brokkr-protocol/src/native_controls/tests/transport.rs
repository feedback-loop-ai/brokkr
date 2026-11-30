//! The configuration a transport's harness is handed, under the builder's
//! present name and the hands' deprecated one.

#[test]
fn the_harness_config_names_this_binary_and_the_spec() {
    use crate::hands::{seal, serve_args, tool_definition, GitFacts, HandsSpec, SERVER_NAME};
    use serde_json::json;
    use std::path::Path;

    let spec = HandsSpec::parse(&json!({"kind": "workspace", "network": true})).unwrap();
    let (work, artifacts) = (Path::new("/work"), Path::new("/state/artifacts"));
    let reach = seal(&spec, Path::new("/home"), work, &GitFacts::default(), None);
    let brokkr = Path::new("/usr/local/bin/brokkr");
    let config = super::super::mcp_config(brokkr, work, artifacts, &reach, &spec);
    assert_eq!(
        config["mcpServers"][SERVER_NAME]["command"],
        "/usr/local/bin/brokkr"
    );
    let args = serve_args(work, artifacts, &reach, &spec);
    let carried = [
        "--workdir",
        "/work",
        "--artifacts",
        "/state/artifacts",
        "--reach",
    ];
    assert_eq!(&args[..7], [&["hands", "serve"][..], &carried].concat());
    assert_eq!(
        serde_json::from_str::<crate::hands::Sealed>(&args[7]).unwrap(),
        reach
    );
    assert_eq!(args[8], "--spec");
    assert_eq!(
        HandsSpec::parse(&serde_json::from_str(&args[9]).unwrap()).unwrap(),
        spec
    );
    assert_eq!(config["mcpServers"][SERVER_NAME]["args"], json!(args));
    let definition = tool_definition();
    assert_eq!(definition["inputSchema"]["required"], json!(["command"]));
}

/// The name the hands held until 0.16.2 still answers, with exactly the
/// document `native_controls::mcp_config` writes, until 0.17.0 removes it.
#[test]
#[expect(deprecated, reason = "the test calls the deprecated name on purpose")]
fn the_deprecated_hands_name_forwards_to_the_one_builder() {
    use crate::hands::{seal, GitFacts, HandsSpec};
    use std::path::Path;

    let spec = HandsSpec::parse(&serde_json::json!({"kind": "workspace"})).unwrap();
    let (work, artifacts) = (Path::new("/work"), Path::new("/state/artifacts"));
    let reach = seal(&spec, Path::new("/home"), work, &GitFacts::default(), None);
    let brokkr = Path::new("/usr/local/bin/brokkr");
    let built = super::super::mcp_config(brokkr, work, artifacts, &reach, &spec);
    let old = crate::hands::mcp_config(brokkr, work, artifacts, &reach, &spec);
    assert_eq!(old, built);
    assert_eq!(
        old["mcpServers"]["brokkr"]["command"],
        "/usr/local/bin/brokkr"
    );
}
