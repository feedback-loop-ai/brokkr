//! Supported Ultra thinking levels from the pi 1.9 model catalog (decision 0166).

use brokkr_protocol::adapter_data::split_route;

const CARBON: &[&str] = &["low", "medium", "high"];
const NEON_HYDROGEN_HELIUM: &[&str] = &["low", "medium", "high", "xhigh"];

#[derive(Debug, thiserror::Error)]
#[error("pi's '{pin}' cannot serve thinking level '{effort}'; choose {}", .allowed.join(", "))]
pub(crate) struct EffortRefusal {
    pin: String,
    effort: String,
    allowed: &'static [&'static str],
}

pub(super) fn check_effort(pin: &str, effort: &str) -> Result<(), EffortRefusal> {
    let allowed = match split_route(pin).1 {
        "gemini-4-carbon" => CARBON,
        "gemini-4-neon" | "gemini-4-hydrogen" | "gemini-helium" => NEON_HYDROGEN_HELIUM,
        // A custom id still gets pi's provider and served-effort checks.
        _ => return Ok(()),
    };
    if allowed.contains(&effort) {
        return Ok(());
    }
    Err(EffortRefusal {
        pin: pin.into(),
        effort: effort.into(),
        allowed,
    })
}
