//! The store URL a client reaches (decision 0156 ruling 6).
//!
//! `https://` is the store's scheme. Cleartext `http://` is refused unless
//! the host is loopback, where the bytes never leave the machine, and a
//! URL never carries credentials, a query or a fragment, so the token
//! cannot ride in it to a log (decision 0012).

use url::{Host, Url};

use crate::HttpStoreError;

/// A validated store base URL, without its trailing slash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    base: String,
}

impl Endpoint {
    /// Admit `text` as a store URL, refusing what the contract refuses.
    pub fn parse(text: &str) -> Result<Endpoint, HttpStoreError> {
        let url = Url::parse(text).map_err(|_| HttpStoreError::NotAUrl)?;
        let authority = text
            .trim_start()
            .split_once(':')
            .map_or("", |(_, rest)| rest.trim_start_matches(['/', '\\']))
            .split(['/', '\\', '?', '#'])
            .next()
            .unwrap_or_default();
        if authority.contains('@')
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(HttpStoreError::UrlExtras);
        }
        let host = url.host().ok_or(HttpStoreError::NotAUrl)?;
        match url.scheme() {
            "https" => {}
            "http" if loopback(&host) => {}
            "http" => return Err(HttpStoreError::Cleartext(host.to_string())),
            other => return Err(HttpStoreError::Scheme(other.to_string())),
        }
        Ok(Endpoint {
            base: url.as_str().trim_end_matches('/').to_string(),
        })
    }

    /// The validated base URL, with no trailing slash.
    pub fn base(&self) -> &str {
        &self.base
    }

    /// The URL of the contract path `path`.
    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }
}

/// Whether `host` is the machine itself.
fn loopback(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(name) => name.eq_ignore_ascii_case("localhost"),
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
    }
}
