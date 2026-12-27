use super::*;
use crate::hands::git::corpus::{Layout, Ordinary};

#[test]
fn observe_error_and_panic_paths() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let plain = Plain::at(&f, &f.repo);

    // answer() failure panic.
    assert!(std::panic::catch_unwind(|| {
        plain.answer(&["rev-parse", "--verify", "no-such-ref-1088"]);
    })
    .is_err());

    // listing() on non-listing probe panics.
    assert!(std::panic::catch_unwind(|| {
        plain.listing(Probe::GitDir);
    })
    .is_err());

    // local() on a non-Local-scope row panics.
    let list = ConfigListing(vec![answers::ConfigEntry {
        source: ConfigSource::Report(answers::ListedScope::Global, ConfigOrigin::CommandLine),
        key: b"user.name".to_vec(),
        value: answers::ConfigValue::Explicit(b"x".to_vec()),
    }]);
    assert!(std::panic::catch_unwind(|| {
        plain.local(&list, "user.name", &[(Path::new("a"), Path::new("b"), "x")]);
    })
    .is_err());

    // Probe::Child non-NotFound symlink_metadata error.
    let locked = f.root.join("locked-child");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let res = std::panic::catch_unwind(|| plain.collect(Probe::Child(&locked, "entry")));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(res.is_err());
}
