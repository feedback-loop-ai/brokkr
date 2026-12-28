//! Configuration locations derived from the observed environment (design DD9).

use std::path::PathBuf;

use super::super::env::ObservedEnv;
use super::bytes_os;

fn home_of(observed: &ObservedEnv<'_>) -> Option<PathBuf> {
    observed.value("HOME").map(PathBuf::from)
}

pub(super) fn expand_value(observed: &ObservedEnv<'_>, bytes: &[u8]) -> Option<PathBuf> {
    if bytes.starts_with(b"~/") {
        let home = home_of(observed)?;
        return Some(home.join(bytes_os(&bytes[2..])));
    }
    if bytes.starts_with(b"/") {
        return Some(PathBuf::from(bytes_os(bytes)));
    }
    if bytes.starts_with(b"~") || bytes.starts_with(b"%(prefix)") {
        return None;
    }
    Some(PathBuf::from(bytes_os(bytes)))
}

pub(in crate::hands::git) fn global_locations(observed: &ObservedEnv<'_>) -> Vec<PathBuf> {
    let mut locations = Vec::new();
    if let Some(global) = observed.value("GIT_CONFIG_GLOBAL") {
        if !global.is_empty() {
            locations.push(PathBuf::from(global));
        }
        return locations;
    }
    let home = home_of(observed);
    let xdg = observed
        .value("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    match (home.clone(), xdg) {
        (Some(_), Some(xdg)) => locations.push(xdg.join("git/config")),
        (Some(home), None) => {
            if home.as_os_str().is_empty() {
                locations.push(PathBuf::from("/.config/git/config"));
            } else {
                locations.push(home.clone().join(".config/git/config"));
            }
        }
        (None, Some(xdg)) => locations.push(xdg.join("git/config")),
        (None, None) => {}
    }
    if let Some(home) = home {
        if home.as_os_str().is_empty() {
            locations.push(PathBuf::from("/.gitconfig"));
        } else {
            locations.push(home.join(".gitconfig"));
        }
    }
    locations
}

pub(super) fn system_location(observed: &ObservedEnv<'_>) -> Option<PathBuf> {
    observed
        .value("GIT_CONFIG_SYSTEM")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}
