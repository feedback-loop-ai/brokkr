//! Why an unboxed exec site's pinned script was refused (decision 0046
//! ruling 4; decision 0048; decision 0049 ruling 3).
//!
//! `pinned_script` and its lookup half `pinned_key` refuse in this one
//! cause, so a test can name the check that fired. Its `Display` is the
//! operator's text byte for byte; `inline_hands_boundary` folds it into
//! the compile refusal, the one place it becomes text (#353).

use std::path::Path;

use crate::places::SkipError;

/// Why a pinned script was refused, each field borrowed from the argv,
/// its script token or the declaring layer's directory.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum PinnedScriptRefusal<'a> {
    /// The argv has no `--` ending `{brokkr} driver exec`.
    #[error("the dispatch carries no `--` after `exec`")]
    NoSeparator,
    /// An option token stands before the script.
    #[error(
        "'{token}' is an option token before the script; interpreters take no options here \
         (`bash -c` would run text, not pinned bytes)"
    )]
    OptionToken { token: &'a str },
    /// A path token that is not `./`-relative.
    #[error(
        "'{token}' is spelled as a path that is not `./`-relative to the bundle; only a `./` \
         script the manifest walk pins is admitted unboxed"
    )]
    Spelled { token: &'a str },
    /// The argv after `--` holds bare interpreter names only.
    #[error(
        "the command names no `./`-relative script after its interpreters ({})",
        .after.join(" ")
    )]
    NoScript { after: &'a [String] },
    /// A component holds one of decision 0048's startup metacharacters.
    #[error(
        "'{token}' has component {component:?} containing refused startup character \
         {character:?}; rename the component to meet the pinned-script admission rule \
         (decision 0048; decision 0046 ruling 4)"
    )]
    Startup {
        token: &'a str,
        component: &'a str,
        character: char,
    },
    /// A component is empty, `.`, `..` or a drive.
    #[error(
        "'{token}' is not a plain `./`-relative path: every component is a plain name, never \
         `..`, `.`, empty, a `\\` or a drive"
    )]
    NotPlain { token: &'a str },
    /// Git could not say whether the walk pins the script.
    #[error(transparent)]
    Git(SkipError),
    /// The manifest walk skips the script's path.
    #[error("'{token}' names a path the manifest walk does not pin ({relative} is {holds})")]
    Unpinned {
        token: &'a str,
        relative: &'a str,
        holds: &'static str,
    },
    /// No regular file stands at the script's path.
    #[error(
        "'{token}' names no regular file under the declaring layer {}",
        .dir.display()
    )]
    NotAFile { token: &'a str, dir: &'a Path },
}

/// The bundle's own pinned script, read off a RAW exec dispatch before
/// `expand_command` erases the `./` spelling (decision 0046 ruling 4;
/// design DD9): after the `--` that ends `{brokkr} driver exec`, zero or
/// more bare interpreter names, then exactly one `./`-relative script
/// token, then arguments nobody judges. The token's components are plain
/// names — no `..`, no `.`, no empty component, no `\`, no drive or UNC
/// prefix, and none of the measured startup metacharacters (0048) — and, joined
/// to the declaring layer's directory, a regular
/// file by `metadata` (following a symlink, as the manifest walk does)
/// that the walk pins. Nothing is canonicalised and no two spellings are
/// compared: a token spelled any other way is refused as not `./`-relative.
/// This checks bundle bytes: under `harness` and `open` the interpreter
/// is unpinned and resolved through inherited PATH, so admission defends
/// a careless bundle, not a hostile seat (decision 0049 ruling 3).
///
/// Returns the manifest key the script is pinned under.
#[cfg(test)]
pub(super) fn pinned_script<'a>(
    dir: &'a Path,
    parts: &'a [String],
) -> Result<String, PinnedScriptRefusal<'a>> {
    pinned_script_under(dir, parts, brokkr_hands::hands::HandsBoundary::Namespace)
}
pub(super) fn pinned_script_under<'a>(
    dir: &'a Path,
    parts: &'a [String],
    boundary: brokkr_hands::hands::HandsBoundary,
) -> Result<String, PinnedScriptRefusal<'a>> {
    let after = parts
        .iter()
        .position(|part| part == "--")
        .map(|i| &parts[i + 1..])
        .ok_or(PinnedScriptRefusal::NoSeparator)?;
    for token in after {
        if let Some(relative) = token.strip_prefix("./") {
            return pinned_key_under(dir, token, relative, boundary);
        }
        if token.starts_with('-') {
            return Err(PinnedScriptRefusal::OptionToken { token });
        }
        if token.contains(['/', '\\']) {
            return Err(PinnedScriptRefusal::Spelled { token });
        }
        // A bare interpreter name (`bash`, `python3`, `true`): walked
        // past, until a script token or the end of the argv.
    }
    Err(PinnedScriptRefusal::NoScript { after })
}

/// The lookup half of [`pinned_script`]: the components of one `./`
/// token, and the file they name under the declaring layer.
#[cfg(test)]
pub(super) fn pinned_key<'a>(
    dir: &'a Path,
    token: &'a str,
    relative: &'a str,
) -> Result<String, PinnedScriptRefusal<'a>> {
    pinned_key_under(
        dir,
        token,
        relative,
        brokkr_hands::hands::HandsBoundary::Namespace,
    )
}
fn pinned_key_under<'a>(
    dir: &'a Path,
    token: &'a str,
    relative: &'a str,
    boundary: brokkr_hands::hands::HandsBoundary,
) -> Result<String, PinnedScriptRefusal<'a>> {
    let components: Vec<&str> = relative.split('/').collect();
    // Closed against the interpreters measured in decision 0048 only:
    // * ? [ ] select glob matches; { } expand brace alternatives; ( )
    // trigger MSYS globify too; ' " delimit quotes and \ escapes them;
    // ~ introduces tilde expansion; ` is removed by powershell.exe;
    // CR/LF split MSYS arguments but Rust does not autoquote them.
    // A different interpreter may reinterpret other bytes. The execution
    // guarantee rests on a boundary supplying the filesystem and PATH,
    // never on this set (0049 ruling 3; 0046 ruling 4). The backtick is
    // a small engineering refusal of the reviewed route, with no guarantee.
    // Refuse each even unmatched or in a
    // later component: admission reads bundle bytes, never the host OS,
    // interpreter, environment, or which matching siblings exist today.
    // This changes admission only; walk_files and the canonical pin keep
    // the exact filename bytes. See 0048 for evidence and scope.
    const STARTUP_METACHARACTERS: &str = "*?[]{}()'\"\\~`\r\n";
    for &component in &components {
        if let Some(character) = component
            .chars()
            .find(|c| STARTUP_METACHARACTERS.contains(*c))
        {
            return Err(PinnedScriptRefusal::Startup {
                token,
                component,
                character,
            });
        }
    }
    let plain = |component: &&str| {
        !component.is_empty() && *component != "." && *component != ".." && !component.contains(':')
    };
    if !components.iter().all(plain) {
        return Err(PinnedScriptRefusal::NotPlain { token });
    }
    if let Some(skip) = crate::places::unpinned_reason_under(dir, Path::new(relative), boundary)
        .map_err(PinnedScriptRefusal::Git)?
    {
        let holds = match skip {
            crate::places::Skip::Workspace
            | crate::places::Skip::State
            | crate::places::Skip::Shelf => "workspace data, never bundle bytes",
            crate::places::Skip::GitMetadata => "git's own metadata, which no bundle pins",
            crate::places::Skip::GitIgnored => {
                "in a tree git ignores in the bundle's repository, whose bytes are not part of \
                 the bundle's identity"
            }
        };
        return Err(PinnedScriptRefusal::Unpinned {
            token,
            relative,
            holds,
        });
    }
    let mut path = dir.to_path_buf();
    for component in &components {
        path.push(component);
    }
    match std::fs::metadata(&path) {
        Ok(meta) if meta.is_file() => Ok(components.join("/")),
        _ => Err(PinnedScriptRefusal::NotAFile { token, dir }),
    }
}

#[cfg(test)]
mod tests;
