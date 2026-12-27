use super::super::config_record::{ConfigPlan, ExternalDir, ExternalKind};
use super::super::refusal::{RouteCause, RouteOrigin, RouteRefusal};
use super::*;

#[test]
fn slice_b_direction_edges() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let git_dir = root.join("git");
    std::fs::create_dir(&git_dir).unwrap();

    // Debug for DirectionManifest + observe_with duplicate root.
    let manifest = DirectionManifest::observe_with(&[git_dir.as_path(), git_dir.as_path()], &|p| {
        std::fs::symlink_metadata(p)
    })
    .unwrap();
    let debug = format!("{manifest:?}");
    assert!(debug.contains("DirectionManifest"));

    // PinPaths::new with top: None, record_operated_routes with top: None, missing .git, and malformed .git.
    let mut observer = Observer::new(None);
    let bare_paths = PinPaths::new(&git_dir, &git_dir, None);
    record_operated_routes(&mut observer, &bare_paths).unwrap();

    let no_git_top = root.join("no_git_top");
    std::fs::create_dir(&no_git_top).unwrap();
    let no_git_paths = PinPaths::new(&git_dir, &git_dir, Some(no_git_top));
    record_operated_routes(&mut observer, &no_git_paths).unwrap();

    let bad_git_top = root.join("bad_git_top");
    std::fs::create_dir(&bad_git_top).unwrap();
    std::fs::write(bad_git_top.join(".git"), "not a gitfile\n").unwrap();
    let bad_git_paths = PinPaths::new(&git_dir, &git_dir, Some(bad_git_top));
    record_operated_routes(&mut observer, &bad_git_paths).unwrap();

    // walk_worktree with top: None.
    let git = GitEnvironment::capture();
    let walked = walk_worktree(&mut observer, &bare_paths, &git, GitPinTrust::Namespace).unwrap();
    assert!(walked.0.is_empty());

    // apply_config_plan with ExternalDir pointing to a regular file (!kind.is_dir()).
    let hooks_file = root.join("hooks_file");
    std::fs::write(&hooks_file, "file").unwrap();
    let plan = ConfigPlan {
        routes: Vec::new(),
        listings: Vec::new(),
        external_dirs: vec![ExternalDir {
            spelling: hooks_file.clone(),
            route_owner: BudgetOwner::SharedConfig,
            content_owner: BudgetOwner::SharedConfig,
            phase: 0,
            repository: 0,
            kind: ExternalKind::Hooks,
        }],
        unsupported: Vec::new(),
        worktree_enabled: Vec::new(),
        region_listings: Vec::new(),
    };
    let mut destinations = report::Destinations::default();
    apply_config_plan(&mut observer, &plan, &mut destinations).unwrap();

    // record_default_hooks when common_dir/hooks is a regular file (!kind.is_dir()).
    let common_file_hooks = root.join("common_file_hooks");
    std::fs::create_dir(&common_file_hooks).unwrap();
    std::fs::write(common_file_hooks.join("hooks"), "not a dir").unwrap();
    let region = RegionArm {
        top: root.clone(),
        git_dir: common_file_hooks.clone(),
        common_dir: common_file_hooks.clone(),
        order: 0,
        worktree: root.clone(),
    };
    record_default_hooks(&mut observer, &[region], &[], &mut destinations).unwrap();
}

#[test]
fn slice_b_direction_prune_and_route_candidates() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let git = GitEnvironment::capture();

    // prune_candidates: non-dir child inside worktrees/, locked dir, and prune_target_missing
    // with non-UTF-8 and whitespace-only gitdir.
    let wt_root = root.join("wt_root");
    let wt_dir = wt_root.join("worktrees");
    std::fs::create_dir_all(&wt_dir).unwrap();
    std::fs::write(wt_dir.join("stray_file"), "x").unwrap();
    let locked_admin = wt_dir.join("locked_admin");
    std::fs::create_dir(&locked_admin).unwrap();
    std::fs::write(locked_admin.join("locked"), "reason").unwrap();
    let bad_utf8_admin = wt_dir.join("bad_utf8");
    std::fs::create_dir(&bad_utf8_admin).unwrap();
    std::fs::write(bad_utf8_admin.join("gitdir"), b"\xff\xfe").unwrap();
    let empty_admin = wt_dir.join("empty_admin");
    std::fs::create_dir(&empty_admin).unwrap();
    std::fs::write(empty_admin.join("gitdir"), "   \n").unwrap();
    let candidates = prune_candidates(&[wt_root.as_path()]);
    assert!(candidates
        .iter()
        .any(|c| c.admin == bad_utf8_admin && c.eligible));
    assert!(candidates
        .iter()
        .any(|c| c.admin == empty_admin && c.eligible));
    assert!(candidates
        .iter()
        .any(|c| c.admin == locked_admin && !c.eligible));

    // decide_route_candidates: 3 template roots (both < and > order) + 2 file refusals (sort_by).
    let tpl_a = root.join("tpl_a");
    let tpl_b = root.join("tpl_b");
    let tpl_c = root.join("tpl_c");
    std::fs::create_dir(&tpl_a).unwrap();
    std::fs::create_dir(&tpl_b).unwrap();
    std::fs::create_dir(&tpl_c).unwrap();
    let mut tpl_observer = Observer::new(None);
    tpl_observer.template_roots.push(tpl_b.clone());
    tpl_observer.template_roots.push(tpl_a.clone());
    tpl_observer.template_roots.push(tpl_c.clone());
    for tpl in [&tpl_b, &tpl_a, &tpl_c] {
        let entry = tpl.join("commondir");
        tpl_observer.entries.insert(
            entry.clone(),
            ArmedEntry::new(
                record::Record::Present,
                0,
                BudgetOwner::HooksOrTemplate(tpl.clone()),
                0,
                0,
                RecordClass::Content,
                entry,
            ),
        );
    }
    let multi_plan = ConfigPlan {
        routes: Vec::new(),
        listings: Vec::new(),
        external_dirs: Vec::new(),
        unsupported: vec![
            RouteRefusal {
                origin: RouteOrigin::File(CanonicalPath::of(&root.join("z")).unwrap()),
                cause: RouteCause::BareInclude,
            },
            RouteRefusal {
                origin: RouteOrigin::File(CanonicalPath::of(&root.join("a")).unwrap()),
                cause: RouteCause::EmptyInclude,
            },
        ],
        worktree_enabled: Vec::new(),
        region_listings: Vec::new(),
    };
    let err = decide_route_candidates(&tpl_observer, &multi_plan).unwrap_err();
    assert!(matches!(
        err,
        GitPinError::Arm(ArmRefusal::UnsupportedRoute {
            origin: RouteOrigin::File(_),
            cause: RouteCause::EmptyInclude,
        })
    ));

    // observe_for_pin with worktree: None covers paths.top == None in observe_for_pin (L449).
    let repo = root.join("normal_repo");
    let status = std::process::Command::new("git")
        .args(["init", "--quiet"])
        .arg(&repo)
        .status()
        .unwrap();
    assert!(status.success());
    let repo_git = repo.join(".git");
    let observed = super::super::env::ObservedEnv::judge(&git.inherited).unwrap();
    let discovery = super::super::ask::DiscoveryAnswers {
        git_dir: repo_git.clone(),
        common_dir: repo_git.clone(),
        toplevel: None,
    };
    let _ = DirectionManifest::observe_for_pin(
        &repo,
        &repo_git,
        None,
        GitPinTrust::Namespace,
        &git,
        &observed,
        &discovery,
    );
}
