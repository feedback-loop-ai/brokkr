use clap::{CommandFactory, FromArgMatches, Parser};

use crate::{Cli, Cmd};

/// The verbs `command` lists in its help: clap's `help` and every hidden
/// verb are left out.
fn listed(command: &clap::Command) -> Vec<&str> {
    command
        .get_subcommands()
        .filter(|verb| !verb.is_hide_set() && verb.get_name() != "help")
        .map(clap::Command::get_name)
        .collect()
}

#[test]
fn the_help_lists_fourteen_roots_and_each_family_its_verbs() {
    let tree = Cli::command();
    // Decision 0113's twelve, decision 0119's `completions` beside
    // `doctor`, and decision 0116's `orders` beside `queue`.
    assert_eq!(
        listed(&tree),
        [
            "init",
            "run",
            "resume",
            "watch",
            "tui",
            "doctor",
            "completions",
            "runs",
            "journal",
            "library",
            "queue",
            "orders",
            "stats",
            "system"
        ]
    );
    let family = |name: &str| listed(tree.find_subcommand(name).unwrap()).join(" ");
    assert_eq!(
        family("runs"),
        "list inspect seats transcript compare replay rerun conclude operator muninn"
    );
    assert_eq!(
        family("journal"),
        "export import verify backup restore reindex migrate anchor keep-refs evidence"
    );
    assert_eq!(family("library"), "recipes agents compile");
    assert_eq!(
        family("queue"),
        "add list cooldowns judge move hold release repin drop merged dispatch sweep"
    );
    assert_eq!(family("orders"), "list show add edit rule");
    assert_eq!(family("stats"), "analytics graph costs ledger");
    assert_eq!(family("system"), "realms secrets host probe ui");
}

#[test]
fn the_engines_verbs_stay_at_the_root_hidden() {
    let tree = Cli::command();
    for name in ["driver", "hands", "bridge", "broker", "fake-driver"] {
        let verb = tree.find_subcommand(name).unwrap();
        assert!(verb.is_hide_set(), "{name} is hidden");
    }
    let driven = Cli::try_parse_from(["brokkr", "driver", "exec", "--", "true"]).unwrap();
    assert!(matches!(driven.command, Cmd::Driver(args) if args.kind == "exec"));
    let line = ["brokkr", "bridge", "--run", "r", "--looper-url", "http://x"];
    let bridged = Cli::try_parse_from(line).unwrap();
    assert!(matches!(bridged.command, Cmd::Bridge(args) if args.run == "r"));
}

#[test]
fn a_bare_runs_lists_runs_as_runs_list_does() {
    for line in [
        &["brokkr", "runs", "--json", "--limit", "2"][..],
        &["brokkr", "runs", "list", "--json", "--limit", "2"],
    ] {
        let parsed = Cli::try_parse_from(line).unwrap();
        assert!(
            matches!(parsed.command, Cmd::Runs(args) if args.read.json && args.limit == Some(2)),
            "{line:?}"
        );
    }
    // A flag of the bare listing is not also taken beside a verb.
    let both = Cli::try_parse_from(["brokkr", "runs", "--json", "inspect", "--run", "r"]);
    assert_eq!(
        both.err().map(|error| error.kind()),
        Some(clap::error::ErrorKind::ArgumentConflict)
    );
}

#[test]
fn a_bare_orders_lists_work_orders_as_orders_list_does() {
    use crate::{GroupedCmd, OrdersCmd};

    for line in [
        &["brokkr", "orders", "--json", "--db", "scratch.db"][..],
        &["brokkr", "orders", "list", "--json", "--db", "scratch.db"],
    ] {
        let parsed = Cli::try_parse_from(line).unwrap();
        assert!(
            matches!(
                parsed.command,
                Cmd::Grouped(GroupedCmd::Orders(OrdersCmd::List(args)))
                    if args.json && args.journal.db.as_deref() == Some(std::path::Path::new("scratch.db"))
            ),
            "{line:?}"
        );
    }
    let both = Cli::try_parse_from(["brokkr", "orders", "--json", "show", "WO-1"]);
    assert_eq!(
        both.err().map(|error| error.kind()),
        Some(clap::error::ErrorKind::ArgumentConflict)
    );
}

#[test]
fn a_family_verb_reaches_the_command_its_flat_one_did() {
    let parsed = |line: &[&str]| Cli::try_parse_from(line).unwrap().command;
    assert!(matches!(
        parsed(&["brokkr", "journal", "verify", "x.ndjson"]),
        Cmd::VerifyRun(args) if args.file.to_str() == Some("x.ndjson")
    ));
    assert!(matches!(
        parsed(&["brokkr", "runs", "inspect", "--run", "r", "--json"]),
        Cmd::Inspect(args) if args.run == "r" && args.read.json
    ));
    assert!(matches!(
        parsed(&["brokkr", "queue", "list"]),
        Cmd::Queue {
            command: crate::QueueCmd::List(_)
        }
    ));
}

#[test]
fn an_update_from_matches_reads_the_tree_again() {
    let matches = Cli::command()
        .try_get_matches_from(["brokkr", "system", "realms", "--json"])
        .unwrap();
    let mut cli = Cli::try_parse_from(["brokkr", "doctor"]).unwrap();
    cli.update_from_arg_matches(&matches).unwrap();
    assert!(matches!(cli.command, Cmd::Realms(args) if args.json));
}

/// Split a POSIX shell command line into words, handling whitespace, single
/// quotes `'...'`, and unquoted backslash escapes `\<ch>` (such as `\'` inside
/// POSIX `'\''` quoting) without external dependencies (#1461 L2).
fn split_posix_shell_words(input: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut in_single = false;
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                current.push(ch);
            }
            continue;
        }
        match ch {
            '\'' => {
                in_single = true;
                in_word = true;
            }
            '\\' => {
                let escaped = chars.next().expect("dangling backslash in shell command");
                current.push(escaped);
                in_word = true;
            }
            c if c.is_ascii_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            c => {
                current.push(c);
                in_word = true;
            }
        }
    }
    assert!(!in_single, "unterminated single quote in `{input}`");
    if in_word {
        words.push(current);
    }
    words
}

/// #1461 M4 & L2: the remedy printed by `SecretsStoreChanged` (and H2's
/// `LegacyRunWouldBindHost`) quotes paths as one POSIX shell word per argument
/// (including spaces and embedded single quotes) and parses with the real clap
/// parser to `brokkr resume --run <id> --secrets-file <exact path>`.
#[test]
fn secrets_store_changed_remedy_parses_to_resume_with_secrets_file() {
    use brokkr_runtime::launch::{LaunchError, SecretsPinError};
    use std::path::PathBuf;

    let run_id = "run-1461-m4";
    let now = PathBuf::from("/tmp/xdg/brokkr/secrets.env");

    for started in [
        PathBuf::from("/tmp/ws/.brokkr/state/secrets.env"),
        PathBuf::from("/tmp/my space dir/.brokkr/state/secrets.env"),
        PathBuf::from("/tmp/bob's space dir/.brokkr/state/secrets.env"),
    ] {
        for msg in [
            LaunchError::SecretsStoreChanged {
                run_id: run_id.into(),
                started: started.clone(),
                now: now.clone(),
            }
            .to_string(),
            LaunchError::SecretsPin(SecretsPinError::LegacyRunWouldBindHost {
                run_id: run_id.into(),
                host: now.clone(),
                workspace: started.clone(),
            })
            .to_string(),
        ] {
            let (_, rest) = msg
                .split_once('`')
                .expect("remedy must contain backticked command");
            let (cmd_line, _) = rest
                .split_once('`')
                .expect("remedy must close backticked command");
            let argv = split_posix_shell_words(cmd_line);
            let parsed = Cli::try_parse_from(&argv)
                .unwrap_or_else(|err| panic!("remedy `{cmd_line}` must parse in clap: {err}"));
            assert!(
                matches!(
                    parsed.command,
                    Cmd::Resume(ref args)
                        if args.run == run_id
                            && args.delivery.secrets_file.as_ref() == Some(&started)
                ),
                "remedy `{cmd_line}` parsed to unexpected command for {}",
                started.display()
            );
        }
    }
}

#[test]
fn driver_verb_parsing_delegates_to_canonical_decision_0009_parser() {
    use brokkr_protocol::adapter_data::DriverDispatch;
    use clap::error::ErrorKind;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let valid: &[&[&str]] = &[
        &["brokkr", "driver", "claude"],
        &["brokkr", "driver", "claude", "--"],
        &["brokkr", "driver", "claude", "--model", "opus"],
        &["brokkr", "driver", "claude", "--", "--model", "opus"],
        &["brokkr", "driver", "dsh", "--", "--", "--model", "p/m"],
        &["brokkr", "driver", "claude", "--help"],
        &["brokkr", "driver", "unknown", "--", "--flag"],
        &["brokkr", "driver", "unknown", "--flag"],
    ];
    for line in valid {
        let owned: Vec<String> = line.iter().map(|part| (*part).to_owned()).collect();
        let DriverDispatch::Driver { kind, tail } = DriverDispatch::parse(&owned) else {
            panic!("expected canonical driver dispatch for {line:?}");
        };
        let parsed = Cli::try_parse_from(*line).unwrap_or_else(|e| panic!("{line:?}: {e}"));
        match parsed.command {
            Cmd::Driver(args) => {
                assert_eq!(args.kind, kind, "{line:?}");
                assert_eq!(args.args, tail, "{line:?}");
            }
            _ => panic!("expected Cmd::Driver for {line:?}"),
        }
    }

    let refused: &[(&[&str], ErrorKind)] = &[
        // The #1481 divergence case: `--` before `<KIND>`.
        (
            &["brokkr", "driver", "--", "claude", "--model", "opus"],
            ErrorKind::InvalidValue,
        ),
        (
            &["brokkr", "driver", "--", "exec", "true"],
            ErrorKind::InvalidValue,
        ),
        (&["brokkr", "driver", "--"], ErrorKind::InvalidValue),
        (
            &["brokkr", "driver", "--foo", "claude"],
            ErrorKind::UnknownArgument,
        ),
        (&["brokkr", "driver", "-x"], ErrorKind::UnknownArgument),
        (&["brokkr", "driver", "-"], ErrorKind::UnknownArgument),
        (&["brokkr", "driver", ""], ErrorKind::InvalidValue),
        (&["brokkr", "driver"], ErrorKind::MissingRequiredArgument),
        (
            &["brokkr", "--", "driver", "claude"],
            ErrorKind::UnknownArgument,
        ),
    ];
    for (line, expected_kind) in refused {
        let owned: Vec<String> = line.iter().map(|part| (*part).to_owned()).collect();
        assert_eq!(
            DriverDispatch::parse(&owned),
            DriverDispatch::Raw,
            "{line:?}"
        );
        let err = Cli::try_parse_from(*line).err().expect("refused");
        assert_eq!(err.kind(), *expected_kind, "{line:?}: {err}");
        assert!(err.use_stderr(), "{line:?} must exit non-zero");
    }

    for help in [
        &["brokkr", "driver", "--help"][..],
        &["brokkr", "driver", "-h"],
        &["brokkr", "driver", "--help", "claude"],
    ] {
        let owned: Vec<String> = help.iter().map(|part| (*part).to_owned()).collect();
        assert_eq!(
            DriverDispatch::parse(&owned),
            DriverDispatch::Raw,
            "{help:?}"
        );
        let err = Cli::try_parse_from(help).err().expect("help");
        assert_eq!(err.kind(), ErrorKind::DisplayHelp, "{help:?}");
        assert!(!err.use_stderr(), "{help:?} exits 0");
    }

    for non_utf8 in [
        vec![
            OsString::from("brokkr"),
            OsString::from("driver"),
            OsString::from_vec(vec![0xff]),
        ],
        vec![
            OsString::from("brokkr"),
            OsString::from("driver"),
            OsString::from("exec"),
            OsString::from_vec(vec![0xff]),
        ],
    ] {
        let err = Cli::try_parse_from(non_utf8)
            .err()
            .expect("non-utf8 refused");
        assert_eq!(err.kind(), ErrorKind::InvalidUtf8);
        assert!(err.use_stderr());
    }
}

#[test]
fn driver_empty_kind_refusal_pins_exact_message() {
    use clap::error::ErrorKind;

    let empty_err = Cli::try_parse_from(["brokkr", "driver", ""])
        .err()
        .expect("empty kind refused");
    assert_eq!(empty_err.kind(), ErrorKind::InvalidValue);
    assert!(empty_err.use_stderr());
    assert!(
        empty_err.to_string().contains("<KIND> must not be empty"),
        "{empty_err}"
    );
}

#[test]
fn driver_refusal_escapes_control_and_format_characters_in_rejected_token() {
    use brokkr_protocol::adapter_data::DriverDispatch;
    use clap::error::ErrorKind;

    for (token, expected_escaped) in [
        ("--bad\rlabel", "--bad\\rlabel"),
        ("--bad\nfake", "--bad\\nfake"),
        ("--bad\x1b[31m", "--bad\\u{1b}[31m"),
        ("--bad\u{009b}31m", "--bad\\u{9b}31m"),
        ("--bad\u{202e}x", "--bad\\u{202e}x"),
        ("--bad'quote", "--bad\\'quote"),
    ] {
        let argv = vec!["brokkr".to_owned(), "driver".to_owned(), token.to_owned()];
        assert_eq!(
            DriverDispatch::parse(&argv),
            DriverDispatch::Raw,
            "{token:?}"
        );

        let err = Cli::try_parse_from(["brokkr", "driver", token])
            .err()
            .expect("hostile option token refused");
        assert_eq!(err.kind(), ErrorKind::UnknownArgument, "{token:?}: {err}");
        assert!(err.use_stderr(), "{token:?} must exit non-zero");

        let rendered = err.render().to_string();
        let error_line = rendered.lines().next().expect("clap error line");
        assert!(
            error_line.contains(&format!(
                "unexpected argument '{expected_escaped}' before <KIND>"
            )),
            "{token:?}: {rendered:?}"
        );
        assert!(
            !rendered.bytes().any(|b| b == b'\r' || b == 0x1b),
            "{token:?}: raw CR or ESC survived in {rendered:?}"
        );
        assert!(
            !rendered.chars().any(|c| (c.is_control() && c != '\n')
                || matches!(c, '\u{202e}' | '\u{061c}' | '\u{200b}')),
            "{token:?}: raw control or format char survived in {rendered:?}"
        );
    }
}

#[test]
fn cli_from_arg_matches_refuses_clap_driver_matches() {
    // Clap's matcher strips `--` before `<KIND>`, so `Cli::from_arg_matches`
    // must never reconstruct `Cmd::Driver` from clap matches.
    let matches = Cli::command()
        .try_get_matches_from(["brokkr", "driver", "--", "exec", "true"])
        .expect("clap's driver subcommand matches");
    let err = Cli::from_arg_matches(&matches)
        .err()
        .expect("Tree::from_arg_matches must refuse driver matches");
    assert!(err.use_stderr(), "{err}");
}
