use std::fmt;

use crate::Result;

/// One display mode: resolution and refresh rate.
///
/// The refresh is in millihertz so fractional rates (179.96 Hz) are kept
/// exactly enough to match the mode Windows reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub refresh_mhz: u32,
}

impl Mode {
    pub const fn new(width: u32, height: u32, refresh_mhz: u32) -> Self {
        Self {
            width,
            height,
            refresh_mhz,
        }
    }

    /// Same resolution, and refresh rates within half a hertz: Windows lists
    /// whole hertz (180) for a mode that really runs at 179.96 Hz.
    pub fn same_as(&self, other: &Mode) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.refresh_mhz.abs_diff(other.refresh_mhz) <= 500
    }

    /// Parses `1920x1080@180` or `1920x1080@179.96`.
    pub fn parse(s: &str) -> Option<Self> {
        let (res, hz) = s.trim().split_once('@')?;
        let (w, h) = res.split_once(['x', 'X', '×'])?;
        let hz: f64 = hz
            .trim()
            .trim_end_matches(['H', 'h', 'z', 'Z'])
            .parse()
            .ok()?;
        if !(1.0..=1000.0).contains(&hz) {
            return None;
        }
        Some(Self::new(
            w.trim().parse().ok()?,
            h.trim().parse().ok()?,
            (hz * 1000.0).round() as u32,
        ))
    }
}

impl fmt::Display for Mode {
    /// `1920 × 1080 @ 179.96 Hz` (whole rates without decimals).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (whole, milli) = (self.refresh_mhz / 1000, self.refresh_mhz % 1000);
        write!(f, "{} × {} @ {whole}", self.width, self.height)?;
        if milli != 0 {
            let frac = format!("{milli:03}");
            write!(f, ".{}", frac.trim_end_matches('0'))?;
        }
        f.write_str(" Hz")
    }
}

/// A monitor's resolution and refresh rate.
///
/// Changing the mode is not here: the engine sets every monitor's mode in
/// one call, so the whole desk flickers once (MONITORS-PLAN §4).
pub trait DisplayMode {
    /// Every mode the driver lists for this monitor, as Windows reports them.
    fn modes(&mut self) -> Result<Vec<Mode>>;

    /// The mode in use now (with its exact refresh rate).
    fn current(&mut self) -> Result<Mode>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_shows_modes() {
        let m = Mode::parse("1920x1080@179.96").unwrap();
        assert_eq!(m, Mode::new(1920, 1080, 179_960));
        assert_eq!(m.to_string(), "1920 × 1080 @ 179.96 Hz");
        assert_eq!(
            Mode::parse(" 3440×1440 @ 144Hz").unwrap().to_string(),
            "3440 × 1440 @ 144 Hz"
        );
        assert_eq!(Mode::new(1, 1, 59_940).to_string(), "1 × 1 @ 59.94 Hz");
        assert!(Mode::parse("1920x1080").is_none());
        assert!(Mode::parse("1920x1080@0").is_none());
        assert!(Mode::parse("axb@60").is_none());
    }

    #[test]
    fn whole_hertz_matches_the_exact_rate() {
        let exact = Mode::new(1920, 1080, 179_960);
        assert!(Mode::new(1920, 1080, 180_000).same_as(&exact));
        assert!(!Mode::new(1920, 1080, 165_000).same_as(&exact));
        assert!(!Mode::new(2560, 1440, 180_000).same_as(&exact));
    }
}
