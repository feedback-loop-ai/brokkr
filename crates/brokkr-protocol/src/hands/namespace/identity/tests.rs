//! #1091 ar7, B6: the broker's server identity tree is placed through the
//! one placement before it is made.

use super::*;
use crate::broker::Network;
use crate::env_guard::EnvGuard;

/// A Git checkout at `dir/repo` holding a stray, empty `.git` directory in
/// `sub`, as B2's case does: Git names the checkout, not `sub`.
fn checkout(dir: &Path) -> PathBuf {
    let repo = dir.join("repo");
    std::fs::create_dir(&repo).unwrap();
    let mut git = std::process::Command::new("git");
    git.args(["init", "-q"]).current_dir(&repo);
    git.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    assert!(git.output().unwrap().status.success());
    std::fs::create_dir_all(repo.join("sub/.git")).unwrap();
    repo
}

/// A seat whose reach is the checkout's `sub`, with the engine's TMPDIR
/// inside the checkout. Beneath no ignored path, its server box's identity
/// tree is refused before anything is made there, as the placement
/// refuses it in its own words; beneath an ignored one, or outside the
/// checkout, the tree is made there, placed. Prepared without an asker,
/// as provisioning prepares it, the tree is made unplaced, as before.
#[test]
fn a_server_identity_tree_is_placed_against_the_checkout_its_reach_lies_in() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = checkout(&root);
    // Its Git directory is in reach too, as a broker seat's is: Git answers
    // that no worktree holds it, which refuses nothing.
    let reach = Reach {
        writable: vec![repo.join("sub"), repo.join(".git")],
        readable: Vec::new(),
    };
    let profile = ServerProfile {
        reach: &reach,
        network: &Network::Isolated,
        bootstrap: Path::new("/srv/brokkr/bootstrap"),
        writers: &[],
    };
    let (inside, outside) = (repo.join("temp"), root.join("outside"));
    let (unignored, ignored): (&Ignored, &Ignored) = (&|_, _| Ok(false), &|_, _| Ok(true));
    let refusal = Misplaced::Unignored {
        root: inside.clone(),
        workdir: repo.clone(),
    };
    assert_eq!(placement(&inside, &reach, unignored).err(), Some(refusal));
    let mut env = EnvGuard::lock();
    env.set("TMPDIR", &inside);
    let refused = identity(&profile, Resolver::Files, Some(unignored)).err();
    assert_eq!(refused, Some(Refusal::Establishment));
    assert!(!inside.exists(), "nothing is made in the checkout");
    for (tmp, asker) in [(&inside, ignored), (&outside, unignored)] {
        env.set("TMPDIR", tmp);
        let (session, etc) = identity(&profile, Resolver::Files, Some(asker)).unwrap();
        assert_eq!(session.path().parent(), Some(tmp.as_path()));
        assert_eq!(etc, session.path().join("etc"));
        assert_eq!(session.placed_for(&repo.join("sub")), Ok(()));
    }
    let (unplaced, _) = identity(&profile, Resolver::Files, None).unwrap();
    let session = unplaced.path().to_path_buf();
    let refused = Err(Misplaced::Unplaced { session });
    assert_eq!(unplaced.placed_for(&repo.join("sub")), refused);
    let nowhere = Reach {
        writable: vec![root.join("absent")],
        readable: Vec::new(),
    };
    let none = placement(&outside, &nowhere, unignored).map(|placed| placed.is_none());
    assert_eq!(none, Ok(true), "no root stands");
}
