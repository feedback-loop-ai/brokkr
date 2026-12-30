use std::fs;
use std::io;
use std::path::Path;
use std::rc::Rc;

use super::*;
use crate::drivers::secret_mask::{tests::sqlite_fixture, StagedRead};
use crate::services::{DriverServices, OpenCodeDatabase, OpenCodeSeatState};

pub(crate) const REFRESH_SECRET: &str = "refresh-secret-token-value-1234";
pub(crate) const ACCESS_SECRET: &str = "access-secret-token-value-5678";

pub(crate) fn services() -> DriverServices {
    DriverServices {
        opencode: Some(Rc::new(FakeState::Credential)),
        ..DriverServices::default()
    }
}

pub(crate) fn create_operator_db(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("{REFRESH_SECRET}\n{ACCESS_SECRET}")).unwrap();
}

/// A deterministic header for the driver's continuity guard, followed by
/// one secret per line in place of SQLite's append-only history.
pub(crate) enum FakeState {
    Credential,
    /// Pass preflight, then report an unreadable database on the next refresh.
    FailAfterCheck(std::cell::Cell<bool>),
    /// Try allocating twice, then report success without writing a header.
    EmptyDatabase,
}

impl OpenCodeSeatState for FakeState {
    fn prepare(
        &self,
        source: &Path,
        stage_root: &Path,
        mode: OpenCodeDatabase,
        create: &dyn Fn() -> io::Result<PathBuf>,
    ) -> Result<Vec<(&'static str, Vec<u8>)>, StageError> {
        let body = fs::read_to_string(source).map_err(|_| StageError::SignIn)?;
        let db = create().unwrap();
        assert!(
            db.starts_with(stage_root)
                || db
                    .parent()
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with("brokkr-opencode-ultra-")
        );
        assert_eq!(
            db.metadata().unwrap().len() == 0,
            matches!(mode, OpenCodeDatabase::Cold)
        );
        match self {
            Self::Credential | Self::FailAfterCheck(_) => sqlite_fixture(&db, 1, &body),
            Self::EmptyDatabase => {
                assert_eq!(create().unwrap_err().kind(), io::ErrorKind::AlreadyExists);
                return Ok(entries(ACCESS_SECRET));
            }
        }
        Ok(entries(&body))
    }

    fn complete(&self, private: &Path) -> StagedRead {
        if matches!(self, Self::EmptyDatabase) {
            // Even a reader claiming a valid credential cannot repair a missing header.
            return StagedRead::Valid(entries(ACCESS_SECRET));
        }
        if let Self::FailAfterCheck(checked) = self {
            if checked.replace(true) {
                return StagedRead::Unparseable;
            }
        }
        let Ok(bytes) = fs::read(private) else {
            return StagedRead::Unparseable;
        };
        match bytes.get(100..).and_then(|b| std::str::from_utf8(b).ok()) {
            Some(body) if !body.is_empty() => StagedRead::Valid(entries(body)),
            _ => StagedRead::Unparseable,
        }
    }
}

fn entries(body: &str) -> Vec<(&'static str, Vec<u8>)> {
    body.lines()
        .map(|line| (MASK_NAME, line.as_bytes().to_vec()))
        .collect()
}

pub(crate) fn update_credential(db: &Path, token: &str) {
    let bytes = fs::read(db).unwrap();
    let counter = u32::from_be_bytes(bytes[24..28].try_into().unwrap());
    let body = std::str::from_utf8(&bytes[100..]).unwrap();
    sqlite_fixture(db, counter + 1, &format!("{body}\n{token}"));
}

#[test]
fn operator_db_path_prefers_xdg_data_home_and_falls_back_to_home() {
    let xdg = operator_db_from(|name| match name {
        "XDG_DATA_HOME" => Some(OsString::from("/custom/data")),
        "HOME" => Some(OsString::from("/ignored/home")),
        _ => None,
    })
    .unwrap();
    assert_eq!(xdg, PathBuf::from("/custom/data/opencode/opencode.db"));

    let home = operator_db_from(|name| match name {
        "XDG_DATA_HOME" => Some(OsString::from("")),
        "HOME" => Some(OsString::from("/user/home")),
        _ => None,
    })
    .unwrap();
    assert_eq!(
        home,
        PathBuf::from("/user/home/.local/share/opencode/opencode.db")
    );

    let missing = operator_db_from(|_| None).unwrap_err();
    assert!(matches!(missing, StageError::SignIn));
}

fn watch_initial_credential(db: &Path, token: &str) -> crate::drivers::secret_mask::AttemptSecrets {
    use crate::drivers::secret_mask::AttemptSecrets;

    sqlite_fixture(db, 1, token);
    let initial = match FakeState::Credential.complete(db) {
        StagedRead::Valid(secrets) => secrets,
        _ => panic!("initial staged database must read valid"),
    };
    let secrets = AttemptSecrets::new(Vec::new());
    secrets.watch_staged_database(db.to_path_buf(), initial, |path| {
        FakeState::Credential.complete(path)
    });
    secrets
}

#[test]
fn staged_database_watch_refuses_replacement_after_a_refresh() {
    use crate::drivers::secret_mask::LiveMaskState;

    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("watched.db");
    let token_a = "continuity-access-token-aaaa";
    let token_b = "continuity-access-token-bbbb";
    let token_c = "continuity-access-token-cccc";
    let secrets = watch_initial_credential(&db, token_a);
    assert!(matches!(secrets.live_mask(), LiveMaskState::Ready(_)));

    update_credential(&db, token_b);
    {
        let LiveMaskState::Ready(bindings) = secrets.live_mask() else {
            panic!("refreshed staged database must read valid");
        };
        for token in [token_a, token_b] {
            assert_eq!(
                crate::secret::mask_projected(token, &bindings),
                "[secret:GOOGLE_AI_PLAN_CREDENTIAL]"
            );
        }
    }

    let replacement = dir.path().join("replacement.db");
    sqlite_fixture(&replacement, 1, token_c);
    fs::copy(&replacement, &db).unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
    assert_eq!(
        secrets.violation(),
        Some(crate::drivers::secret_mask::StagedRefreshError::InvalidContent { path: db })
    );
}

#[test]
fn staged_database_watch_refuses_a_tampered_template_that_omits_a_refresh() {
    use crate::drivers::secret_mask::LiveMaskState;

    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("watched.db");
    let token_a = "tamper-access-token-aaaa";
    let token_b = "tamper-access-token-bbbb";
    let token_c = "tamper-access-token-cccc";
    let secrets = watch_initial_credential(&db, token_a);

    // Actual history records A->B->C with no live observation of B.
    for token in [token_b, token_c] {
        update_credential(&db, token);
    }

    // A separately built tampered template replays [A, A, C], omitting B.
    let tampered = dir.path().join("tampered.db");
    sqlite_fixture(&tampered, 3, &format!("{token_a}\n{token_a}\n{token_c}"));
    // Keep the inode and the known token, but change the generation.
    let mut bytes = fs::read(&tampered).unwrap();
    bytes[60] ^= 1;
    fs::write(&tampered, bytes).unwrap();

    fs::copy(&tampered, &db).unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
    assert_eq!(
        secrets.violation(),
        Some(crate::drivers::secret_mask::StagedRefreshError::InvalidContent { path: db.clone() })
    );

    // Replaying an older snapshot of the same staged file is refused by the
    // monotonic change counter even when no credential version was dropped:
    // advance the header counter, observe the still-valid
    // credential, then restore the older snapshot bytes in the same inode.
    let replay = dir.path().join("replay.db");
    let watched = watch_initial_credential(&replay, token_a);
    let snapshot = fs::read(&replay).unwrap();
    sqlite_fixture(&replay, 2, token_a);
    assert!(matches!(watched.live_mask(), LiveMaskState::Ready(_)));
    fs::write(&replay, &snapshot).unwrap();
    assert!(matches!(watched.live_mask(), LiveMaskState::Violated));
    assert_eq!(
        watched.violation(),
        Some(crate::drivers::secret_mask::StagedRefreshError::InvalidContent { path: replay })
    );
}
