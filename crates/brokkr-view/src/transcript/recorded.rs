//! Recorded metadata for Claude and Codex and the projected role vocabulary.

macro_rules! roles {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            recorded { $($rec_variant:ident => $rec_word:literal),+ $(,)? }
            sentinel { $($sent_variant:ident => $sent_word:literal),+ $(,)? }
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
        pub enum $name {
            $(#[serde(rename = $rec_word)] $rec_variant,)+
            $(#[serde(rename = $sent_word)] $sent_variant,)+
        }

        impl $name {
            /// Classify a recorded role using the harness vocabulary.
            pub(super) fn recorded(word: &str) -> Self {
                match word {
                    $($rec_word => Self::$rec_variant,)+
                    _ => Self::InvalidRecorded,
                }
            }

            /// The spelling every surface shows.
            pub const fn into_wire(self) -> &'static str {
                match self {
                    $(Self::$rec_variant => $rec_word,)+
                    $(Self::$sent_variant => $sent_word,)+
                }
            }
        }
    };
}

roles! {
    /// Who speaks a turn. A no-turn outcome from `RowOutcome::nothing` has an empty role.
    pub enum Role {
        recorded {
            User => "user",
            Assistant => "assistant",
            Tool => "tool",
            Developer => "developer",
            System => "system",
        }
        sentinel {
            InvalidRecorded => "unknown",
            NoTurn => "",
        }
    }
}

const DATE_TIME: &[u8] = b"####-##-##T##:##:##";
const OFFSET: &[u8] = b"##:##";
const MAX_FRACTION_DIGITS: usize = 9;

/// Check each byte of the recorded RFC 3339 date-time shape, without
/// validating calendar or clock ranges.
pub(super) fn timestamp(word: &str) -> bool {
    let Some((date_time, rest)) = word.as_bytes().split_at_checked(DATE_TIME.len()) else {
        return false;
    };
    if !matches_shape(date_time, DATE_TIME) {
        return false;
    }
    let zone = if let Some(fraction) = rest.strip_prefix(b".") {
        let digits = fraction
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        if !(1..=MAX_FRACTION_DIGITS).contains(&digits) {
            return false;
        }
        &fraction[digits..]
    } else {
        rest
    };
    match zone {
        b"Z" => true,
        [b'+' | b'-', offset @ ..] => matches_shape(offset, OFFSET),
        _ => false,
    }
}

fn matches_shape(bytes: &[u8], shape: &[u8]) -> bool {
    bytes.len() == shape.len()
        && bytes.iter().zip(shape).all(|(byte, class)| match class {
            b'#' => byte.is_ascii_digit(),
            literal => byte == literal,
        })
}

#[cfg(test)]
mod tests;
