//! Bearer tokens and their scopes (decision 0156 ruling 5).

use std::fmt;

use sha2::{Digest, Sha256};

use crate::HttpStoreError;

/// The longest token accepted, in bytes.
pub(crate) const TOKEN_MAX: usize = 4096;

/// What a token may do: each scope covers the ones below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    /// Read-only queries.
    Read,
    /// A driver's or dispatcher's work: claims, run appends and reads.
    Worker,
    /// Everything, the operator's commands among it.
    Admin,
}

impl Scope {
    /// The spelling used in the operator's token file.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Worker => "worker",
            Self::Admin => "admin",
        }
    }

    /// A scope name from the operator's token file.
    pub fn parse(name: &str) -> Option<Scope> {
        [Self::Read, Self::Worker, Self::Admin]
            .into_iter()
            .find(|scope| scope.name() == name)
    }

    /// Whether this scope covers an operation that needs `needed`.
    pub(crate) fn covers(self, needed: Scope) -> bool {
        self >= needed
    }
}

/// A bearer token. Its secret is never printed: there is no `Display`,
/// and `Debug` shows only that it is redacted (decision 0012).
#[derive(Clone)]
pub struct Token(String);

impl Token {
    /// Admit `secret` as a token: 1 to 4096 visible ASCII characters, so it
    /// is a lawful header value.
    pub fn new(secret: String) -> Result<Token, HttpStoreError> {
        let visible = secret.bytes().all(|byte| byte.is_ascii_graphic());
        if secret.is_empty() || secret.len() > TOKEN_MAX || !visible {
            return Err(HttpStoreError::TokenShape);
        }
        Ok(Token(secret))
    }

    /// The `Authorization` header value this token is sent as.
    pub(crate) fn bearer(&self) -> String {
        format!("Bearer {}", self.0)
    }

    /// The line to install in a server's digest-only token file.
    pub fn digest_line(&self, scope: Scope) -> String {
        format!("{} {}", scope.name(), hex::encode(self.digest()))
    }

    pub(crate) fn digest(&self) -> [u8; 32] {
        digest_of(self.0.as_bytes())
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

fn digest_of(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Equal digests, compared in time that does not depend on where they
/// differ.
fn same(left: &[u8; 32], right: &[u8; 32]) -> bool {
    left.iter()
        .zip(right)
        .fold(0u8, |differ, (l, r)| differ | (l ^ r))
        == 0
}

/// The server's tokens, each by its digest and scope.
#[derive(Clone)]
pub struct TokenDigests(Vec<([u8; 32], Scope)>);

impl TokenDigests {
    /// Read one scope and one SHA-256 hex digest per nonblank line.
    /// Refusals identify the line without echoing any contents.
    pub fn parse(text: &str) -> Result<Self, HttpStoreError> {
        let mut digests = Vec::new();
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let mut fields = line.split_whitespace();
            let bad_line = || HttpStoreError::TokenLine(index + 1);
            let scope = fields.next().and_then(Scope::parse).ok_or_else(bad_line)?;
            let mut digest = [0; 32];
            hex::decode_to_slice(fields.next().ok_or_else(bad_line)?, &mut digest)
                .map_err(|_| bad_line())?;
            if fields.next().is_some() {
                return Err(bad_line());
            }
            digests.push((digest, scope));
        }
        Self::nonempty(digests)
    }

    fn nonempty(digests: Vec<([u8; 32], Scope)>) -> Result<Self, HttpStoreError> {
        if digests.is_empty() {
            return Err(HttpStoreError::NoTokens);
        }
        Ok(Self(digests))
    }

    pub(crate) fn new(tokens: &[(Scope, Token)]) -> Result<TokenDigests, HttpStoreError> {
        Self::nonempty(
            tokens
                .iter()
                .map(|(scope, token)| (token.digest(), *scope))
                .collect(),
        )
    }

    /// The widest scope a presented token holds, comparing it with every
    /// configured token in full whichever matches, so the time taken says
    /// nothing of which one did.
    pub(crate) fn scope_of(&self, presented: &[u8]) -> Option<Scope> {
        let digest = digest_of(presented);
        self.0
            .iter()
            .filter(|(known, _)| same(known, &digest))
            .map(|(_, scope)| *scope)
            .fold(None, |widest, scope| widest.max(Some(scope)))
    }
}
