use super::*;
use std::io;
use std::os::unix::fs::{symlink, PermissionsExt};

fn write_fake_git(dir: &Path, name: &str, body: &str) -> PathBuf {
    let script = dir.join(name);
    std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

#[test]
fn slice_b_pins_edges() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();

    // Create a real git repository for pin tests.
    let repo = root.join("repo");
    let status = Command::new("git")
        .args(["init", "--quiet"])
        .arg(&repo)
        .status()
        .unwrap();
    assert!(status.success());
    let git_dir = repo.join(".git");

    // 1. resolve_with: git_dir matches but common_dir mismatches (DirectoryMismatch),
    //    and git_dir & common_dir match but toplevel mismatches (WorktreeMismatch).
    let wrong_common = root.join("wrong_common");
    let wrong_top = root.join("wrong_top");
    std::fs::create_dir(&wrong_common).unwrap();
    std::fs::create_dir(&wrong_top).unwrap();

    let fake_common = write_fake_git(
        &root,
        "fake_common.sh",
        &format!(
            "case \"$*\" in\n  *--git-common-dir*) printf '%s\\n' '{}' ;;\n  *--git-dir*) printf '%s\\n' '{}' ;;\n  *--show-toplevel*) printf '%s\\n' '{}' ;;\nesac",
            wrong_common.display(),
            git_dir.display(),
            repo.display(),
        ),
    );
    let mut git_env = GitEnvironment::capture();
    git_env.program = fake_common.into_os_string();
    assert!(matches!(
        GitPins::resolve_with(&repo, GitPinTrust::Namespace, &git_env, None),
        Err(GitPinError::UnresolvableEntry {
            cause: EntryCause::DirectoryMismatch,
            ..
        })
    ));

    let fake_top = write_fake_git(
        &root,
        "fake_top.sh",
        &format!(
            "case \"$*\" in\n  *--git-common-dir*) printf '%s\\n' '{}' ;;\n  *--git-dir*) printf '%s\\n' '{}' ;;\n  *--show-toplevel*) printf '%s\\n' '{}' ;;\nesac",
            git_dir.display(),
            git_dir.display(),
            wrong_top.display(),
        ),
    );
    git_env.program = fake_top.into_os_string();
    assert!(matches!(
        GitPins::resolve_with(&repo, GitPinTrust::Namespace, &git_env, None),
        Err(GitPinError::UnresolvableEntry {
            cause: EntryCause::WorktreeMismatch,
            ..
        })
    ));

    // 2. from_dirs + arm_direction (exercises ask_discovery when self.discovery is None)
    //    + verify_entry with entry == None + with_cwd outside toplevel (nearer_git strip_prefix Err).
    let mut manual = GitPins::from_dirs(&repo, Some(&repo), &git_dir, &git_dir);
    manual.arm_direction().unwrap();
    manual.verify_entry().unwrap();
    manual.with_cwd(&wrong_top).verify_entry().unwrap();

    // Bare pin verify_entry (nearer_git worktree == None).
    let bare_manual = GitPins::from_dirs(&git_dir, None, &git_dir, &git_dir);
    bare_manual.verify_entry().unwrap();

    // Unresolved pin at "/" has ceiling == None -> pin() hits else-if false branch.
    let root_unresolved = GitPins::unresolved(Path::new("/"), GitPinTrust::Namespace, "git".into());
    let mut cmd = Command::new("git");
    root_unresolved.pin(&mut cmd);

    // 3. resolve_bare_with: non-absolute git-dir output (parse_git_directory None),
    //    and --is-bare-repository failing (discover returns None).
    let fake_bare_bad_dir = write_fake_git(&root, "fake_bare_bad_dir.sh", "printf 'relative\\n'");
    assert_eq!(
        resolve_bare_with(&repo, GitPinTrust::Namespace, fake_bare_bad_dir.as_os_str()).unwrap(),
        None
    );
    let fake_bare_fail_second = write_fake_git(
        &root,
        "fake_bare_fail_second.sh",
        &format!(
            "case \"$*\" in\n  *--is-bare-repository*) exit 1 ;;\n  *--git-dir*) printf '%s\\n' '{}' ;;\nesac",
            repo.display(),
        ),
    );
    assert_eq!(
        resolve_bare_with(
            &repo,
            GitPinTrust::Namespace,
            fake_bare_fail_second.as_os_str()
        )
        .unwrap(),
        None
    );
}

#[test]
fn slice_b_pins_entry_identity_and_worktree_edges() {
    struct FailingReader;
    impl Read for FailingReader {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("read fail"))
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = root.join("repo");
    let status = Command::new("git")
        .args(["init", "--quiet"])
        .arg(&repo)
        .status()
        .unwrap();
    assert!(status.success());
    let git_dir = repo.join(".git");
    let wrong_top = root.join("wrong_top");
    std::fs::create_dir(&wrong_top).unwrap();

    // 4. open_git_entry_following on missing path (non-ELOOP error),
    //    read_gitfile_bytes error, canonical_dir error, refuse_commondir_entry PermissionDenied.
    assert!(open_git_entry_following(&root.join("missing")).is_err());
    assert!(read_gitfile_bytes(&root.join(".git"), &mut FailingReader).is_err());
    assert!(canonical_dir(&root.join("missing")).is_err());

    let denied_dir = root.join("denied_dir");
    std::fs::create_dir(&denied_dir).unwrap();
    std::fs::set_permissions(&denied_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    let commondir_err = refuse_commondir_entry(&denied_dir);
    let refuse_primary_err = refuse_primary_commondir(&denied_dir.join(".git"));
    std::fs::set_permissions(&denied_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(commondir_err.is_err());
    assert!(refuse_primary_err.is_err());

    // 5. read_regular_single_line: directory (!is_file), embedded \n, embedded \r.
    assert_eq!(read_regular_single_line(&root), None);
    let multi_lf = root.join("multi_lf");
    std::fs::write(&multi_lf, "a\nb\n").unwrap();
    assert_eq!(read_regular_single_line(&multi_lf), None);
    let multi_cr = root.join("multi_cr");
    std::fs::write(&multi_cr, "a\rb\n").unwrap();
    assert_eq!(read_regular_single_line(&multi_cr), None);

    // gitfile_target_dir on a directory (!is_file).
    assert_eq!(gitfile_target_dir(&root), None);

    // 6. GitEntryIdentity::observe error paths & observe_link_bytes error.
    assert!(GitEntryIdentity::observe(&root.join("missing"), &git_dir, &git_dir).is_err());
    let unreadable = root.join("unreadable");
    std::fs::write(&unreadable, "gitdir: x\n").unwrap();
    std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000)).unwrap();
    let obs_err = GitEntryIdentity::observe(&unreadable, &git_dir, &git_dir);
    std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(obs_err.is_err());
    assert!(observe_link_bytes(&unreadable).is_err());
    assert!(GitEntryIdentity::observe(&unreadable, &root.join("no_git"), &git_dir).is_err());
    // 7. GitEntryIdentity::changed_path / changed_content / changed_target_dirs / present.
    assert!(matches!(
        GitEntryIdentity::observe(&unreadable, &unreadable, &unreadable),
        Err(GitPinError::UnresolvableEntry {
            cause: EntryCause::PinNotDirectory,
            ..
        })
    ));
}

#[test]
fn slice_b_pins_changed_and_linked_worktree_edges() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = root.join("repo");
    let status = Command::new("git")
        .args(["init", "--quiet"])
        .arg(&repo)
        .status()
        .unwrap();
    assert!(status.success());
    let git_dir = repo.join(".git");
    let wrong_top = root.join("wrong_top");
    std::fs::create_dir(&wrong_top).unwrap();

    // GitEntryIdentity::changed_path / changed_content / changed_target_dirs / present.
    let entry_file = root.join("entry_file");
    std::fs::write(&entry_file, "gitdir: ./git\n").unwrap();
    let target_dir = root.join("target_dir");
    std::fs::create_dir(&target_dir).unwrap();
    let mut id = GitEntryIdentity::observe(&entry_file, &target_dir, &target_dir).unwrap();

    // Device mismatch in changed_path.
    let saved_dev = id.device;
    id.device = saved_dev.wrapping_add(1);
    assert_eq!(id.changed_path().unwrap(), Some(entry_file.clone()));
    id.device = saved_dev;

    // Target dir device mismatch and replaced by file, then deleted.
    let saved_tdev = id.target_dirs[0].1;
    id.target_dirs[0].1 = saved_tdev.wrapping_add(1);
    assert_eq!(id.changed_target_dirs().unwrap(), Some(target_dir.clone()));
    id.target_dirs[0].1 = saved_tdev;

    std::fs::remove_dir(&target_dir).unwrap();
    assert_eq!(id.changed_target_dirs().unwrap(), Some(target_dir.clone()));
    std::fs::write(&target_dir, "now a file").unwrap();
    assert_eq!(id.changed_target_dirs().unwrap(), Some(target_dir.clone()));

    // Missing entry_file in changed_path and changed_content.
    std::fs::remove_file(&entry_file).unwrap();
    assert_eq!(id.changed_path().unwrap(), Some(entry_file.clone()));
    assert_eq!(id.changed_content().unwrap(), Some(entry_file.clone()));

    // Symlink changed_content: target changed, then deleted.
    let sym = root.join("sym_git");
    symlink(&git_dir, &sym).unwrap();
    let mut sym_id = GitEntryIdentity::observe(&sym, &git_dir, &git_dir).unwrap();
    sym_id.link = Some(b"different".to_vec());
    assert_eq!(sym_id.changed_content().unwrap(), Some(sym.clone()));
    std::fs::remove_file(&sym).unwrap();
    assert_eq!(sym_id.changed_content().unwrap(), Some(sym.clone()));

    // present() with non-NotFound error.
    assert!(present(
        &root,
        Err::<(), _>(io::Error::from_raw_os_error(libc::EACCES))
    )
    .is_err());

    // 8. linked_worktree_common & linked_direct_admin edge cases.
    let common = root.join("wt_common");
    let admin = common.join("worktrees/w1");
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::write(admin.join("commondir"), "../..\n").unwrap();
    // Missing gitdir file -> linked_worktree_common Ok(None), linked_direct_admin Ok(false).
    assert_eq!(
        linked_worktree_common(&admin, &repo.join(".git")).unwrap(),
        None
    );
    assert!(!linked_direct_admin(&admin).unwrap());
    // gitdir pointing to a different .git -> entry missing (canonicalize Err), then mismatch.
    std::fs::write(
        admin.join("gitdir"),
        format!("{}\n", wrong_top.join(".git").display()),
    )
    .unwrap();
    assert_eq!(
        linked_worktree_common(&admin, &root.join("missing/.git")).unwrap(),
        None
    );
    assert_eq!(
        linked_worktree_common(&admin, &repo.join(".git")).unwrap(),
        None
    );
}
