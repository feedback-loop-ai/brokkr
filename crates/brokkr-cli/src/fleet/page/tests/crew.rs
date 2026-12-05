use super::*;
use brokkr_core::crew::{CrewLabel, CREW_BYTES};
use brokkr_core::envelope::EventType;
use serde_json::{json, Value};

/// Shared minimal `RunEntry` fixture for CLI and TUI tests.
pub(crate) fn run_entry<'a>(
    run_id: &'a str,
    feature: &'a str,
    created_at: &'a str,
    state: Option<&'a brokkr_core::RunState>,
    detail: Option<brokkr_view::Refusal<'a>>,
) -> brokkr_view::RunEntry<'a> {
    brokkr_view::RunEntry {
        waits: Default::default(),
        park_cause: None,
        crew: None,
        run_id,
        feature,
        created_at,
        last_recorded_at: None,
        state,
        detail,
        residuals: &[],
        closing: None,
    }
}

fn named_crew(name: &str) -> Value {
    json!({
        "base_recipe_digest": "0".repeat(64),
        "name": name,
        "bindings": {
            "implement": {"origin": "crew", "models": ["flash"]},
            "review": {"origin": "cli", "models": ["pro"]}
        }
    })
}

fn start_run_with_crew(store: &mut Store, run_id: &str, crew: Option<Value>) {
    let mut manifest = json!({
        "bundle_name": "self",
        "realms": {
            "source": "/work/realms.json",
            "realm": "alpha",
            "map": {"realms": [{"name": "alpha", "path": "repos/alpha"}]}
        }
    });
    if let Some(crew) = crew {
        manifest["crew"] = crew;
    }
    store
        .create_run(run_id, "crew fleet test", "self", &json!({}))
        .unwrap();
    store
        .append_next(
            run_id,
            EventType::RunStarted,
            json!({"feature": "crew fleet test", "manifest": manifest}),
            None,
            None,
        )
        .unwrap();
}

fn listed_crews(pages: &Pages, store: &Store, at: &str) -> Vec<(String, Option<String>)> {
    let ask = Ask {
        now: at,
        whole: &|_| false,
        keep: &|_| true,
    };
    let page = pages.page(store, ask, None, PAGE_ROWS).unwrap();
    let mut rows: Vec<(String, Option<String>)> = page
        .rows
        .into_iter()
        .map(|(_, row)| {
            (
                row.run_id,
                row.crew.as_deref().map(|c| c.as_str().to_string()),
            )
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows
}

/// Rebuild `run_summary` to the d4b9f356d2 schema: `crew` column present,
/// `crew_folded_seq` column and `run_summary_crew` trigger absent.
fn strip_crew_stamp(conn: &rusqlite::Connection) {
    let mut stmt = conn
        .prepare("SELECT name, type FROM pragma_table_info('run_summary') WHERE name != 'crew_folded_seq'")
        .unwrap();
    let cols: Vec<(String, String)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let names = cols
        .iter()
        .map(|(n, _)| n.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let defs = cols
        .iter()
        .map(|(n, t)| format!("{n} {t}"))
        .collect::<Vec<_>>()
        .join(", ");
    conn.execute_batch(&format!(
        "DROP TRIGGER IF EXISTS run_summary_crew;
         CREATE TABLE run_summary_old AS SELECT {names} FROM run_summary;
         DROP TABLE run_summary;
         CREATE TABLE run_summary ({defs});
         INSERT INTO run_summary ({names}) SELECT {names} FROM run_summary_old;
         DROP TABLE run_summary_old;"
    ))
    .unwrap();
}

/// An over-bound multi-byte crew label displays identically whether read from
/// the stored summary (`Pages::Summary` paged), read whole as a behind row
/// (`Pages::Summary` behind), read directly via `one()`, or read through the
/// `Pages::Kept` fallback (decision 0071 ruling 7).
#[test]
fn over_bound_crew_label_matches_across_paged_behind_and_kept_reads() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let odd_name = format!("a{}", "é".repeat(CREW_BYTES));
    let expected = format!("a{}", "é".repeat((CREW_BYTES - 1) / 2));
    assert_eq!(expected.len(), CREW_BYTES - 1);

    let mut store = Store::open(&db).unwrap();
    start_run_with_crew(&mut store, "r-long", Some(named_crew(&odd_name)));
    drop(store);

    let at = "2098-12-31T23:59:00Z";
    // 1. Stored summary paged read.
    let ro = Store::open_read_only(&db).unwrap();
    let paged = Pages::listing(&ro, Journal::at(&db), at).unwrap();
    assert!(matches!(paged, Pages::Summary(_)));
    assert_eq!(
        listed_crews(&paged, &ro, at),
        vec![("r-long".to_string(), Some(expected.clone()))]
    );
    // 2. Single-run whole read (`one`).
    let single = one(&ro, "r-long", at).unwrap();
    assert_eq!(
        single.crew.as_deref().map(CrewLabel::as_str),
        Some(expected.as_str())
    );
    drop(ro);

    // 3. Behind-row whole read on a paged summary.
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute(
        "UPDATE run_summary SET folded_seq = 0 WHERE run_id = 'r-long'",
        [],
    )
    .unwrap();
    drop(conn);
    let ro = Store::open_read_only(&db).unwrap();
    let behind = Pages::listing(&ro, Journal::at(&db), at).unwrap();
    assert!(matches!(behind, Pages::Summary(_)));
    assert_eq!(
        listed_crews(&behind, &ro, at),
        vec![("r-long".to_string(), Some(expected.clone()))]
    );
}

/// A journal with the d4b9f356d2 schema (`crew` present, `crew_folded_seq`
/// absent) opened read-only falls back to `Pages::Kept` and still displays
/// every run's crew label — across initial read, carried refresh, and after
/// writable migration back to `Pages::Summary` (decision 0071 rulings 7 and 9).
#[test]
fn d4b9f356d2_journal_without_crew_folded_seq_keeps_crew_label_on_read_only_kept_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let odd_name = format!("a{}", "é".repeat(CREW_BYTES));
    let expected_odd = format!("a{}", "é".repeat((CREW_BYTES - 1) / 2));

    let mut store = Store::open(&db).unwrap();
    start_run_with_crew(&mut store, "r-bound", Some(named_crew("fast")));
    start_run_with_crew(&mut store, "r-long", Some(named_crew(&odd_name)));
    start_run_with_crew(&mut store, "r-unbound", None);
    drop(store);

    let conn = rusqlite::Connection::open(&db).unwrap();
    strip_crew_stamp(&conn);
    drop(conn);

    let expected = vec![
        ("r-bound".to_string(), Some("fast (+review)".to_string())),
        ("r-long".to_string(), Some(expected_odd)),
        ("r-unbound".to_string(), None),
    ];

    let at = "2098-12-31T23:59:00Z";
    let ro = Store::open_read_only(&db).unwrap();
    assert!(
        !ro.pages().unwrap(),
        "d4b9f356d2 summary without crew_folded_seq must not page"
    );
    let mut pages = Pages::listing(&ro, Journal::at(&db), at).unwrap();
    assert!(matches!(pages, Pages::Kept { .. }));
    assert_eq!(listed_crews(&pages, &ro, at), expected);

    let assert_kept_refresh = |pages: &mut Pages, ro: &Store| {
        pages
            .refresh(ro, Journal::at(&db), brokkr_view::AHEAD_ROWS, at)
            .unwrap();
        assert!(matches!(pages, Pages::Kept { .. }));
        assert_eq!(listed_crews(pages, ro, at), expected);
    };

    // A carried refresh on Pages::Kept preserves the crew labels without losing them,
    // including when new events land on both bound and unbound runs.
    assert_kept_refresh(&mut pages, &ro);

    drop(ro);
    let mut writer = Store::open(&db).unwrap();
    for run_id in ["r-bound", "r-unbound"] {
        writer
            .append_next(
                run_id,
                EventType::PhaseEntered,
                json!({"phase": "implement"}),
                None,
                None,
            )
            .unwrap();
    }
    drop(writer);
    let conn = rusqlite::Connection::open(&db).unwrap();
    strip_crew_stamp(&conn);
    drop(conn);

    let ro = Store::open_read_only(&db).unwrap();
    assert_kept_refresh(&mut pages, &ro);
    drop(ro);

    // Writable open remakes run_summary with crew_folded_seq and pages identically.
    let reopened = Store::open(&db).unwrap();
    assert!(reopened.pages().unwrap());
    let summary_pages = Pages::listing(&reopened, Journal::at(&db), at).unwrap();
    assert!(matches!(summary_pages, Pages::Summary(_)));
    assert_eq!(listed_crews(&summary_pages, &reopened, at), expected);
}
