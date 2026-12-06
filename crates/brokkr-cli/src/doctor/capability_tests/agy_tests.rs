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

    assert!(
        fetch.contains(
            "declared by the adapter: tools [read_url_content] · ON: cannot be switched \
             (Antigravity CLI 1.5.14 and 1.5.25 give the model no URL-fetching tool in print mode:"
        ) && fetch.contains(" · OFF: the harness default (Antigravity CLI 1.5.14 and 1.5.25"),
        "{fetch}"
    );
    assert!(
        search.contains(
            "declared by the adapter: tools [search_web] · ON: tool lists include [search_web] \
             allow [] deny [] · OFF: the harness default (brokkr driver agy writes one \
             PreToolUse hook"
        ),
        "{search}"
    );
}
