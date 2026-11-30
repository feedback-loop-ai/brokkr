//! What the engine binds the box's hands to in the fixtures, and the
//! documents and arguments those transports expand to, written out by
//! hand. Moved out of the parent suite, which sits at its line baseline,
//! when the transport gained the reach sealed at admission (decision 0065
//! slice two, U8a2c).

use super::Transport;

/// The typed hands declaration the fixtures' sites carry.
pub(super) static SPEC: crate::hands::HandsSpec = crate::hands::HandsSpec {
    network: false,
    binds: Vec::new(),
};

/// The reach the fixtures' boxes are sealed: one that seals nothing, as
/// the driver binds where its input carries none (U8a2c).
pub(super) static REACH: std::sync::LazyLock<crate::hands::Sealed> =
    std::sync::LazyLock::new(Default::default);

/// What the engine binds the box's hands to in the fixtures.
pub(super) fn transport() -> Transport<'static> {
    Transport {
        brokkr: std::path::Path::new("/bin/brokkr"),
        workdir: std::path::Path::new("/w"),
        artifacts: std::path::Path::new("/a"),
        sealed: &REACH,
        spec: &SPEC,
    }
}

/// The MCP document [`transport`] binds, written out by hand.
pub(super) const MCP_DOCUMENT: &str = "{\"mcpServers\":{\"brokkr\":{\"args\":[\"hands\",\
    \"serve\",\"--workdir\",\"/w\",\"--artifacts\",\"/a\",\"--reach\",\
    \"{\\\"home\\\":\\\"\\\",\\\"worktree\\\":{\\\"path\\\":\\\"\\\",\\\"identity\\\":null},\
    \\\"git\\\":null,\\\"binds\\\":[],\\\"store\\\":null}\",\"--spec\",\"{\\\"binds\\\":[],\\\"kind\\\":\
    \\\"workspace\\\",\\\"network\\\":false}\"],\"command\":\"/bin/brokkr\"}}}";

/// The server's arguments [`transport`] binds, as the TOML array Codex is
/// handed, written out by hand.
pub(super) const SERVER_ARGUMENTS: &str = "[\"hands\",\"serve\",\"--workdir\",\"/w\",\
    \"--artifacts\",\"/a\",\"--reach\",\
    \"{\\\"home\\\":\\\"\\\",\\\"worktree\\\":{\\\"path\\\":\\\"\\\",\\\"identity\\\":null},\
    \\\"git\\\":null,\\\"binds\\\":[],\\\"store\\\":null}\",\"--spec\",\
    \"{\\\"binds\\\":[],\\\"kind\\\":\\\"workspace\\\",\\\"network\\\":false}\"]";

/// A transport whose executable and workdir hold what a TOML basic string
/// must escape: a literal backslash-u002f, a quote and a backslash (R2).
pub(super) fn escaped_transport() -> Transport<'static> {
    Transport {
        brokkr: std::path::Path::new("/opt/a\\u002fb/brokkr"),
        workdir: std::path::Path::new("/w/a\"b\\c"),
        artifacts: std::path::Path::new("/a"),
        sealed: &REACH,
        spec: &SPEC,
    }
}

/// The Codex hands [`escaped_transport`] binds, as TOML text, written out
/// by hand from TOML's basic-string escapes.
pub(super) const ESCAPED_COMMAND: &str = "mcp_servers.brokkr.command=\"/opt/a\\\\u002fb/brokkr\"";
pub(super) const ESCAPED_ARGUMENTS: &str = "[\"hands\",\"serve\",\"--workdir\",\
    \"/w/a\\\"b\\\\c\",\"--artifacts\",\"/a\",\"--reach\",\
    \"{\\\"home\\\":\\\"\\\",\\\"worktree\\\":{\\\"path\\\":\\\"\\\",\\\"identity\\\":null},\
    \\\"git\\\":null,\\\"binds\\\":[],\\\"store\\\":null}\",\"--spec\",\
    \"{\\\"binds\\\":[],\\\"kind\\\":\\\"workspace\\\",\\\"network\\\":false}\"]";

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
