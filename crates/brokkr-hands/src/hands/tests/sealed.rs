//! Every workspace box built from the reach sealed at admission (decision
//! 0065 slice two, U8a2c; CR2, MB3): each bind from its sealed canonical
//! source at its authored spelling, the Git directories from the sealed
//! reach, and, before each box starts and again once its argv is final,
//! the reach observed again, a source, an ancestor of one or the
//! worktree's Git pointer that no longer resolves to its sealed identity
//! refusing with MB3's identity cause before anything spawns. In real
//! namespaces, a writer's own box redirecting a later box of its own is
//! refused at the next workspace call and the following exec alike, while
//! an unchanged writer's calls, worktree writes and commits run.

use super::super::evidence::CONFIRMING;
use super::super::sealed::Drifted;
use super::super::sealed::SealedExt;
use super::*;

/// MB3's refusal of a box built from `path`, which no longer resolves as
/// it was sealed, in the words a workspace call and an exec return it.
fn moved(path: &Path) -> String {
    format!(
        "hands namespace: {}: '{}', which the box is built from, no longer resolves as it was \
         sealed",
        crate::broker::Refusal::Identity,
        path.display()
    )
}

/// The refusal a box build returned, as the drift it is.
fn drifted_of(built: std::io::Result<Vec<String>>) -> Drifted {
    let error = built.expect_err("the box was built");
    *error.into_inner().unwrap().downcast::<Drifted>().unwrap()
}

/// The typed Git arm refusal a box build returned.
fn arm_refusal_of(
    built: std::io::Result<Vec<String>>,
) -> super::super::namespace::workspace::GitArmRefusal {
    let error = built.expect_err("the box was built");
    error
        .get_ref()
        .and_then(|e| e.downcast_ref::<super::super::namespace::workspace::GitArmRefusal>())
        .cloned()
        .unwrap_or_else(|| panic!("expected GitArmRefusal, got {error}"))
}

/// The argv of a box of `spec` in `work`, built from `reach`, its private
/// tree and session under `dir`.
fn built(
    spec: &HandsSpec,
    work: &Path,
    reach: &Sealed,
    dir: &Path,
) -> std::io::Result<Vec<String>> {
    boxed_from(spec, work, &artifact_root(dir), reach, dir)
}

/// Under `root`, a repository `main` with a linked worktree of it,
/// `linked`, beside another repository, `other`: `main`, `other` and
/// `linked`.
fn beside_another(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let (main, other, linked) = (root.join("main"), root.join("other"), root.join("linked"));
    linked_worktree(&main, &linked);
    committed(&other);
    (main, other, linked)
}

/// Under `root`, a directory `tools` and hands binding it read-only.
fn tools_bound(root: &Path) -> (PathBuf, HandsSpec) {
    let tools = root.join("tools");
    std::fs::create_dir(&tools).unwrap();
    let spec = binding(&[(&tools, "ro")]);
    (tools, spec)
}

/// Whether the box argv `text` binds the Git common directory `common`
/// read-write at its own path, from its handle (U8k).
fn binds_in_place(text: &str, common: &Path) -> bool {
    text.contains(&format!("--bind-fd {c} {c}", c = common.display()))
}

/// A spec binding each `(path, mode)` as authored.
fn binding(binds: &[(&Path, &str)]) -> HandsSpec {
    let binds: Vec<Value> = (binds.iter())
        .map(|(path, mode)| json!({"path": path, "mode": mode}))
        .collect();
    spec_of(json!({"kind": "workspace", "binds": binds}))
}

/// Each bind is mounted from the source sealed for it, its canonical path,
/// at the spelling its authored path names, in every mode: a source
/// authored through a link is mounted from what the link named when it was
/// sealed, never resolved again from the spelling.
#[test]
fn every_bind_is_mounted_from_its_sealed_source_at_its_authored_spelling() {
    let (dir, root, work) = fixture();
    let (real, link) = (root.join("real"), root.join("link"));
    for mode in ["ro", "rw", "overlay"] {
        std::fs::create_dir_all(real.join(mode)).unwrap();
    }
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let (ro, rw, overlay) = (link.join("ro"), link.join("rw"), link.join("overlay"));
    let spec = binding(&[(&ro, "ro"), (&rw, "rw"), (&overlay, "overlay")]);
    let reach = sealed(&spec, &work, &root.join("home"));
    let text = built(&spec, &work, &reach, dir.path()).unwrap().join(" ");
    let (r, l) = (real.display(), link.display());
    assert!(
        text.contains(&format!("--ro-bind-fd {r}/ro {l}/ro")),
        "{text}"
    );
    assert!(text.contains(&format!("--bind-fd {r}/rw {l}/rw")), "{text}");
    let upper = dir.path().join("session/overlay/2");
    let layers = format!("--overlay {u}/upper {u}/work", u = upper.display());
    let lower = format!("--ro-bind-fd {r}/overlay {l}/overlay --overlay-src {r}/overlay");
    let overlaid = format!("{lower} {layers} {l}/overlay");
    assert!(text.contains(&overlaid), "{text}");
    assert!(
        text.contains(&format!("--bind-fd {w} {w}", w = work.display())),
        "{text}"
    );
}

/// The Git directories a box binds are the sealed reach's: a linked
/// worktree's common directory outside it is mounted from the path sealed,
/// its hooks hidden and its config read-only from the handle opened beneath
/// the common directory's own (U8k).
#[test]
fn the_git_directories_a_box_binds_are_those_sealed() {
    let (dir, root, _) = fixture();
    let (main, linked) = (root.join("main"), root.join("linked"));
    linked_worktree(&main, &linked);
    let spec = HandsSpec::default();
    let reach = sealed(&spec, &linked, &root.join("home"));
    let text = built(&spec, &linked, &reach, dir.path()).unwrap().join(" ");
    let common = main.join(".git");
    assert!(binds_in_place(&text, &common), "{text}");
    assert!(
        text.contains(&format!("--tmpfs {}/hooks", common.display())),
        "{text}"
    );
    let config = format!("--ro-bind-fd {c}/config {c}/config", c = common.display());
    assert!(text.contains(&config), "{text}");
}

/// A worktree `commondir` redirected at another repository between the
/// reach's observation and the box's mounts is refused at arm with the
/// typed primary-commondir refusal, never followed and never bound.
#[test]
fn a_box_binds_the_sealed_common_directory_whatever_git_answers_meanwhile() {
    let (dir, root, _) = fixture();
    let (main, other, linked) = beside_another(&root);
    let spec = HandsSpec::default();
    let reach = sealed(&spec, &linked, &root.join("home"));
    let commondir = main.join(".git/worktrees/linked/commondir");
    let (was, elsewhere) = (std::fs::read(&commondir).unwrap(), other.join(".git"));
    let redirected = (commondir.clone(), format!("{}\n", elsewhere.display()));
    super::super::sealed::CONFIRMED.set(Some(Box::new(move || {
        std::fs::write(redirected.0, redirected.1).unwrap()
    })));
    let restored = (commondir.clone(), was.clone());
    CONFIRMING.set(Some(Box::new(move || {
        std::fs::write(restored.0, restored.1).unwrap()
    })));
    let outcome = built(&spec, &linked, &reach, dir.path());
    std::fs::write(&commondir, was).unwrap();
    let expected = main
        .canonicalize()
        .unwrap()
        .join(".git/worktrees/linked/commondir");
    assert_eq!(
        arm_refusal_of(outcome),
        super::super::namespace::workspace::GitArmRefusal::PrimaryCommonDir { path: expected }
    );
    let _ = &elsewhere;
}

/// A reach that does not seal each bind the box declares, or that seals
/// no worktree, builds no box: MB3's identity cause, nothing derived again.
#[test]
fn a_reach_that_does_not_seal_the_box_refuses_it() {
    let (dir, root, work) = fixture();
    let (_, spec) = tools_bound(&root);
    let bare = sealed(&HandsSpec::default(), &work, &root.join("home"));
    assert_eq!(
        drifted_of(built(&spec, &work, &bare, dir.path())),
        Drifted::Unsealed
    );
    let nothing = Sealed::default();
    let none = HandsSpec::default();
    assert_eq!(
        drifted_of(built(&none, &work, &nothing, dir.path())),
        Drifted::Unsealed
    );
    let text = format!(
        "{}: the box's reach was never sealed for the hands it declares",
        crate::broker::Refusal::Identity
    );
    assert_eq!(Drifted::Unsealed.to_string(), text);
}

/// Observed again before the box starts, a sealed source that is replaced,
/// an ancestor of one that is, one absent then that stands now, and the
/// worktree's Git pointer or its `commondir` naming another repository
/// each refuse by the path sealed in its place; the reach as sealed builds.
#[test]
fn a_reach_that_no_longer_resolves_as_sealed_refuses_before_the_box_starts() {
    let (dir, root, _) = fixture();
    let (main, other, linked) = beside_another(&root);
    let (deep, absent) = (linked.join("vendor/tools"), linked.join("cache"));
    std::fs::create_dir_all(&deep).unwrap();
    let spec = binding(&[(&deep, "ro"), (&absent, "rw")]);
    let reach = sealed(&spec, &linked, &root.join("home"));
    let build = || built(&spec, &linked, &reach, dir.path());
    assert!(build().is_ok(), "the reach as sealed builds");
    // An ancestor of a source replaced by a link toward elsewhere.
    let vendor = linked.join("vendor");
    std::fs::rename(&vendor, root.join("vendor.old")).unwrap();
    std::fs::create_dir_all(root.join("elsewhere/tools")).unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere"), &vendor).unwrap();
    assert_eq!(drifted_of(build()), Drifted::Moved(deep.clone()));
    // Renamed back to the very directory it was, the reach builds again.
    std::fs::remove_file(&vendor).unwrap();
    std::fs::rename(root.join("vendor.old"), &vendor).unwrap();
    assert!(build().is_ok(), "the very directory again");
    // Another directory put at its path: the same spelling, another inode.
    std::fs::rename(&deep, root.join("tools.old")).unwrap();
    std::fs::create_dir(&deep).unwrap();
    assert_eq!(drifted_of(build()), Drifted::Moved(deep.clone()));
    std::fs::remove_dir(&deep).unwrap();
    std::fs::rename(root.join("tools.old"), &deep).unwrap();
    // A source absent when sealed that stands now.
    std::fs::create_dir(&absent).unwrap();
    assert_eq!(drifted_of(build()), Drifted::Moved(absent.clone()));
    std::fs::remove_dir(&absent).unwrap();
    assert!(build().is_ok(), "absent again");
    // The worktree's Git pointer, and its per-worktree `commondir`.
    let pointer = linked.join(".git");
    let was = std::fs::read(&pointer).unwrap();
    let elsewhere = format!("gitdir: {}\n", other.join(".git").display());
    std::fs::write(&pointer, elsewhere).unwrap();
    let git_dir = main.join(".git/worktrees/linked");
    assert_eq!(drifted_of(build()), Drifted::Moved(git_dir.clone()));
    std::fs::write(&pointer, was).unwrap();
    std::fs::write(
        git_dir.join("commondir"),
        format!("{}\n", other.join(".git").display()),
    )
    .unwrap();
    // The build preflight runs before the drift observation (design DD12), so
    // a `commondir` naming another repository refuses as decision 0164's
    // primary-commondir error at the canonical file, never followed.
    let expected = std::fs::canonicalize(git_dir.join("commondir")).unwrap();
    assert_eq!(
        arm_refusal_of(build()),
        super::super::namespace::workspace::GitArmRefusal::PrimaryCommonDir { path: expected }
    );
}

/// The reach is observed again once the box's argv is final, as U8a's
/// confirm observes the evidence: a source replaced after the box started
/// building and before its argv is final refuses it (L1).
#[test]
fn a_source_replaced_as_the_argv_is_made_final_refuses_the_box() {
    let (dir, root, work) = fixture();
    let (tools, spec) = tools_bound(&root);
    let reach = sealed(&spec, &work, &root.join("home"));
    let (moved_to, swapped) = (root.join("tools.old"), tools.clone());
    CONFIRMING.set(Some(Box::new(move || {
        std::fs::rename(&swapped, moved_to).unwrap();
        std::fs::create_dir(&swapped).unwrap();
    })));
    assert_eq!(
        drifted_of(built(&spec, &work, &reach, dir.path())),
        Drifted::Moved(tools)
    );
}

/// A writer admitted in real namespaces (MB3's proof): a linked worktree
/// of `main` beside another repository, its hands binding `vendor/tools`
/// read-only and `cache`, absent, read-write beneath it, its reach sealed,
/// protected evidence and a coordination root outside the worktree, and
/// the artifact root its boxes are given.
#[cfg(target_os = "linux")]
struct Admitted {
    dir: tempfile::TempDir,
    root: PathBuf,
    linked: PathBuf,
    spec: HandsSpec,
    reach: Sealed,
    session: Session,
    artifacts: PathBuf,
}

#[cfg(target_os = "linux")]
impl Admitted {
    /// The writer, or none where this host cannot make a namespace.
    fn new() -> Option<Admitted> {
        if !can_create_namespace() {
            let reason = "this environment cannot create a bubblewrap namespace";
            skip_boundary_proof(boundary_evidence_required(), reason);
            return None;
        }
        let (dir, root, _) = fixture();
        let (_, _, linked) = beside_another(&root);
        std::fs::create_dir_all(root.join("evidence/tools")).unwrap();
        std::fs::write(root.join("evidence/tools/artifact"), "evidence\n").unwrap();
        std::fs::create_dir(root.join("coordination")).unwrap();
        std::fs::write(root.join("coordination/reservation.json"), "{}\n").unwrap();
        std::fs::create_dir_all(linked.join("vendor/tools")).unwrap();
        let (deep, absent) = (linked.join("vendor/tools"), linked.join("cache"));
        let spec = binding(&[(&deep, "ro"), (&absent, "rw")]);
        let reach = sealed(&spec, &linked, &root.join("home"));
        let session = Session::placed_under(dir.path(), &linked, "test");
        let artifacts = artifact_root(dir.path());
        Some(Admitted {
            dir,
            root,
            linked,
            spec,
            reach,
            session,
            artifacts,
        })
    }

    /// [`Admitted::new`], its artifact root the run-local one inside its
    /// worktree, as the engine's is, holding one published artifact; and
    /// that artifact's path.
    fn holding_evidence() -> Option<(Admitted, PathBuf)> {
        let mut writer = Admitted::new()?;
        writer.artifacts = writer.linked.join(".forge/artifacts");
        let digests = writer.artifacts.join("sha256");
        std::fs::create_dir_all(&digests).unwrap();
        let artifact = digests.join("a".repeat(64));
        std::fs::write(&artifact, b"retained").unwrap();
        Some((writer, artifact))
    }

    /// The writer's next workspace call, running `command` in its box.
    fn call(&self, command: &str) -> Result<Executed, String> {
        let long = Duration::from_secs(30);
        let at = &self.session;
        execute(
            &self.spec,
            &self.linked,
            &self.artifacts,
            &self.reach,
            at,
            command,
            long,
        )
    }

    /// The writer's next exec, boxed whole.
    fn exec(&self) -> Result<i32, String> {
        let bwrap = require_bwrap().unwrap();
        let (spec, work, reach) = (&self.spec, &self.linked, &self.reach);
        let session = self.dir.path().join("exec");
        run_boxed_in(
            &bwrap,
            spec,
            work,
            &self.artifacts,
            reach,
            &session,
            &[],
            None,
            &one("true"),
        )
    }

    /// `command`, run by the writer's own box, which must run it.
    fn attacks(&self, command: &str) {
        let ran = self.call(command).unwrap();
        assert_eq!(ran.exit_code, 0, "{command}: {}", ran.render());
    }

    /// The writer's next workspace call and the following exec, each
    /// refused before spawn by MB3's cause for `path`.
    fn refused(&self, path: &Path, how: &str) {
        let called = self.call("true").map(|ran| ran.exit_code);
        assert_eq!(called, Err(moved(path)), "{how}");
        assert_eq!(self.exec(), Err(moved(path)), "{how}");
    }

    /// What no box of the writer may change: the evidence, the
    /// coordination root's record, and the other repository's HEAD.
    fn protected(&self) -> [Vec<u8>; 3] {
        let read = |path: &str| std::fs::read(self.root.join(path)).unwrap();
        let held = ["evidence/tools/artifact", "coordination/reservation.json"];
        [read(held[0]), read(held[1]), read("other/.git/HEAD")]
    }
}

/// In real namespaces (MB3's proof): after admission sealed its reach, an
/// unchanged writer's repeated calls, worktree writes, commits and exec
/// run; then its own box replaces an ancestor of a bind source beneath its
/// worktree by a link toward protected evidence, puts a link toward the
/// coordination root where a source stood absent, renames another
/// directory into that source's place. Each time its next workspace call
/// and the following exec refuse before spawn with MB3's exact cause, the
/// protected bytes unchanged, and once undone it runs again. A hard link
/// there is bound alone
/// ([`a_hard_link_where_a_source_stood_absent_refuses_the_next_box`]).
#[cfg(target_os = "linux")]
#[test]
fn a_writers_own_box_cannot_redirect_a_later_box_through_a_source() {
    let Some(writer) = Admitted::new() else {
        return;
    };
    for _ in 0..2 {
        assert_eq!(writer.call("true").unwrap().exit_code, 0);
    }
    let commit = "git -c user.name=Seat -c user.email=s@x commit -qm boxed";
    writer.attacks(&format!("echo w > made && git add made && {commit}"));
    assert_eq!(
        std::fs::read_to_string(writer.linked.join("made")).unwrap(),
        "w\n"
    );
    assert_eq!(writer.exec(), Ok(0));
    let before = writer.protected();
    let (evidence, coordination) = (
        writer.root.join("evidence"),
        writer.root.join("coordination"),
    );
    let (deep, absent) = (
        writer.linked.join("vendor/tools"),
        writer.linked.join("cache"),
    );
    let attacks = [
        (
            format!(
                "mv vendor vendor.old && ln -s {} vendor",
                evidence.display()
            ),
            &deep,
            "rm vendor && mv vendor.old vendor",
        ),
        (
            format!("ln -s {} cache", coordination.display()),
            &absent,
            "rm cache",
        ),
        (
            "mkdir decoy && mv decoy cache".to_string(),
            &absent,
            "rmdir cache",
        ),
    ];
    for (attack, path, undo) in attacks {
        writer.attacks(&attack);
        writer.refused(path, &attack);
        assert_eq!(writer.protected(), before, "{attack}");
        let mut undone = Command::new("sh");
        let undone = undone
            .args(["-c", undo])
            .current_dir(&writer.linked)
            .status();
        assert!(undone.unwrap().success(), "{undo}");
        assert_eq!(
            writer.call("true").unwrap().exit_code,
            0,
            "{attack}: undone"
        );
    }
}

/// In real namespaces, bound alone (L3 of U8a2c's review): a writer's own
/// box hard-links a file of its worktree where a bind source stood absent,
/// and its next workspace call and the following exec refuse before spawn
/// with MB3's exact cause, the protected bytes unchanged; once the link is
/// removed it runs again.
#[cfg(target_os = "linux")]
#[test]
fn a_hard_link_where_a_source_stood_absent_refuses_the_next_box() {
    let Some(writer) = Admitted::new() else {
        return;
    };
    let (before, absent) = (writer.protected(), writer.linked.join("cache"));
    writer.attacks("echo w > made && ln made cache");
    writer.refused(&absent, "a hard link");
    assert_eq!(writer.protected(), before);
    std::fs::remove_file(&absent).unwrap();
    assert_eq!(writer.call("true").unwrap().exit_code, 0, "undone");
}

/// In real namespaces (L3 of U8a2c's review): a writer's own box cannot
/// hard-link protected evidence, or the coordination root's record, where
/// a bind source stood absent. The evidence it sees is the read-only mount
/// of its run-local artifact root, which a link into the worktree's mount
/// would cross, and the coordination root is not in its box at all: each
/// link fails inside the box by the kernel's own refusal, the artifact
/// keeps its one link and its bytes, and the next call runs.
#[cfg(target_os = "linux")]
#[test]
fn a_hard_link_toward_protected_evidence_or_coordination_fails_in_the_box() {
    use std::os::unix::fs::MetadataExt;
    let Some((writer, artifact)) = Admitted::holding_evidence() else {
        return;
    };
    let before = writer.protected();
    let reservation = writer.root.join("coordination/reservation.json");
    let refusals = [
        (&artifact, "Invalid cross-device link"),
        (&reservation, "No such file or directory"),
    ];
    for (target, refusal) in refusals {
        let ran = writer.call(&format!("ln '{}' cache", target.display()));
        let ran = ran.unwrap();
        assert_eq!(ran.exit_code, 1, "{}", ran.render());
        assert!(ran.stderr.contains(refusal), "{}", ran.render());
        assert!(!writer.linked.join("cache").exists(), "{target:?}: no link");
        assert_eq!(writer.call("true").unwrap().exit_code, 0, "{target:?}");
    }
    assert_eq!(std::fs::metadata(&artifact).unwrap().nlink(), 1);
    assert_eq!(std::fs::read(&artifact).unwrap(), b"retained");
    assert_eq!(writer.protected(), before);
}

/// In real namespaces (MB3's proof): a writer's own box cannot rewrite the
/// worktree's Git pointer or its per-worktree `commondir` to name another
/// repository's Git directory. Both are read-only self binds, so each write
/// is refused inside the box with `EROFS`, neither file changes, and the
/// next workspace call and the following exec run with the original pointer
/// (no later box is redirected). The other repository is unchanged.
#[cfg(target_os = "linux")]
#[test]
fn a_writers_own_box_cannot_redirect_a_later_box_through_its_git_pointer() {
    let Some(writer) = Admitted::new() else {
        return;
    };
    let before = writer.protected();
    let (main, other) = (
        writer.root.join("main/.git"),
        writer.root.join("other/.git"),
    );
    let git_dir = main.join("worktrees/linked");
    let pointer_path = writer.linked.join(".git");
    let pointer_before = std::fs::read(&pointer_path).unwrap();
    let refused = writer
        .call(&format!("printf 'gitdir: {}\n' > .git", other.display()))
        .unwrap();
    assert_eq!(refused.exit_code, 1, "{}", refused.render());
    assert!(
        refused.stderr.contains("Read-only file system"),
        "the gitfile bind must refuse the write with EROFS: {}",
        refused.render()
    );
    assert_eq!(
        std::fs::read(&pointer_path).unwrap(),
        pointer_before,
        "the git pointer must stay unchanged"
    );
    assert_eq!(writer.call("true").unwrap().exit_code, 0);
    assert_eq!(writer.exec(), Ok(0));

    let commondir = git_dir.join("commondir");
    let commondir_before = std::fs::read(&commondir).unwrap();
    let refused = writer
        .call(&format!(
            "printf '{}\n' > {}",
            other.display(),
            commondir.display()
        ))
        .unwrap();
    assert_eq!(refused.exit_code, 1, "{}", refused.render());
    assert!(
        refused.stderr.contains("Read-only file system"),
        "the commondir bind must refuse the write with EROFS: {}",
        refused.render()
    );
    assert_eq!(
        std::fs::read(&commondir).unwrap(),
        commondir_before,
        "the commondir must stay unchanged"
    );
    assert_eq!(writer.call("true").unwrap().exit_code, 0);
    assert_eq!(writer.exec(), Ok(0));
    assert_eq!(writer.protected(), before, "the other repository unchanged");
}

/// #1091 ar14, W3: a reach names the run state's root a server and an exec
/// box place their session in only by the key admission sealed beside its
/// HOME: a reach sealing none refuses as `Keyless`, one whose HOME is not
/// absolute as `Homeless`, typed, each in MB3's words pinned here once; a
/// sealed key round-trips the wire, and a reach sealed without one writes
/// no key at all.
#[test]
fn a_reach_names_its_run_states_root_only_by_its_sealed_key() {
    use super::super::sealed::RelativeHome;
    use super::super::{Keyed, Rootless, StateKey};
    let (_dir, root, work) = fixture();
    let spec = HandsSpec::default();
    let home = root.join("home");
    let keyless = seal(&spec, &home, &work, &GitFacts::default(), None);
    assert_eq!(keyless.keyed(), Err(Rootless::Keyless));
    let key = StateKey::of(&root.join("state"));
    let keyed = keyless.clone().for_run_state(key.clone());
    let wire: Sealed = serde_json::from_str(&serde_json::to_string(&keyed).unwrap()).unwrap();
    assert_eq!(wire.keyed(), Ok(Keyed::new(&home, key.clone())));
    let wire = serde_json::to_string(&keyless).unwrap();
    assert!(!wire.contains("run_state"), "{wire}");
    let relative = seal(&spec, Path::new("h"), &work, &GitFacts::default(), None);
    let homeless = relative.for_run_state(key).keyed();
    let relative_home = RelativeHome::new("h".into()).unwrap();
    assert_eq!(homeless, Err(Rootless::Relative(relative_home.clone())));
    let identity = crate::broker::Refusal::Identity;
    assert_eq!(
        [
            Rootless::Keyless.to_string(),
            Rootless::Relative(relative_home).to_string(),
            Rootless::Homeless.to_string(),
        ],
        [
            format!(
                "{identity}: the box's reach seals no run state's key, so no session of it is \
                 placed"
            ),
            format!(
                "{identity}: the box's reach seals no absolute HOME ('h'), so no run state's root \
                 stands under it"
            ),
            format!(
                "{identity}: the box's reach seals no absolute HOME (''), so no run state's root \
                 stands under it"
            ),
        ]
    );
}

/// #1091 ar17, L4: a reach that seals no HOME, or one that is not
/// absolute, reaches no reader of the HOME. The box refuses it, typed, at
/// its first confirmation ([`Sealed::confirm`]), before its binds'
/// destinations, the store's observation, the protected root's views and
/// mounts or its environment read one; those take the HOME it confirmed
/// by type. The re-observation admission runs names its worktree, as one
/// that never rechecks clean. The same reach under its absolute HOME
/// builds. Removal controls: `Sealed::confirm` reading the HOME as
/// `self.home().unwrap_or(Path::new(""))` refuses the HOME-less box by
/// another cause than `Drifted::Rootless`; `drifted` re-observing it under
/// the empty path answers `None`.
#[test]
fn a_reach_without_an_absolute_home_refuses_before_any_reader_of_it() {
    use super::super::sealed::RelativeHome;
    use super::super::Rootless;
    let (_dir, root, work) = fixture();
    let (_, spec) = tools_bound(&root);
    let home = root.join("home");
    std::fs::create_dir(&home).unwrap();
    let dir = root.join("box");
    std::fs::create_dir(&dir).unwrap();
    assert!(built(&spec, &work, &sealed(&spec, &work, &home), &dir).is_ok());
    for (spelled, refused) in [
        ("", Rootless::Homeless),
        (
            "h",
            Rootless::Relative(RelativeHome::new("h".into()).unwrap()),
        ),
    ] {
        let reach = sealed(&spec, &work, Path::new(spelled));
        let built = built(&spec, &work, &reach, &dir);
        assert_eq!(drifted_of(built), Drifted::Rootless(refused), "{spelled:?}");
        assert_eq!(
            super::super::drifted(&reach, &spec, &work).unwrap(),
            Some(work.clone())
        );
    }
    let under = sealed(&spec, &work, &home);
    assert_eq!(super::super::drifted(&under, &spec, &work).unwrap(), None);
}

#[test]
fn an_empty_home_on_the_wire_round_trips_as_typed_absence() {
    use super::super::{Rootless, StateKey};

    let keyed = Sealed::default().for_run_state(StateKey::of(Path::new("/work/.forge")));
    let wire = serde_json::to_value(&keyed).unwrap();
    assert_eq!(wire["home"].as_str(), Some(""));
    let read: Sealed = serde_json::from_value(wire).unwrap();
    assert_eq!(read, keyed);
    assert_eq!(read.keyed(), Err(Rootless::Homeless));
}

/// #1091 ar18, L3: `Rootless::Relative` holds a `RelativeHome` whose
/// constructor admits only non-empty relative paths, refusing empty and
/// absolute paths. Removal control: dropping either check in
/// `RelativeHome::new` admits the corresponding refused shape.
#[test]
fn a_relative_home_refuses_empty_and_absolute_paths() {
    use super::super::sealed::RelativeHome;

    assert_eq!(RelativeHome::new(PathBuf::new()), None);
    assert_eq!(RelativeHome::new(PathBuf::from("/")), None);
    assert_eq!(RelativeHome::new(PathBuf::from("/home/u")), None);
    assert!(RelativeHome::new(PathBuf::from("h")).is_some());
}

/// #1091 M2: an unobservable run-states root under HOME refuses in `unkept`
/// as `Unkept::Unobserved`, and an unobservable writable view refuses in
/// `Kept::refuse` as `Unkept::Unobserved`.
#[test]
fn unkept_and_kept_refuse_map_unobserved_exclusion_errors() {
    use super::super::sealed::{unkept, Unkept};

    let (_dir, root, _work) = fixture();
    let bad_home = root.join("bad-home");
    std::fs::create_dir(&bad_home).unwrap();
    std::os::unix::fs::symlink(bad_home.join("missing"), bad_home.join(".local")).unwrap();
    let err = unkept(&bad_home)
        .err()
        .expect("expected Unkept::Unobserved");
    assert!(matches!(err, Unkept::Unobserved { .. }), "{err:?}");

    let good_home = root.join("good-home");
    std::fs::create_dir(&good_home).unwrap();
    let kept = unkept(&good_home).expect("expected valid Kept");
    let loop_view = root.join("loop-view");
    std::os::unix::fs::symlink(&loop_view, &loop_view).unwrap();
    let err = kept.refuse(&loop_view).unwrap_err();
    assert!(matches!(err, Unkept::Unobserved { .. }), "{err:?}");
}
