//! Unit tests closing exact line, branch, and function coverage for
//! `config_record` submodules.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::super::answers::{ConfigListing, ConfigOrigin, ConfigSource, ConfigValue, ListedScope};
use super::super::ask::Step2Answers;
use super::super::corpus::{Layout, Ordinary};
use super::super::direction::budget::{
    BudgetOwner, Budgets, DIRECTION_ENTRY_LIMIT, DIRECTION_FILE_BYTE_LIMIT,
    DIRECTION_TOTAL_BYTE_LIMIT,
};
use super::super::env::{GitEnvironment, ObservedEnv};
use super::super::refusal::{RouteCause, RouteOrigin};
use super::super::route::SpelledPath;
use super::super::{GitPinError, GitPinTrust};
use super::command::command_scope_keys;
use super::hooks::{decide_hooks, HookOutcome};
use super::locations::{expand_value, global_locations};
use super::pending::PendingBudget;
use super::{discover, ConfigReader, Discovery, DiscoveryInputs, ExternalKind, RegionSeed};

fn git_env_with(pairs: &[(&str, &str)], no_system: bool) -> GitEnvironment {
    let mut f = Layout::Ordinary(Ordinary::Plain).build();
    f.env = pairs
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect();
    if no_system {
        f.env
            .entry(OsString::from("GIT_CONFIG_NOSYSTEM"))
            .or_insert_with(|| OsString::from("1"));
    }
    GitEnvironment::from(&f)
}

fn git_env_exact(pairs: &[(&str, &str)]) -> GitEnvironment {
    git_env_with(pairs, false)
}

fn git_env(pairs: &[(&str, &str)]) -> GitEnvironment {
    git_env_with(pairs, true)
}

fn init_temp_repo() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let status = std::process::Command::new("git")
        .args(["init", "--template=", "-b", "main"])
        .current_dir(&repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", dir.path())
        .status()
        .unwrap();
    assert!(status.success());
    (dir, repo)
}

#[test]
fn locations_expand_and_global_edge_cases() {
    let empty_env = git_env_exact(&[]);
    let observed_empty = ObservedEnv::judge(&empty_env.inherited).unwrap();
    assert_eq!(expand_value(&observed_empty, b"~/cfg"), None);
    assert_eq!(expand_value(&observed_empty, b"~other/cfg"), None);
    assert_eq!(expand_value(&observed_empty, b"%(prefix)/cfg"), None);
    assert_eq!(
        expand_value(&observed_empty, b"/abs/cfg"),
        Some(PathBuf::from("/abs/cfg"))
    );
    assert_eq!(
        expand_value(&observed_empty, b"rel/cfg"),
        Some(PathBuf::from("rel/cfg"))
    );
    assert!(global_locations(&observed_empty).is_empty());

    let home_set = git_env_exact(&[("HOME", "/home/u")]);
    let observed_home = ObservedEnv::judge(&home_set.inherited).unwrap();
    assert_eq!(
        expand_value(&observed_home, b"~/cfg"),
        Some(PathBuf::from("/home/u/cfg"))
    );

    let empty_home = git_env_exact(&[("HOME", "")]);
    let observed_empty_home = ObservedEnv::judge(&empty_home.inherited).unwrap();
    assert_eq!(
        global_locations(&observed_empty_home),
        vec![
            PathBuf::from("/.config/git/config"),
            PathBuf::from("/.gitconfig"),
        ]
    );

    let xdg_only = git_env_exact(&[("XDG_CONFIG_HOME", "/xdg")]);
    let observed_xdg = ObservedEnv::judge(&xdg_only.inherited).unwrap();
    assert_eq!(
        global_locations(&observed_xdg),
        vec![PathBuf::from("/xdg/git/config")]
    );

    assert_eq!(
        global_locations(&observed_home),
        vec![
            PathBuf::from("/home/u/.config/git/config"),
            PathBuf::from("/home/u/.gitconfig"),
        ]
    );
    let home_and_xdg = git_env_exact(&[("HOME", "/home/u"), ("XDG_CONFIG_HOME", "/xdg")]);
    let obs_home_xdg = ObservedEnv::judge(&home_and_xdg.inherited).unwrap();
    assert_eq!(
        global_locations(&obs_home_xdg),
        vec![
            PathBuf::from("/xdg/git/config"),
            PathBuf::from("/home/u/.gitconfig"),
        ]
    );
    let global_set = git_env_exact(&[("GIT_CONFIG_GLOBAL", "/g/cfg")]);
    let obs_global = ObservedEnv::judge(&global_set.inherited).unwrap();
    assert_eq!(global_locations(&obs_global), vec![PathBuf::from("/g/cfg")]);
    let global_empty = git_env_exact(&[("GIT_CONFIG_GLOBAL", "")]);
    let obs_global_empty = ObservedEnv::judge(&global_empty.inherited).unwrap();
    assert!(global_locations(&obs_global_empty).is_empty());
    let sys_set = git_env_exact(&[("GIT_CONFIG_SYSTEM", "/sys/cfg")]);
    let obs_sys = ObservedEnv::judge(&sys_set.inherited).unwrap();
    assert_eq!(
        super::locations::system_location(&obs_sys),
        Some(PathBuf::from("/sys/cfg"))
    );
}

fn expect_target(out: &[HookOutcome]) -> &super::ExternalDir {
    match &out[0] {
        HookOutcome::Target(dir) => dir,
        HookOutcome::Refuse(cause) => panic!("unexpected refusal: {cause:?}"),
    }
}

fn path_bytes(path: &Path) -> Vec<u8> {
    path.to_string_lossy().into_owned().into_bytes()
}

fn row(key: &[u8], val: &[u8]) -> (Vec<u8>, ConfigValue) {
    (key.to_vec(), ConfigValue::Explicit(val.to_vec()))
}

#[test]
fn hooks_route_content_and_value_variants() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = root.join("repo");
    let git_dir = repo.join(".git/worktrees/wt");
    let common_dir = repo.join(".git");
    let held_mod = root.join("held/mod");
    std::fs::create_dir_all(git_dir.join("hooks")).unwrap();
    std::fs::create_dir_all(common_dir.join("hooks")).unwrap();
    std::fs::create_dir_all(held_mod.join("hooks")).unwrap();

    let empty_env = git_env_exact(&[]);
    let observed_empty = ObservedEnv::judge(&empty_env.inherited).unwrap();
    let home_env = git_env_exact(&[("HOME", "/home/u")]);
    let observed_home = ObservedEnv::judge(&home_env.inherited).unwrap();

    let region = RegionSeed {
        top: repo.clone(),
        git_dir: git_dir.clone(),
        common_dir: common_dir.clone(),
        order: 1,
    };
    let held = vec![held_mod.clone()];
    let regions = vec![region.clone()];

    let out = decide_hooks(
        &BTreeSet::new(),
        &ConfigValue::Explicit(path_bytes(&git_dir.join("hooks"))),
        &observed_empty,
        &regions,
        &held,
    );
    let d = expect_target(&out);
    assert_eq!(d.route_owner, BudgetOwner::SharedConfig);
    assert_eq!(d.content_owner, BudgetOwner::GitDir(region.git_dir.clone()));
    assert_eq!(d.phase, 1);

    let out_common = decide_hooks(
        &BTreeSet::from([ConfigReader::Region(region.top.clone())]),
        &ConfigValue::Explicit(path_bytes(&common_dir.join("hooks"))),
        &observed_empty,
        &regions,
        &held,
    );
    let d = expect_target(&out_common);
    assert_eq!(d.route_owner, BudgetOwner::Repository(region.top.clone()));
    assert_eq!(d.content_owner, BudgetOwner::GitDir(region.git_dir.clone()));
    assert_eq!((d.phase, d.repository), (0, 1));

    let held_hooks = path_bytes(&held_mod.join("hooks"));
    let out_held = decide_hooks(
        &BTreeSet::from([
            ConfigReader::Held(held[0].clone()),
            ConfigReader::Held(root.join("held/zzz")),
            ConfigReader::Region(region.top.clone()),
            ConfigReader::Region(root.join("repo-zzz")),
        ]),
        &ConfigValue::Explicit(held_hooks.clone()),
        &observed_empty,
        &regions,
        &held,
    );
    let d = expect_target(&out_held);
    assert_eq!(d.route_owner, BudgetOwner::Repository(held[0].clone()));
    assert_eq!(d.content_owner, BudgetOwner::GitDir(held[0].clone()));

    let out_shared = decide_hooks(
        &BTreeSet::from([ConfigReader::Shared]),
        &ConfigValue::Explicit(held_hooks),
        &observed_empty,
        &regions,
        &held,
    );
    assert_eq!(
        expect_target(&out_shared).route_owner,
        BudgetOwner::SharedConfig
    );

    assert_hooks_refusal_and_relative_variants(
        &region,
        &regions,
        &held,
        &observed_empty,
        &observed_home,
    );
}

fn assert_hooks_refusal_and_relative_variants(
    region: &RegionSeed,
    regions: &[RegionSeed],
    held: &[PathBuf],
    observed_empty: &ObservedEnv<'_>,
    observed_home: &ObservedEnv<'_>,
) {
    let region_readers = BTreeSet::from([ConfigReader::Region(region.top.clone())]);
    let refusals = [
        (ConfigValue::Bare, RouteCause::EmptyHooksPath),
        (
            ConfigValue::Explicit(Vec::new()),
            RouteCause::EmptyHooksPath,
        ),
        (
            ConfigValue::Explicit(b":(optional)/h".to_vec()),
            RouteCause::OptionalPath,
        ),
        (
            ConfigValue::Explicit(b"~user/h".to_vec()),
            RouteCause::UnsupportedForm,
        ),
        (
            ConfigValue::Explicit(b"%(prefix)/h".to_vec()),
            RouteCause::UnsupportedForm,
        ),
        (
            ConfigValue::Explicit(b"~/h".to_vec()),
            RouteCause::UnsupportedForm,
        ),
    ];
    for (value, expected) in refusals {
        let out = decide_hooks(&region_readers, &value, observed_empty, regions, held);
        assert!(matches!(&out[0], HookOutcome::Refuse(cause) if *cause == expected));
    }
    let home_val = ConfigValue::Explicit(b"~/h".to_vec());
    assert!(matches!(
        decide_hooks(&region_readers, &home_val, observed_home, regions, held)[0],
        HookOutcome::Target(_)
    ));
    let rel = ConfigValue::Explicit(b"rel/h".to_vec());
    let shared = BTreeSet::from([ConfigReader::Shared]);
    assert!(matches!(
        decide_hooks(&shared, &rel, observed_empty, regions, held)[0],
        HookOutcome::Refuse(RouteCause::RelativeHooksPath)
    ));
    assert!(matches!(
        decide_hooks(&region_readers, &rel, observed_empty, regions, held)[0],
        HookOutcome::Target(_)
    ));
}

#[test]
fn pending_budget_limits_and_refresh() {
    let definite = BTreeSet::from([PathBuf::from("/def")]);
    let owner = BTreeSet::from([BudgetOwner::SharedConfig]);
    let mut pending = PendingBudget::new(definite, Budgets::default());

    // Empty check is Ok.
    assert!(pending.check().is_ok());

    // Definite path is skipped.
    assert!(pending.is_definite(Path::new("/def")));
    pending
        .add_record(
            PathBuf::from("/def"),
            DIRECTION_FILE_BYTE_LIMIT + 1,
            owner.clone(),
        )
        .unwrap();

    // Single file exceeding limit is rejected.
    let err = pending
        .add_record(
            PathBuf::from("/too-big"),
            DIRECTION_FILE_BYTE_LIMIT + 1,
            owner.clone(),
        )
        .unwrap_err();
    assert!(matches!(err, GitPinError::DirectionEntryTooLarge { .. }));

    // Refresh route with both present and absent paths, plus present and absent listing.
    pending
        .add_record(PathBuf::from("/a"), 10, owner.clone())
        .unwrap();
    pending
        .add_record(PathBuf::from("/a"), 20, owner.clone())
        .unwrap();
    pending.add_listing((PathBuf::from("/a"), PathBuf::from("/")), owner.clone());
    pending.refresh_route(
        &[PathBuf::from("/a"), PathBuf::from("/absent")],
        Path::new("/a"),
        Path::new("/"),
        &owner,
        &owner,
    );
    pending.refresh_route(
        &[PathBuf::from("/absent")],
        Path::new("/none"),
        Path::new("/"),
        &owner,
        &owner,
    );
    assert!(pending.check().is_ok());

    // Total bytes exceeding DIRECTION_TOTAL_BYTE_LIMIT.
    let mut bytes_pending = PendingBudget::new(BTreeSet::new(), Budgets::default());
    let per_file = DIRECTION_FILE_BYTE_LIMIT;
    let count = (DIRECTION_TOTAL_BYTE_LIMIT / per_file) + 1;
    for i in 0..count {
        bytes_pending
            .add_record(PathBuf::from(format!("/f{i}")), per_file, owner.clone())
            .unwrap();
    }
    assert!(matches!(
        bytes_pending.check(),
        Err(GitPinError::DirectionManifestBytesTooLarge { .. })
    ));

    // Entry count exceeding DIRECTION_ENTRY_LIMIT via records.
    let mut rec_pending = PendingBudget::new(BTreeSet::new(), Budgets::default());
    for i in 0..=DIRECTION_ENTRY_LIMIT {
        rec_pending
            .add_record(PathBuf::from(format!("/r{i}")), 1, owner.clone())
            .unwrap();
    }
    assert!(matches!(
        rec_pending.check(),
        Err(GitPinError::DirectionManifestTooLarge { .. })
    ));

    // Entry count exceeding DIRECTION_ENTRY_LIMIT via listings.
    let mut list_pending = PendingBudget::new(BTreeSet::new(), Budgets::default());
    for i in 0..=DIRECTION_ENTRY_LIMIT {
        list_pending.add_listing(
            (PathBuf::from(format!("/l{i}")), PathBuf::from("/")),
            owner.clone(),
        );
    }
    assert!(matches!(
        list_pending.check(),
        Err(GitPinError::DirectionManifestTooLarge { .. })
    ));
}

#[test]
fn command_scope_all_branches_and_seed_listings() {
    let (_dir, repo) = init_temp_repo();

    // command_scope_keys with missing key index.
    let partial_env = git_env_exact(&[("GIT_CONFIG_COUNT", "2"), ("GIT_CONFIG_KEY_0", "a.b")]);
    let observed_partial = ObservedEnv::judge(&partial_env.inherited).unwrap();
    assert_eq!(
        command_scope_keys(&observed_partial),
        vec![("GIT_CONFIG_KEY_0".to_string(), b"a.b".to_vec())]
    );

    // Unmatched command key -> unmatched_command().
    let git_mismatch = git_env(&[("GIT_CONFIG_COUNT", "1"), ("GIT_CONFIG_KEY_0", "a.b")]);
    let obs_mismatch = ObservedEnv::judge(&git_mismatch.inherited).unwrap();
    let mut disc_mismatch =
        Discovery::new_for_test(&git_mismatch, &obs_mismatch, repo.clone(), vec![], vec![]);
    disc_mismatch.command_rows = vec![(b"other.key".to_vec(), ConfigValue::Bare)];
    assert!(disc_mismatch.add_command_scope().is_err());

    // origin_path absolute vs relative.
    assert_eq!(
        disc_mismatch.origin_path(Path::new("/base"), Path::new("/abs")),
        PathBuf::from("/abs")
    );
    assert_eq!(
        disc_mismatch.origin_path(Path::new("/base"), Path::new("rel")),
        PathBuf::from("/base/rel")
    );

    // seed_listings with empty regions and cached_report: None.
    let git_plain = git_env(&[]);
    let obs_plain = ObservedEnv::judge(&git_plain.inherited).unwrap();
    let mut disc_empty_regions =
        Discovery::new_for_test(&git_plain, &obs_plain, repo.clone(), vec![], vec![]);
    disc_empty_regions.seed_listings().unwrap();
    assert_eq!(disc_empty_regions.plan.region_listings.len(), 1);

    // seed_listings with two regions and synthetic cached report exercising all row arms.
    let synthetic = ConfigListing(vec![
        super::super::answers::ConfigEntry {
            source: ConfigSource::Report(ListedScope::Command, ConfigOrigin::CommandLine),
            key: b"user.name".to_vec(),
            value: ConfigValue::Explicit(b"a".to_vec()),
        },
        super::super::answers::ConfigEntry {
            source: ConfigSource::Report(ListedScope::Global, ConfigOrigin::CommandLine),
            key: b"user.email".to_vec(),
            value: ConfigValue::Explicit(b"b".to_vec()),
        },
        super::super::answers::ConfigEntry {
            source: ConfigSource::Report(
                ListedScope::Worktree,
                ConfigOrigin::File(SpelledPath::observed(Path::new(".git/config.worktree"))),
            ),
            key: b"a.b".to_vec(),
            value: ConfigValue::Bare,
        },
        super::super::answers::ConfigEntry {
            source: ConfigSource::Report(
                ListedScope::Global,
                ConfigOrigin::File(SpelledPath::observed(&repo.join(".git/config"))),
            ),
            key: b"a.c".to_vec(),
            value: ConfigValue::Bare,
        },
        super::super::answers::ConfigEntry {
            source: ConfigSource::Report(
                ListedScope::System,
                ConfigOrigin::File(SpelledPath::observed(Path::new("relative-sys"))),
            ),
            key: b"a.d".to_vec(),
            value: ConfigValue::Bare,
        },
    ]);
    let region0 = RegionSeed {
        top: repo.clone(),
        git_dir: repo.join(".git"),
        common_dir: repo.join(".git"),
        order: 0,
    };
    let region1 = RegionSeed {
        top: repo.clone(),
        git_dir: repo.join(".git"),
        common_dir: repo.join(".git"),
        order: 1,
    };
    let mut disc_seed = Discovery::new_for_test(
        &git_plain,
        &obs_plain,
        repo.clone(),
        vec![region0, region1],
        vec![],
    );
    disc_seed.cached_report = Some((repo.clone(), synthetic));
    disc_seed.seed_listings().unwrap();
    assert_eq!(disc_seed.command_rows.len(), 1);
    assert_eq!(disc_seed.plan.worktree_enabled.len(), 1);

    // seed_listings when cached_report entry does not match entry_dir.
    let mut disc_cache_miss =
        Discovery::new_for_test(&git_plain, &obs_plain, repo.clone(), vec![], vec![]);
    disc_cache_miss.cached_report =
        Some((PathBuf::from("/other-entry"), ConfigListing(Vec::new())));
    disc_cache_miss.seed_listings().unwrap();
    assert_eq!(disc_cache_miss.plan.region_listings.len(), 1);
}

#[test]
fn command_scope_include_hooks_and_template_variants() {
    let (_dir, repo) = init_temp_repo();
    let git_plain = git_env(&[]);
    let obs_plain = ObservedEnv::judge(&git_plain.inherited).unwrap();

    let mut disc_no_home =
        Discovery::new_for_test(&git_plain, &obs_plain, repo.clone(), vec![], vec![]);
    disc_no_home.command_rows = vec![
        (b"include.path".to_vec(), ConfigValue::Bare),
        row(b"include.path", b""),
        row(b"include.path", b"~u/a"),
        row(b"include.path", b"%(prefix)/a"),
        row(b"include.path", b"~/a"),
        row(b"include.path", b"rel/a"),
        row(b"include.path", &path_bytes(&repo.join("inc.cfg"))),
        (b"core.hookspath".to_vec(), ConfigValue::Bare),
        row(b"core.hookspath", b""),
        row(b"core.hookspath", b":(optional)/h"),
        row(b"core.hookspath", b"~u/h"),
        row(b"core.hookspath", b"%(prefix)/h"),
        row(b"core.hookspath", b"~/h"),
        row(b"core.hookspath", b"rel/h"),
        row(b"core.hookspath", &path_bytes(&repo.join("hooks"))),
        (b"init.templatedir".to_vec(), ConfigValue::Bare),
        row(b"init.templatedir", b""),
        row(b"init.templatedir", b":(optional)/t"),
        row(b"init.templatedir", b"~u/t"),
        row(b"init.templatedir", b"%(prefix)/t"),
        row(b"init.templatedir", b"~/t"),
        row(b"init.templatedir", b"rel/t"),
        row(b"init.templatedir", &path_bytes(&repo.join("tpl"))),
        row(b"user.name", b"x"),
    ];
    disc_no_home.add_command_scope().unwrap();
    assert!(disc_no_home
        .plan
        .external_dirs
        .iter()
        .any(|d| d.kind == ExternalKind::Hooks));
    assert!(disc_no_home
        .plan
        .external_dirs
        .iter()
        .any(|d| d.kind == ExternalKind::Template));
    assert!(disc_no_home.plan.unsupported.iter().any(|u| matches!(
        u.origin,
        RouteOrigin::Command(_)
    ) && u.cause
        == RouteCause::RelativeTemplate));

    let home_str = repo.to_string_lossy().into_owned();
    let git_home = git_env(&[("HOME", &home_str)]);
    let obs_home = ObservedEnv::judge(&git_home.inherited).unwrap();
    let mut disc_home = Discovery::new_for_test(&git_home, &obs_home, repo.clone(), vec![], vec![]);
    disc_home.command_rows = vec![
        row(b"include.path", b"~/inc"),
        row(b"core.hookspath", b"~/hooks"),
        row(b"init.templatedir", b"~/tpl"),
    ];
    disc_home.add_command_scope().unwrap();
    assert_eq!(disc_home.plan.external_dirs.len(), 2);
}

#[test]
fn discovery_edge_cases_and_held_worktree_config() {
    let (dir, repo) = init_temp_repo();
    let root = dir.path().canonicalize().unwrap();
    let git_plain = git_env(&[]);
    let obs_plain = ObservedEnv::judge(&git_plain.inherited).unwrap();

    // Missing git_dir in region exercises unwrap_or_else in process_worktree.
    let missing_git_dir = root.join("nonexistent-gitdir");
    let region_missing = RegionSeed {
        top: root.join("wt-top"),
        git_dir: missing_git_dir.clone(),
        common_dir: root.join("common-dir"),
        order: 0,
    };
    let mut disc = Discovery::new_for_test(
        &git_plain,
        &obs_plain,
        repo.clone(),
        vec![region_missing.clone()],
        vec![],
    );

    // possible_owners with Template reader whose root does NOT contain canonical,
    // and with a Region reader not present in self.regions.
    let tpl_readers = BTreeSet::from([
        ConfigReader::Template(root.join("tpl-root")),
        ConfigReader::Region(root.join("unknown-top")),
    ]);
    let owners = disc.possible_owners(&tpl_readers, &root.join("outside"), false);
    assert!(!owners
        .iter()
        .any(|o| matches!(o, BudgetOwner::HooksOrTemplate(_))));

    // include_target edge cases: %(prefix) and ~/ without HOME.
    let cfg_path = repo.join(".git/config");
    assert_eq!(
        disc.include_target(
            &cfg_path,
            &BTreeSet::from([ConfigReader::Shared]),
            &ConfigValue::Explicit(b"%(prefix)/x".to_vec())
        )
        .unwrap(),
        None
    );
    assert_eq!(
        disc.include_target(
            &cfg_path,
            &BTreeSet::from([ConfigReader::Shared]),
            &ConfigValue::Explicit(b"~/x".to_vec())
        )
        .unwrap(),
        None
    );

    // template_value edge cases: ~user, %(prefix), and ~/ without HOME.
    disc.template_value(&cfg_path, b"~user/t").unwrap();
    disc.template_value(&cfg_path, b"%(prefix)/t").unwrap();
    disc.template_value(&cfg_path, b"~/t").unwrap();

    // process_worktree edge cases: Bare, empty, unknown region, own_git_config match, non-match.
    let reg_readers = BTreeSet::from([ConfigReader::Region(region_missing.top.clone())]);
    disc.process_worktree(&cfg_path, &reg_readers, &ConfigValue::Bare)
        .unwrap();
    disc.process_worktree(&cfg_path, &reg_readers, &ConfigValue::Explicit(Vec::new()))
        .unwrap();
    let unknown_readers = BTreeSet::from([ConfigReader::Region(root.join("unknown-top"))]);
    disc.process_worktree(
        &cfg_path,
        &unknown_readers,
        &ConfigValue::Explicit(b"/wt".to_vec()),
    )
    .unwrap();
    let own_git_cfg = super::super::route::canonical_entry(&missing_git_dir.join("config"));
    disc.process_worktree(
        &own_git_cfg,
        &reg_readers,
        &ConfigValue::Explicit(b"/wt".to_vec()),
    )
    .unwrap();
    assert_eq!(disc.plan.routes.len(), 1);
    disc.process_worktree(
        &root.join("other/config"),
        &reg_readers,
        &ConfigValue::Explicit(b"/wt".to_vec()),
    )
    .unwrap();
    assert_eq!(disc.plan.routes.len(), 1);

    // discover() with a held module containing config.worktree.
    let held_mod = root.join("held-mod");
    std::fs::create_dir_all(&held_mod).unwrap();
    std::fs::write(held_mod.join("config"), "[core]\n\tbare = false\n").unwrap();
    std::fs::write(held_mod.join("config.worktree"), "[user]\n\tname = wt\n").unwrap();
    let step2 = Step2Answers {
        entry: repo.clone(),
        report: ConfigListing(Vec::new()),
        own: None,
    };
    let plan = discover(DiscoveryInputs {
        git: &git_plain,
        trust: GitPinTrust::Namespace,
        entry: &repo,
        regions: &[],
        held: std::slice::from_ref(&held_mod),
        definite: &BTreeSet::new(),
        budgets: &Budgets::default(),
        step2: &step2,
    })
    .unwrap();
    assert!(plan
        .routes
        .iter()
        .any(|r| r.spelling == held_mod.join("config.worktree")));
}
