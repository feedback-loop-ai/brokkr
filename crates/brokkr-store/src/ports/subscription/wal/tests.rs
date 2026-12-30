use super::*;
use crate::ports::subscription::{EventSubscription, SqliteReader};
use crate::Store;

#[test]
fn unavailable_watcher_uses_the_whole_timeout_without_waking() {
    let dir = tempfile::tempdir().unwrap();
    let mut wake = WalWake::arm(&dir.path().join("absent"));
    let timeout = Duration::from_millis(1050);
    let start = Instant::now();
    assert!(!wake.wait(timeout));
    assert!(start.elapsed() >= timeout);
}

#[test]
fn wal_creation_during_an_unarmed_wait_wakes_the_first_reader() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("db");
    std::fs::write(&db, []).unwrap();
    let mut wake = WalWake::arm(&db);
    // Publish the populated file in one step. No write can race registration.
    let staged = dir.path().join("staged");
    std::fs::write(&staged, b"first").unwrap();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        std::fs::rename(staged, sqlite_sidecar_path(&db, "-wal")).unwrap();
    });
    let timeout = Duration::from_secs(5);
    let start = Instant::now();
    assert!(wake.wait(timeout));
    assert!(start.elapsed() < timeout);
    writer.join().unwrap();
    assert!(!wake.wait(Duration::ZERO));
}

#[test]
fn interrupted_wal_poll_retries_only_the_remaining_time() {
    let mut first = None;
    let result = poll_until(Duration::from_secs(1), |left| {
        if let Some(budget) = first {
            assert!(left < budget);
            return Ok(true);
        }
        first = Some(left);
        std::thread::sleep(Duration::from_millis(2));
        Err(Errno::INTR)
    });
    assert_eq!(result, Some(true));
    assert_eq!(
        poll_until(Duration::ZERO, |_| Err(Errno::INTR)),
        Some(false)
    );
    let start = Instant::now();
    let timeout = Duration::from_millis(10);
    assert_eq!(poll_until(timeout, |_| Err(Errno::IO)), None);
    assert!(start.elapsed() >= timeout);
}

#[test]
fn sqlite_subscription_detects_delayed_publication_without_another_wal_signal() {
    // Separate the filesystem hint from visibility: only the first
    // write reaches the watched file. The actual commit follows later.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let writer = Store::open(&path).unwrap();
    let hint = dir.path().join("hint");
    std::fs::write(&hint, []).unwrap();
    let wal = sqlite_sidecar_path(&hint, "-wal");
    std::fs::write(&wal, []).unwrap();
    let mut reader = SqliteReader {
        store: Store::open_read_only(&path).unwrap(),
        wake: WalWake::arm(&hint),
        publication: None,
    };
    std::fs::write(&wal, b"write").unwrap();
    assert!(reader.wait(Duration::from_secs(1)).unwrap());
    assert!(!reader.wait(Duration::from_millis(160)).unwrap());
    // Publish between two waits, after the old 100 ms retry would have
    // expired. The next probe must see the commit even with no time to sleep.
    writer
        .conn
        .execute_batch("CREATE TABLE published (n INTEGER)")
        .unwrap();
    assert!(reader.wait(Duration::ZERO).unwrap());
    assert!(!reader.wait(Duration::ZERO).unwrap());
    // A single long wait must probe again after the hint, even though
    // the commit writes only to the real database's unwatched WAL.
    std::fs::write(wal, b"again").unwrap();
    assert!(reader.wait(Duration::from_secs(1)).unwrap());
    let commit = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        writer
            .conn
            .execute_batch("INSERT INTO published VALUES (1)")
            .unwrap();
    });
    let start = Instant::now();
    assert!(reader.wait(Duration::from_secs(2)).unwrap());
    assert!(start.elapsed() < Duration::from_secs(1));
    commit.join().unwrap();

    reader.publication = Some((
        Instant::now() - Duration::from_secs(3),
        reader.version().unwrap(),
    ));
    assert!(!reader.wait(Duration::ZERO).unwrap());
    assert_eq!(reader.publication, None);
}
