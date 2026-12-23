//! Doctor native capability rows for the shipped `docs/examples/adapters/agy.json`
//! example adapter (#1269, S6).

use super::*;

#[test]
fn doctor_prints_agy_web_search_selection_and_web_fetch_unsupported() {
    let dir = workspace_with(None);
    let root = dir.path();
    // An unreadable realms map makes doctor report each installed adapter's
    // declared ON and OFF controls through `report_native_assessments` and
    // `disposition_words`.
    write(root, "realms.json", &json!(null));
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/adapters/agy.json"),
        root.join("adapters/agy.json"),
    )
    .unwrap();

    let mut availability = Availability::unspecified();
    availability.record("agy", Presence::Available);
    let (healthy, readout) = lines(root, &availability);
    assert!(healthy, "{readout:#?}");

    let fetch = readout
        .iter()
        .find(|line| line.starts_with("warn     capabilities native agy 'web-fetch': "))
        .unwrap_or_else(|| panic!("missing agy web-fetch row in {readout:#?}"));
    let search = readout
        .iter()
        .find(|line| line.starts_with("warn     capabilities native agy 'web-search': "))
        .unwrap_or_else(|| panic!("missing agy web-search row in {readout:#?}"));

    assert_eq!(
        fetch,
        "warn     capabilities native agy 'web-fetch': declared by the adapter: tools \
         [read_url_content] · ON: cannot be switched (Antigravity CLI 1.5.14 and 1.5.25 give \
         the model no URL-fetching tool in print mode: across web-02-off-fetch, \
         web-04-on-prior-fetch, web-06-on-allow-fetch to web-09-on-allow-fetch-local-neon \
         (1.5.14) and web25-04-on-prior-fetch, web25-07-on-allow-fetch-neon to \
         web25-09-on-allow-fetch-local-neon (1.5.25), no fetch call ever reached the hook and a \
         loopback page was never requested, and web-12-own-tools-* / web25-12-own-tools-* name \
         no fetch tool (docs/evidence/adapters/agy-cli-1-5.md, Fourteenth measurement)) · OFF: \
         the harness default (Antigravity CLI 1.5.14 and 1.5.25 give the model no URL-fetching \
         tool in print mode (web-02-off-fetch, web-04-on-prior-fetch, web-06-on-allow-fetch to \
         web-09-on-allow-fetch-local-neon, web-12-own-tools-*, web25-04-on-prior-fetch, \
         web25-07-on-allow-fetch-neon to web25-09-on-allow-fetch-local-neon, \
         web25-12-own-tools-*); brokkr driver agy also writes one PreToolUse hook with matcher \
         \"\" into the engine's HOME that denies by name every tool outside its list, so a \
         fetch call, were one ever made, is denied by name \
         (docs/evidence/adapters/agy-cli-1-5.md, Native tools and hooks and Fourteenth \
         measurement)) · evidence: web-02-off-fetch, web-04-on-prior-fetch, \
         web-06-on-allow-fetch to web-09-on-allow-fetch-local-neon and web-12-own-tools-* \
         (1.5.14), and web25-04-on-prior-fetch, web25-07-on-allow-fetch-neon to \
         web25-09-on-allow-fetch-local-neon and web25-12-own-tools-* (1.5.25), beside \
         hook-allowlist-others and gate-prior-grant (1.5.13): no fetch tool is given to the \
         model in print mode and no fetch call was ever made · still unmeasured: because agy \
         gives the model no fetch tool in print mode on 1.5.14 and 1.5.25, no live fetch call \
         was ever made to the gate hook, so denial of a fetch call is the gate's rule by name \
         rather than a refused live call; whether a PreToolUse hook also sees a subagent's tool \
         calls is not measured (docs/evidence/adapters/agy-cli-1-5.md, Not measured) · whether \
         any realm grants it is UNKNOWN, so neither a grant nor a denial is claimed"
    );
    assert_eq!(
        search,
        "warn     capabilities native agy 'web-search': declared by the adapter: tools \
         [search_web] · ON: tool lists include [search_web] allow [] deny [] · OFF: the harness \
         default (brokkr driver agy writes one PreToolUse hook with matcher \"\" into the \
         engine's HOME whose list omits search_web unless the capability plan holds web-search; \
         web-search-default (1.5.13) measured that search_web runs with no rule, \
         web-search-deny-rules (1.5.13) that no deny rule stops it, and gate-prior-grant \
         (1.5.13), web-01-off-search (1.5.14) and web25-01-off-search (1.5.25) that the gate \
         denies it by name while the turn goes on (docs/evidence/adapters/agy-cli-1-5.md, \
         Native tools and hooks and Fourteenth measurement)) · evidence: live search_web calls \
         denied when unlisted (gate-prior-grant on 1.5.13; web-01-off-search on 1.5.14; \
         web25-01-off-search on 1.5.25), running when listed under deny_unless_prior_grant with \
         no permission rule unboxed (web-03-on-prior-search on 1.5.14; web25-03-on-prior-search \
         and web25-03n-on-prior-search-neon on 1.5.25) and boxed beside call_mcp_tool on 1.5.25 \
         while read_file and run_command remain denied by name (web25-10-box-search-and-hands \
         and web25-11-box-native-still-off), and running under allow both unboxed \
         (web-05-on-allow-search) and boxed beside call_mcp_tool while read_file and \
         run_command remain denied by name on 1.5.14 (web-10-box-search-and-hands and \
         web-11-box-native-still-off) · still unmeasured: the gate's hook was measured as \
         gate.py and web-gate.py, not as brokkr driver agy's gate mode, which answers the same \
         decisions; whether a PreToolUse hook also sees a subagent's tool calls is not measured \
         (docs/evidence/adapters/agy-cli-1-5.md, Not measured); restrictions on search_web are \
         not measured; a search_web call is stamped with its tool, capability, dialect and call \
         id only once its step reads a terminal state under a held web-search capability (an \
         unheld call is refused and yields no checkpoint, and a call left at ACTIVE yields no \
         row), while its query is not journaled by the seat record's rule and MCP calls through \
         call_mcp_tool are not observed by this reader · whether any realm grants it is \
         UNKNOWN, so neither a grant nor a denial is claimed"
    );
}
