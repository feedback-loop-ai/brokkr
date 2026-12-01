//! The driver's reaper (#1133) holds a launched box's launcher, as it
//! holds every child spawned through its door. Held here, beside the box
//! that is launched, as the process layer names no hands (decision 0132
//! ruling 9).

use std::os::fd::AsFd;
use std::time::Instant;

use rustix::process::Pid;
use serde_json::json;

use crate::reaped::PATIENCE;
use brokkr_protocol::test_support::{held_pids, serve_unswept};

/// A launched box's launcher is held as the door holds every child: a wait
/// on it releases its hold at once, while the box is still kept. A shell
/// stands for bubblewrap, the launch's flags its arguments.
#[test]
fn a_wait_on_the_launcher_of_a_launched_box_releases_its_hold() {
    const TEST: &str =
        "hands::tests::reaped_launch::a_wait_on_the_launcher_of_a_launched_box_releases_its_hold";
    if !crate::process::in_its_own_engine(TEST) {
        return;
    }
    // Serving with no reaper: no sweep runs to release the hold instead.
    serve_unswept();
    let own = std::process::id();
    let tree = std::env::temp_dir().join(format!("brokkr-reaper-{own}-launched"));
    let argv = json!([{"text": "sh"}, {"text": "-c"}, {"text": "exit 4"}]);
    let entry = json!({"argv": argv, "launcher": 0, "bootstrap": "/brokkr", "identity": tree});
    let entry: crate::hands::ServerEntry = serde_json::from_value(entry).unwrap();
    let sh = std::fs::File::open("/bin/sh").unwrap();
    let never = || false;
    let startup = (
        Instant::now() + PATIENCE,
        &never as &(dyn Fn() -> bool + Sync),
    );
    let launch = crate::hands::ServerBox::launch;
    let mut launched = launch(&entry, &[sh.as_fd()], |_, _, _| Vec::new(), startup).unwrap();
    let pid = Pid::from_child(&launched.child).as_raw_pid();
    assert_eq!(held_pids(), [pid]);
    assert_eq!(launched.child.wait().unwrap().code(), Some(4));
    assert_eq!(held_pids(), Vec::<i32>::new());
    drop(launched);
}
