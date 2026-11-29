//! How the terminal wants to be written to: colour and width, read from
//! the environment and stdout once, by rules that are pure.

use std::ffi::OsString;
use std::io::IsTerminal;
use std::os::fd::AsFd;

const DEFAULT_WIDTH: usize = 80;
const MIN_WIDTH: usize = 20;
const MAX_WIDTH: usize = 1000;

/// Where a readout's width comes from.
#[derive(Clone, Copy)]
pub(crate) enum Width {
    /// `COLUMNS` where it is set, else the default: how every readout but
    /// `brokkr stats graph` has always been sized, so none of them moves.
    Columns,
    /// A `COLUMNS` that is a whole, nonzero number of cells, else the
    /// columns of the stdout the readout writes to where that is a
    /// terminal, else the default (#1167). Never the controlling
    /// terminal, which may be another width than a redirected stdout.
    Stdout,
}

/// How the terminal wants to be written to. Both facts come from the
/// environment; the rules that read them are pure.
pub(crate) struct Style {
    pub color: bool,
    pub width: usize,
}

/// The style and raw positive width read from the environment and stdout in
/// one pass (`brokkr stats graph`, decision 0129): `style.width` carries the
/// tables' clamped width ([`MIN_WIDTH`]..=[`MAX_WIDTH`], else
/// [`DEFAULT_WIDTH`]), while `found` carries the positive width read before
/// the tables' lower clamp (capped at [`MAX_WIDTH`], or `None` when neither
/// `COLUMNS` nor stdout gave a positive width).
pub(crate) struct Measured {
    pub style: Style,
    pub found: Option<usize>,
}

impl Style {
    /// The style of a readout sized by [`Width::Columns`].
    pub(crate) fn detect() -> Style {
        Style::detect_for(Width::Columns)
    }

    /// The style of a readout sized by `width`, read from this process's
    /// stdout and environment.
    pub(crate) fn detect_for(width: Width) -> Style {
        Style::measure_for(width).style
    }

    /// The style and raw positive width of a readout sized by `width`, read
    /// once from this process's stdout and environment (`brokkr stats graph`,
    /// decision 0129). The tables take `style.width` (clamped to
    /// [`MIN_WIDTH`]..=[`MAX_WIDTH`], else [`DEFAULT_WIDTH`]); the drawing
    /// takes `found` as read (capped at [`MAX_WIDTH`], unclamped below so any
    /// narrow terminal is fitted) or its own piped width when `found` is
    /// `None`.
    pub(crate) fn measure_for(width: Width) -> Measured {
        let tty = std::io::stdout().is_terminal();
        Style::measure_in(tty, std::env::var_os, width, stdout_columns)
    }

    /// [`Style::detect_for`] over a given terminal, environment `var` and
    /// stdout's `columns`, which only [`Width::Stdout`] asks for, and
    /// only where stdout is a terminal.
    #[cfg(test)]
    pub(crate) fn detect_in(
        tty: bool,
        var: impl Fn(&'static str) -> Option<OsString>,
        width: Width,
        columns: impl FnOnce() -> Option<u16>,
    ) -> Style {
        Style::measure_in(tty, var, width, columns).style
    }

    /// [`Style::measure_for`] over a given terminal, environment `var` and
    /// stdout's `columns`, which only [`Width::Stdout`] asks for, and
    /// only where stdout is a terminal.
    pub(crate) fn measure_in(
        tty: bool,
        var: impl Fn(&'static str) -> Option<OsString>,
        width: Width,
        columns: impl FnOnce() -> Option<u16>,
    ) -> Measured {
        let set = var("COLUMNS").and_then(|value| value.into_string().ok());
        let (found, width) = match width {
            Width::Columns => (None, width_from(set.as_deref())),
            Width::Stdout => {
                let raw = measured(set.as_deref(), || tty.then(columns).flatten());
                (raw.map(|columns| columns.min(MAX_WIDTH)), sized(raw))
            }
        };
        Measured {
            style: Style {
                color: color_enabled(
                    tty,
                    var("NO_COLOR").is_some(),
                    var("TERM") == Some("dumb".into()),
                ),
                width,
            },
            found,
        }
    }

    /// The shape every golden runs in: colour is a post-processing wrap,
    /// so the goldens prove content and exactly one test proves colour.
    #[cfg(test)]
    pub(crate) fn plain(width: usize) -> Style {
        Style {
            color: false,
            width,
        }
    }
}

/// The columns of the window `fd` is, where it is a terminal that says.
pub(super) fn window_columns(fd: impl AsFd) -> Option<u16> {
    rustix::termios::tcgetwinsize(fd)
        .ok()
        .map(|size| size.ws_col)
}

fn stdout_columns() -> Option<u16> {
    window_columns(std::io::stdout())
}

pub(super) fn color_enabled(is_terminal: bool, no_color: bool, term_is_dumb: bool) -> bool {
    is_terminal && !no_color && !term_is_dumb
}

/// `COLUMNS` where it is a whole number of cells.
fn whole(set: Option<&str>) -> Option<usize> {
    set.and_then(|text| text.parse::<usize>().ok())
}

/// A width found, clamped, else the default: both policies end here.
fn sized(width: Option<usize>) -> usize {
    width.map_or(DEFAULT_WIDTH, |width| width.clamp(MIN_WIDTH, MAX_WIDTH))
}

/// [`Width::Columns`]' rule: `COLUMNS` where it is a whole number, 0
/// clamped up as on main, else the default.
pub(super) fn width_from(value: Option<&str>) -> usize {
    sized(whole(value))
}

/// [`Width::Stdout`]'s raw positive width: `set` where it is a whole,
/// nonzero number, else what `measure` reads, nonzero, else `None`.
fn measured(set: Option<&str>, measure: impl FnOnce() -> Option<u16>) -> Option<usize> {
    let nonzero = |width: &usize| *width > 0;
    whole(set)
        .filter(nonzero)
        .or_else(|| measure().map(usize::from).filter(nonzero))
}
