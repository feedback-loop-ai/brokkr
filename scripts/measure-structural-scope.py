"""Reproduce #437 from Git objects, independent of the checkout and quality/."""

import argparse
from collections import Counter
from pathlib import Path
import re
import subprocess
import tempfile


DEFAULT_BASELINE = "3b1f7053d637398f2cddb4a61c4d6452c2d5d2ae"


def git(*args):
    return subprocess.check_output(["git", *args], text=True).strip()


def footprint(label, paths):
    counts = Counter(path.split("/")[1] for path in paths)
    print(f"{label}  files={sum(counts.values())}  crates={len(counts)}", dict(sorted(counts.items())))


def sites(files, label, pattern):
    pattern = re.compile(pattern)
    hits = {}
    for path, source in files.items():
        lines = [i for i, line in enumerate(source.splitlines(), 1)
                 if not line.lstrip().startswith("//") and pattern.search(line)]
        if lines:
            hits[path] = lines
    footprint(f"{label} ({sum(map(len, hits.values()))} sites)", hits)
    for path, lines in sorted(hits.items()):
        print(f"  {path}", *lines)


def drivers(root, files):
    dispatch = "crates/brokkr-drivers/src/drivers.rs"
    sites({dispatch: files[dispatch]}, "Vibe registration",
          r"^\s*(Vibe\(vibe::|AdapterKind::Vibe => Self::|Self::Vibe\()")
    sites({dispatch: files[dispatch]}, "test registration", r"^\s*Fake\(tests::")
    sites(files, "qualified kind", r"\bAdapterKind::Vibe\b")
    provider = {p: text for p, text in files.items()
                if p.startswith(("crates/brokkr-drivers/", "crates/brokkr-provider-io/"))}
    sites(provider, "provider libraries", r"\b(rusqlite|ureq)::")
    tree = subprocess.check_output([
        "cargo", "tree", "--locked", "--offline", "--all-features", "--target", "all",
        "--package", "brokkr-drivers", "--prefix", "none", "--format", "{p}",
    ], cwd=root, text=True)
    names = {line.split()[0] for line in tree.splitlines() if line.strip()}
    if "brokkr-drivers" not in names:
        raise ValueError("missing driver root")
    print("driver closure:", sorted(names & {"rusqlite", "ureq"}))


def store(files):
    ports = "crates/brokkr-store/src/ports"
    wide = files[ports + ".rs"].split("pub trait CoordinationStore {")[1].split("\n}")[0]
    capabilities = files.get(ports + "/capabilities.rs", "")
    methods = re.compile(r"^ +fn (\w+)\(", re.M)
    # Both capability tables expand into the legacy trait as well.
    traits = {}
    backend = methods.findall(wide)
    for name, body in re.findall(r"pub trait (\w+) \{(.*?)\n            \}", capabilities, re.S):
        traits[name] = methods.findall(body)
        backend.extend(traits[name])
    traits["CoordinationStore"] = backend
    print("trait methods:", {name: len(names) for name, names in traits.items()})
    http = files["crates/brokkr-store-http/src/server/dispatch.rs"]
    consumer = "list_queue" if "fn list_queue(" in http else "entry"
    bound = re.search(rf"fn {consumer}\(\w+: &dyn (\w+)", http)[1]
    print(f"HTTP {consumer}: {bound}, {len(traits[bound])} methods")
    sites(files, "list_queue calls", r"\.list_queue\(\)")
    sites(files, "list_queue declaration and implementations", r"\bfn list_queue\(&self\)")


def runtime(files):
    engine = "crates/brokkr-runtime/src/engine"
    dispatch = files[engine + "/dispatch.rs"]
    args = dispatch.split("fn start_dispatch", 1)[1].split(") ->", 1)[0]
    # Each parameter occupies a line in these snapshots, including tuple patterns.
    parameters = [line.strip() for line in args.splitlines()[2:] if line.strip()]
    print("start_dispatch arguments after self:", len(parameters), *parameters)
    for name, path in [("AttemptPlan", "/dispatch"), ("AttemptState", "")]:
        body = re.search(rf"struct {name}\b.*?\{{(.*?)\n\}}", files[engine + path + ".rs"], re.S)
        fields = re.findall(r"^    (\w+):", body[1], re.M) if body else []
        print(name, len(fields), *fields)
    sites(files, "turn reset", r"self\.attempt = AttemptState::default\(")
    sites(files, "retry readers", r"\bfn read_member_retry\w*\(")
    retry = engine + "/operator/retry.rs"
    sites({retry: files[retry]}, "backend selectors", r"\.(as_sqlite_mut|ports_journal)\(")
    sites({retry: files[retry]}, "SQLite parameters", r"&mut Store\b")
    sites(files, "retry pair handoff", r"\bappend_member_retry\(")


def is_production(path):
    if any(part in {"tests", "benches", "examples", "test_support"} or part.endswith("_tests")
           for part in path.parts[:-1]):
        return False
    return path.name not in {"tests.rs", "test_support.rs"} and not path.name.endswith(
        ("_tests.rs", "_test.rs"))


def measure(revision):
    print(f"\n{revision}")
    with tempfile.TemporaryDirectory(dir=".forge") as root:
        archive = subprocess.check_output(
            ["git", "archive", revision, "Cargo.toml", "Cargo.lock", "crates"])
        subprocess.run(["tar", "-xf", "-", "-C", root], input=archive, check=True)
        files = {path.relative_to(root).as_posix(): path.read_text(encoding="utf-8")
                 for path in Path(root).glob("crates/*/src/**/*.rs")
                 if is_production(path.relative_to(root))}
        drivers(root, files)
        store(files)
        runtime(files)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", default=DEFAULT_BASELINE, help="before revision (default: %(default)s)")
    parser.add_argument("--target", default="HEAD", help="after revision (default: %(default)s)")
    args = parser.parse_args(argv)
    baseline, target = (git("rev-parse", "--verify", "--end-of-options", rev + "^{commit}")
                        for rev in (args.baseline, args.target))
    Path(".forge").mkdir(exist_ok=True)
    for revision in (baseline, target):
        measure(revision)
    # Count the net change under crates/, including tests.
    paths = git("diff", "--name-only", baseline, target, "--", "crates").splitlines()
    footprint(f"{baseline}..{target}", paths)


if __name__ == "__main__":
    main()
