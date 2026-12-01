//! The configuration a transport's harness is handed by the engine's one
//! builder. The hands' deprecated name for it is held to the same document
//! beside the forward (`hands::deprecated`'s tests).

#[test]
fn the_harness_config_names_this_binary_and_the_spec() {
    use crate::hands_data::{serve_args, HandsSpec, Sealed, Source, SERVER_NAME};
    use serde_json::json;
    use std::path::Path;

    let spec = HandsSpec::parse(&json!({"kind": "workspace", "network": true})).unwrap();
    let (work, artifacts) = (Path::new("/work"), Path::new("/state/artifacts"));
    let worktree = Source::new(work.to_path_buf(), None);
    let reach = Sealed::new("/home".into(), worktree, None, Vec::new(), None);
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
    assert_eq!(serde_json::from_str::<Sealed>(&args[7]).unwrap(), reach);
    assert_eq!(args[8], "--spec");
    assert_eq!(
        HandsSpec::parse(&serde_json::from_str(&args[9]).unwrap()).unwrap(),
        spec
    );
    assert_eq!(config["mcpServers"][SERVER_NAME]["args"], json!(args));
}
