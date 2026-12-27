//! A small test launcher for the supplied Git program (design DD15,
//! task 5.4). It lives in its own temporary directory, outside every
//! fixture checkout and unreachable from a boxed body, and records each
//! started invocation with length-delimited fields: working directory,
//! program, complete argv and the relevant pinned environment.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::Fixture;

const MAGIC: &str = "forge-git-launch-v1";
const PINNED: [&str; 7] = [
    "GIT_DIR",
    "GIT_COMMON_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_CEILING_DIRECTORIES",
];

#[derive(Debug, thiserror::Error)]
pub enum LaunchLogError {
    #[error("launch record is missing at {}", .0.display())]
    Missing(PathBuf),
    #[error("launch record could not be read at {}: {source}", .path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("launch record is truncated at {path} after {offset} bytes")]
    Truncated { path: PathBuf, offset: usize },
    #[error("launch record at {path} is malformed at {offset}: {detail}")]
    Malformed {
        path: PathBuf,
        offset: usize,
        detail: String,
    },
    #[error("launch record at {path} has unknown magic {magic:?}")]
    UnknownMagic { path: PathBuf, magic: String },
}

/// One invocation the supplied program started.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LaunchStart {
    pub program: PathBuf,
    pub cwd: PathBuf,
    pub argv: Vec<OsString>,
    pub pinned: BTreeMap<&'static str, OsString>,
}

impl LaunchStart {
    pub fn argv_strings(&self) -> Vec<String> {
        self.argv
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }
}

/// The installed launcher and where it records starts.
pub struct Launcher {
    _owner: tempfile::TempDir,
    pub program: PathBuf,
    pub log: PathBuf,
}

fn find_git_in(path: &std::ffi::OsStr) -> PathBuf {
    for dir in std::env::split_paths(path) {
        let candidate = dir.join("git");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("/usr/bin/git")
}

fn find_git() -> PathBuf {
    find_git_in(&std::env::var_os("PATH").unwrap_or_default())
}

fn quote(path: &Path) -> String {
    let text = path.to_string_lossy();
    format!("'{}'", text.replace('\'', "'\\''"))
}

impl Launcher {
    fn script(real: &Path, log: &Path) -> String {
        let mut script = String::from("#!/bin/sh\nLC_ALL=C\nlog=");
        script.push_str(&quote(log));
        script.push_str("\n{\n");
        script.push_str("  emit() { printf '%s:' \"${#1}\"; printf '%s' \"$1\"; }\n");
        script.push_str("  emit ");
        script.push_str(&quote(Path::new(MAGIC)));
        script.push('\n');
        script.push_str("  cwd=$(/bin/pwd -P)\n");
        script.push_str("  emit \"$cwd\"\n");
        script.push_str("  emit \"$0\"\n");
        script.push_str("  emit \"$#\"\n");
        script.push_str("  for a in \"$@\"; do emit \"$a\"; done\n");
        for name in PINNED {
            script.push_str(&format!("  emit \"${{{name}-}}\"\n"));
        }
        script.push_str("} >> \"$log\"\n");
        script.push_str("exec ");
        script.push_str(&quote(real));
        script.push_str(" \"$@\"\n");
        script
    }

    /// Install a launcher and point `fixture.program` at it.
    pub fn install(fixture: &mut Fixture) -> Self {
        let owner = tempfile::tempdir().unwrap();
        let program = owner.path().join("git-launch");
        let log = owner.path().join("launches.log");
        let real = find_git();
        fs::write(&program, Self::script(&real, &log)).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        fixture.program = program.clone();
        Self {
            _owner: owner,
            program,
            log,
        }
    }

    /// Decode the recorded starts once; a missing, incomplete or corrupt
    /// record is an error, never an empty trace.
    pub fn decode(&self) -> Result<Vec<LaunchStart>, LaunchLogError> {
        let bytes = match fs::read(&self.log) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(LaunchLogError::Missing(self.log.clone()));
            }
            Err(source) => {
                return Err(LaunchLogError::Io {
                    path: self.log.clone(),
                    source,
                })
            }
        };
        decode_bytes(&self.log, &bytes)
    }
}

fn field(path: &Path, bytes: &[u8], at: &mut usize) -> Result<Vec<u8>, LaunchLogError> {
    if *at >= bytes.len() {
        return Err(LaunchLogError::Truncated {
            path: path.to_path_buf(),
            offset: *at,
        });
    }
    let rest = &bytes[*at..];
    let Some(colon) = rest.iter().position(|&b| b == b':') else {
        return Err(LaunchLogError::Malformed {
            path: path.to_path_buf(),
            offset: *at,
            detail: "field has no length".into(),
        });
    };
    let length_text =
        std::str::from_utf8(&rest[..colon]).map_err(|_| LaunchLogError::Malformed {
            path: path.to_path_buf(),
            offset: *at,
            detail: "non-utf8 field length".into(),
        })?;
    let length: usize = length_text.parse().map_err(|_| LaunchLogError::Malformed {
        path: path.to_path_buf(),
        offset: *at,
        detail: format!("invalid field length {length_text:?}"),
    })?;
    let start = *at + colon + 1;
    let end = start.checked_add(length).ok_or(LaunchLogError::Malformed {
        path: path.to_path_buf(),
        offset: *at,
        detail: "field length overflow".into(),
    })?;
    if end > bytes.len() {
        return Err(LaunchLogError::Truncated {
            path: path.to_path_buf(),
            offset: *at,
        });
    }
    *at = end;
    Ok(bytes[start..end].to_vec())
}

fn text(path: &Path, bytes: &[u8], at: &mut usize) -> Result<OsString, LaunchLogError> {
    use std::os::unix::ffi::OsStringExt;
    Ok(OsString::from_vec(field(path, bytes, at)?))
}

fn decode_bytes(path: &Path, bytes: &[u8]) -> Result<Vec<LaunchStart>, LaunchLogError> {
    let mut starts = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let magic = field(path, bytes, &mut at)?;
        if magic != MAGIC.as_bytes() {
            return Err(LaunchLogError::UnknownMagic {
                path: path.to_path_buf(),
                magic: String::from_utf8_lossy(&magic).into_owned(),
            });
        }
        let cwd = text(path, bytes, &mut at)?;
        let program = text(path, bytes, &mut at)?;
        let count = text(path, bytes, &mut at)?;
        let count: usize =
            count
                .to_string_lossy()
                .parse()
                .map_err(|_| LaunchLogError::Malformed {
                    path: path.to_path_buf(),
                    offset: at,
                    detail: "invalid argument count".into(),
                })?;
        let mut argv = Vec::with_capacity(count);
        for _ in 0..count {
            argv.push(text(path, bytes, &mut at)?);
        }
        let mut pinned = BTreeMap::new();
        for name in PINNED {
            pinned.insert(name, text(path, bytes, &mut at)?);
        }
        starts.push(LaunchStart {
            program: PathBuf::from(program),
            cwd: PathBuf::from(cwd),
            argv,
            pinned,
        });
    }
    Ok(starts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hands::git::corpus::{Layout, Ordinary};

    #[test]
    fn find_git_in_falls_back_when_absent() {
        assert_eq!(
            find_git_in(std::ffi::OsStr::new("")),
            PathBuf::from("/usr/bin/git")
        );
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("git");
        fs::write(&fake, "#!/bin/sh\n").unwrap();
        assert_eq!(find_git_in(dir.path().as_os_str()), fake);
    }

    #[test]
    fn launcher_decode_reports_missing_and_io_errors() {
        let mut fixture = Layout::Ordinary(Ordinary::Plain).build();
        let launcher = Launcher::install(&mut fixture);
        assert!(matches!(launcher.decode(), Err(LaunchLogError::Missing(_))));

        fs::create_dir(&launcher.log).unwrap();
        assert!(matches!(launcher.decode(), Err(LaunchLogError::Io { .. })));
    }

    #[test]
    fn decode_bytes_rejects_truncated_malformed_and_bad_magic() {
        let path = Path::new("launches.log");
        let magic_field = format!("{}:{MAGIC}", MAGIC.len());

        // Truncated right after magic (hits *at >= bytes.len() in field).
        assert!(matches!(
            decode_bytes(path, magic_field.as_bytes()),
            Err(LaunchLogError::Truncated { .. })
        ));
        // Field with no colon.
        assert!(matches!(
            decode_bytes(path, b"nocolon"),
            Err(LaunchLogError::Malformed { .. })
        ));
        // Non-UTF8 field length.
        assert!(matches!(
            decode_bytes(path, b"\xff:abc"),
            Err(LaunchLogError::Malformed { .. })
        ));
        // Non-numeric field length.
        assert!(matches!(
            decode_bytes(path, b"abc:def"),
            Err(LaunchLogError::Malformed { .. })
        ));
        // Field length overflow.
        assert!(matches!(
            decode_bytes(path, format!("{}:x", usize::MAX).as_bytes()),
            Err(LaunchLogError::Malformed { .. })
        ));
        // Truncated payload (end > bytes.len()).
        assert!(matches!(
            decode_bytes(path, b"99:short"),
            Err(LaunchLogError::Truncated { .. })
        ));
        // Unknown magic.
        assert!(matches!(
            decode_bytes(path, b"3:bad"),
            Err(LaunchLogError::UnknownMagic { .. })
        ));
        // Invalid argument count.
        let bad_count = format!("{magic_field}1:/1:g3:NaN");
        assert!(matches!(
            decode_bytes(path, bad_count.as_bytes()),
            Err(LaunchLogError::Malformed { .. })
        ));
    }
}
