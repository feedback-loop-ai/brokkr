//! Provider services supplied by the process that hosts a driver.

use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub use crate::drivers::opencode::auth::{
    check_credential_json, push_label, CredentialCheck, StageError,
};
pub use crate::drivers::secret_mask::{StagedRead, StagedRefreshError, StagedUpdate};
pub use crate::drivers::ultra_json::SecretWalkError;
pub use brokkr_protocol::adapter_data::OPENCODE_ULTRA_ROUTE;

/// Check the private database and every sidecar SQLite may open during a
/// refresh. Both the driver and the service check before handing off the
/// path, since SQLite can block opening a writerless rollback journal.
pub fn opencode_database_files_regular(database: &Path) -> bool {
    database.symlink_metadata().is_ok_and(|meta| meta.is_file())
        && ["-journal", "-wal", "-shm"].iter().all(|suffix| {
            let mut path = database.as_os_str().to_owned();
            path.push(suffix);
            match std::fs::symlink_metadata(path) {
                Ok(meta) => meta.is_file(),
                Err(error) => error.kind() == io::ErrorKind::NotFound,
            }
        })
}

/// Only a newly allocated seat database may initialize credential history.
pub enum OpenCodeDatabase {
    Cold,
    Warm,
}

/// The OpenCode process boundary (decision 0176). The same service stages
/// private state and reads its refresh history before the driver releases
/// output. Only boxed Google AI Ultra launches require this service.
pub trait OpenCodeSeatState {
    /// Snapshot the operator credential under the private staging root,
    /// then obtain the leased seat file. Warm refreshes must validate and
    /// return the full credential history alongside the new mask entries.
    /// Before returning the initial mask entries, write a readable 100-byte
    /// SQLite 3 header with fresh, nonzero `user_version` and `application_id`
    /// words. Keep both words and the file identity stable across
    /// refreshes. The header change counter must never decrease. An invalid
    /// initial header refuses even the version probe. Never modify the operator store.
    fn prepare(
        &self,
        source: &Path,
        stage_root: &Path,
        mode: OpenCodeDatabase,
        create: &dyn Fn() -> io::Result<PathBuf>,
    ) -> Result<Vec<(&'static str, Vec<u8>)>, StageError>;

    /// Read all credential versions, including transient rotations. Called
    /// on live checkpoints and again at completion, before private cleanup.
    fn complete(&self, private: &Path) -> StagedRead;
}

/// Vibe's credential format and private staging primitives shared by the
/// driver and the host coordinator. Only the coordinator takes refresh locks.
pub mod vibe {
    pub use crate::drivers::secret_mask::{read_bounded_regular, sha256, MAX_STAGED_REFRESH_BYTES};
    pub use crate::drivers::vibe::stage::{
        checked_seat, existing, inspect_oidc, preview_oidc, read_bounded, read_credentials,
        read_oidc_secrets, Error, OidcPreview, SeatDocument, CLI_OIDC_KEY, CREDENTIAL_LIMIT,
        OIDC_FILE, SECRET_NAME,
    };
}

/// Host side of the Vibe OIDC service boundary (decision 0177). Preview
/// before pin validation and stage under the same lock used for redemption.
/// Report mask entries even when a later validation refuses the credential.
pub trait VibeTurnCoordinator {
    fn preview(&self, source: &Path) -> Result<vibe::OidcPreview, vibe::Error>;
    fn prepare(
        &self,
        source: &Path,
        home: &Path,
        mask: &dyn Fn(&str, Vec<u8>),
    ) -> Result<Box<dyn VibeTurn>, vibe::Error>;
}

/// One boxed Vibe process and its host refresh worker. The verifier shares
/// the publisher's first violation and pending masks, including after join.
pub trait VibeTurn {
    fn verifier(&self) -> Box<dyn Fn() -> StagedUpdate>;
    /// Refresh before spawn and coordinate sibling rotations during the turn.
    fn coordinate(&mut self);
    /// Stop and join before the last verification, even for an unstarted turn.
    fn finalize(self: Box<Self>);
}

/// OpenCode Google AI Ultra and Vibe OIDC require their respective service.
#[derive(Clone, Default)]
pub struct DriverServices {
    pub opencode: Option<Rc<dyn OpenCodeSeatState>>,
    pub vibe: Option<Rc<dyn VibeTurnCoordinator>>,
}
