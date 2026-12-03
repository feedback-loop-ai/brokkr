//! The browser's pane for a transcript the server withholds (#1461): the
//! served controller in `tests.rs`'s Boa harness, wired by the page's own
//! adapter, fetch path and renderer to the answers the server gives.

use super::tests::{participant_fixture, percent_encode, transcript_route, Boa};
use super::*;
use crate::tests::env_guard::EnvGuard;
use crate::tests::fresh_value::{assert_no_path_holds, fresh_value};
use serde_json::json;

/// The served page's text from `start` up to `end`.
fn page_between(start: &str, end: &str) -> &'static str {
    let from = PAGE.find(start).expect("the page marks the start");
    let to = from + PAGE[from..].find(end).expect("the page marks the end");
    &PAGE[from..to]
}

/// What the page's code meets in a browser: text nodes, the checkpoint table
/// it falls back to, the timer, and a `fetch` answering each route as served.
const BROWSER: &str = r#"
function el(tag, cls, text) { return { tag: tag, text: text ?? null }; }
function checkpointTable() { return el('table', null, 'checkpoints'); }
function setInterval() { return 1; }
function clearInterval() {}
function fetch(url) {
  var served = url.indexOf('/api/presentation/') === 0
    ? __served.presentation : __served.transcript;
  return Promise.resolve({ ok: served.status < 300, status: served.status,
    json: function () { return Promise.resolve(JSON.parse(served.body)); } });
}
"#;

/// The pane after the operator drills participant `key` of run `r1`.
const DRILL: &str = r#"
transcriptBox = { children: [],
  replaceChildren: function () { this.children = []; },
  appendChild: function (child) { this.children.push(child); } };
transcriptPart = {};
transcriptController.operator_select(
  participantSubject('r1', { key: __key, working: false }));
"#;

fn served(response: &Response) -> Value {
    let status: u16 = response.status[..3].parse().unwrap();
    json!({"status": status, "body": response.body})
}

/// Each line the pane holds, as its element and text.
fn painted(boa: &mut Boa) -> Vec<(String, String)> {
    let lines = boa.call("JSON.stringify(transcriptBox.children)");
    let lines: Vec<Value> = serde_json::from_str(&lines).expect("the pane reads");
    let text = |line: &Value, member: &str| line[member].as_str().unwrap().to_string();
    lines
        .iter()
        .map(|line| (text(line, "tag"), text(line, "text")))
        .collect()
}

/// #1461: the 404 a mode-0644 store beside the journal produces carries the
/// store and why in its notices, and the pane paints them above the
/// checkpoint stream it falls back to, on its first paint and on a repaint.
#[test]
fn the_pane_paints_why_a_transcript_was_withheld() {
    use std::os::unix::fs::PermissionsExt;
    let mut env = EnvGuard::lock();
    let value = fresh_value("fake-pane-never-shown");
    let value = value.as_str();
    let home = tempfile::tempdir().unwrap();
    let projects = home.path().join(".claude/projects");
    std::fs::create_dir_all(projects.join("seat")).unwrap();
    let said = json!({"type": "assistant", "message": {"content": format!("says {value}")}});
    std::fs::write(projects.join("seat/abcd-1234.jsonl"), format!("{said}\n")).unwrap();
    env.set("HOME", home.path());
    let (_made, made_db, key) = participant_fixture(None, Some("claude"), Some("abcd-1234"));
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    std::fs::copy(&made_db, &db).unwrap();
    let store = crate::local_transcript::store_beside(&db);
    // The pane names these paths, so none may hold the value it must not show.
    assert_no_path_holds(
        value,
        &[home.path(), &projects, dir.path(), &db, &store, &made_db],
    );
    brokkr_hands::secret::store_set(&store, "GH_TOKEN", value).unwrap();
    std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o644)).unwrap();

    let withheld = transcript_route(&db, &key);
    assert_eq!(withheld.status, "404 Not Found", "{}", withheld.body);
    let presented = handle(
        &db,
        &format!("/api/presentation/r1/{}", percent_encode(&key)),
    );
    let answers = json!({
        "presentation": served(&presented),
        "transcript": served(&withheld),
    });

    let mut boa = Boa::boot();
    boa.call(&format!(
        "var __served = {answers}; var __key = {};",
        json!(key)
    ));
    boa.call(BROWSER);
    boa.call(page_between(
        "let transcriptBox = null;",
        "/* opened-run:start */",
    ));
    boa.call(page_between(
        "/* opened-run:start */",
        "async function loadDetail",
    ));
    boa.call(DRILL);

    let why = format!(
        "transcript not shown, since a secrets store it must be masked against cannot be read: \
         refusing secrets store {}: permissions 644 are broader than 0600",
        store.display()
    );
    let tail = [
        ("p", why.as_str()),
        (
            "p",
            "no local transcript for this session — showing the journal checkpoint stream",
        ),
        ("table", "checkpoints"),
    ]
    .map(|(tag, text)| (tag.to_string(), text.to_string()));
    let first = painted(&mut boa);
    assert!(first.ends_with(&tail), "{first:?}");
    let shown = format!("{first:?}");
    assert!(!shown.contains(value), "{shown}");

    boa.call("transcriptController.repaint();");
    assert_eq!(painted(&mut boa), first);
}
