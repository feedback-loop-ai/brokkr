//! One capture for a span. Only a judged view can supply discovery,
//! while data reads always use decision 0164's isolated environment.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::process::Command;

use super::{ArmRefusal, ConfigScope};

macro_rules! variables {
    ($name:ident { $($variant:ident => $key:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum $name { $($variant),+ }

        impl $name {
            fn parse(key: &OsStr) -> Option<Self> {
                $(if key == $key { return Some(Self::$variant); })+
                None
            }

            fn name(self) -> &'static str {
                match self { $(Self::$variant => $key),+ }
            }
        }
    };
}

variables!(LocationVar {
    Home => "HOME",
    Xdg => "XDG_CONFIG_HOME",
    Global => "GIT_CONFIG_GLOBAL",
    System => "GIT_CONFIG_SYSTEM",
    NoSystem => "GIT_CONFIG_NOSYSTEM",
});

variables!(DirectionVar {
    Dir => "GIT_DIR",
    WorkTree => "GIT_WORK_TREE",
    Common => "GIT_COMMON_DIR",
    Objects => "GIT_OBJECT_DIRECTORY",
    Alternates => "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    Template => "GIT_TEMPLATE_DIR",
});

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RefusedVariable {
    Location(LocationVar),
    Direction(DirectionVar),
}

impl RefusedVariable {
    pub fn name(self) -> &'static str {
        match self {
            Self::Location(var) => var.name(),
            Self::Direction(var) => var.name(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CommandScopeVar {
    Count,
    Parameters,
    Key(usize),
    Value(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum GitEnvVar {
    Location(LocationVar),
    CommandScope(CommandScopeVar),
    Direction(DirectionVar),
    OtherGit,
    NotGit,
}

fn index(name: &[u8], prefix: &[u8]) -> Option<usize> {
    let digits = name.strip_prefix(prefix)?;
    if (digits.len() > 1 && digits.starts_with(b"0")) || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

pub(super) fn classify_env(key: &OsStr) -> GitEnvVar {
    if let Some(var) = LocationVar::parse(key) {
        return GitEnvVar::Location(var);
    }
    let bytes = key.as_bytes();
    if !bytes.starts_with(b"GIT_") {
        return GitEnvVar::NotGit;
    }
    if let Some(var) = DirectionVar::parse(key) {
        return GitEnvVar::Direction(var);
    }
    let var = match bytes {
        b"GIT_CONFIG_COUNT" => CommandScopeVar::Count,
        b"GIT_CONFIG_PARAMETERS" => CommandScopeVar::Parameters,
        _ => {
            if let Some(n) = index(bytes, b"GIT_CONFIG_KEY_") {
                CommandScopeVar::Key(n)
            } else if let Some(n) = index(bytes, b"GIT_CONFIG_VALUE_") {
                CommandScopeVar::Value(n)
            } else {
                return GitEnvVar::OtherGit;
            }
        }
    };
    GitEnvVar::CommandScope(var)
}

pub(super) struct InheritedEnv {
    variables: BTreeMap<OsString, OsString>,
}

pub struct GitEnvironment {
    pub(super) program: OsString,
    pub(super) inherited: InheritedEnv,
}

impl GitEnvironment {
    pub fn capture() -> Self {
        Self {
            program: "git".into(),
            inherited: InheritedEnv {
                variables: std::env::vars_os().collect(),
            },
        }
    }
}

pub(super) struct EngineReadEnv<'a>(pub(super) &'a InheritedEnv);

impl EngineReadEnv<'_> {
    pub(super) fn command(&self, program: &OsStr) -> Command {
        super::scrubbed_git_command_with_env(program, &self.0.variables, ConfigScope::Isolated)
    }
}

pub(super) struct ObservedEnv<'a> {
    variables: BTreeMap<&'a OsStr, &'a OsStr>,
}

impl<'a> ObservedEnv<'a> {
    pub(super) fn judge(env: &'a InheritedEnv) -> Result<Self, ArmRefusal> {
        let count = env
            .variables
            .get(OsStr::new("GIT_CONFIG_COUNT"))
            .and_then(|value| value.to_str()?.trim_start().parse::<usize>().ok())
            .unwrap_or_default();
        let mut variables = BTreeMap::new();
        for (key, value) in &env.variables {
            let refuse = |variable| ArmRefusal::Environment {
                variable,
                value: value.clone(),
            };
            match classify_env(key) {
                GitEnvVar::Direction(var) => return Err(refuse(RefusedVariable::Direction(var))),
                GitEnvVar::Location(var) => {
                    if var != LocationVar::NoSystem && invalid_location(value) {
                        return Err(refuse(RefusedVariable::Location(var)));
                    }
                }
                GitEnvVar::CommandScope(CommandScopeVar::Key(n) | CommandScopeVar::Value(n)) => {
                    if n >= count {
                        continue;
                    }
                }
                GitEnvVar::CommandScope(CommandScopeVar::Count | CommandScopeVar::Parameters)
                | GitEnvVar::NotGit => {}
                GitEnvVar::OtherGit => continue,
            }
            variables.insert(key.as_os_str(), value.as_os_str());
        }
        Ok(Self { variables })
    }

    pub(super) fn command(&self, program: &OsStr) -> Command {
        let mut cmd = Command::new(program);
        cmd.env_clear().envs(&self.variables);
        super::pin_programs(cmd, super::Hooks::Observe)
    }
}

fn invalid_location(value: &OsStr) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && (!bytes.starts_with(b"/")
            || bytes.contains(&b'\n')
            || bytes
                .split(|&byte| byte == b'/')
                .any(|part| matches!(part, b"." | b"..")))
}

#[cfg(test)]
#[path = "tests/env.rs"]
mod tests;
