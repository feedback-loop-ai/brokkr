//! The kept page rows over the wire: a reader's token lists them and folds
//! one behind, and a server that does not know them lists none.

use std::collections::BTreeMap;
use std::io::Write;
use std::net::TcpListener;
use std::sync::Mutex;

use brokkr_core::envelope::EventEnvelope;
use brokkr_core::page::Kept;
use brokkr_store::ports::{
    CoordinationStore, EventLog, KeptAsk, KeptRow, ListedRun, OwnedSqlitePorts, ProjectionStore,
};
use brokkr_store::StoreError;
use serde_json::Value;

use super::{config, http_refusal, journal, start, token, Local, Served};
use crate::{HttpStore, HttpStoreError, Ports, Scope, Server};

/// A journal beside the rows kept of it.
struct Keeping {
    inner: OwnedSqlitePorts,
    kept: Mutex<BTreeMap<String, Kept>>,
}

impl ProjectionStore for Keeping {
    fn apply_envelopes(
        &self,
        _: &str,
        _: Option<&Value>,
        _: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        Ok(())
    }

    fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
        unreachable!("the kept rows list the runs")
    }

    fn rebuild_from(&self, _: &dyn EventLog) -> Result<u64, StoreError> {
        unreachable!("nothing is rebuilt")
    }

    fn kept_runs(&self, ask: &KeptAsk) -> Result<Option<Vec<ListedRun>>, StoreError> {
        let kept = self.kept.lock().unwrap();
        let mut run_ids = self.inner.list_run_ids()?;
        if let KeptAsk::WholeOf(named) = ask {
            run_ids.retain(|run_id| named.contains(run_id));
        }
        let listed = run_ids.into_iter().map(|run_id| {
            let head = self.inner.head(&run_id)?;
            let at_head = kept.get(&run_id).filter(|kept| kept.row.folded == head);
            let kept = at_head.cloned().map(|kept| KeptRow::Whole(Box::new(kept)));
            Ok(ListedRun { run_id, kept })
        });
        listed.collect::<Result<_, _>>().map(Some)
    }

    fn keep_run(&self, kept: &Kept) -> Result<(), StoreError> {
        let mut rows = self.kept.lock().unwrap();
        rows.insert(kept.row.run_id.clone(), kept.clone());
        Ok(())
    }
}

fn ports(keeping: &Keeping) -> Ports<'_> {
    Ports {
        event_log: &keeping.inner as &dyn EventLog,
        projections: keeping,
        coordination: &keeping.inner as &dyn CoordinationStore,
    }
}

#[test]
fn a_readers_token_folds_a_run_behind_once_and_lists_it_kept() {
    let local = Local::new();
    let path = local._dir.path().join("forge.db");
    let keeping = Keeping {
        inner: local.ports,
        kept: Mutex::default(),
    };
    let server = Server::with_ports(keeping, ports, config()).unwrap();
    let served = Served::from_server(server, path);
    let worker = served.client(Scope::Worker);
    let started = start(&journal(&worker), "run-1");

    let reader = served.client(Scope::Read);
    let listed = |reader: &HttpStore| reader.kept_runs(&KeptAsk::Whole).unwrap().unwrap();
    assert!(listed(&reader)[0].kept.is_none());
    let folded = reader.catch_up_run("run-1").unwrap().unwrap();
    assert_eq!(folded.row.folded, (started.seq, started.event_hash));
    let again = reader.catch_up_run("run-1").unwrap().unwrap();
    assert_eq!(again.row, folded.row);
    let Some(KeptRow::Whole(kept)) = &listed(&reader)[0].kept else {
        panic!("the server kept what it folded");
    };
    assert_eq!((&kept.row, &kept.whole), (&folded.row, &folded.whole));
    let absent = reader.catch_up_run("absent").unwrap_err();
    assert!(
        matches!(&absent, StoreError::RunNotFound(run) if run == "absent"),
        "{absent:?}"
    );
}

#[test]
fn a_journal_that_keeps_no_rows_says_so() {
    let served = Served::start();
    let reader = served.client(Scope::Read);
    assert!(reader.kept_runs(&KeptAsk::Rows).unwrap().is_none());
}

/// A client of a server that answers its one request with `status`.
fn answered(status: &'static str) -> (HttpStore, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let answering = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        crate::server::http::read_request(&mut stream, 1 << 20, |_| true).unwrap();
        let head = "Content-Length: 2\r\nConnection: close";
        write!(stream, "HTTP/1.1 {status}\r\n{head}\r\n\r\n{{}}").unwrap();
    });
    let client = HttpStore::connect(&url, token(Scope::Read)).unwrap();
    (client, answering)
}

#[test]
fn an_older_server_lists_no_rows_and_any_other_refusal_stands() {
    let (older, answering) = answered("404 Not Found");
    assert!(older.kept_runs(&KeptAsk::Rows).unwrap().is_none());
    answering.join().unwrap();

    let (failing, answering) = answered("500 Internal Server Error");
    let refused = failing.kept_runs(&KeptAsk::Rows).unwrap_err();
    assert!(matches!(
        http_refusal(&refused),
        Some(HttpStoreError::Status { status: 500, .. })
    ));
    answering.join().unwrap();
    assert!(!crate::client::unknown_to_server(&StoreError::LockLost));
}
