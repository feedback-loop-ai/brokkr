//! Pure classification of Git's configuration output for active content
//! filter programs, shared by the runtime preflight and private-store
//! promotion refresh (decision 0139 ruling 1; commission 1088b16 item 2).

use std::collections::BTreeMap;

/// What a `git config --show-scope --null --list` reading says about active
/// `filter.<name>.{clean,process}` entries.
#[derive(Debug, PartialEq, Eq)]
pub enum ContentFilterCheck {
    Clear,
    Refuse(String),
    CheckAmbient(BTreeMap<Vec<u8>, Vec<u8>>),
}

fn filter_driver_name(key: &[u8]) -> Option<&[u8]> {
    let rest = key.strip_prefix(b"filter.")?;
    rest.strip_suffix(b".clean")
        .or_else(|| rest.strip_suffix(b".process"))
}

fn parse_config_record(record: &[u8]) -> (&[u8], bool) {
    match record.iter().position(|&b| b == b'\n') {
        Some(pos) => (&record[..pos], !record[pos + 1..].is_empty()),
        None => (record, true),
    }
}

/// Classify effectively active `filter.<name>.{clean,process}` entries from
/// `git config --show-scope --null --list` output using raw byte keys, honoring
/// Git's last-value-wins precedence so a later empty `""` override disables an
/// earlier command.
///
/// Non-ambient scopes (`local`, `worktree`, `command`, etc.) are refused
/// unconditionally; ambient `system`/`global` drivers (such as runner-wide
/// `git-lfs`) are returned for the caller to match against the attributes
/// actually bound in the checkout.
pub fn classify_content_filters(stdout: &[u8]) -> ContentFilterCheck {
    let mut effective: BTreeMap<Vec<u8>, (bool, bool)> = BTreeMap::new();
    let fields: Vec<&[u8]> = stdout.split(|&b| b == 0).collect();
    for &[scope, record] in fields.as_chunks::<2>().0 {
        let (key, active) = parse_config_record(record);
        if filter_driver_name(key).is_some() {
            let ambient = matches!(scope, b"system" | b"global");
            effective.insert(key.to_vec(), (active, ambient));
        }
    }
    let mut ambient_drivers: BTreeMap<Vec<u8>, Vec<u8>> = BTreeMap::new();
    for (key, (active, ambient)) in effective {
        if !active {
            continue;
        }
        let driver = filter_driver_name(&key).expect("filtered above");
        if !ambient || matches!(driver, b"unspecified" | b"unset" | b"set") {
            return ContentFilterCheck::Refuse(String::from_utf8_lossy(&key).into_owned());
        }
        ambient_drivers.entry(driver.to_vec()).or_insert(key);
    }
    if ambient_drivers.is_empty() {
        ContentFilterCheck::Clear
    } else {
        ContentFilterCheck::CheckAmbient(ambient_drivers)
    }
}
