use std::path::{Path, PathBuf};

use brokkr_runtime::admission::HostError;

use super::seeded;

/// Ask E's seed never refuses `init`: a host file that cannot be placed,
/// or that its seed cannot write, is a note naming why (1193c's review,
/// finding 3).
#[test]
fn seeding_a_host_file_never_refuses_init() {
    let named = |file: &Path| Ok(vec![file.display().to_string()]);
    let placed = seeded(Ok(PathBuf::from("/h/host.json")), named);
    assert_eq!(placed, ["/h/host.json"]);
    let unplaced = seeded(Err(HostError::Unplaced), named);
    assert_eq!(unplaced.len(), 1, "{unplaced:?}");
    assert!(
        unplaced[0].starts_with("No host file was seeded: no host configuration can be found"),
        "{unplaced:?}"
    );
    let failed = seeded(Ok(PathBuf::from("/h/host.json")), |_| {
        Err(anyhow::anyhow!("denied"))
    });
    assert_eq!(
        failed,
        [
            "No host file was seeded: denied. The .brokkr folder is written; declare a host file \
          by hand (contracts/host.v5.schema.json)."
        ]
    );
}

/// #1461: `--host` conflicts with `--secrets-file` on every `system secrets` verb.
#[test]
fn secrets_host_conflicts_with_secrets_file_in_clap() {
    use clap::Parser;
    for argv in [
        &[
            "brokkr",
            "system",
            "secrets",
            "set",
            "NAME",
            "--host",
            "--secrets-file",
            "x.env",
        ][..],
        &[
            "brokkr",
            "system",
            "secrets",
            "list",
            "--host",
            "--secrets-file",
            "x.env",
        ][..],
        &[
            "brokkr",
            "system",
            "secrets",
            "remove",
            "NAME",
            "--host",
            "--secrets-file",
            "x.env",
        ][..],
    ] {
        let err = crate::Cli::try_parse_from(argv)
            .err()
            .expect("must conflict");
        assert_eq!(
            err.kind(),
            clap::error::ErrorKind::ArgumentConflict,
            "{argv:?}: {err}"
        );
        let msg = err.to_string();
        assert!(
            msg.contains("--host") && msg.contains("--secrets-file"),
            "{argv:?}: {msg}"
        );
    }
}

/// #1461 ruling A: `ensure_host_dir` creates missing directories with mode 0700
/// and never alters the mode of directories that already exist.
#[test]
fn ensure_host_dir_creates_missing_0700_and_keeps_existing_modes() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();

    // Pre-existing parent with mode 0755; missing child brokkr/.
    let config = dir.path().join("cfg");
    std::fs::create_dir(&config).unwrap();
    std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o755)).unwrap();
    let store = config.join("brokkr/secrets.env");
    super::ensure_host_dir(&store).unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&config), 0o755, "existing parent mode must not change");
    assert_eq!(
        mode(&config.join("brokkr")),
        0o700,
        "created dir must be 0700"
    );

    // Pre-existing brokkr/ with mode 0755 stays 0755.
    let existing = dir.path().join("existing/brokkr");
    std::fs::create_dir_all(&existing).unwrap();
    std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o755)).unwrap();
    super::ensure_host_dir(&existing.join("secrets.env")).unwrap();
    assert_eq!(
        mode(&existing),
        0o755,
        "existing brokkr/ mode must not change"
    );
}

/// #1461r4 C3: `ensure_host_dir` returns `Ok(())` without creating anything
/// when given a store path with an empty parent (a bare file name) or no
/// parent (`/` or empty path).
#[test]
fn ensure_host_dir_is_noop_when_store_has_no_or_empty_parent() {
    for store in [Path::new("secrets.env"), Path::new("/"), Path::new("")] {
        super::ensure_host_dir(store)
            .unwrap_or_else(|err| panic!("expected Ok(()) for {}: {err}", store.display()));
    }
}

/// Helper: parse a `brokkr driver ...` argv through `Cli` and pass it to
/// `resolve_driver`.
fn parse_and_resolve_driver(
    line: &[&str],
) -> anyhow::Result<(brokkr_drivers::adapters::AdapterKind, Vec<String>)> {
    use clap::Parser;
    let parsed = crate::Cli::try_parse_from(line).expect("parses as driver");
    let crate::Cmd::Driver { args, argv } = parsed.command else {
        panic!("expected Cmd::Driver for {line:?}");
    };
    super::resolve_driver(args, &argv)
}

const ALL_DRIVER_KINDS: [(&str, brokkr_drivers::adapters::AdapterKind); 8] = [
    ("claude", brokkr_drivers::adapters::AdapterKind::Claude),
    (
        "lanetally",
        brokkr_drivers::adapters::AdapterKind::Lanetally,
    ),
    ("codex", brokkr_drivers::adapters::AdapterKind::Codex),
    ("dsh", brokkr_drivers::adapters::AdapterKind::Dsh),
    ("qoder", brokkr_drivers::adapters::AdapterKind::Qoder),
    ("agy", brokkr_drivers::adapters::AdapterKind::Agy),
    ("exec", brokkr_drivers::adapters::AdapterKind::Exec),
    ("pi", brokkr_drivers::adapters::AdapterKind::Pi),
];

/// #1481 (D1, D4): for every admitted spelling across all seven built-in
/// drivers, `resolve_driver` returns the exact `(kind, tail)` that
/// `brokkr_runtime::argv::driver_dispatch` computes.
#[test]
fn resolve_driver_admits_canonical_forms_with_engine_tail() {
    for (name, expected_kind) in ALL_DRIVER_KINDS {
        let forms: [(&str, Vec<&str>, Vec<&str>); 7] = [
            ("empty", vec!["brokkr", "driver", name], vec![]),
            (
                "one-escape-empty",
                vec!["brokkr", "driver", name, "--"],
                vec![],
            ),
            (
                "no-escape",
                vec!["brokkr", "driver", name, "plain", "arg"],
                vec!["plain", "arg"],
            ),
            (
                "one-escape",
                vec!["brokkr", "driver", name, "--", "--model", "m"],
                vec!["--model", "m"],
            ),
            (
                "dash-no-escape",
                vec!["brokkr", "driver", name, "--model", "m"],
                vec!["--model", "m"],
            ),
            (
                "interior-escape",
                vec!["brokkr", "driver", name, "a", "--", "b"],
                vec!["a", "--", "b"],
            ),
            (
                "kind-twice",
                vec!["brokkr", "driver", name, name],
                vec![name],
            ),
        ];
        for (label, line, expected_tail) in forms {
            let owned: Vec<String> = line.iter().map(|s| (*s).to_owned()).collect();
            let (kind, extra) = parse_and_resolve_driver(&line)
                .unwrap_or_else(|e| panic!("{name}/{label} should admit: {e}"));
            assert_eq!(kind, expected_kind, "{name}/{label}");
            assert_eq!(extra, expected_tail, "{name}/{label}");
            assert_eq!(
                brokkr_runtime::argv::driver_dispatch(&owned),
                Some((name, extra.as_slice())),
                "{name}/{label}"
            );
        }
    }
}

/// #1481 (D1, D3, D4): `driver -- <kind>` is refused as `OtherKind("--")`,
/// and two leading escapes (`driver <kind> -- -- ...`) admit for `dsh` (which
/// keeps the second `--`) and refuse as `TailMismatch` for the other six.
#[test]
fn resolve_driver_refuses_escaped_kind_and_double_escape_tail_mismatch() {
    use super::{DriverDispatchRefusal, DriverReading};
    use brokkr_drivers::adapters::AdapterKind;

    for (name, expected_kind) in ALL_DRIVER_KINDS {
        let err = parse_and_resolve_driver(&["brokkr", "driver", "--", name])
            .expect_err("escape before kind must refuse");
        assert_eq!(
            err.downcast_ref::<DriverDispatchRefusal>(),
            Some(&DriverDispatchRefusal {
                requested: name.to_owned(),
                reading: DriverReading::OtherKind("--".into()),
            })
        );

        let two = ["brokkr", "driver", name, "--", "--", "--model", "m"];
        let res = parse_and_resolve_driver(&two);
        if expected_kind == AdapterKind::Dsh {
            let (kind, extra) = res.expect("dsh preserves residual --");
            assert_eq!(kind, AdapterKind::Dsh);
            assert_eq!(extra, ["--", "--model", "m"]);
        } else {
            let err = res.expect_err("non-dsh two escapes must refuse");
            assert_eq!(
                err.downcast_ref::<DriverDispatchRefusal>(),
                Some(&DriverDispatchRefusal {
                    requested: name.to_owned(),
                    reading: DriverReading::TailMismatch {
                        engine_tail: vec!["--".into(), "--model".into(), "m".into()],
                        driver_tail: vec!["--model".into(), "m".into()],
                    },
                })
            );
        }
    }
}

/// #1481 (D2, ruling 8): pin the exact rendered text of every
/// `DriverDispatchRefusal` variant once, plus raw/non-UTF-8 `argv` handling.
#[test]
fn resolve_driver_pins_refusal_wording_and_raw_argv_boundaries() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    use super::{resolve_driver, DriverDispatchRefusal, DriverReading};
    use brokkr_drivers::adapters::AdapterKind;

    let suffix = "; the engine reads a built-in driver only as <engine> driver <kind> [--] ...";

    let other_err = parse_and_resolve_driver(&["brokkr", "driver", "--", "nope"]).unwrap_err();
    assert_eq!(
        other_err.downcast_ref::<DriverDispatchRefusal>(),
        Some(&DriverDispatchRefusal {
            requested: "nope".into(),
            reading: DriverReading::OtherKind("--".into()),
        })
    );
    assert_eq!(
        other_err.to_string(),
        format!("refused driver 'nope': engine read driver '--'{suffix}")
    );

    let tail_err =
        parse_and_resolve_driver(&["brokkr", "driver", "claude", "--", "--", "y"]).unwrap_err();
    assert_eq!(
        tail_err.to_string(),
        format!(
            "refused driver 'claude': engine read tail ['--', 'y'] while the driver would receive ['y']{suffix}"
        )
    );

    let make_args = || crate::cli_args::DriverArgs {
        kind: "exec".into(),
        args: Vec::new(),
    };
    for raw_argv in [
        vec![],
        vec![OsString::from("brokkr"), OsString::from("run")],
        vec![
            OsString::from("brokkr"),
            OsString::from("driver"),
            OsString::from_vec(vec![0xff]),
        ],
    ] {
        let err = resolve_driver(make_args(), &raw_argv).expect_err("raw argv must refuse");
        assert_eq!(
            err.downcast_ref::<DriverDispatchRefusal>(),
            Some(&DriverDispatchRefusal {
                requested: "exec".into(),
                reading: DriverReading::Raw,
            })
        );
        assert_eq!(
            err.to_string(),
            format!("refused driver 'exec': engine read no built-in driver (raw command){suffix}")
        );
    }

    let non_utf8_prog = vec![
        OsString::from_vec(vec![b'/', 0xff, b'b']),
        OsString::from("driver"),
        OsString::from("exec"),
        OsString::from("--"),
        OsString::from("true"),
    ];
    let (kind, extra) = resolve_driver(
        crate::cli_args::DriverArgs {
            kind: "exec".into(),
            args: vec!["true".into()],
        },
        &non_utf8_prog,
    )
    .expect("non-UTF-8 argv[0] is ignored by Dispatch::of");
    assert_eq!(kind, AdapterKind::Exec);
    assert_eq!(extra, ["true"]);
}

/// Non-bundle seats (such as `muninn`) enforce the same one-kind-per-seat
/// check when expanding their composed command (#1481).
#[test]
fn expand_checked_command_refuses_when_composition_or_expansion_changes_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let adapters_dir = dir.path().join("adapters");
    std::fs::create_dir_all(&adapters_dir).unwrap();
    for (provider, driver, model_flag) in [
        ("smuggle", serde_json::json!(["{brokkr}", "driver"]), "exec"),
        (
            "expand",
            serde_json::json!(["{brokkr}", "driver", "./exec"]),
            "--model",
        ),
        (
            "clean",
            serde_json::json!(["{brokkr}", "driver", "claude", "--"]),
            "--model",
        ),
    ] {
        let body = serde_json::json!({
            "provider": provider,
            "binary": "{brokkr}",
            "driver": driver,
            "models": {provider: "true"},
            "model_flag": model_flag,
            "efforts": [],
            "effort_flag": "unsupported",
            "tool_permissions": "unsupported",
            "mcp": "unsupported"
        });
        std::fs::write(
            adapters_dir.join(format!("{provider}.json")),
            serde_json::to_vec_pretty(&body).unwrap(),
        )
        .unwrap();
    }
    let adapters = brokkr_runtime::Adapters::load(&adapters_dir).unwrap();
    let argv = |parts: &[&str]| parts.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

    let smuggle_err = super::expand_checked_command(
        &adapters,
        "muninn",
        "smuggle",
        dir.path(),
        &argv(&["{brokkr}", "driver", "exec", "true"]),
    )
    .expect_err("smuggled model_flag must refuse");
    assert_eq!(
        smuggle_err.to_string(),
        "seat 'muninn': adapter 'smuggle' declared driver reads as raw command, but composed \
         command reads as driver 'exec'; the driver kind must be declared in the adapter's driver array"
    );

    let expand_err = super::expand_checked_command(
        &adapters,
        "muninn",
        "expand",
        dir.path(),
        &argv(&["{brokkr}", "driver", "./exec", "--model", "true"]),
    )
    .expect_err("placeholder-expanded kind must refuse");
    assert!(
        expand_err
            .to_string()
            .contains("declared driver reads as driver './exec'"),
        "{expand_err}"
    );

    let missing_err = super::expand_checked_command(
        &adapters,
        "muninn",
        "absent",
        dir.path(),
        &argv(&["{brokkr}", "driver", "claude", "--", "--model", "true"]),
    )
    .expect_err("missing adapter must refuse");
    assert_eq!(
        missing_err.to_string(),
        "seat 'muninn': adapter 'absent' not found in loaded adapters"
    );

    let clean = super::expand_checked_command(
        &adapters,
        "muninn",
        "clean",
        dir.path(),
        &argv(&["{brokkr}", "driver", "claude", "--", "--model", "true"]),
    )
    .expect("consistent driver must pass");
    assert_eq!(clean[1], "driver");
    assert_eq!(clean[2], "claude");
}
