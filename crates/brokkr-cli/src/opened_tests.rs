//! Decision 0089 ruling 5: every readout of one run opens it, its chain
//! read whole and verified before anything else of it is read, and keeps
//! the store's refusal of a corrupt run in the store's own words, however
//! the fleet's page, which checks a row against its run's head alone,
//! lists the run.

use std::path::Path;

use brokkr_core::envelope::ChainError;
use brokkr_store::test_support::unmigrate;
use brokkr_store::{Store, StoreError};
use brokkr_view::Quarantine;
use clap::Parser;

use crate::tests::running_store;
use crate::tui_read::tui_views;
use crate::{run, tui, Cli};

#[path = "../../../tests/support/composed_read.rs"]
mod composed_read;
#[path = "../../../tests/support/seat_read.rs"]
mod seat_read;

/// The store's refusal of a run whose first event was edited.
const EDITED: &str = "chain: event 1: event_hash does not match canonical content";

/// Runs `r1` and `r2` in a fresh journal at `db`, then `r1`'s first event
/// edited beneath its head by a hand at the file: its summary row still
/// stands at its head.
fn edited_below_its_head(db: &Path) {
    running_store(db, "r1");
    running_store(db, "r2");
    let journal = rusqlite::Connection::open(db).unwrap();
    journal
        .execute_batch("DROP TRIGGER events_append_only_update")
        .unwrap();
    let edit = r#"UPDATE events SET envelope = replace(envelope, '"manifest":{}',
        '"manifest":{"edited":true}') WHERE run_id = 'r1' AND seq = 1"#;
    assert_eq!(journal.execute(edit, []).unwrap(), 1);
}

/// The console's frame over `db`, the operator on `r1`, at its run level
/// and detail pane or at the level of the participant `key` names: whether
/// it drew a run view, and the fleet's row of `r1`.
fn opened_in_the_console(db: &Path, key: Option<&str>) -> (bool, brokkr_view::RunRow) {
    let subject = key.map(|key| tui::Subject {
        tab: 0,
        realm: None,
        run: "r1".to_string(),
        key: key.to_string(),
        reference: None,
        provenance: brokkr_view::transcript::LegacyProvenance::Absent,
        legacy_id: None,
        working: false,
    });
    let ask = tui::Ask {
        run: Some("r1"),
        subject,
        run_level: false,
        force: true,
        fleet: true,
        tab: 0,
        window: Default::default(),
        live_rows: 0,
        live_offset: 0,
    };
    let clock = || "2026-10-20T00:00:00Z".to_string();
    let views = tui_views(db, true, ask, &mut None, &mut None, clock).unwrap();
    let views = views.expect("a forced frame is drawn");
    let row = views.runs.runs.into_iter().find(|row| row.run_id == "r1");
    (views.run.is_some(), row.expect("the opened run is listed"))
}

/// The console opened on `r1` over `db`, at its run level and detail pane
/// and at a participant's level, draws no run and shows its row
/// quarantined in the store's words.
fn the_console_refuses_it(db: &Path) {
    let quarantined = (false, Some(EDITED), Some(Quarantine::DoesNotLoad));
    for key in [None, Some("work")] {
        let (drawn, row) = opened_in_the_console(db, key);
        let shown = (drawn, row.detail.as_deref(), row.quarantine);
        assert_eq!(shown, quarantined, "{key:?}");
    }
}

/// The page `brokkr system ui` serves, its ending-to-tone table written in.
static PAGE: std::sync::LazyLock<String> = std::sync::LazyLock::new(crate::ui::page);

/// The served page's text between `/* <name>:start */` and its end.
fn page_block(name: &str) -> &'static str {
    let (start, end) = (format!("/* {name}:start */"), format!("/* {name}:end */"));
    let from = PAGE.find(&start).expect("the page marks the block's start") + start.len();
    let to = from + PAGE[from..].find(&end).expect("the page marks its end");
    &PAGE[from..to]
}

/// The DOM, the fetch and the page globals the page's reads of one run
/// meet in a browser, each recording what reaches it: `fetch` answers
/// each route as `brokkr system ui` served it (`__served`).
const BROWSER: &str = r#"
var __painted = [];
var __transcript = [];
function el(tag, cls, text) {
  return { tag: tag, cls: cls ?? null, text: text ?? null, children: [],
    appendChild: function (child) { this.children.push(child); } };
}
function badge(text) { return el('span', 'badge', text); }
var __detail = el('div');
__detail.replaceChildren = function () { this.children = []; };
var document = { getElementById: function () { return __detail; } };
function renderDetail(id) { __painted.push('view ' + id); }
var activeParticipant = 'work', transcriptBox = {}, transcriptPart = {}, explicitSelectKey = 'work';
var transcriptController = { clear: function () { __painted.push('cleared'); } };
var __unreachable = 0, __timers = [];
function fetch(url) {
  if (__unreachable > 0) {
    __unreachable -= 1;
    return Promise.reject(new TypeError('Failed to fetch'));
  }
  var served = __served[url];
  return Promise.resolve({ ok: served.status < 300, status: served.status,
    json: function () { return Promise.resolve(JSON.parse(served.body)); } });
}
var __participant = createTranscriptController({
  requestPresentation: function (subject) {
    return fetchJson('/api/presentation/' + subject.runId + '/' + subject.participantKey);
  },
  requestBody: function () { return fetchJson('/api/transcript/r1/work'); },
  openWatch: function () { return {}; }, closeWatch: function () {},
  schedule: function (tick) { __timers.push(tick); return {}; },
  cancel: function () {}, clear: function () {},
  render: function (view) { __transcript.push(view.reason + ': ' + view.explanation); }
});
function __drawn() {
  return JSON.stringify({ painted: __painted, detail: __detail.children,
    transcript: __transcript, active: activeParticipant });
}
"#;

/// The operator drilling run `run`'s participant `work`, in the page.
fn drill(run: &str) -> String {
    format!(
        "__participant.operator_select({{ runId: '{run}', participantKey: 'work', \
         reference: null, sessionId: null, provider: null, working: false }});"
    )
}

/// The operator opening run `run` in the detail pane, in the page.
fn open(run: &str) -> String {
    format!("loadDetail('{run}').catch(function (error) {{ __painted.push('threw ' + error); }});")
}

/// What the page `brokkr system ui` serves draws of run `run` over `db`, its own
/// code run in Boa against each route as `handle` serves it: the run
/// opened in the detail pane, and its participant `work` drilled.
fn drawn_in_the_page(db: &Path, run: &str) -> serde_json::Value {
    drawn_after(db, run, &[&drill(run), &open(run)])
}

/// What the page draws of run `run` over `db` after `steps`, each run in
/// turn with its promises settled, against each route as `handle` serves
/// it.
fn drawn_after(db: &Path, run: &str, steps: &[&str]) -> serde_json::Value {
    let routes = [
        format!("/api/view/{run}"),
        format!("/api/presentation/{run}/work"),
    ];
    let served: serde_json::Map<String, serde_json::Value> = routes
        .iter()
        .map(|route| {
            let answer = crate::ui::handle(db, route);
            let status: u16 = answer.status[..3].parse().unwrap();
            let served = serde_json::json!({"status": status, "body": answer.body});
            (route.clone(), served)
        })
        .collect();
    let mut boa = boa_engine::Context::default();
    let served = format!("var __served = {};", serde_json::Value::Object(served));
    let page = [
        served.as_str(),
        page_block("view-palette"),
        page_block("transcript-controller"),
        page_block("opened-run"),
        BROWSER,
    ];
    for source in page.iter().chain(steps) {
        boa.eval(boa_engine::Source::from_bytes(source.as_bytes()))
            .unwrap_or_else(|error| panic!("evaluating the page: {error}"));
        boa.run_jobs().expect("the page's promises settle");
    }
    let drawn = boa
        .eval(boa_engine::Source::from_bytes(b"__drawn()"))
        .unwrap();
    let drawn = drawn.as_string().expect("the page's drawing reads as text");
    serde_json::from_str(&drawn.to_std_string_escaped()).unwrap()
}

/// Is `refusal` the store's of the edited event, its broken hash?
fn is_the_edit(refusal: Option<&StoreError>) -> bool {
    matches!(
        refusal,
        Some(StoreError::Chain(ChainError::BadHash { seq: 1 }))
    )
}

/// `line` run as `brokkr` runs it, refused: the refusal's words, and each
/// cause's beneath them. A readout that reads the run, or refuses it with
/// no store refusal of the edit among its causes, is named.
fn refused(line: &[&str]) -> Vec<String> {
    let cli = Cli::try_parse_from(line).unwrap();
    let Err(refusal) = run(cli) else {
        panic!("{line:?} read the corrupt run");
    };
    let store = refusal.chain().find_map(|cause| cause.downcast_ref());
    assert!(is_the_edit(store), "{line:?}: {store:?}");
    refusal.chain().map(ToString::to_string).collect()
}

/// The opening the readouts move to refuses the run as they do, in the
/// store's variant and words.
fn the_opening_refuses_it(db: &Path) {
    let opened = Store::open_read_only(db).unwrap().open_run("r1");
    assert!(is_the_edit(opened.as_ref().err()), "{opened:?}");
    assert_eq!(opened.unwrap_err().to_string(), EDITED);
}

/// The run view's read (#753) is made at the head its opening verified,
/// so the view composed from it refuses the run as the opening does, in
/// the store's variant and words, though the run's index and seat rows
/// stand at its head; the run beside it composes.
fn the_run_views_read_refuses_it(db: &Path) {
    let store = Store::open_read_only(db).unwrap();
    refused_as_opened(|run| {
        composed_read::pages(&store, run).map(|pages| pages.map(|pages| pages.len()))
    });
}

/// The seat view's read (#753) is made at the head its opening verified
/// too, so a participant's pages refuse the run as the opening does, in
/// the store's variant and words; the run beside it reads its one page.
fn the_seat_views_read_refuses_it(db: &Path) {
    let store = Store::open_read_only(db).unwrap();
    let seat = ("work", None);
    refused_as_opened(|run| {
        seat_read::pages(&store, run, seat).map(|pages| pages.map(|pages| pages.len()))
    });
}

/// `pages`, a readout's pages of a run counted, refuses `r1` in the
/// store's variant and words, and reads one page of `r2`.
fn refused_as_opened(pages: impl Fn(&str) -> Result<Option<usize>, StoreError>) {
    let read = pages("r1");
    assert!(is_the_edit(read.as_ref().err()), "{read:?}");
    assert_eq!(read.unwrap_err().to_string(), EDITED);
    assert_eq!(pages("r2").unwrap(), Some(1));
}

/// The binding ruling 5 names: a journal with one event below a run's
/// head edited, whose summary row the page's head check passes, is
/// refused by every readout of that run in the store's words, each verb
/// with the store's own variant, the edited event's broken hash, as the
/// opening the readouts move to refuses it, and the run view's read after
/// it — the
/// console's opened run, at its run level and at a participant's, on a
/// journal the summary pages and on one it does not, shows it quarantined
/// and draws no run; `/api/view`, the
/// participant presentation and the transcript refuse it in the same
/// words, where a run the journal does not hold is not found — and the
/// run beside it reads.
#[test]
fn a_corrupt_run_is_refused_wherever_it_is_opened() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    edited_below_its_head(&db);
    let at = db.to_str().unwrap();
    let out = dir.path().join("out");
    let readouts: [&[&str]; 9] = [
        &["brokkr", "runs", "inspect", "--run", "r1", "--db", at],
        &["brokkr", "runs", "seats", "--run", "r1", "--db", at],
        &[
            "brokkr",
            "watch",
            "--run",
            "r1",
            "--db",
            at,
            "--once",
            "--no-view",
        ],
        &[
            "brokkr",
            "runs",
            "transcript",
            "--run",
            "r1",
            "--seat",
            "work",
            "--db",
            at,
        ],
        &["brokkr", "stats", "ledger", "--run", "r1", "--db", at],
        &["brokkr", "runs", "replay", "--run", "r1", "--db", at],
        &["brokkr", "stats", "costs", "--run", "r1", "--db", at],
        &[
            "brokkr",
            "journal",
            "export",
            "--run",
            "r1",
            "--db",
            at,
            "--out",
            out.to_str().unwrap(),
        ],
        &["brokkr", "runs", "compare", "r2", "r1", "--db", at],
    ];
    let chain = "event 1: event_hash does not match canonical content";
    for line in readouts {
        let words = match line[2] {
            "compare" => vec!["loading run 'r1'", EDITED, chain],
            _ => vec![EDITED, chain],
        };
        assert_eq!(refused(line), words, "{line:?}");
    }
    the_opening_refuses_it(&db);
    the_run_views_read_refuses_it(&db);
    the_seat_views_read_refuses_it(&db);
    let served = serde_json::json!({ "error": EDITED }).to_string();
    for route in [
        "/api/view/r1",
        "/api/presentation/r1/work",
        "/api/transcript/r1/work",
    ] {
        let refused = crate::ui::handle(&db, route);
        assert_eq!(
            (refused.status, refused.body.as_str()),
            ("500 Internal Server Error", served.as_str()),
            "{route}"
        );
    }
    // The browser draws what it was served, by the page's own code: the
    // run quarantined in the store's words and no view, a drilled
    // participant gone with it, and the participant's own read refused in
    // the same words; the run beside it draws its view.
    let quarantined = serde_json::json!({
        "painted": ["cleared"],
        "detail": [
            {"tag": "h1", "cls": null, "text": "r1", "children": []},
            {"tag": "p", "cls": null, "text": null, "children": [
                {"tag": "span", "cls": "badge", "text": "quarantined", "children": []},
            ]},
            {"tag": "p", "cls": "problem", "text": EDITED, "children": []},
        ],
        "transcript": [format!("unreadable: {EDITED}")],
        "active": null,
    });
    assert_eq!(drawn_in_the_page(&db, "r1"), quarantined);
    let beside = drawn_in_the_page(&db, "r2");
    assert_eq!(beside["painted"], serde_json::json!(["view r2"]));
    let missing = crate::ui::handle(&db, "/api/view/r3");
    assert_eq!(missing.body, r#"{"error":"r3 not found"}"#);
    // A run the journal does not hold is drawn in the server's words
    // alone, never quarantined.
    let not_found = serde_json::json!([
        {"tag": "h1", "cls": null, "text": "r3", "children": []},
        {"tag": "p", "cls": "problem", "text": "r3 not found", "children": []},
    ]);
    assert_eq!(drawn_in_the_page(&db, "r3")["detail"], not_found);
    assert!(Store::open_read_only(&db).unwrap().pages().unwrap());
    the_console_refuses_it(&db);
    unmigrate(&rusqlite::Connection::open(&db).unwrap()).unwrap();
    the_console_refuses_it(&db);
    let beside = Store::open_read_only(&db).unwrap().load("r2").unwrap();
    assert_eq!(beside.len(), 2, "the run beside it reads");
}

/// Ruling 5 on the participant's read: a drilled participant whose first
/// presentation read never reached the server is drawn unreadable as the
/// browser found it, and when the interval's next read is the store's
/// refusal of its run, the pane is drawn again in the store's words.
#[test]
fn a_participant_refused_after_a_failed_read_is_drawn_in_the_store_words() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    edited_below_its_head(&db);
    let drilled = drill("r1");
    let steps = ["__unreachable = 1;", drilled.as_str(), "__timers[0]();"];
    let drawn = drawn_after(&db, "r1", &steps);
    assert_eq!(
        drawn["transcript"],
        serde_json::json!([
            "unreadable: the browser could not establish the shared presentation",
            format!("unreadable: {EDITED}"),
        ])
    );
}

/// The page's run list runs with a document, a clock's worth of fetch and
/// nothing else, so what it paints is the page's own code.
const RUN_LIST: &str = r#"
// Boa 0.21 predates Object.hasOwn, which the page's badge uses.
Object.hasOwn = Object.hasOwn || function (object, key) { return Object.prototype.hasOwnProperty.call(object, key); };
var FAVICON_IDLE = 'idle';
var FAVICON_FORGING = 'forging';
var __forging = [];
var __list = { children: [],
  replaceChildren: function () { this.children = []; },
  appendChild: function (child) { this.children.push(child); } };
function __node(tag) {
  return { tag: tag, text: null, className: null, title: null, children: [],
    setAttribute: function (name, value) { this[name] = value; },
    appendChild: function (child) { this.children.push(child); } };
}
var document = {
  body: { classList: { toggle: function (name, on) { __forging.push(on); } } },
  getElementById: function (id) {
    if (id === 'runlist') return __list;
    return { href: '', classList: { toggle: function () {} } };
  },
  createElement: function (tag) { return __node(tag); },
  createElementNS: function (_, tag) { return __node(tag); },
  createTextNode: function (text) { return { tag: '#text', text: text, children: [] }; }
};
var active = 'r1';
function select() {}
function fetch() {
  return Promise.resolve({ ok: true, status: 200,
    json: function () { return Promise.resolve(__served); } });
}
function __words(node) {
  const own = node.textContent === undefined ? node.text : node.textContent;
  return (own === null || own === undefined ? '' : own) + node.children.map(__words).join('');
}
function __listed() {
  return { list: __list.children.map(__words), forging: __forging,
    detail: runDetail(__served[0]) };
}
"#;

/// What the page's run list paints over `runs` as `/api/runs` serves it.
fn drawn_in_the_run_list(runs: serde_json::Value) -> serde_json::Value {
    let mut boa = boa_engine::Context::default();
    let served = format!("var __served = {runs};");
    for source in [
        page_block("view-palette"),
        page_block("run-list"),
        RUN_LIST,
        served.as_str(),
    ] {
        boa.eval(boa_engine::Source::from_bytes(source.as_bytes()))
            .unwrap_or_else(|error| panic!("evaluating the page: {error}"));
    }
    boa.eval(boa_engine::Source::from_bytes(b"loadRuns();"))
        .expect("the run list loads");
    boa.run_jobs().expect("the page's promises settle");
    let drawn = boa
        .eval(boa_engine::Source::from_bytes(
            b"JSON.stringify(__listed())",
        ))
        .unwrap();
    let drawn = drawn
        .as_string()
        .expect("the run list's drawing reads as text");
    serde_json::from_str(&drawn.to_std_string_escaped()).unwrap()
}

/// #909: the run list paints the served `status_word`, not a word it
/// chooses from the standing and the journal's running status, and a
/// stopping run is not counted as forging; the served detail is the run
/// page's, not a word the page derives (decision 0102 ruling 5).
#[test]
fn the_run_list_reads_a_stopping_run_from_the_shared_standing() {
    let detail = "stop accepted at seq 4; no ending written. If no driver is running it, \
                  `brokkr runs conclude` closes it.";
    let drawn = drawn_in_the_run_list(serde_json::json!([{
        "run_id": "r1",
        "status": "running",
        "status_known": true,
        "status_word": "stopping",
        "wants": "action",
        "phase": "verify",
        "seq": 4,
        "verdict": {"standing": "stopping", "detail": detail},
    }]));
    assert_eq!(
        drawn["list"],
        serde_json::json!(["wants you", "r1stopping verify seq 4"])
    );
    assert_eq!(drawn["forging"], serde_json::json!([false]));
    assert_eq!(drawn["detail"], detail);
    // The page paints the served word even where the standing disagrees:
    // the choice is `brokkr-view`'s, never the page's.
    let contradicted = drawn_in_the_run_list(serde_json::json!([{
        "run_id": "r1",
        "status": "running",
        "status_known": true,
        "status_word": "stopping",
        "wants": "action",
        "phase": "verify",
        "seq": 9,
        "verdict": {"standing": "running", "detail": detail},
    }]));
    assert_eq!(
        contradicted["list"],
        serde_json::json!(["wants you", "r1stopping verify seq 9"])
    );
    assert_eq!(contradicted["forging"], serde_json::json!([false]));
    // The run header paints the same word and why.
    assert!(PAGE.contains("const word = runWord(s);"));
    assert!(PAGE.contains("const stop = runDetail(s);"));
}

/// Decision 0064 ruling 6 in the console: every row `brokkr runs` paints
/// wears the same tone class here, each ending's written into the served
/// page from brokkr-core's `Ending::tone` and held to the listing's own
/// painting, and lists under the group its gutter names, the groups drawn
/// in order; the six tone classes stand in the page's fixed class
/// allowlist, each one styled; and the page file restates no ending's
/// tone, its table written only as it is served.
#[test]
fn the_console_paints_every_row_in_its_tone_class_and_groups_the_fleet() {
    use crate::render::ending::{group, painted, Group, Shade};
    use brokkr_core::ending::Tone;
    let mut rows = crate::render::ending::tests::every_row();
    let (_dir, db) = crate::tests::cooling::mixed_cooling_journal();
    let store = Store::open_read_only(&db).unwrap();
    rows.push(crate::fleet::one(&store, "r1", "2098-12-31T23:59:00Z").unwrap());
    let mut boa = boa_engine::Context::default();
    let polyfill = RUN_LIST
        .lines()
        .nth(2)
        .expect("the harness polyfills Object.hasOwn");
    for source in [polyfill, page_block("view-palette"), page_block("run-tone")] {
        boa.eval(boa_engine::Source::from_bytes(source.as_bytes()))
            .unwrap_or_else(|error| panic!("evaluating the page: {error}"));
    }
    for row in &rows {
        let served = serde_json::to_string(row).unwrap();
        let asked = format!("toneOf({served}) + '|' + groupOf({served})");
        let painted_here = boa
            .eval(boa_engine::Source::from_bytes(asked.as_bytes()))
            .unwrap();
        let tone = match painted(row).0 {
            Shade::Toned(Tone::Green) => "green",
            Shade::Toned(Tone::Yellow) => "yellow",
            Shade::Toned(Tone::Cyan) => "cyan",
            Shade::Toned(Tone::Red) => "red",
            Shade::Toned(Tone::Dim) => "dim",
            Shade::Live => "bold",
        };
        let listed = match group(row) {
            Group::WantsYou => "wants you",
            Group::Live => "live",
            Group::Settled => "settled",
        };
        assert_eq!(
            painted_here.as_string().unwrap().to_std_string_escaped(),
            format!("{tone}|{listed}"),
            "{}",
            row.run_id
        );
    }
    for tone in ["green", "yellow", "cyan", "red", "dim", "bold"] {
        assert!(PAGE.contains(&format!("{tone}: 'tone-{tone}'")), "{tone}");
        assert!(
            PAGE.contains(&format!("  .tone-{tone} {{")),
            "{tone} is styled"
        );
    }
    let file = include_str!("ui.html");
    assert!(file.contains("const ENDING_TONE = /* ending-tone */{};"));
    assert!(
        !file.contains("shipped: 'green'"),
        "the file restates no tone"
    );
    let drawn = drawn_in_the_run_list(serde_json::to_value(&rows).unwrap());
    let listed = [
        "wants you",
        "run-refused",
        "run-blocked",
        "run-exhausted",
        "run-infrastructure",
        "run-parked",
        "run-stopping",
        "run-quarantined",
        "live",
        "run-running",
        "run-cooling",
        "r1waiting work seq 5",
        "settled",
        "run-shipped",
        "run-shipped-flagged",
        "run-failed",
        "run-superseded",
        "run-delivered-elsewhere",
        "run-withdrawn",
        "run-operator-stopped",
        "run-unclassified",
    ];
    assert_eq!(drawn["list"], serde_json::json!(listed));
}

#[test]
fn a_waiting_run_keeps_the_browser_forging_and_its_current_phase_pulses() {
    let (_dir, db) = crate::tests::cooling::mixed_cooling_journal();
    let store = Store::open_read_only(&db).unwrap();
    let now = "2098-12-31T23:59:00Z";
    let row = crate::fleet::one(&store, "r1", now).unwrap();
    let drawn = drawn_in_the_run_list(serde_json::json!([row]));
    let mut view = crate::run_pages::viewed(&store, "r1", crate::run_pages::Shows::Frame, now)
        .unwrap()
        .view;
    for phase in &mut view.phases {
        phase.plain = true;
        phase.columns.clear();
    }
    let served = format!("var view = {};", serde_json::to_string(&view).unwrap());
    let mut boa = boa_engine::Context::default();
    for source in [
        page_block("view-palette"),
        page_block("run-list"),
        RUN_LIST,
        page_block("run-graph"),
        &served,
    ] {
        boa.eval(boa_engine::Source::from_bytes(source.as_bytes()))
            .unwrap_or_else(|error| panic!("evaluating the page: {error}"));
    }
    let draw = r#"
        var selectedPhase = null;
        var detail = __node('div');
        renderLoops(detail, view, 'r1');
        detail.children[0].children[0].children
            .filter(node => node.tag === 'circle').map(node => node.class).join('|');
    "#;
    let classes = boa.eval(boa_engine::Source::from_bytes(draw)).unwrap();
    assert_eq!(
        (
            &drawn["forging"],
            classes
                .as_string()
                .unwrap()
                .to_std_string_escaped()
                .as_str()
        ),
        (
            &serde_json::json!([true]),
            "halo halo-on|on-phosphor loop-pulse"
        )
    );
}
