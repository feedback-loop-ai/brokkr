use super::*;

fn operator_args(command: &str, findings: Vec<u64>, member: MemberRetryArgs) -> OperatorArgs {
    OperatorArgs {
        store: None,
        run: "unused".into(),
        command: command.into(),
        reason: "test".into(),
        findings,
        by_run: None,
        by_seq: None,
        by_realm: None,
        cause: None,
        by_ref: None,
        approval: Default::default(),
        journal: JournalArgs {
            realms: None,
            db: None,
        },
        member,
    }
}

#[test]
fn member_arguments_are_refused_before_the_existing_command_checks() {
    let retry = "--run, --reason, --realms, --db and --member, and with --member also --repo, --bundle, --recipe, --recipes-dir, --crew, --seat, --model and --secrets-file";
    assert_eq!(accepted_arguments("retry"), retry);
    let ending = "--run, --cause, --reason, --by-run, --by-realm, --by-ref, --realms and --db";
    assert_eq!(accepted_arguments("stop"), ending);
    assert_eq!(accepted_arguments("classify"), ending);
    assert_eq!(
        accepted_arguments("release"),
        "--run, --reason, --realms and --db"
    );
    for command in ["stop", "bogus", "acknowledge", "supersede"] {
        let args = MemberRetryArgs {
            member: vec!["x".into()],
            ..Default::default()
        };
        assert_eq!(
            validate(command, &args).unwrap_err().to_string(),
            "--member belongs to 'retry' alone"
        );
    }
    for (args, named) in [
        (
            MemberRetryArgs {
                repo: Some("repo".into()),
                delivery: DeliveryArgs {
                    recipe: Some("recipe".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
            "--repo, --recipe",
        ),
        (
            MemberRetryArgs {
                delivery: DeliveryArgs {
                    bundle: Some("bundle".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
            "--bundle",
        ),
    ] {
        assert_eq!(
            validate("retry", &args).unwrap_err().to_string(),
            format!("{named} belong to 'retry --member' alone")
        );
    }
    // `--secrets-file` is valid on any `runs operator` command for HTTP store tokens.
    let with_secrets = MemberRetryArgs {
        delivery: DeliveryArgs {
            secrets_file: Some("keys.env".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    validate("stop", &with_secrets).unwrap();
    validate("retry", &with_secrets).unwrap();
    let supersede_only = |command: &str, takes: &str| {
        format!("--findings, --by-run, --by-seq and --by-realm belong to 'supersede'; '{command}' takes {takes}")
    };
    for (command, members, expected) in [
        ("retry", vec![], supersede_only("retry", retry)),
        ("retry", vec!["x".into()], supersede_only("retry", retry)),
        (
            "stop",
            vec![],
            format!("--findings and --by-seq belong to 'supersede'; 'stop' takes {ending}"),
        ),
    ] {
        let args = operator_args(
            command,
            vec![1],
            MemberRetryArgs {
                member: members,
                ..Default::default()
            },
        );
        assert_eq!(
            operator(Path::new("."), args).unwrap_err().to_string(),
            expected
        );
    }
}

#[test]
fn operator_verbs_refuse_model_crew_and_seat_without_member() {
    for (delivery, named) in [
        (
            DeliveryArgs {
                model: vec!["implement=sonnet".into()],
                ..Default::default()
            },
            "--model",
        ),
        (
            DeliveryArgs {
                crew: Some("fast".into()),
                seat: vec!["implement=worker".into()],
                model: vec!["review=fable".into()],
                ..Default::default()
            },
            "--crew, --seat, --model",
        ),
    ] {
        let args = MemberRetryArgs {
            delivery,
            ..Default::default()
        };
        for cmd in ["retry", "stop"] {
            assert_eq!(
                validate(cmd, &args).unwrap_err().to_string(),
                format!("{named} belong to 'retry --member' alone")
            );
        }
    }
    let with_member_and_model = MemberRetryArgs {
        member: vec!["x".into()],
        delivery: DeliveryArgs {
            model: vec!["implement=sonnet".into()],
            ..Default::default()
        },
        ..Default::default()
    };
    validate("retry", &with_member_and_model).unwrap();
    let stop_with_model = operator_args(
        "stop",
        vec![],
        MemberRetryArgs {
            delivery: DeliveryArgs {
                model: vec!["implement=sonnet".into()],
                ..Default::default()
            },
            ..Default::default()
        },
    );
    assert_eq!(
        operator(Path::new("."), stop_with_model)
            .unwrap_err()
            .to_string(),
        "--model belong to 'retry --member' alone"
    );
}

#[test]
fn the_member_form_operates_the_folder_root_from_a_subdirectory_unless_repo_is_typed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for entry in [".git", ".brokkr", "nested/deeper"] {
        std::fs::create_dir_all(root.join(entry)).unwrap();
    }
    let layout = Layout::discover(&root.join("nested/deeper")).unwrap();
    let journal = (root.join("forge.db"), true);
    let request = |repo: Option<PathBuf>| {
        let delivery = DeliveryArgs {
            bundle: Some("bundle".into()),
            ..Default::default()
        };
        super::request(&layout, delivery, journal.clone(), repo).unwrap()
    };
    assert_eq!(request(None).repo, Some(root.clone()));
    assert_eq!(
        request(Some("elsewhere".into())).repo,
        Some(root.join("nested/deeper/elsewhere"))
    );
}
