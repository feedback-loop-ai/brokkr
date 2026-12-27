//! Independent, bounded Git controls. The start and expected base belong
//! to the case, never to the pin or the answer under test.

use super::{name, Fixture};
use crate::hands::git::answers::{self, ConfigOrigin, ConfigSource};
use crate::hands::git::{ConfigListing, Listing};
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::hands::git) enum Probe<'a> {
    GitDir,
    CommonDir,
    Toplevel,
    Hooks,
    CountObjects,
    Scoped,
    Own(&'a Path),
    Child(&'a Path, &'a str),
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::hands::git) enum Observation {
    Directory(PathBuf),
    Alternates(Vec<PathBuf>),
    Listing(ConfigListing),
    Absent,
    Regular { mode: u32, bytes: Vec<u8> },
}

pub(in crate::hands::git) struct Plain<'a> {
    fixture: &'a Fixture,
    start: &'a Path,
    version: String,
}

impl<'a> Plain<'a> {
    pub(in crate::hands::git) fn at(fixture: &'a Fixture, start: &'a Path) -> Self {
        let version = fixture.run(&fixture.root, &["version"]);
        answers::GitVersion::parse(version.as_bytes()).unwrap();
        eprintln!(
            "{} {} at {}",
            std::env::consts::OS,
            version.trim_end(),
            start.display()
        );
        Self {
            fixture,
            start,
            version,
        }
    }

    fn answer(&self, args: &[&str]) -> Vec<u8> {
        let out = self.fixture.output(self.start, args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?} {} {}",
            self.version,
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }

    fn directory_path(&self, flags: &[&str]) -> PathBuf {
        let args = [&["rev-parse", "--path-format=absolute"][..], flags].concat();
        answers::directory(&self.answer(&args)).unwrap()
    }

    fn directory(&self, flags: &[&str]) -> Observation {
        Observation::Directory(self.directory_path(flags))
    }

    fn collect(&self, probe: Probe<'_>) -> Observation {
        match probe {
            Probe::GitDir => self.directory(&["--absolute-git-dir"]),
            Probe::CommonDir => self.directory(&["--git-common-dir"]),
            Probe::Toplevel => self.directory(&["--show-toplevel"]),
            Probe::Hooks => self.directory(&["--git-path", "hooks"]),
            Probe::CountObjects => {
                let bytes = self.answer(&["count-objects", "-v"]);
                Observation::Alternates(answers::CountObjects::parse(&bytes).unwrap().0)
            }
            Probe::Scoped => {
                let bytes =
                    self.answer(&["config", "--list", "--show-origin", "--show-scope", "-z"]);
                Observation::Listing(ConfigListing::report(&bytes).unwrap())
            }
            Probe::Own(file) => {
                let bytes = self.answer(&[
                    "config",
                    "--file",
                    name(file),
                    "--no-includes",
                    "--list",
                    "-z",
                ]);
                Observation::Listing(ConfigListing::parse(&bytes, Listing::OwnFile).unwrap())
            }
            Probe::Child(base, child) => {
                assert!(base.starts_with(&self.fixture.root));
                let path = base.join(child);
                let metadata = match fs::symlink_metadata(&path) {
                    Ok(metadata) => metadata,
                    Err(error) if error.kind() == ErrorKind::NotFound => {
                        return Observation::Absent
                    }
                    Err(error) => panic!("{}: {error}", path.display()),
                };
                assert!(metadata.is_file(), "{path:?}");
                assert!(path.canonicalize().unwrap().starts_with(&self.fixture.root));
                Observation::Regular {
                    mode: metadata.permissions().mode() & 0o7777,
                    bytes: fs::read(path).unwrap(),
                }
            }
        }
    }

    pub(in crate::hands::git) fn check(&self, probe: Probe<'_>, expected: Observation) {
        let actual = self.collect(probe);
        assert_eq!(
            actual, expected,
            "{} {probe:?} at {:?}",
            self.version, self.start
        );
    }

    pub(in crate::hands::git) fn listing(&self, probe: Probe<'_>) -> ConfigListing {
        match self.collect(probe) {
            Observation::Listing(list) => list,
            Observation::Absent
            | Observation::Regular { .. }
            | Observation::Directory(_)
            | Observation::Alternates(_) => {
                panic!("expected listing from {probe:?}")
            }
        }
    }

    /// Git reads the relative file names in its report after moving to
    /// the worktree top. Check each raw origin before resolving there.
    pub(in crate::hands::git) fn local(
        &self,
        list: &ConfigListing,
        key: &str,
        expected: &[(&Path, &Path, &str)],
    ) {
        use crate::hands::git::answers::{ConfigValue, ListedScope};
        let rows: Vec<_> = list
            .0
            .iter()
            .filter(|row| row.key == key.as_bytes())
            .collect();
        assert_eq!(
            rows.len(),
            expected.len(),
            "{} {key} {rows:?}",
            self.version
        );
        for (row, (raw, location, value)) in rows.into_iter().zip(expected) {
            let ConfigSource::Report(ListedScope::Local, ConfigOrigin::File(file)) = &row.source
            else {
                panic!("{row:?}")
            };
            assert_eq!(file.path().as_os_str(), raw.as_os_str());
            assert_eq!(
                self.fixture.repo.join(file.path()).canonicalize().unwrap(),
                *location
            );
            assert_eq!(row.value, ConfigValue::Explicit(value.as_bytes().to_vec()));
        }
    }

    pub(in crate::hands::git) fn hooks(
        &self,
        expected: &Path,
        child: &str,
        contents: Option<&[u8]>,
    ) {
        let base = self.directory_path(&["--git-path", "hooks"]);
        assert_eq!(
            base.as_os_str(),
            expected.as_os_str(),
            "{} from {:?}",
            self.version,
            self.start
        );
        let entry = match contents {
            None => Observation::Absent,
            Some(bytes) => Observation::Regular {
                mode: 0o644,
                bytes: bytes.to_vec(),
            },
        };
        self.check(Probe::Child(&base, child), entry);
    }
}

#[cfg(test)]
mod tests {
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
}
