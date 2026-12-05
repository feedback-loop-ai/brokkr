//! #338's ratchets, driven through the real script: `quality/ratchet.sh`
//! holds the tree to the committed baselines under `quality/`, lets a number
//! only shrink, and passes a raised baseline only when the pull request
//! names the ruling that allowed it. Each test builds a scratch git
//! repository carrying the script, its shared definitions and the ruled
//! ceilings, so every verdict is the script's own. The checks that run a
//! measuring tool (cargo-crap, jscpd, cargo-public-api) are bound by the
//! removal controls in their commit; the judgements here need only git, jq
//! and a POSIX shell. Unix only: the ratchets are shell, because CI is.

#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Output};

use crate::workspace_root::read;

fn git(repo: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "user.name=ratchet",
            "-c",
            "user.email=ratchet@example.invalid",
        ])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn write(repo: &Path, path: &str, text: &str) {
    let path = repo.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn rust_lines(count: usize) -> String {
    "let _ = 0;\n".repeat(count)
}

/// A scratch repository with the ratchet, its shared definitions, the
/// generator, the ruled ceilings and the exact gate (whose test vocabulary
/// `lib.sh` reads), copied from this tree.
fn scratch() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "lib.sh",
        "ratchet.sh",
        "measure.sh",
        "ceilings.json",
        "rs-lines.py",
    ] {
        write(
            dir.path(),
            &format!("quality/{name}"),
            &read(&format!("quality/{name}")),
        );
    }
    let gate = "scripts/coverage-exact.sh";
    write(dir.path(), gate, &read(gate));
    git(dir.path(), &["init", "-q"]);
    dir
}

/// Run `quality/ratchet.sh`, with `PR_BODY` set only when a body is given.
fn ratchet(repo: &Path, args: &[&str], pr_body: Option<&str>) -> Output {
    ratchet_on(repo, args, pr_body, None)
}

/// Run `quality/ratchet.sh` with a directory of stub tools first on `PATH`
/// and the stub's report mode in its environment, when given.
fn ratchet_on(
    repo: &Path,
    args: &[&str],
    pr_body: Option<&str>,
    stubs: Option<(&Path, &str)>,
) -> Output {
    let mut command = Command::new("bash");
    if let Some((stubs, report)) = stubs {
        let path = std::env::var("PATH").unwrap_or_default();
        command.env("PATH", format!("{}:{path}", stubs.display()));
        command.env("JSCPD_STUB_REPORT", report);
    }
    command
        .arg("quality/ratchet.sh")
        .args(args)
        .current_dir(repo);
    command.env_remove("PR_BODY");
    if let Some(body) = pr_body {
        command.env("PR_BODY", body);
    }
    command.output().unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_refused(output: &Output, lines: &[&str]) {
    let text = stderr(output);
    assert_eq!(output.status.code(), Some(1), "expected a refusal:\n{text}");
    for line in lines {
        assert!(text.contains(line), "missing {line:?} in:\n{text}");
    }
}

fn assert_holds(output: &Output, what: &str) {
    assert!(output.status.success(), "{}", stderr(output));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains(what), "{stdout}");
}

const FILE_LINES: &str =
    "# produced by quality/measure.sh with git ls-files and quality/rs-lines.py
# production
   900 crates/demo/src/big.rs
    10 crates/demo/src/small.rs
# test
    10 crates/demo/tests/t.rs
";

/// A scratch repository seeded with `FILE_LINES` and its three baseline Rust
/// files (`big.rs`, `small.rs`, `t.rs`), already staged.
fn scratch_file_tree(big: &str, small: &str, test: &str) -> tempfile::TempDir {
    let repo = scratch();
    let at = repo.path();
    write(at, "quality/file-lines.txt", FILE_LINES);
    write(at, "crates/demo/src/big.rs", big);
    write(at, "crates/demo/src/small.rs", small);
    write(at, "crates/demo/tests/t.rs", test);
    git(at, &["add", "-A"]);
    repo
}

/// A grandfathered file may not grow past its baseline, any other file may
/// not grow past the ruled ceiling, and a baseline it cannot read is refused.
#[test]
fn the_file_ratchet_holds_each_file_to_its_baseline_or_ceiling() {
    let repo = scratch_file_tree(&rust_lines(900), &rust_lines(10), &rust_lines(10));
    let at = repo.path();
    assert_holds(&ratchet(at, &["files"], None), "ratchet: file size holds");

    write(at, "crates/demo/src/big.rs", &rust_lines(901));
    write(at, "crates/demo/src/small.rs", &rust_lines(801));
    write(at, "crates/demo/tests/new.rs", &rust_lines(2001));
    git(at, &["add", "-A"]);
    assert_refused(
        &ratchet(at, &["files"], None),
        &[
            "crates/demo/src/big.rs: 901 lines, over 900",
            "crates/demo/src/small.rs: 801 lines, over 800",
            "crates/demo/tests/new.rs: 2001 lines, over 2000",
            "ratchet refusal: file size: 3 finding(s)",
        ],
    );

    write(at, "crates/demo/src/big.rs", &rust_lines(850));
    write(at, "crates/demo/src/small.rs", &rust_lines(800));
    write(at, "crates/demo/tests/new.rs", &rust_lines(2000));
    git(at, &["add", "-A"]);
    assert_holds(&ratchet(at, &["files"], None), "ratchet: file size holds");

    write(
        at,
        "quality/file-lines.txt",
        &format!("{FILE_LINES}not a count\n"),
    );
    assert_refused(
        &ratchet(at, &["files"], None),
        &["quality/file-lines.txt:7 is not \"<count> <path>\""],
    );

    let misfiled = FILE_LINES
        .replace("   900 crates/demo/src/big.rs\n", "")
        .replace("# test\n", "# test\n   900 crates/demo/src/big.rs\n");
    write(at, "quality/file-lines.txt", &misfiled);
    assert_refused(
        &ratchet(at, &["files"], None),
        &["quality/file-lines.txt:5: crates/demo/src/big.rs is production code, listed under # test"],
    );
    write(at, "quality/file-lines.txt", "# production\n# test\n");
    assert_refused(
        &ratchet(at, &["files"], None),
        &["quality/file-lines.txt: no baseline entry parsed"],
    );
}

/// #1518 (proposed decision 0135): `rs_lines` counts code lines only
/// (excluding line/block comments and blank lines), so adding documentation
/// never trips the ceiling, deleting doc comments buys zero headroom, trailing
/// comments on code lines still count, and root-level edge filenames (`a=b.rs`)
/// or comment-only/empty files are handled fail-closed.
#[test]
fn the_file_ratchet_counts_code_lines_and_ignores_comments_and_blanks() {
    let repo = scratch();
    let at = repo.path();
    write(at, "quality/file-lines.txt", FILE_LINES);
    let doc_padding = concat!(
        "//! module doc\n",
        "/// item doc\n",
        "// plain comment\n",
        "    // indented comment\n",
        "\t/// tabbed doc comment\n",
        "\n",
        "   \n",
        "\t\n",
    )
    .repeat(50); // 400 non-code lines

    write(
        at,
        "crates/demo/src/big.rs",
        &format!("{doc_padding}{}", rust_lines(900)),
    );
    write(
        at,
        "crates/demo/src/small.rs",
        &format!("{doc_padding}{}", rust_lines(800)),
    );
    write(
        at,
        "crates/demo/tests/t.rs",
        &format!("{doc_padding}{}", rust_lines(2000)),
    );
    write(at, "crates/demo/src/docs_only.rs", &doc_padding);
    write(at, "crates/demo/src/empty.rs", "");
    write(at, "a=b.rs", &rust_lines(5));
    git(at, &["add", "-A"]);
    assert_holds(&ratchet(at, &["files"], None), "ratchet: file size holds");

    // Removing every doc comment while adding a single code line (including a
    // trailing comment) still refuses: trimming docs never buys headroom.
    write(
        at,
        "crates/demo/src/small.rs",
        &format!("{}let _ = 1; // trailing comment\n", rust_lines(800)),
    );
    write(at, "crates/demo/src/big.rs", &rust_lines(901));
    write(at, "a=b.rs", &rust_lines(801));
    git(at, &["add", "-A"]);
    assert_refused(
        &ratchet(at, &["files"], None),
        &[
            "a=b.rs: 801 lines, over 800",
            "crates/demo/src/big.rs: 901 lines, over 900",
            "crates/demo/src/small.rs: 801 lines, over 800",
            "ratchet refusal: file size: 3 finding(s)",
        ],
    );
}

/// #1518 (proposed decision 0135): `quality/rs-lines.py` lexes Rust comments,
/// strings, raw strings, and char literals accurately: block doc comments and
/// nested block comments never count as code, `'"'` and lifetimes do not
/// desynchronise string state, lines starting with `//` inside multi-line raw
/// or normal strings still count as code (preventing fail-open), and an
/// unterminated block comment is refused fail-closed.
#[test]
fn the_file_ratchet_lexes_raw_strings_block_comments_and_char_literals() {
    let block_padding = concat!(
        "/*! Module doc. */\n",
        "/** Item doc.\n",
        " *  Second line.\n",
        " */\n",
        "/* outer /* inner */ still comment */\n",
        "/* outer\n",
        "   /* nested\n",
        "      block */\n",
        "   still outer */\n",
    )
    .repeat(20);
    // 798 code lines + 2 code lines (char literal `'"'` and lifetime fn) = 800,
    // surrounded by block doc comments and nested block comments.
    let char_and_lifetime = concat!(
        "const QUOTE: char = '\"';\n",
        "fn keep<'a>(s: &'a str) -> &'a str { s } /* trailing */\n",
    );
    let small = format!(
        "{block_padding}{char_and_lifetime}{block_padding}{}",
        rust_lines(798)
    );
    let repo = scratch_file_tree(&rust_lines(10), &small, &rust_lines(10));
    let at = repo.path();
    assert_holds(&ratchet(at, &["files"], None), "ratchet: file size holds");

    // Multi-line raw strings (r#""#, br#""#, cr#""#) and normal strings with
    // `//` lines MUST count those lines as code: 799 + 2 = 801 -> refused.
    write(
        at,
        "crates/demo/src/raw.rs",
        &format!(
            "{}const UNC: &str = r#\"quote: \"\n//server/share\"#; fn run() {{}}\n",
            rust_lines(799)
        ),
    );
    write(
        at,
        "crates/demo/src/raw_byte.rs",
        &format!(
            "{}const B: &[u8] = br#\"quote: \"\n//byte/raw\"#;\n",
            rust_lines(799)
        ),
    );
    write(
        at,
        "crates/demo/src/raw_cstr.rs",
        &format!(
            "{}const C: &core::ffi::CStr = cr#\"quote: \"\n//c/raw\"#;\n",
            rust_lines(799)
        ),
    );
    write(
        at,
        "crates/demo/src/quoted.rs",
        &format!(
            "{}const Q: &str = \"escaped \\\"\\\n//still-string\";\n",
            rust_lines(799)
        ),
    );
    git(at, &["add", "-A"]);
    assert_refused(
        &ratchet(at, &["files"], None),
        &[
            "crates/demo/src/quoted.rs: 801 lines, over 800",
            "crates/demo/src/raw.rs: 801 lines, over 800",
            "crates/demo/src/raw_byte.rs: 801 lines, over 800",
            "crates/demo/src/raw_cstr.rs: 801 lines, over 800",
            "ratchet refusal: file size: 4 finding(s)",
        ],
    );

    // Remove the 801-line sibling fixtures so the unterminated-comment refusal
    // below is strictly bound to the unterminated block comment error alone.
    git(
        at,
        &[
            "rm",
            "-qf",
            "crates/demo/src/quoted.rs",
            "crates/demo/src/raw_byte.rs",
            "crates/demo/src/raw_cstr.rs",
        ],
    );
    // An unterminated block comment cannot hide code: refused fail-closed.
    write(
        at,
        "crates/demo/src/raw.rs",
        "/* unclosed comment\nfn hidden() {}\n",
    );
    assert_refused(
        &ratchet(at, &["files"], None),
        &["rs-lines: crates/demo/src/raw.rs: unterminated block comment"],
    );
}

/// #1518 (proposed decision 0135): `quality/rs-lines.py` strips a leading
/// `rustc` shebang (after an optional UTF-8 BOM) so `/*` on a shebang line
/// cannot hide subsequent code while `#![...]` inner attributes still count as
/// code, and treats every Rust `Pattern_White_Space` scalar (including
/// `U+200E` LRM and `U+200F` RLM) as whitespace rather than code.
#[test]
fn the_file_ratchet_handles_rust_shebangs_and_pattern_whitespace() {
    // 800 code lines plus lines containing only Rust `Pattern_White_Space`
    // scalars (including U+200E LRM and U+200F RLM) must measure 800 and hold.
    let pattern_ws_lines = "\u{200e}\n\u{200f}\n\u{0085}\n\u{2028}\n\u{2029}\n\x0b\n\x0c\n";
    let const_800 = "const _: () = ();\n".repeat(800);
    let repo = scratch_file_tree(
        &rust_lines(10),
        &format!("{const_800}{pattern_ws_lines}"),
        &rust_lines(10),
    );
    let at = repo.path();
    assert_holds(&ratchet(at, &["files"], None), "ratchet: file size holds");

    // A shebang containing `/*` (with or without a leading UTF-8 BOM) is
    // stripped by rustc and must not start a block comment that hides 801
    // code lines; an inner attribute `#![...]` is NOT a shebang and counts.
    let const_801 = "const _: () = ();\n".repeat(801);
    write(
        at,
        "crates/demo/src/shebang.rs",
        &format!("#!/usr/bin/env rust-script /*\n{const_801}// */\n"),
    );
    write(
        at,
        "crates/demo/src/bom_shebang.rs",
        &format!("\u{feff}#!/usr/bin/env rust-script /*\n{const_801}// */\n"),
    );
    write(
        at,
        "crates/demo/src/inner_attr.rs",
        &format!("#![allow(dead_code)]\n{const_800}"),
    );
    write(
        at,
        "crates/demo/src/spaced_inner_attr.rs",
        &format!("#! /* note */ [allow(dead_code)]\n{const_800}"),
    );
    git(at, &["add", "-A"]);
    assert_refused(
        &ratchet(at, &["files"], None),
        &[
            "crates/demo/src/bom_shebang.rs: 801 lines, over 800",
            "crates/demo/src/inner_attr.rs: 801 lines, over 800",
            "crates/demo/src/shebang.rs: 801 lines, over 800",
            "crates/demo/src/spaced_inner_attr.rs: 801 lines, over 800",
            "ratchet refusal: file size: 4 finding(s)",
        ],
    );
}

/// A stub jscpd, first on PATH, that exits 0 having written the report
/// `JSCPD_STUB_REPORT` names: nothing (`empty`), or a well-formed report
/// of a scan that read no file (`nothing-read`).
const JSCPD_STUB: &str = r#"#!/bin/sh
while [ $# -gt 0 ]; do
  if [ "$1" = --output ]; then
    mkdir -p "$2"
    case "$JSCPD_STUB_REPORT" in
      empty) : > "$2/jscpd-report.json" ;;
      nothing-read) echo '{"duplicates":[],"statistics":{"total":{"sources":0}}}' > "$2/jscpd-report.json" ;;
    esac
  fi
  shift
done
exit 0
"#;

/// A clone scan that measured nothing passes nothing: a report left empty,
/// and a well-formed report of a scan that read no file, are each refused
/// though the tool exited 0.
#[test]
fn the_clone_ratchet_refuses_a_scan_that_measured_nothing() {
    let repo = scratch();
    let at = repo.path();
    for scope in ["prod", "tests", "data"] {
        let path = format!("quality/jscpd-baseline-{scope}.json");
        write(at, &path, r#"{"version":1,"fingerprints":{}}"#);
    }
    write(at, "stubs/jscpd", JSCPD_STUB);
    let stub = at.join("stubs/jscpd");
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&stub, mode).unwrap();
    let stubs = at.join("stubs");
    for (report, refusal) in [
        ("empty", "jscpd wrote an empty report for prod"),
        ("nothing-read", "jscpd read no file for prod"),
    ] {
        let output = ratchet_on(at, &["clones"], None, Some((&stubs, report)));
        assert_refused(&output, &[refusal]);
    }
}

/// A tree with no test file is measured, not refused for its empty section.
#[test]
fn the_file_ratchet_reads_a_tree_with_no_test_file() {
    let repo = scratch();
    let at = repo.path();
    write(
        at,
        "quality/file-lines.txt",
        "# production\n    10 crates/demo/src/small.rs\n# test\n",
    );
    write(at, "crates/demo/src/small.rs", &rust_lines(10));
    git(at, &["add", "-A"]);
    assert_holds(&ratchet(at, &["files"], None), "ratchet: file size holds");
}

const LIB: &str = "./crates/demo/src/lib.rs";
const OLD: &str = "./crates/demo/src/old/mod.rs";
const NEW: &str = "./crates/demo/src/new/mod.rs";
const OTHER: &str = "./crates/demo/src/new/other.rs";

/// One measured entry at line 1 and 100% coverage, whose CRAP is its
/// cyclomatic complexity, as a committed baseline holds it.
fn measured(file: &str, function: &str, cyclomatic: i64) -> serde_json::Value {
    serde_json::json!({"file": file, "function": function, "line": 1,
        "cyclomatic": cyclomatic, "coverage": 100, "crap": cyclomatic})
}

/// `entry` with each field set, or removed when its value is `None`, so a
/// fixture can hold CRAP apart from cyclomatic complexity or break any field
/// the contract reads.
fn with(
    mut entry: serde_json::Value,
    fields: &[(&str, Option<serde_json::Value>)],
) -> serde_json::Value {
    let object = entry.as_object_mut().unwrap();
    for (field, value) in fields {
        match value {
            Some(value) => object.insert((*field).to_owned(), value.clone()),
            None => object.remove(*field),
        };
    }
    entry
}

/// A complexity document holding `entries`.
fn entries_of(entries: Vec<serde_json::Value>) -> String {
    serde_json::json!({ "entries": entries }).to_string()
}

/// The committed complexity baseline the judge reads: `(file, function,
/// cyclomatic)` per entry, measured.
fn judged_baseline(entries: &[(&str, &str, i64)]) -> String {
    entries_of(
        entries
            .iter()
            .map(|(f, n, cc)| measured(f, n, *cc))
            .collect(),
    )
}

/// One cargo-crap `--baseline` report entry, measured. Pairing fields
/// (`baseline_crap`, `previous_file`) and other overrides are set on the
/// value it returns.
fn crap_entry(file: &str, function: &str, cyclomatic: i64, status: &str) -> serde_json::Value {
    with(
        measured(file, function, cyclomatic),
        &[("status", Some(status.into()))],
    )
}

/// `entry` paired by cargo-crap with a baseline score, and with the file it
/// says the function came from, when it names one.
fn paired(mut entry: serde_json::Value, baseline: i64, from: Option<&str>) -> serde_json::Value {
    entry["baseline_crap"] = baseline.into();
    if let Some(from) = from {
        entry["previous_file"] = from.into();
    }
    entry
}

/// Write `report` and `baseline`, and judge the one against the other.
fn crap_judge(at: &Path, report: &serde_json::Value, baseline: &str) -> Output {
    crap_judge_text(at, &report.to_string(), baseline)
}

/// Judge a report written as text, which may hold what serde cannot write.
fn crap_judge_text(at: &Path, report: &str, baseline: &str) -> Output {
    write(at, "report.json", report);
    write(at, "baseline.json", baseline);
    ratchet(at, &["crap-judge", "report.json", "baseline.json"], None)
}

/// A report whose source scan and LCOV agree.
fn matched_report(entries: Vec<serde_json::Value>) -> serde_json::Value {
    let matched = serde_json::json!({"source_only": {"count": 0}, "lcov_only": {"count": 0}});
    serde_json::json!({ "entries": entries, "diagnostics": matched })
}

/// The allowance is read from the committed baseline by the entry's own file
/// and name, never from cargo-crap's pairing. A function with an entry may
/// grow to the ceiling or its baseline, whichever is higher. One with no
/// entry at its own file is new, whatever status the tool gives it, and
/// grows only to the ceiling: a relocation over it moves its baseline entry
/// with a ruling (quality/README.md). cargo-crap reports a relocation whose
/// score changed as `improved` with `previous_file`, and one between two
/// files sharing a filename as `unchanged` with none.
#[test]
fn the_complexity_judge_reads_the_allowance_from_the_baseline() {
    let repo = scratch();
    let at = repo.path();
    let baseline = judged_baseline(&[
        (LIB, "big", 40),
        (LIB, "grew", 20),
        (LIB, "twin", 20),
        (LIB, "twin", 18),
        (OLD, "foo", 30),
        (OLD, "bar", 30),
        (OLD, "tiny", 5),
        (OLD, "trim", 12),
        (OLD, "same", 15),
    ]);
    let holds = matched_report(vec![
        paired(crap_entry(LIB, "big", 35, "improved"), 40, None),
        paired(crap_entry(LIB, "grew", 20, "regressed"), 17, None),
        paired(crap_entry(LIB, "twin", 20, "unchanged"), 20, None),
        crap_entry(LIB, "fresh", 15, "new"),
        paired(crap_entry(OTHER, "tiny", 5, "moved"), 5, Some(OLD)),
        paired(crap_entry(OTHER, "trim", 10, "improved"), 12, Some(OLD)),
        paired(crap_entry(NEW, "same", 15, "unchanged"), 15, None),
    ]);
    assert_holds(
        &crap_judge(at, &holds, &baseline),
        "ratchet: cyclomatic complexity holds",
    );
    let mut half = crap_entry(LIB, "half", 2, "new");
    half["coverage"] = 50.into();
    let refused = matched_report(vec![
        paired(crap_entry(LIB, "big", 41, "regressed"), 40, None),
        crap_entry(LIB, "fresh", 16, "new"),
        paired(crap_entry(OTHER, "foo", 25, "improved"), 30, Some(OLD)),
        paired(crap_entry(NEW, "bar", 30, "unchanged"), 30, None),
        paired(crap_entry(OTHER, "moved", 16, "moved"), 16, Some(OLD)),
        half,
        crap_entry(LIB, "odd", 1, "renamed"),
    ]);
    assert_refused(
        &crap_judge(at, &refused, &baseline),
        &[
            "lib.rs:1 big: CC 41 over its baseline 40 (regressed)",
            "lib.rs:1 fresh: CC 16 over 15, new: no baseline entry at this file (new)",
            "other.rs:1 foo: CC 25 over 15, new: no baseline entry at this file (improved)",
            "new/mod.rs:1 bar: CC 30 over 15, new: no baseline entry at this file (unchanged)",
            "other.rs:1 moved: CC 16 over 15, new: no baseline entry at this file (moved)",
            "lib.rs:1 half: 50% covered, so CRAP is not cyclomatic complexity",
            "lib.rs:1 odd: status renamed is not one this check reads",
            "ratchet refusal: cyclomatic complexity: 7 finding(s)",
        ],
    );
}

/// Cfg twins of one file and name pair in line order, as `baselines` pairs
/// them: each is judged against the baseline twin at its own place, and a
/// twin with none there is new.
#[test]
fn cfg_twins_pair_in_line_order() {
    let repo = scratch();
    let at = repo.path();
    let twin = |line: i64, cc: i64| with(measured(LIB, "twin", cc), &[("line", Some(line.into()))]);
    let baseline = entries_of(vec![twin(9, 3), twin(1, 40)]);
    let reported = |twins: &[(i64, i64)]| {
        let entries = twins
            .iter()
            .map(|(line, cc)| with(twin(*line, *cc), &[("status", Some("unchanged".into()))]));
        matched_report(entries.collect())
    };
    assert_holds(
        &crap_judge(at, &reported(&[(1, 40), (9, 15)]), &baseline),
        "ratchet: cyclomatic complexity holds",
    );
    assert_refused(
        &crap_judge(at, &reported(&[(9, 40), (1, 40), (20, 16)]), &baseline),
        &[
            "lib.rs:9 twin: CC 40 over its baseline 15 (unchanged)",
            "lib.rs:20 twin: CC 16 over 15, new: no baseline entry at this file for twin #2 (unchanged)",
            "ratchet refusal: cyclomatic complexity: 2 finding(s)",
        ],
    );
}

/// Both documents are read by one contract: exactly one JSON object with
/// entries, each naming its file, function and whole line, with a finite
/// complexity from 1 and a finite CRAP that equals it at 100% coverage.
/// Every shape that breaks it, in the report or in the baseline, is
/// refused as unreadable, naming the entry and the field.
#[test]
fn the_complexity_judge_reads_both_documents_by_one_contract() {
    let repo = scratch();
    let at = repo.path();
    let baseline = judged_baseline(&[(LIB, "big", 40)]);
    let big = |fields: &[(&str, Option<serde_json::Value>)]| {
        let entry = with(crap_entry(LIB, "big", 40, "regressed"), fields);
        matched_report(vec![entry]).to_string()
    };
    let report = "the cargo-crap report at report.json is not one this check reads";
    let base = "the complexity baseline at baseline.json is not one this check reads";
    let nan = big(&[("crap", Some("NAN".into()))]).replace(r#""NAN""#, "NaN");
    let wide = big(&[("cyclomatic", Some(200.into())), ("crap", Some(200.into()))]);
    let loose =
        judged_baseline(&[(LIB, "big", 500)]).replace(r#""coverage":100"#, r#""coverage":50"#);
    let cases = [
        (
            big(&[("crap", Some(1.into()))]),
            baseline.clone(),
            "entry 0: crap 1 is not its cyclomatic 40 at 100% coverage",
            report,
        ),
        (
            big(&[("crap", Some((-1).into()))]),
            baseline.clone(),
            "entry 0: crap -1 is not its cyclomatic 40 at 100% coverage",
            report,
        ),
        (
            nan,
            baseline.clone(),
            "entry 0: crap NaN is not a finite number",
            report,
        ),
        (
            big(&[("file", None)]),
            baseline.clone(),
            "entry 0: file null is not a non-empty string",
            report,
        ),
        (
            big(&[("function", None)]),
            baseline.clone(),
            "entry 0: function null is not a non-empty string",
            report,
        ),
        (
            big(&[("line", Some(1.5.into()))]),
            baseline.clone(),
            "entry 0: line 1.5 is not a whole number from 1",
            report,
        ),
        (
            wide.clone(),
            loose + &baseline,
            "2 JSON documents, not one",
            base,
        ),
        (
            big(&[]).repeat(2),
            baseline.clone(),
            "2 JSON documents, not one",
            report,
        ),
        (
            wide,
            baseline.replace(r#""cyclomatic":40"#, r#""cyclomatic":"x""#),
            r#"entry 0: cyclomatic "x" is not a finite number from 1"#,
            base,
        ),
    ];
    for (report, baseline, entry, refusal) in cases {
        assert_refused(&crap_judge_text(at, &report, &baseline), &[entry, refusal]);
    }
}

/// A report or a baseline this check cannot read as cyclomatic complexity
/// is refused, and so is an empty one.
#[test]
fn the_complexity_judge_refuses_what_it_cannot_read() {
    let repo = scratch();
    let at = repo.path();
    let baseline = judged_baseline(&[(LIB, "big", 40)]);
    assert_refused(
        &crap_judge(at, &matched_report(vec![]), &baseline),
        &["no entries: no function was measured"],
    );
    let one = || vec![crap_entry(LIB, "fresh", 1, "new")];
    write(at, "empty.json", "");
    assert_refused(
        &ratchet(at, &["crap-judge", "empty.json", "baseline.json"], None),
        &[
            "0 JSON documents, not one",
            "the cargo-crap report at empty.json is not one this check reads",
        ],
    );
    write(at, "list.json", "[]");
    assert_refused(
        &ratchet(at, &["crap-judge", "list.json", "baseline.json"], None),
        &["not a JSON object", "the cargo-crap report at list.json"],
    );
    assert_refused(
        &crap_judge(at, &serde_json::json!({ "entries": one() }), &baseline),
        &["the report carries no source and LCOV match counts"],
    );
    let mismatch = serde_json::json!({"source_only": {"count": 0}, "lcov_only": {"count": 2}});
    assert_refused(
        &crap_judge(
            at,
            &serde_json::json!({ "entries": one(), "diagnostics": mismatch }),
            &baseline,
        ),
        &["the scan and the LCOV disagree: 0 source file(s) with no coverage, 2 covered file(s) not scored"],
    );
    let no_cc = baseline.replace(r#""cyclomatic":40"#, r#""score":40"#);
    assert_refused(
        &crap_judge(at, &matched_report(one()), &no_cc),
        &[
            "entry 0: cyclomatic null is not a finite number from 1",
            "the complexity baseline at baseline.json is not one this check reads",
        ],
    );
    // A baseline measured from a partial LCOV inflates CRAP past complexity
    // (CC squared plus CC): read as an allowance, it would pass anything.
    let grew = || vec![crap_entry(LIB, "big", 200, "regressed")];
    let inflated = baseline
        .replace(r#""coverage":100"#, r#""coverage":50"#)
        .replace(r#""crap":40"#, r#""crap":1640"#);
    assert_refused(
        &crap_judge(at, &matched_report(grew()), &inflated),
        &["the complexity baseline at baseline.json holds an entry below 100% coverage, whose CRAP is not its complexity"],
    );
    // A hand-edited CRAP at full coverage is not a measurement: the
    // allowance is the cyclomatic complexity `baselines` guards.
    let edited = baseline.replace(r#""crap":40"#, r#""crap":1640"#);
    assert_refused(
        &crap_judge(at, &matched_report(grew()), &edited),
        &[
            "entry 0: crap 1640 is not its cyclomatic 40 at 100% coverage",
            "the complexity baseline",
        ],
    );
}

fn crap_baseline(big: i64, small: i64, extra: &[(&str, i64)]) -> String {
    let at = |function: &str, line: i64, cc: i64| {
        with(measured(LIB, function, cc), &[("line", Some(line.into()))])
    };
    let mut entries = vec![at("big", 1, big), at("small", 9, small)];
    entries.extend(extra.iter().map(|(function, cc)| at(function, 20, *cc)));
    entries_of(entries)
}

const VALUE: &str = "pub fn brokkr_core::f() -> serde_json::value::Value\n";

const TOO_MANY_LINES: &str = "# produced by quality/measure.sh
# production
 120 crates/demo/src/lib.rs:1 big
# test
 150 crates/demo/tests/t.rs:3 long_test
";

const MISS: &str = "crates/demo/src/lib.rs:1:1: replace f with ()\n";

const VIEW_API: &str = "# produced by quality/measure.sh
pub fn brokkr_view::a()
pub fn brokkr_view::b()
";

const SUPPRESSIONS: &str = "# by lint
# production
    2 expect clippy::too_many_lines
# test
    5 expect clippy::too_many_lines
";

/// A budget file (#342): ceilings its own gate holds the tree to.
const BUDGETS: &str = r#"{"budgets":{"a/x":10,"a/y":20}}"#;

/// Commit a set of baselines as the base a pull request is compared with.
fn baselined(at: &Path) {
    write(at, "quality/crap-baseline.json", &crap_baseline(20, 3, &[]));
    write(at, "quality/file-lines.txt", FILE_LINES);
    for scope in ["prod", "tests", "data"] {
        let fingerprints = r#"{"version":1,"fingerprints":{"aa":1,"cc":1}}"#;
        write(
            at,
            &format!("quality/jscpd-baseline-{scope}.json"),
            fingerprints,
        );
    }
    write(at, "quality/public-api/brokkr-core.txt", &VALUE.repeat(2));
    write(at, "quality/public-api/brokkr-view.txt", VIEW_API);
    write(at, "quality/too-many-lines.txt", TOO_MANY_LINES);
    write(at, "quality/suppressions.txt", SUPPRESSIONS);
    write(at, "quality/duplicate-skips.txt", "syn@1.0.0\nsyn@2.0.0\n");
    write(at, "quality/mutants/brokkr-core.missed.txt", MISS);
    write(at, "quality/mutants/brokkr-view.missed.txt", "");
    write(at, "quality/prompt-bytes.json", BUDGETS);
    git(at, &["add", "-A"]);
    git(at, &["commit", "-q", "-m", "base"]);
}

/// Raise every baseline once, and return the line each raise is named by.
fn raise_everything(at: &Path) -> Vec<&'static str> {
    let crap = crap_baseline(21, 14, &[("fresh", 16), ("tiny", 4)]);
    write(at, "quality/crap-baseline.json", &crap);
    let big = FILE_LINES.replace(
        "   900 crates/demo/src/big.rs",
        "   950 crates/demo/src/big.rs",
    );
    write(at, "quality/file-lines.txt", &big);
    let long = TOO_MANY_LINES.replace(
        " 120 crates/demo/src/lib.rs:1 big",
        " 125 crates/demo/src/lib.rs:1 big",
    ) + " 101 crates/demo/src/lib.rs:40 fresh\n";
    write(at, "quality/too-many-lines.txt", &long);
    let clones = r#"{"version":1,"fingerprints":{"aa":1,"bb":1}}"#;
    write(at, "quality/jscpd-baseline-tests.json", clones);
    write(at, "quality/public-api/brokkr-core.txt", &VALUE.repeat(3));
    write(
        at,
        "quality/public-api/brokkr-view.txt",
        &(VIEW_API.to_owned() + "pub fn brokkr_view::c()\n"),
    );
    write(
        at,
        "quality/public-api/brokkr-new.txt",
        "pub fn brokkr_new::c()\n",
    );
    std::fs::remove_file(at.join("quality/jscpd-baseline-data.json")).unwrap();
    let suppressions =
        SUPPRESSIONS.replace("    2 expect", "    3 expect") + "    1 allow  dead_code\n";
    write(at, "quality/suppressions.txt", &suppressions);
    write(
        at,
        "quality/duplicate-skips.txt",
        "syn@1.0.0\nsyn@2.0.0\nsyn@3.0.0\n",
    );
    let misses = MISS.to_owned() + "crates/demo/src/lib.rs:9:1: replace g with ()\n";
    write(at, "quality/mutants/brokkr-core.missed.txt", &misses);
    let budgets = r#"{"budgets":{"a/x":11,"a/y":20,"a/z":1}}"#;
    write(at, "quality/prompt-bytes.json", budgets);
    write(at, "quality/heap-bytes.json", r#"{"budgets":{"k":5}}"#);
    vec![
        "crap-baseline.json: ./crates/demo/src/lib.rs big #0 at CC 21 (was 20)",
        "crap-baseline.json: ./crates/demo/src/lib.rs fresh #0 at CC 16 (was absent)",
        "file-lines.txt: crates/demo/src/big.rs at 950 lines (was 900)",
        "too-many-lines.txt: crates/demo/src/lib.rs big #0 at 125 lines (was 120)",
        "too-many-lines.txt: crates/demo/src/lib.rs fresh #0 at 101 lines (was absent)",
        "jscpd-baseline-tests.json: new clone bb",
        "public-api/brokkr-core.txt: 3 public items (was 2)",
        "public-api/brokkr-view.txt: 3 public items (was 2)",
        "public-api/brokkr-new.txt: 1 public items (was absent)",
        "public-api/brokkr-core.txt: 3 items name serde_json::Value (was 2)",
        "quality/jscpd-baseline-data.json: removed",
        "suppressions.txt: production expect clippy::too_many_lines at 3 (was 2)",
        "suppressions.txt: test allow dead_code at 1 (was 0)",
        "duplicate-skips.txt: new skip syn@3.0.0",
        "quality/mutants/brokkr-core.missed.txt: new miss crates/demo/src/lib.rs:9:1: replace g with ()",
        "prompt-bytes.json: a/x at 11 (was 10)",
        "prompt-bytes.json: a/z at 1 (was absent)",
        "heap-bytes.json: k at 5 (was absent)",
    ]
}

/// Every way a baseline can be raised is named, and the set passes only
/// when the pull request carries a line of its own naming the ruling.
#[test]
fn a_raised_baseline_passes_only_with_a_named_ruling() {
    let repo = scratch();
    let at = repo.path();
    baselined(at);
    let raised = raise_everything(at);
    let refused = ratchet(at, &["baselines", "HEAD"], None);
    assert_refused(&refused, &raised);
    let text = stderr(&refused);
    assert!(!text.contains("small") && !text.contains("tiny"), "{text}");
    let passing = Some("Mentions Ruling: in passing only");
    assert_refused(&ratchet(at, &["baselines", "HEAD"], passing), &raised);
    let allowed = ratchet(
        at,
        &["baselines", "HEAD"],
        Some("## What changed\n\nRuling: #338\n"),
    );
    assert_holds(
        &allowed,
        "ratchet: raised baselines allowed by: Ruling: #338",
    );
}

/// A web form's CRLF body is read with its carriage returns dropped: a
/// Ruling line that names nothing is refused, and one that names a ruling
/// passes.
#[test]
fn the_ruling_line_must_name_something_whatever_its_line_ends() {
    let repo = scratch();
    let at = repo.path();
    baselined(at);
    let raised = raise_everything(at);
    let blank = Some("## What changed\r\n\r\nRuling: \r\n");
    assert_refused(&ratchet(at, &["baselines", "HEAD"], blank), &raised);
    let named = Some("## What changed\r\n\r\nRuling: #338\r\n");
    assert_holds(
        &ratchet(at, &["baselines", "HEAD"], named),
        "allowed by: Ruling: #338",
    );
}

/// A baseline this check cannot read is refused, and no ruling passes it:
/// a listing with no entry, and a file listed under the section its path
/// does not belong to.
#[test]
fn a_baseline_this_check_cannot_read_is_refused_under_any_ruling() {
    let repo = scratch();
    let at = repo.path();
    baselined(at);
    let ruled = Some("Ruling: #338\n");
    write(at, "quality/file-lines.txt", "# production\n# test\n");
    assert_refused(
        &ratchet(at, &["baselines", "HEAD"], ruled),
        &[
            "file-lines.txt: no baseline entry parsed",
            "no ruling passes it",
        ],
    );
    let misfiled = FILE_LINES
        .replace("   900 crates/demo/src/big.rs\n", "")
        .replace("# test\n", "# test\n  1900 crates/demo/src/big.rs\n");
    write(at, "quality/file-lines.txt", &misfiled);
    assert_refused(
        &ratchet(at, &["baselines", "HEAD"], ruled),
        &["file-lines.txt:5: crates/demo/src/big.rs is production code, listed under # test"],
    );
    write(at, "quality/file-lines.txt", FILE_LINES);
    write(
        at,
        "quality/too-many-lines.txt",
        "# production\nnot an entry\n",
    );
    assert_refused(
        &ratchet(at, &["baselines", "HEAD"], ruled),
        &["too-many-lines.txt:2 is not \"<lines> <path>:<line> <name>\""],
    );
    write(at, "quality/too-many-lines.txt", TOO_MANY_LINES);
    write(at, "quality/crap-baseline.json", "");
    assert_refused(
        &ratchet(at, &["baselines", "HEAD"], ruled),
        &["quality/crap-baseline.json: empty at HEAD or here"],
    );
    unreadable_shapes_are_refused(at, ruled);
}

/// Each JSON and text baseline shape this check cannot read, planted one
/// at a time on a baselined repository, is refused under a Ruling line.
fn unreadable_shapes_are_refused(at: &Path, ruled: Option<&str>) {
    let no_cc = crap_baseline(21, 3, &[]).replace(r#""cyclomatic":21"#, r#""complexity":21"#);
    let two = crap_baseline(21, 3, &[]).repeat(2);
    let not_counts = r#"{"version":1,"fingerprints":{"aa":"one"}}"#;
    let cases: [(&str, &str, &str); 9] = [
        (
            "quality/crap-baseline.json",
            &no_cc,
            "crap-baseline.json: entry 0: cyclomatic null is not a finite number from 1 (here)",
        ),
        (
            "quality/crap-baseline.json",
            &two,
            "crap-baseline.json: 2 JSON documents, not one (here)",
        ),
        (
            "quality/jscpd-baseline-prod.json",
            not_counts,
            "no fingerprints object of counts (here)",
        ),
        (
            "quality/public-api/brokkr-view.txt",
            "# produced by quality/measure.sh\n",
            "brokkr-view.txt: no public item parsed (here)",
        ),
        (
            "quality/public-api/brokkr-view.txt",
            "",
            "brokkr-view.txt: no public item parsed (here)",
        ),
        (
            "quality/public-api/brokkr-core.txt",
            "# produced by quality/measure.sh\n",
            "brokkr-core.txt: no public item parsed (here)",
        ),
        (
            "quality/suppressions.txt",
            "# production\n    two expect clippy::x\n",
            "suppressions.txt:2 is not \"<count> <expect|allow> <lint>\" (here)",
        ),
        (
            "quality/duplicate-skips.txt",
            "syn 2.0.0\n",
            "duplicate-skips.txt:1 is not \"<crate>@<version>\" (here)",
        ),
        (
            "quality/prompt-bytes.json",
            r#"{"budgets":{"a/x":10.5,"a/y":20}}"#,
            "prompt-bytes.json: no budgets object of whole numbers (here)",
        ),
    ];
    for (path, text, refusal) in cases {
        let committed = read_at(at, path);
        write(at, path, text);
        assert_refused(
            &ratchet(at, &["baselines", "HEAD"], ruled),
            &[refusal, "no ruling passes it"],
        );
        write(at, path, &committed);
    }
}

fn read_at(repo: &Path, path: &str) -> String {
    std::fs::read_to_string(repo.join(path)).unwrap()
}

/// A lowered number needs no ruling; a changed measuring rule does, and a
/// revision that does not resolve is refused.
#[test]
fn a_lowered_baseline_needs_no_ruling_but_a_changed_rule_does() {
    let repo = scratch();
    let at = repo.path();
    baselined(at);
    write(at, "quality/crap-baseline.json", &crap_baseline(19, 2, &[]));
    write(
        at,
        "quality/jscpd-baseline-prod.json",
        r#"{"version":1,"fingerprints":{"aa":1}}"#,
    );
    write(at, "quality/public-api/brokkr-core.txt", VALUE);
    let fewer = VIEW_API.replace("pub fn brokkr_view::b()\n", "");
    write(at, "quality/public-api/brokkr-view.txt", &fewer);
    let shorter = TOO_MANY_LINES.replace(
        " 120 crates/demo/src/lib.rs:1 big",
        " 110 crates/demo/src/lib.rs:1 big",
    );
    write(at, "quality/too-many-lines.txt", &shorter);
    write(
        at,
        "quality/suppressions.txt",
        &SUPPRESSIONS.replace("    5 expect", "    4 expect"),
    );
    write(at, "quality/duplicate-skips.txt", "syn@2.0.0\n");
    write(at, "quality/prompt-bytes.json", r#"{"budgets":{"a/x":9}}"#);
    assert_holds(
        &ratchet(at, &["baselines", "HEAD"], None),
        "ratchet: no baseline raised since HEAD",
    );

    let ceilings = std::fs::read_to_string(at.join("quality/ceilings.json")).unwrap();
    write(
        at,
        "quality/ceilings.json",
        &ceilings.replace("\"ccNewFunction\": 15", "\"ccNewFunction\": 16"),
    );
    assert_refused(
        &ratchet(at, &["baselines", "HEAD"], None),
        &["quality/ceilings.json: the measuring rules changed"],
    );
    write(at, "quality/ceilings.json", &ceilings);
    let scanner = read_at(at, "quality/rs-lines.py");
    write(at, "quality/rs-lines.py", &format!("{scanner}# drift\n"));
    assert_refused(
        &ratchet(at, &["baselines", "HEAD"], None),
        &["quality/rs-lines.py: the measuring rules changed"],
    );
    assert_refused(
        &ratchet(at, &["baselines", "no-such-revision"], None),
        &["cannot resolve no-such-revision"],
    );
}

/// Every listing `baselines` reads, enumerated from the script's own table
/// (`ratchet.sh listings`), is planted with a head that parses to zero
/// entries: JSON as `{}`, text as its comment lines only. Each is refused
/// under a Ruling line wherever its base had entries; a listing empty at the
/// base (brokkr-view's allow-list here) stays allowed. Dropping the shared
/// guard turns every row red.
#[test]
fn a_listing_that_reads_zero_entries_is_refused_under_any_ruling() {
    let repo = scratch();
    let at = repo.path();
    baselined(at);
    let listings = stdout(&ratchet(at, &["listings"], None));
    let ruled = Some("Ruling: #338\n");
    let mut counters = std::collections::BTreeSet::new();
    let mut unrefused = Vec::new();
    for row in listings.lines() {
        let fields: Vec<&str> = row.split_whitespace().collect();
        assert_ne!(fields.get(1), Some(&"unknown"), "{row}");
        let [path, "listing", counter, _] = fields[..] else {
            continue;
        };
        counters.insert(counter.to_owned());
        let committed = read_at(at, path);
        write(at, path, &zero_entries(path, &committed));
        let output = ratchet(at, &["baselines", "HEAD"], ruled);
        write(at, path, &committed);
        let text = stderr(&output);
        let held = output.status.code() == Some(1)
            && text.contains(&format!("{path}: no entry parsed here, where HEAD had"))
            && text.contains("no ruling passes it");
        // A listing empty at the base may stay empty; every other row is held
        // by the shared guard, by its own message.
        let as_ruled = if committed.is_empty() {
            output.status.success()
        } else {
            held
        };
        if !as_ruled {
            unrefused.push(format!("{path}: {text}"));
        }
    }
    assert!(
        unrefused.is_empty(),
        "rows not held by the shared guard:\n{}",
        unrefused.join("\n")
    );
    let table = stdout(&ratchet(at, &["table"], None));
    let every: std::collections::BTreeSet<String> = table
        .lines()
        .filter_map(|row| match row.split_whitespace().collect::<Vec<_>>()[..] {
            [_, "listing", counter, _] => Some(counter.to_owned()),
            _ => None,
        })
        .collect();
    assert_eq!(
        counters, every,
        "the fixture plants a file for every listing row"
    );
    write(at, "quality/new-baseline.json", "{}");
    assert_refused(
        &ratchet(at, &["baselines", "HEAD"], ruled),
        &[
            "quality/new-baseline.json: not in ratchet.sh's table of baselines",
            "no ruling passes it",
        ],
    );
}

/// A head that parses to zero entries: JSON as an object with nothing in it,
/// text as its comment lines only.
fn zero_entries(path: &str, committed: &str) -> String {
    if path.ends_with(".json") {
        return "{}".to_owned();
    }
    committed
        .lines()
        .filter(|line| line.starts_with('#'))
        .map(|line| format!("{line}\n"))
        .collect()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// One parsed job in `.github/workflows/<file>`.
fn workflow_job(file: &str, id: &str) -> crate::workflow::Job {
    let text = read(&format!(".github/workflows/{file}"));
    crate::workflow::Workflow::parse(&text)
        .unwrap_or_else(|e| panic!("{file} parses: {e}"))
        .require_job(file, id)
        .unwrap()
        .clone()
}

/// Every ratchet runs in CI, in order: complexity and the public API in
/// the required coverage job, complexity only after the exact gate wrote its
/// LCOV, and the rest in pr-gates.yml's ratchets job (#1295), a raised
/// baseline judged against the pull request's base. Dropping a step fails
/// here.
#[test]
fn ci_runs_every_ratchet() {
    let coverage = workflow_job("ci.yml", "coverage");
    let gate = coverage
        .steps
        .iter()
        .position(|s| {
            s.run
                .as_deref()
                .is_some_and(|r| r.contains("bash scripts/coverage-exact.sh"))
        })
        .expect("the exact gate");
    let crap = coverage
        .steps
        .iter()
        .position(|s| s.run.as_deref() == Some("quality/ratchet.sh crap"))
        .expect("the complexity ratchet");
    assert!(
        gate < crap,
        "the complexity ratchet reads the gate's LCOV, so it runs after it"
    );
    assert!(
        coverage
            .steps
            .iter()
            .any(|s| s.run.as_deref() == Some("quality/ratchet.sh api")),
        "the public-API ratchet"
    );
    let ratchets = workflow_job("pr-gates.yml", "ratchets");
    assert!(
        ratchets
            .steps
            .iter()
            .any(|s| s.uses.as_deref() == Some("./.github/actions/setup-jscpd")),
        "the ratchets job does not set up jscpd"
    );
    for cmd in [
        "quality/ratchet.sh files",
        "quality/ratchet.sh clones",
        "cargo shear --deny-warnings --locked",
    ] {
        assert!(
            ratchets.steps.iter().any(|s| s.run.as_deref() == Some(cmd)),
            "the ratchets job does not run {cmd:?}"
        );
    }
    assert!(
        ratchets.steps.iter().any(|s| {
            s.run
                .as_deref()
                .is_some_and(|r| r.contains("quality/ratchet.sh baselines"))
                && s.env_value("PR_BODY") == Some("${{ github.event.pull_request.body }}")
        }),
        "the ratchets job does not run quality/ratchet.sh baselines with PR_BODY"
    );
}
