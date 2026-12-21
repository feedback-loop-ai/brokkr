//! Incoming seat argv parsed once into typed harness-neutral slots
//! (`SeatArgv`), the harness's parsed native grammar (`placed()`), and an
//! ordered outgoing argv builder (`ArgvBuilder`) (decision 0071 ruling 10;
//! decision 0133).

use crate::adapter_data::AdapterKind;
use crate::adapters::{effort_token, placed, probe};
use crate::native_controls::grammar::Command;

/// Per-harness slot grammar keeping [`SeatArgv`] aligned with each harness's
/// admitted flag spellings and legacy splitters (decision 0071 rulings 2 and 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValueForm {
    SeparateOnly,
    SeparateOrJoined,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShortModel {
    None,
    Separate(&'static str),
    Flexible(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExtraSlot {
    None,
    Sandbox,
    Patch,
}

#[derive(Debug, Clone, Copy)]
struct SlotGrammar {
    long_model: Option<&'static str>,
    model_form: ValueForm,
    short_model: ShortModel,
    effort_flag: &'static str,
    effort_form: ValueForm,
    extra: ExtraSlot,
}

impl SlotGrammar {
    fn for_kind(kind: AdapterKind) -> Option<Self> {
        match kind {
            AdapterKind::Exec => None,
            AdapterKind::Claude | AdapterKind::Lanetally => Some(Self {
                long_model: Some("--model"),
                model_form: ValueForm::SeparateOrJoined,
                short_model: ShortModel::None,
                effort_flag: "--effort",
                effort_form: ValueForm::SeparateOrJoined,
                extra: ExtraSlot::None,
            }),
            AdapterKind::Codex => Some(Self {
                long_model: Some("--model"),
                model_form: ValueForm::SeparateOrJoined,
                short_model: probe::model_flag(kind).map_or(ShortModel::None, ShortModel::Flexible),
                effort_flag: "--effort",
                effort_form: ValueForm::SeparateOrJoined,
                extra: ExtraSlot::Sandbox,
            }),
            AdapterKind::Dsh => Some(Self {
                long_model: Some("--model"),
                model_form: ValueForm::SeparateOnly,
                short_model: ShortModel::None,
                effort_flag: "--effort",
                effort_form: ValueForm::SeparateOrJoined,
                extra: ExtraSlot::Patch,
            }),
            // Qoder admits only separate `-m <model>` and `--reasoning-effort <level>`
            // (`adapters/qoder.json`, `adapters/qoder.rs` CONTROLS).
            AdapterKind::Qoder | AdapterKind::Grok => Some(Self {
                long_model: None,
                model_form: ValueForm::SeparateOnly,
                short_model: ShortModel::Separate("-m"),
                effort_flag: "--reasoning-effort",
                effort_form: ValueForm::SeparateOnly,
                extra: ExtraSlot::None,
            }),
            AdapterKind::Opencode => Some(Self {
                long_model: None,
                model_form: ValueForm::SeparateOnly,
                short_model: ShortModel::Separate("-m"),
                effort_flag: "--variant",
                effort_form: ValueForm::SeparateOnly,
                extra: ExtraSlot::None,
            }),
            AdapterKind::Muse => Some(Self {
                long_model: Some(super::muse::MODEL_FLAG),
                model_form: ValueForm::SeparateOnly,
                short_model: ShortModel::None,
                effort_flag: super::muse::EFFORT_FLAG,
                effort_form: ValueForm::SeparateOnly,
                extra: ExtraSlot::None,
            }),
            AdapterKind::Vibe => Some(Self {
                long_model: Some("--model"),
                model_form: ValueForm::SeparateOnly,
                short_model: ShortModel::None,
                effort_flag: "--thinking",
                effort_form: ValueForm::SeparateOnly,
                extra: ExtraSlot::None,
            }),
            AdapterKind::Pi => Some(Self {
                long_model: Some(super::pi::MODEL_FLAG),
                model_form: ValueForm::SeparateOnly,
                short_model: ShortModel::None,
                effort_flag: super::pi::THINKING_FLAG,
                effort_form: ValueForm::SeparateOnly,
                extra: ExtraSlot::None,
            }),
            // Agy admits only separate `--model <model>` and `--effort <level>`
            // (`adapters/agy.rs` CONTROLS).
            AdapterKind::Agy => Some(Self {
                long_model: Some("--model"),
                model_form: ValueForm::SeparateOnly,
                short_model: ShortModel::None,
                effort_flag: "--effort",
                effort_form: ValueForm::SeparateOnly,
                extra: ExtraSlot::None,
            }),
        }
    }
}

/// Incoming seat arguments parsed once into the five typed slots shared across
/// drivers (`model`, `effort`, `sandbox`, `patch`, `passthrough`), the parsed
/// native grammar [`Command`] where the harness has one, and the original raw
/// token slice for sealed `native_controls` verification and raw command
/// templates (`exec`).
///
/// Slice 1 (#347) reads `model` for migrated-driver route attribution,
/// `placed()` for `claude` / `lanetally` selector and restriction checks,
/// `passthrough` for `exec` command templates, and `raw()` for sealed
/// composition and `check_final` verification; `effort`, `sandbox`, `patch`,
/// and model-harness `passthrough` carry the typed slots specified by
/// decision 0133 ruling 3 for Slice 2's `codex`, `dsh`, `agy`, and `qoder`
/// migration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SeatArgv {
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) sandbox: Option<String>,
    pub(crate) patch: Option<String>,
    pub(crate) passthrough: Vec<String>,
    placed: Option<Command>,
    raw: Vec<String>,
}

impl SeatArgv {
    /// Parse incoming seat arguments once according to `kind`: `exec` keeps its
    /// command template verbatim in `passthrough`, while model harnesses parse
    /// the typed slots and native grammar [`Command`] once under their
    /// harness-specific [`SlotGrammar`].
    ///
    /// - `model`, `effort`, and `patch` capture the first valid occurrence and
    ///   leave duplicates in `passthrough` so harness-specific guards still see
    ///   and refuse them.
    /// - `sandbox` (`codex`) follows `codex exec` and `split_codex_sandbox`:
    ///   every valid `--sandbox <v>`, `--sandbox=<v>`, or `-s <v>` is consumed
    ///   last-wins, while disallowed spellings (`-s=…`), empty values, and
    ///   dangling or flag-occupied slots stay in `passthrough`.
    pub(crate) fn parse_for(kind: AdapterKind, extra: &[String]) -> Self {
        match SlotGrammar::for_kind(kind) {
            None => Self::raw_only(extra),
            Some(grammar) => Self::parse_with(kind, extra, grammar),
        }
    }

    fn raw_only(extra: &[String]) -> Self {
        Self {
            passthrough: extra.to_vec(),
            raw: extra.to_vec(),
            ..Self::default()
        }
    }

    fn parse_with(kind: AdapterKind, extra: &[String], grammar: SlotGrammar) -> Self {
        let mut parsed = Self {
            passthrough: Vec::with_capacity(extra.len()),
            placed: placed(kind.command_name(), extra),
            raw: extra.to_vec(),
            ..Self::default()
        };
        let mut at = 0;
        while at < extra.len() {
            if let Some(width) = parsed.take_known(extra, at, grammar) {
                at += width;
            } else {
                parsed.passthrough.push(extra[at].clone());
                at += 1;
            }
        }
        parsed
    }

    /// The exact raw slice handed to the driver, preserved for sealed
    /// `native_controls` verification and exact-token `check_final` checks.
    pub(crate) fn raw(&self) -> &[String] {
        &self.raw
    }

    /// The incoming argv parsed once under this harness's native grammar, if
    /// the harness has a modelled grammar and the argv parses cleanly under it.
    pub(crate) fn placed(&self) -> Option<&Command> {
        self.placed.as_ref()
    }

    fn take_known(&mut self, extra: &[String], at: usize, grammar: SlotGrammar) -> Option<usize> {
        if self.model.is_none() {
            if let Some((value, width)) = take_model(extra, at, grammar) {
                self.model = Some(value);
                return Some(width);
            }
        }
        if self.effort.is_none() {
            if let Some((value, width)) = take_effort(extra, at, grammar) {
                self.effort = Some(value);
                return Some(width);
            }
        }
        match grammar.extra {
            ExtraSlot::None => None,
            ExtraSlot::Sandbox => take_sandbox(extra, at).map(|(value, width)| {
                self.sandbox = Some(value);
                width
            }),
            ExtraSlot::Patch if self.patch.is_none() => {
                take_patch(extra, at).map(|(value, width)| {
                    self.patch = Some(value);
                    width
                })
            }
            ExtraSlot::Patch => None,
        }
    }
}

/// Take a separate value token after a flag, refusing missing, empty, or
/// flag-shaped (`-...`) tokens so a following option is never consumed as this
/// slot's value.
fn take_split_value(extra: &[String], at: usize) -> Option<(&str, usize)> {
    extra
        .get(at + 1)
        .map(String::as_str)
        .filter(|value| !value.is_empty() && !value.starts_with('-'))
        .map(|value| (value, 2))
}

fn take_long_flag<'a>(
    extra: &'a [String],
    at: usize,
    flag: &str,
    form: ValueForm,
) -> Option<(&'a str, usize)> {
    let part = &extra[at];
    if part == flag {
        return take_split_value(extra, at);
    }
    if form == ValueForm::SeparateOnly {
        return None;
    }
    part.strip_prefix(flag)
        .and_then(|rest| rest.strip_prefix('='))
        .filter(|value| !value.is_empty())
        .map(|value| (value, 1))
}

fn take_model(extra: &[String], at: usize, grammar: SlotGrammar) -> Option<(String, usize)> {
    if let Some(long) = grammar.long_model {
        if let Some((value, width)) = take_long_flag(extra, at, long, grammar.model_form) {
            return Some((value.to_string(), width));
        }
    }
    let (short, flexible) = match grammar.short_model {
        ShortModel::None => return None,
        ShortModel::Separate(flag) => (flag, false),
        ShortModel::Flexible(flag) => (flag, true),
    };
    let part = &extra[at];
    if part == short {
        return take_split_value(extra, at).map(|(value, width)| (value.to_string(), width));
    }
    if !flexible {
        return None;
    }
    let rest = part.strip_prefix(short)?;
    let value = rest.strip_prefix('=').unwrap_or(rest);
    (!value.is_empty()).then(|| (value.to_string(), 1))
}

fn take_effort(extra: &[String], at: usize, grammar: SlotGrammar) -> Option<(String, usize)> {
    let (raw, width) = take_long_flag(extra, at, grammar.effort_flag, grammar.effort_form)?;
    effort_token(raw).map(|level| (level, width))
}

fn take_sandbox(extra: &[String], at: usize) -> Option<(String, usize)> {
    if extra[at] == "-s" {
        return take_split_value(extra, at).map(|(value, width)| (value.to_string(), width));
    }
    take_long_flag(extra, at, "--sandbox", ValueForm::SeparateOrJoined)
        .map(|(value, width)| (value.to_string(), width))
}

fn take_patch(extra: &[String], at: usize) -> Option<(String, usize)> {
    // Only separate `--patch <overlay>` is admitted (matching `dsh_argv`).
    take_long_flag(extra, at, "--patch", ValueForm::SeparateOnly)
        .map(|(value, width)| (value.to_string(), width))
}

/// Ordered builder for outgoing per-harness argv (decision 0071 ruling 10;
/// decision 0133).
#[derive(Debug, Default)]
pub(crate) struct ArgvBuilder {
    argv: Vec<String>,
}

impl ArgvBuilder {
    pub(crate) fn new(program: impl Into<String>) -> Self {
        Self {
            argv: vec![program.into()],
        }
    }

    pub(crate) fn arg(mut self, value: impl Into<String>) -> Self {
        self.argv.push(value.into());
        self
    }

    pub(crate) fn args<I, S>(mut self, values: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.argv.extend(values.into_iter().map(Into::into));
        self
    }

    pub(crate) fn flag_opt(mut self, flag: &str, value: Option<&str>) -> Self {
        if let Some(value) = value {
            self.argv.push(flag.to_string());
            self.argv.push(value.to_string());
        }
        self
    }

    pub(crate) fn build(self) -> Vec<String> {
        self.argv
    }
}
