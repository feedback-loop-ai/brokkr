//! `brokkr hands`: the box's server and its one-shot runner (decision
//! 0043). Its clap definition moved here from `lib.rs`, frozen at its
//! baseline, when both verbs gained the reach sealed at admission
//! (decision 0065 slice two, U8a2c).

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use brokkr_hands::broker::Refusal;
use brokkr_hands::hands::{
    self, Base64UrlError, BindRefusal, HandsBoundary, HandsSpec, Keyed, Placement, Sealed, Session,
    SessionError, SpecRefusal, Termination, REACH_BASE64URL_OPTION, REACH_OPTION,
    SPEC_BASE64URL_OPTION, SPEC_OPTION,
};
use brokkr_runtime::places::SkipError;
use clap::builder::ArgPredicate;
use clap::Subcommand;

use crate::Exit;

const DEFAULT_SPEC: &str = "\"workspace\"";

fn reach_help() -> String {
    format!(
        "The reach sealed at admission as JSON, which every box is built from (U8a2c). Pass either `--{REACH_OPTION}` or `--{REACH_BASE64URL_OPTION}`"
    )
}

fn reach_base64url_help() -> String {
    format!(
        "The reach sealed at admission as unpadded base64url of its JSON bytes. Pass either `--{REACH_OPTION}` or `--{REACH_BASE64URL_OPTION}`"
    )
}

fn spec_help() -> String {
    format!(
        "The box spec as JSON: {{\"kind\":\"workspace\",\"network\":…,\"binds\":[…]}}. Pass either `--{SPEC_OPTION}` or `--{SPEC_BASE64URL_OPTION}`; omitting both uses `{DEFAULT_SPEC}`"
    )
}

fn spec_base64url_help() -> String {
    format!(
        "The box spec as unpadded base64url of its JSON bytes. Pass either `--{SPEC_OPTION}` or `--{SPEC_BASE64URL_OPTION}`"
    )
}

#[derive(Subcommand, Debug)]
pub enum HandsCommand {
    /// Serve the one `workspace` tool over MCP (newline-delimited JSON-RPC
    /// on stdio); every call runs `bash -lc <command>` inside the box.
    Serve {
        /// The worktree, bound read-write at its own path.
        #[arg(long)]
        workdir: PathBuf,
        /// The engine's artifact root, which the box never writes (U8a).
        #[arg(long)]
        artifacts: PathBuf,
        #[arg(
            long = REACH_OPTION,
            required_unless_present = "reach_base64url",
            help = reach_help()
        )]
        reach: Option<String>,
        #[arg(
            long = REACH_BASE64URL_OPTION,
            allow_hyphen_values = true,
            help = reach_base64url_help()
        )]
        reach_base64url: Option<String>,
        #[arg(
            long = SPEC_OPTION,
            default_value = DEFAULT_SPEC,
            default_value_if("spec_base64url", ArgPredicate::IsPresent, None),
            help = spec_help()
        )]
        spec: Option<String>,
        #[arg(
            long = SPEC_BASE64URL_OPTION,
            allow_hyphen_values = true,
            help = spec_base64url_help()
        )]
        spec_base64url: Option<String>,
        #[command(flatten)]
        container: container::ContainerArgs,
    },
    /// Run one command whole inside the box with stdio passed through —
    /// how a deterministic `exec` seat holds a gate. Exits with the
    /// command's own code.
    Exec {
        /// The worktree, bound read-write at its own path.
        #[arg(long)]
        workdir: PathBuf,
        /// The engine's artifact root, as `serve` takes it.
        #[arg(long)]
        artifacts: PathBuf,
        /// The reach sealed at admission, as `serve` takes it.
        #[arg(long = REACH_OPTION)]
        reach: String,
        /// Strategy root, bound read-only at /runtime/bundle.
        #[arg(long)]
        bundle_root: Option<PathBuf>,
        /// The box spec as JSON, as `serve` takes it.
        #[arg(long = SPEC_OPTION, default_value = DEFAULT_SPEC)]
        spec: String,
        #[command(flatten)]
        container: container::ContainerArgs,
        /// The command and its arguments, run inside the box.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        command: Vec<String>,
    },
}

/// Payload-free variant of [`BindRefusal`]: holds no key or path taken from a
/// decoded `--spec-base64url` document in either `Display` or `Debug` (#1277).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BindRefusalKind {
    NotObject,
    UnknownKey,
    NoPath,
    Mode,
    MaskNotArray,
    MaskName,
}

impl From<BindRefusal> for BindRefusalKind {
    fn from(refusal: BindRefusal) -> Self {
        match refusal {
            BindRefusal::NotObject => Self::NotObject,
            BindRefusal::UnknownKey { .. } => Self::UnknownKey,
            BindRefusal::NoPath => Self::NoPath,
            BindRefusal::Mode { .. } => Self::Mode,
            BindRefusal::MaskNotArray { .. } => Self::MaskNotArray,
            BindRefusal::MaskName { .. } => Self::MaskName,
        }
    }
}

impl fmt::Display for BindRefusalKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotObject => "Bind::NotObject",
            Self::UnknownKey => "Bind::UnknownKey",
            Self::NoPath => "Bind::NoPath",
            Self::Mode => "Bind::Mode",
            Self::MaskNotArray => "Bind::MaskNotArray",
            Self::MaskName => "Bind::MaskName",
        })
    }
}

/// Payload-free variant of [`SpecRefusal`] carried by
/// [`DocumentError::EncodedSpec`]: drops every field name, value and fragment
/// taken from a decoded `--spec-base64url` document so neither `Display` nor
/// `Debug` retains decoded text (#1277).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpecRefusalKind {
    UnknownKind,
    NotKindOrObject,
    Boundary,
    UnknownKey,
    Kind,
    MaxCpus,
    Egress,
    Network,
    BindsNotArray,
    Bind(BindRefusalKind),
}

impl From<SpecRefusal> for SpecRefusalKind {
    fn from(refusal: SpecRefusal) -> Self {
        match refusal {
            SpecRefusal::UnknownKind { .. } => Self::UnknownKind,
            SpecRefusal::NotKindOrObject { .. } => Self::NotKindOrObject,
            SpecRefusal::Boundary => Self::Boundary,
            SpecRefusal::UnknownKey { .. } => Self::UnknownKey,
            SpecRefusal::Kind => Self::Kind,
            SpecRefusal::MaxCpus { .. } => Self::MaxCpus,
            SpecRefusal::EgressNetwork | SpecRefusal::Egress { .. } => Self::Egress,
            SpecRefusal::Network { .. } => Self::Network,
            SpecRefusal::BindsNotArray => Self::BindsNotArray,
            SpecRefusal::Bind(bind) => Self::Bind(bind.into()),
        }
    }
}

impl fmt::Display for SpecRefusalKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownKind => f.write_str("UnknownKind"),
            Self::NotKindOrObject => f.write_str("NotKindOrObject"),
            Self::Boundary => f.write_str("Boundary"),
            Self::UnknownKey => f.write_str("UnknownKey"),
            Self::Kind => f.write_str("Kind"),
            Self::MaxCpus => f.write_str("MaxCpus"),
            Self::Egress => f.write_str("Egress"),
            Self::Network => f.write_str("Network"),
            Self::BindsNotArray => f.write_str("BindsNotArray"),
            Self::Bind(bind) => write!(f, "{bind}"),
        }
    }
}

/// Why a `--reach` / `--reach-base64url` or `--spec` / `--spec-base64url`
/// argument was refused. Plain JSON spellings keep main's diagnostics byte
/// for byte; encoded spellings name the argument and failure class and hold
/// neither the raw argument value nor any decoded field, value, or serde
/// fragment in `Display` or `Debug`.
#[derive(Debug)]
pub(crate) enum DocumentError {
    MissingReach,
    BothSpellings {
        plain: &'static str,
        encoded: &'static str,
    },
    Encoded {
        flag: &'static str,
        cause: Base64UrlError,
    },
    PlainReach {
        cause: serde_json::Error,
    },
    PlainSpecJson {
        cause: serde_json::Error,
    },
    PlainSpec {
        cause: SpecRefusal,
    },
    EncodedReach {
        category: serde_json::error::Category,
    },
    EncodedSpecJson {
        category: serde_json::error::Category,
    },
    EncodedSpec {
        cause: SpecRefusalKind,
    },
}

fn json_category_name(category: serde_json::error::Category) -> &'static str {
    match category {
        serde_json::error::Category::Io => "Io",
        serde_json::error::Category::Syntax => "Syntax",
        serde_json::error::Category::Data => "Data",
        serde_json::error::Category::Eof => "Eof",
    }
}

impl fmt::Display for DocumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingReach => write!(
                f,
                "--{REACH_OPTION}: missing; pass either --{REACH_OPTION} or --{REACH_BASE64URL_OPTION}"
            ),
            Self::BothSpellings { plain, encoded } => write!(
                f,
                "--{plain}: both --{plain} and --{encoded} were given; pass only one"
            ),
            Self::Encoded { flag, cause } => write!(f, "--{flag}: {cause}"),
            Self::PlainReach { cause } => {
                write!(f, "--{REACH_OPTION}: {}: {cause}", Refusal::Identity)
            }
            Self::PlainSpecJson { cause } => write!(f, "{cause}"),
            Self::PlainSpec { cause } => write!(f, "--{SPEC_OPTION}: {cause}"),
            Self::EncodedReach { category } => write!(
                f,
                "--{REACH_BASE64URL_OPTION}: {}: decoded document is not a valid sealed reach ({})",
                Refusal::Identity,
                json_category_name(*category),
            ),
            Self::EncodedSpecJson { category } => write!(
                f,
                "--{SPEC_BASE64URL_OPTION}: decoded document is not valid JSON ({})",
                json_category_name(*category),
            ),
            Self::EncodedSpec { cause } => write!(
                f,
                "--{SPEC_BASE64URL_OPTION}: decoded document is not a valid hands spec ({cause})"
            ),
        }
    }
}

impl std::error::Error for DocumentError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::PlainReach { cause } | Self::PlainSpecJson { cause } => Some(cause),
            Self::PlainSpec { cause } => Some(cause),
            Self::MissingReach
            | Self::BothSpellings { .. }
            | Self::Encoded { .. }
            | Self::EncodedReach { .. }
            | Self::EncodedSpecJson { .. }
            | Self::EncodedSpec { .. } => None,
        }
    }
}

/// Whether `argv` invokes `hands serve` with neither `reach` nor
/// `reach_base64url` supplied, checked from clap's structured `ArgMatches`
/// state rather than rendered diagnostic text (#1277 V3, decision
/// 0127 ruling 2).
fn is_missing_serve_reach(argv: &[std::ffi::OsString], command: &clap::Command) -> bool {
    let matches = command
        .clone()
        .ignore_errors(true)
        .mut_subcommand("hands", |hands| {
            hands
                .ignore_errors(true)
                .mut_subcommand("serve", |serve| serve.ignore_errors(true))
        })
        .try_get_matches_from(argv);
    matches.ok().is_some_and(|matches| {
        matches
            .subcommand_matches("hands")
            .and_then(|hands| hands.subcommand_matches("serve"))
            .is_some_and(|serve| {
                serve.value_source("reach").is_none()
                    && serve.value_source("reach_base64url").is_none()
            })
    })
}

fn serve_args_slice(argv: &[std::ffi::OsString]) -> Option<&[std::ffi::OsString]> {
    let [_, hands, serve, rest @ ..] = argv else {
        return None;
    };
    (hands == "hands" && serve == "serve").then_some(rest)
}

fn matches_long_option(arg: &std::ffi::OsStr, name: &str) -> bool {
    let Some(rest) = arg
        .as_encoded_bytes()
        .strip_prefix(b"--")
        .and_then(|bytes| bytes.strip_prefix(name.as_bytes()))
    else {
        return false;
    };
    rest.is_empty() || rest.starts_with(b"=")
}

fn is_bare_encoded_option(arg: &std::ffi::OsStr) -> bool {
    arg.as_encoded_bytes()
        .strip_prefix(b"--")
        .is_some_and(|name| {
            name == REACH_BASE64URL_OPTION.as_bytes() || name == SPEC_BASE64URL_OPTION.as_bytes()
        })
}

fn has_encoded_serve_option(args: &[std::ffi::OsString]) -> bool {
    args.iter().any(|arg| {
        matches_long_option(arg, REACH_BASE64URL_OPTION)
            || matches_long_option(arg, SPEC_BASE64URL_OPTION)
    })
}

fn is_serve_option_token(arg: &std::ffi::OsStr, serve: &clap::Command) -> bool {
    serve.get_arguments().any(|opt| {
        opt.get_long()
            .is_some_and(|long| matches_long_option(arg, long))
            || opt
                .get_short()
                .is_some_and(|short| arg.as_encoded_bytes() == [b'-', short as u8])
    })
}

/// Build a payload-free `clap::Error` for `hands serve` naming only the error
/// kind and usage synopsis, so neither raw argument tokens nor decoded text
/// ever appear on stderr when an encoded option is present (#1277 V1,
/// decision 0127 ruling 4).
fn redacted_serve_error(mut cmd: clap::Command, kind: clap::error::ErrorKind) -> clap::Error {
    cmd.build();
    let serve = cmd
        .find_subcommand_mut("hands")
        .and_then(|hands| hands.find_subcommand_mut("serve"))
        .expect("hands serve subcommand");
    serve.error(
        kind,
        format!(
            "argument error ({kind:?}); argument values are omitted when an encoded document option is present"
        ),
    )
}

/// Refuse `hands serve` before clap parses when a bare encoded option is
/// immediately followed by another `hands serve` option token, instead of
/// letting `allow_hyphen_values = true` swallow that option name as a value
/// (#1277 V1, decision 0127 ruling 4).
pub(crate) fn refuse_encoded_option_as_value(
    argv: &[std::ffi::OsString],
    command: impl FnOnce() -> clap::Command,
) -> Option<clap::Error> {
    let args = serve_args_slice(argv)?;
    if !has_encoded_serve_option(args) {
        return None;
    }
    let mut cmd = command();
    cmd.build();
    let serve = cmd
        .find_subcommand("hands")
        .and_then(|hands| hands.find_subcommand("serve"))
        .expect("hands serve subcommand");
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            break;
        }
        if is_bare_encoded_option(arg)
            && iter
                .next()
                .is_some_and(|next| is_serve_option_token(next, serve))
        {
            return Some(redacted_serve_error(
                cmd,
                clap::error::ErrorKind::InvalidValue,
            ));
        }
    }
    None
}

/// Rewrite clap errors for `hands serve`: whenever an encoded option appears
/// anywhere in `hands serve`'s arguments, every refusal (`use_stderr()`) is
/// replaced with a payload-free error naming the error kind and usage (#1277
/// V1, decision 0127 ruling 4). When no encoded option is present,
/// plain-spelling diagnostics pass through unchanged (keeping main's exact
/// missing-reach usage order).
pub(crate) fn reformat_serve_clap_error(
    err: clap::Error,
    argv: &[std::ffi::OsString],
    command: impl FnOnce() -> clap::Command,
) -> clap::Error {
    if err.use_stderr() && serve_args_slice(argv).is_some_and(has_encoded_serve_option) {
        return redacted_serve_error(command(), err.kind());
    }
    reformat_missing_serve_reach(err, argv, command)
}

/// When `hands serve` fails clap validation because neither `--reach` nor
/// `--reach-base64url` was given, re-render the error with `--reach` marked
/// unconditionally required so clap emits main's exact usage order
/// (`--reach <REACH>` before `--spec <SPEC>`, #1277 V3, decision
/// 0127 ruling 2).
fn reformat_missing_serve_reach(
    err: clap::Error,
    argv: &[std::ffi::OsString],
    command: impl FnOnce() -> clap::Command,
) -> clap::Error {
    if err.kind() != clap::error::ErrorKind::MissingRequiredArgument {
        return err;
    }
    let cmd = command();
    if !is_missing_serve_reach(argv, &cmd) {
        return err;
    }
    cmd.mut_subcommand("hands", |hands| {
        hands.mut_subcommand("serve", |serve| {
            serve.mut_arg("reach", |reach| {
                reach
                    .required(true)
                    .required_unless_present(clap::builder::Resettable::<clap::Id>::Reset)
            })
        })
    })
    .try_get_matches_from(argv)
    .unwrap_err()
}

pub(crate) fn run(command: HandsCommand) -> anyhow::Result<ExitCode> {
    run_with(command, Session::placed)
}

/// Ask Git through `places::git_ignored`, extracting its detail string on
/// failure for `Placement::of`.
fn git_ignored_detail(dir: &Path, rel: &str) -> Result<bool, String> {
    brokkr_runtime::places::git_ignored(dir, rel).map_err(|error| match error {
        SkipError::Git { detail, .. } => detail,
        SkipError::Pin(refused) => refused.to_string(),
    })
}

/// The run state whose root is `keyed` placed for a box over `workdir` by
/// the one placement check, before any session entry is made (#1091 ar3):
/// every session tree stands in its session root under the engine's
/// protected per-user root, never in the worktree and never under the
/// engine's `TMPDIR` (#1091 ar14, W2); the proof is against the Git worktree that
/// contains the workdir, as Git itself names it from the workdir, never a
/// caller's walk (#1091 ar7, B2), and Git is asked through places.rs's
/// asker, in its own words where it cannot answer. Serve, exec and
/// doctor's probe each place their session here. Then the dead owners'
/// trees in that root are reaped, only once the run state's chain is
/// admitted by the descriptors the placement holds (#1091 ar11, R2), so a
/// chain the session made next refuses is never cleaned, and said on
/// stderr through the safe
/// renderer, as a run's start says its own (#468): with no session under
/// `TMPDIR`, the next hands start in the run state is the next start.
pub(crate) fn placement(workdir: &Path, keyed: &Keyed) -> anyhow::Result<Placement> {
    let placement = Placement::of(keyed, workdir, git_ignored_detail)?;
    let reaped = placement.reap();
    eprint!(
        "{}",
        reaped.lines_with(|tree| crate::render::Safe::new(tree).as_str().to_owned())
    );
    Ok(placement)
}

/// A run's start reaping the trees of hands sessions whose owners died,
/// each said on stderr through the safe renderer (#468): in the engine's
/// temporary directory, admitted by its descriptors (#1091 ar12, H3), and
/// in the session root of the run state's root `keyed` under the engine's
/// protected per-user root, where every box's session stands now (#1091
/// ar14, W2), so a run, resume or rerun collects a killed server's tree
/// with no hands start between. A tree at an old layout position in the
/// worktree is never reaped (#1091 ar15, H1): `brokkr queue sweep` and doctor
/// list it for the operator.
pub(crate) fn reap_at_start(keyed: Option<&Keyed>) {
    let reaped = [
        Some(hands::reap_dead_sessions()),
        keyed.map(hands::reap_keyed),
    ];
    for reaped in reaped.into_iter().flatten() {
        let safe = |tree: &str| crate::render::Safe::new(tree).as_str().to_owned();
        eprint!("{}", reaped.lines_with(safe));
    }
}

/// The run state's root a box of the reach `sealed` places its session in:
/// the key admission sealed beside the engine's HOME, never the artifact
/// root's parent (#1091 ar14, W3); a reach with no key or no HOME refuses,
/// typed ([`hands::Rootless`]).
fn anchored(workdir: &Path, sealed: &Sealed) -> anyhow::Result<Placement> {
    placement(workdir, &brokkr_hands::hands::keyed_reach(sealed)?)
}

/// A session `label` placed for a box over `workdir` in the root under
/// `home`, the person's own, of the run state a launch from it writes
/// ([`placement`]; brokkr-runtime's `places`), or why none is: doctor's
/// dialect probe takes its session here (#1091 ar4, ar8; ar14, W2). With
/// it comes that run state's artifact root, made if absent, the one its
/// box is handed, as exec's and serve's are the engine's (#1091 ar10, M1).
pub(crate) fn placed(
    label: &str,
    workdir: &Path,
    home: &Path,
) -> anyhow::Result<(Session, PathBuf)> {
    let state = brokkr_runtime::places::run_state(workdir)?;
    let keyed = Keyed::of(home, &state);
    let session = Session::placed(label, &placement(workdir, &keyed)?)?;
    let artifacts = std::path::absolute(state.join("artifacts"))?;
    std::fs::create_dir_all(&artifacts)?;
    Ok((session, artifacts))
}

#[cfg(test)]
thread_local! {
    /// The HOME a unit test hands the CLI's own verbs: the seam that keeps
    /// every test's run-state root under a HOME of its own.
    pub(crate) static HOME: std::cell::RefCell<PathBuf> = std::cell::RefCell::default();
}

/// The HOME the CLI's own verbs (doctor's probe, `brokkr queue sweep`) take the
/// run state's root under (#1091 ar14, W2): they run as the person, whose
/// HOME is the engine's, read as the broker reads it
/// ([`hands::engine_home`]); as named where it does not resolve, which the
/// protected walk refuses. A unit test has its own ([`HOME`]), empty
/// unless it sets one, so no test reaches the real HOME.
pub(crate) fn home() -> PathBuf {
    #[cfg(test)]
    return HOME.with_borrow(Clone::clone);
    #[cfg(not(test))]
    {
        let environment = std::env::vars().collect();
        hands::engine_home(&environment).unwrap_or_default()
    }
}

/// Parse a sealed reach JSON document directly into [`Sealed`] with no
/// intermediate `Value` or map: shared by both `--reach` and
/// `--reach-base64url` (#1277 V1).
fn parse_reach_doc(reach: &str) -> Result<Sealed, serde_json::Error> {
    serde_json::from_str(reach)
}

/// The reach `--reach` carries as plain JSON: one that does not read refuses
/// with MB3's identity cause, and no box is built.
fn parse_reach_plain(reach: &str) -> Result<Sealed, DocumentError> {
    parse_reach_doc(reach).map_err(|cause| DocumentError::PlainReach { cause })
}

/// The reach `--reach-base64url` carries after decoding: runs the exact same
/// `serde_json::from_str::<Sealed>` parse as `--reach`, then reduces any error
/// to its [`serde_json::error::Category`] so nothing decoded survives in
/// `Display` or `Debug` (#1277 V1, R3).
fn parse_reach_encoded(reach: &str) -> Result<Sealed, DocumentError> {
    parse_reach_doc(reach).map_err(|cause| DocumentError::EncodedReach {
        category: cause.classify(),
    })
}

enum SpecDocError {
    Json(serde_json::Error),
    Spec(SpecRefusal),
}

/// Both spec spellings refuse duplicate keys anywhere in a policy-bearing
/// document. Preserve decision 0127's last-wins reading for legacy specs.
fn parse_spec_doc(spec: &str) -> Result<HandsSpec, SpecDocError> {
    let raw = brokkr_core::canonical::parse_strict(spec)
        .or_else(
            |error| match serde_json::from_str::<serde_json::Value>(spec) {
                Ok(raw) if raw.get("egress").is_none() => Ok(raw),
                _ => Err(error),
            },
        )
        .map_err(SpecDocError::Json)?;
    HandsSpec::parse(&raw).map_err(SpecDocError::Spec)
}

/// The box spec `--spec` carries as plain JSON, keeping main's diagnostics
/// byte for byte.
fn parse_spec_plain(spec: &str) -> Result<HandsSpec, DocumentError> {
    parse_spec_doc(spec).map_err(|cause| match cause {
        SpecDocError::Json(cause) => DocumentError::PlainSpecJson { cause },
        SpecDocError::Spec(cause) => DocumentError::PlainSpec { cause },
    })
}

/// The box spec `--spec-base64url` carries after decoding: runs the exact same
/// parse as `--spec`, then reduces any error to its serde category or
/// payload-free [`SpecRefusalKind`] so no decoded text survives in `Display`
/// or `Debug` (#1277 V1, R3).
fn parse_spec_encoded(spec: &str) -> Result<HandsSpec, DocumentError> {
    parse_spec_doc(spec).map_err(|cause| match cause {
        SpecDocError::Json(err) => DocumentError::EncodedSpecJson {
            category: err.classify(),
        },
        SpecDocError::Spec(refusal) => DocumentError::EncodedSpec {
            cause: SpecRefusalKind::from(refusal),
        },
    })
}

fn resolve_serve_spec(
    spec: Option<String>,
    spec_base64url: Option<String>,
) -> Result<HandsSpec, DocumentError> {
    match (spec, spec_base64url) {
        (Some(_), Some(_)) => Err(DocumentError::BothSpellings {
            plain: SPEC_OPTION,
            encoded: SPEC_BASE64URL_OPTION,
        }),
        (plain, None) => parse_spec_plain(plain.as_deref().unwrap_or(DEFAULT_SPEC)),
        (None, Some(raw)) => {
            let json = hands::decode_base64url(&raw).map_err(|cause| DocumentError::Encoded {
                flag: SPEC_BASE64URL_OPTION,
                cause,
            })?;
            parse_spec_encoded(&json)
        }
    }
}

fn resolve_serve_reach(
    reach: Option<String>,
    reach_base64url: Option<String>,
) -> Result<Sealed, DocumentError> {
    match (reach, reach_base64url) {
        (Some(_), Some(_)) => Err(DocumentError::BothSpellings {
            plain: REACH_OPTION,
            encoded: REACH_BASE64URL_OPTION,
        }),
        (None, None) => Err(DocumentError::MissingReach),
        (Some(json), None) => parse_reach_plain(&json),
        (None, Some(raw)) => {
            let json = hands::decode_base64url(&raw).map_err(|cause| DocumentError::Encoded {
                flag: REACH_BASE64URL_OPTION,
                cause,
            })?;
            parse_reach_encoded(&json)
        }
    }
}

fn resolve_serve_documents(
    reach: Option<String>,
    reach_base64url: Option<String>,
    spec: Option<String>,
    spec_base64url: Option<String>,
) -> Result<(HandsSpec, Sealed), DocumentError> {
    let spec = resolve_serve_spec(spec, spec_base64url)?;
    let sealed = resolve_serve_reach(reach, reach_base64url)?;
    Ok((spec, sealed))
}

/// `run`, with the server's session made by `session`: the seam a test
/// fails to pin what a refused session prints.
fn run_with(
    command: HandsCommand,
    session: impl FnOnce(&str, &Placement) -> Result<Session, SessionError>,
) -> anyhow::Result<ExitCode> {
    match command {
        HandsCommand::Serve {
            workdir,
            artifacts,
            reach,
            reach_base64url,
            spec,
            spec_base64url,
            container,
        } => run_serve(
            (workdir, artifacts),
            (reach, reach_base64url, spec, spec_base64url),
            container,
            session,
        ),
        HandsCommand::Exec {
            workdir,
            artifacts,
            reach,
            bundle_root,
            spec,
            container,
            command,
        } => run_exec(
            (workdir, artifacts, bundle_root),
            (reach, spec),
            container,
            command,
        ),
    }
}

fn run_serve(
    (workdir, artifacts): (PathBuf, PathBuf),
    (reach, reach_base64url, spec, spec_base64url): (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    ),
    container: ContainerArgs,
    session: impl FnOnce(&str, &Placement) -> Result<Session, SessionError>,
) -> anyhow::Result<ExitCode> {
    // `DocumentError::Display` already carries the plain cause to keep
    // main's stderr text byte for byte while `Error::source` exposes
    // it to typed callers; `Error::msg` stops `lib.rs`'s `{error:#}`
    // from printing the cause a second time.
    let (spec, sealed) = resolve_serve_documents(reach, reach_base64url, spec, spec_base64url)
        .map_err(anyhow::Error::msg)?;
    let allowlist = container.validate_for_boundary()?;
    if container.boundary == HandsBoundary::Container {
        return container::serve_container(
            &workdir,
            &artifacts,
            &spec,
            &sealed,
            allowlist,
            container.policy(),
            container.scratch_root.as_deref(),
        );
    }
    // The session outlives every call: overlay upper layers live
    // here until the harness closes the server's stdin, or a
    // termination signal ends the server (#415). Its place is
    // proved first, so a refused one leaves nothing (#1091 ar3).
    let termination = Termination::observed(Exit::of_signal)?;
    let placement = anchored(&workdir, &sealed)?;
    let session = termination.session(|| session("serve", &placement))?;
    let stdin = std::io::stdin();
    let (input, output) = (stdin.lock(), std::io::stdout());
    let path = session.path().to_path_buf();
    let (work, root) = (&workdir, &artifacts);
    // Every call's box is built from the one reach it was served, in
    // the one session placed for its workdir, which it holds until
    // the server ends (#1091 ar4).
    let run: &hands::Executor = &move |spec, work, root, _, command, timeout| {
        hands::execute(spec, work, root, &sealed, &session, command, timeout)
    };
    hands::serve(input, output, work, root, &path, &spec, run)?;
    Ok(Exit::Completed.into())
}

fn run_exec(
    (workdir, artifacts, bundle_root): (PathBuf, PathBuf, Option<PathBuf>),
    (reach, spec): (String, String),
    container: ContainerArgs,
    command: Vec<String>,
) -> anyhow::Result<ExitCode> {
    let (spec, sealed) = (
        parse_spec_plain(&spec).map_err(anyhow::Error::msg)?,
        parse_reach_plain(&reach).map_err(anyhow::Error::msg)?,
    );
    let allowlist = container.validate_for_boundary()?;
    // Only the leading separator is ours; a command may carry
    // its own `--`.
    let command: Vec<String> = match command.first().map(String::as_str) {
        Some("--") => command[1..].to_vec(),
        _ => command,
    };
    if container.boundary == HandsBoundary::Container {
        return container::exec_container(
            &workdir,
            &spec,
            &sealed,
            &allowlist,
            container.policy(),
            container.scratch_root.as_deref(),
            &command,
        );
    }
    let placed = anchored(&workdir, &sealed)?;
    let bundle_root = bundle_root.as_deref();
    let ran = hands::run_boxed(
        &spec,
        &workdir,
        &placed,
        &artifacts,
        &sealed,
        bundle_root,
        &command,
    );
    let code = ran.map_err(anyhow::Error::msg)?;
    Ok(Exit::of_box(code).into())
}

mod container;
pub use container::ContainerArgs;

#[cfg(test)]
pub(crate) mod tests;
