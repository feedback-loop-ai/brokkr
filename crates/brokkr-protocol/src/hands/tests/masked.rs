//! #1091 ar8, P1: every seat scratch tree stands below the run state, in
//! its session and seat scratch roots.

use super::*;
use crate::hands::session::SESSIONS;

/// A placed session stands in its run state's session root, and its
/// placement makes the chain the engine's alone: both seat scratch roots,
/// standing wider, are narrowed to 0700 before the tree is made in the
/// session root.
#[test]
fn a_placed_session_stands_in_its_run_states_session_root_owner_only() {
    let (_dir, root, work) = fixture();
    let state = root.join("state");
    for (made, mode) in [(SESSIONS, 0o755), (SEAT_SCRATCH, 0o775)] {
        std::fs::create_dir_all(state.join(made)).unwrap();
        let perms = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(state.join(made), perms).unwrap();
    }
    let unasked = |_: &Path, _: &str| -> Result<bool, &'static str> { panic!("outside") };
    let placement = Placement::of(&state, &work, unasked).unwrap();
    let session = Session::placed("test", &placement).unwrap();
    assert_eq!(
        session.path().parent(),
        Some(state.join(SESSIONS).as_path())
    );
    for made in [SESSIONS, SEAT_SCRATCH] {
        let mode = std::fs::metadata(state.join(made))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o7777, 0o700, "{made}");
    }
}
