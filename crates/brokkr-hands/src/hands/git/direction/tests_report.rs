use super::super::super::answers::{ConfigEntry, ConfigValue, ListedScope, Worktree};
use super::super::super::ask::ExitStatusKind;
use super::super::super::env::GitEnvironment;
use super::super::super::route::SpelledPath;
use super::super::budget::BudgetOwner;
use super::super::data::Scope;
use super::super::observe::ContentRoot;
use super::*;

#[test]
fn slice_b_report_edges() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let git_dir = root.join("repo/.git");
    let common_dir = root.join("common");
    let hooks = common_dir.join("hooks");
    std::fs::create_dir_all(&git_dir).unwrap();
    std::fs::create_dir_all(&hooks).unwrap();

    // GitReport::new with region.worktree == None.
    let bare_region = RegionReport {
        entry: git_dir.clone(),
        git_dir: git_dir.clone(),
        common_dir: common_dir.clone(),
        worktree: None,
        hooks: hooks.clone(),
        config: ConfigListing(Vec::new()),
        objects: CountObjects(Vec::new()),
    };
    let bare_report = GitReport::new(
        vec![bare_region],
        WorktreeList(Vec::new()),
        GlobalReport::Asked(Vec::new()),
    )
    .unwrap();
    assert!(!bare_report
        .reported_kinds()
        .iter()
        .any(|(_, k)| *k == DestinationKind::Worktree));
}

#[test]
fn slice_b_report_collect_edges() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let git_dir = root.join("repo/.git");
    let common_dir = root.join("common");
    let hooks = common_dir.join("hooks");
    std::fs::create_dir_all(&git_dir).unwrap();
    std::fs::create_dir_all(&hooks).unwrap();

    // collect_report_with: empty listings -> Err(MissingDestination).
    let git = GitEnvironment::capture();
    let observed = ObservedEnv::judge(&git.inherited).unwrap();
    let discovery = DiscoveryAnswers {
        git_dir: git_dir.clone(),
        common_dir: common_dir.clone(),
        toplevel: None,
    };
    let stub_launch = |inv: &Invocation<'_>, _limits: Limits| -> Ran {
        let out = match inv {
            Invocation::Route {
                question: RouteQuestion::GitDir,
                ..
            } => format!("{}\n", git_dir.display()).into_bytes(),
            Invocation::Route {
                question: RouteQuestion::CommonDir,
                ..
            } => format!("{}\n", common_dir.display()).into_bytes(),
            Invocation::Route {
                question: RouteQuestion::HooksPath,
                ..
            } => format!("{}\n", hooks.display()).into_bytes(),
            Invocation::Route {
                question: RouteQuestion::CountObjects,
                ..
            } => b"count: 0\n".to_vec(),
            Invocation::Route {
                question: RouteQuestion::Version,
                ..
            } => b"git version 2.40.0\n".to_vec(),
            _ => Vec::new(),
        };
        Ran::Exited {
            status: ExitStatusKind::Code(0),
            stdout: out,
            first_line: None,
        }
    };
    assert!(matches!(
        collect_report_with(
            &git,
            &observed,
            GitPinTrust::Namespace,
            &discovery,
            &[],
            &[],
            &stub_launch,
        ),
        Err(GitPinError::Arm(ArmRefusal::MissingDestination { .. }))
    ));

    // collect_report_with: 2nd listing matched in `regions`, 3rd not in `regions` (unwrap_or_else).
    let matched_entry = root.join("matched");
    let second_entry = root.join("second");
    std::fs::create_dir(&matched_entry).unwrap();
    std::fs::create_dir(&second_entry).unwrap();
    let listings = vec![
        (root.join("repo"), ConfigListing(Vec::new())),
        (matched_entry.clone(), ConfigListing(Vec::new())),
        (second_entry.clone(), ConfigListing(Vec::new())),
    ];
    let matched_regions = vec![RegionArm {
        top: matched_entry.clone(),
        git_dir: git_dir.clone(),
        common_dir: common_dir.clone(),
        order: 1,
        worktree: matched_entry.clone(),
    }];
    let collected = collect_report_with(
        &git,
        &observed,
        GitPinTrust::Namespace,
        &discovery,
        &matched_regions,
        &listings,
        &stub_launch,
    )
    .unwrap();
    assert_eq!(collected.regions.len(), 3);
    assert_eq!(collected.regions[1].worktree, Some(matched_entry));
    assert_eq!(collected.regions[2].worktree, Some(second_entry));
}

#[test]
fn slice_b_report_worktree_decision_edges() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let git_dir = root.join("repo/.git");
    let common_dir = root.join("common");
    let hooks = common_dir.join("hooks");
    std::fs::create_dir_all(&git_dir).unwrap();
    std::fs::create_dir_all(&hooks).unwrap();

    // common_config_places_worktree: empty regions, CommandLine source, different File source.
    let common_cfg = CanonicalPath::of(&common_dir.join("config")).unwrap();
    let empty_report = GitReport::reported_only(BTreeSet::new());
    assert!(!common_config_places_worktree(&empty_report, &common_cfg).unwrap());

    let other_cfg = root.join("other.cfg");
    std::fs::write(&other_cfg, "").unwrap();
    let cfg_listing = ConfigListing(vec![
        ConfigEntry {
            source: ConfigSource::Report(ListedScope::Command, ConfigOrigin::CommandLine),
            key: b"core.worktree".to_vec(),
            value: ConfigValue::Explicit(b"/tmp/x".to_vec()),
        },
        ConfigEntry {
            source: ConfigSource::Report(
                ListedScope::Local,
                ConfigOrigin::File(SpelledPath::observed(&other_cfg)),
            ),
            key: b"core.worktree".to_vec(),
            value: ConfigValue::Explicit(b"/tmp/x".to_vec()),
        },
    ]);
    let report_no_match = GitReport::new(
        vec![RegionReport {
            entry: root.join("repo"),
            git_dir: git_dir.clone(),
            common_dir: common_dir.clone(),
            worktree: Some(root.join("repo")),
            hooks: hooks.clone(),
            config: cfg_listing,
            objects: CountObjects(Vec::new()),
        }],
        WorktreeList(Vec::new()),
        GlobalReport::Asked(Vec::new()),
    )
    .unwrap();
    assert!(!common_config_places_worktree(&report_no_match, &common_cfg).unwrap());
}

#[test]
fn slice_b_report_admin_and_decide_worktrees_edges() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let git_dir = root.join("repo/.git");
    let common_dir = root.join("common");
    let hooks = common_dir.join("hooks");
    std::fs::create_dir_all(&git_dir).unwrap();
    std::fs::create_dir_all(&hooks).unwrap();
    let report_no_match = GitReport::reported_only(BTreeSet::new());

    // admin_worktree_candidates & decide_worktrees:
    // - admin pointing to top/.git (worktree == top -> skipped)
    // - admin pointing to git_dir/sub/.git (in git_dirs or inside_checkout)
    // - admin pointing outside checkout (not inside_checkout)
    // - linked worktree with empty report.worktrees (main_entry == None)
    // - multiple candidates so decide_worktrees exercises sort_by comparator
    let top = root.join("top");
    let sub_wt = top.join("nested_wt");
    let outside_wt = root.join("outside_wt");
    std::fs::create_dir_all(&sub_wt).unwrap();
    std::fs::create_dir_all(&outside_wt).unwrap();

    let admin_top = root.join("admin_top");
    let admin_gitdir = root.join("admin_gitdir");
    let admin_in = root.join("admin_in");
    let admin_out = root.join("admin_out");
    for (adm, target) in [
        (&admin_top, top.join(".git")),
        (&admin_gitdir, git_dir.join(".git")),
        (&admin_in, sub_wt.join(".git")),
        (&admin_out, outside_wt.join(".git")),
    ] {
        std::fs::create_dir_all(adm).unwrap();
        std::fs::write(adm.join("gitdir"), format!("{}\n", target.display())).unwrap();
    }

    let mut observer = Observer::new(None);
    for adm in [&admin_top, &admin_gitdir, &admin_in, &admin_out] {
        observer.content_roots.push(ContentRoot {
            root: adm.clone(),
            spelled: adm.clone(),
            scope: Scope::Admin,
            owner: BudgetOwner::GitDir(adm.clone()),
            phase: 0,
            repository: 0,
            is_root_git: true,
        });
    }

    // Linked with empty worktrees -> main_entry is None, admin_in yields InCheckout.
    let linked_empty = named_worktrees(
        &observer,
        &[],
        &report_no_match,
        &top,
        &git_dir,
        &common_dir,
    )
    .unwrap();
    assert_eq!(linked_empty.len(), 1);

    // Now build a report with common config setting core.worktree AND main worktree in_scope & !bare
    // so decide_worktrees gets 3 candidates (InCheckout, MainUnnamed, MainConfig) and sorts them!
    let common_cfg_path = common_dir.join("config");
    std::fs::write(&common_cfg_path, "").unwrap();
    let multi_report = GitReport::new(
        vec![RegionReport {
            entry: top.clone(),
            git_dir: git_dir.clone(),
            common_dir: common_dir.clone(),
            worktree: Some(top.clone()),
            hooks: hooks.clone(),
            config: ConfigListing(vec![ConfigEntry {
                source: ConfigSource::Report(
                    ListedScope::Local,
                    ConfigOrigin::File(SpelledPath::observed(&common_cfg_path)),
                ),
                key: b"core.worktree".to_vec(),
                value: ConfigValue::Explicit(b"/tmp/wt".to_vec()),
            }]),
            objects: CountObjects(Vec::new()),
        }],
        WorktreeList(vec![Worktree {
            path: common_dir.clone(),
            bare: false,
        }]),
        GlobalReport::Asked(Vec::new()),
    )
    .unwrap();
    let regions = vec![RegionArm {
        top: top.clone(),
        git_dir: git_dir.clone(),
        common_dir: common_dir.clone(),
        order: 0,
        worktree: top.clone(),
    }];
    assert!(decide_worktrees(
        &observer,
        &regions,
        &multi_report,
        &top,
        &git_dir,
        &common_dir
    )
    .is_err());
}
