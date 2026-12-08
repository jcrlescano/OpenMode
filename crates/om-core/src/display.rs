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

/// How the GPU fits a desktop smaller than the monitor's signal: the four
/// choices of the NVIDIA panel's "Adjust desktop size and position".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scaling {
    /// Keep the shape, black bars where it doesn't fill (4:3 on 16:9).
    Aspect,
    /// Stretch to fill the whole screen.
    Fullscreen,
    /// One desktop pixel per screen pixel, centred, black border.
    None,
    /// Whole multiples only (NVIDIA, Turing and newer). Not supported yet.
    Integer,
}

impl Scaling {
    pub const ALL: [Scaling; 4] = [
        Scaling::Aspect,
        Scaling::Fullscreen,
        Scaling::None,
        Scaling::Integer,
    ];

    /// The name used in profile files and on the command line.
    pub const fn as_str(self) -> &'static str {
        match self {
            Scaling::Aspect => "aspect",
            Scaling::Fullscreen => "fullscreen",
            Scaling::None => "none",
            Scaling::Integer => "integer",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|x| x.as_str().eq_ignore_ascii_case(s.trim()))
    }
}

impl fmt::Display for Scaling {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Scaling::Aspect => "aspect ratio",
            Scaling::Fullscreen => "full-screen",
            Scaling::None => "no scaling",
            Scaling::Integer => "integer scaling",
        })
    }
}

/// A desktop size for one monitor and how the GPU scales it to the signal.
/// The signal itself (and so the refresh rate) doesn't change
/// (DISPLAY-MODES-PLAN §4, spike S9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Desktop {
    pub width: u32,
    pub height: u32,
    pub scaling: Scaling,
}

impl Desktop {
    pub const fn new(width: u32, height: u32, scaling: Scaling) -> Self {
        Self {
            width,
            height,
            scaling,
        }
    }

    /// Parses `1280x960` (full-screen) or `1280x960 aspect`.
    pub fn parse(s: &str) -> Option<Self> {
        let mut parts = s.split_whitespace();
        let (w, h) = parts.next()?.split_once(['x', 'X', '×'])?;
        let scaling = match parts.next() {
            Some(x) => Scaling::parse(x)?,
            None => Scaling::Fullscreen,
        };
        if parts.next().is_some() {
            return None;
        }
        let (w, h): (u32, u32) = (w.parse().ok()?, h.parse().ok()?);
        (w > 0 && h > 0).then_some(Self::new(w, h, scaling))
    }

    /// True if `modes` lists this size (any refresh rate).
    pub fn listed_in(&self, modes: &[Mode]) -> bool {
        modes
            .iter()
            .any(|m| m.width == self.width && m.height == self.height)
    }
}

impl fmt::Display for Desktop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} × {}, {}", self.width, self.height, self.scaling)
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
    fn parses_and_shows_desktops() {
        let d = Desktop::parse("1280x960").unwrap();
        assert_eq!(d, Desktop::new(1280, 960, Scaling::Fullscreen));
        assert_eq!(d.to_string(), "1280 × 960, full-screen");
        assert_eq!(
            Desktop::parse("1280×960 Aspect").unwrap().scaling,
            Scaling::Aspect
        );
        assert!(Desktop::parse("1280x960 stretched").is_none());
        assert!(Desktop::parse("1280x960 none extra").is_none());
        assert!(Desktop::parse("0x960").is_none());
        for s in Scaling::ALL {
            assert_eq!(Scaling::parse(s.as_str()), Some(s));
        }
        let modes = [Mode::new(1280, 960, 180_000)];
        assert!(d.listed_in(&modes));
        assert!(!Desktop::new(1280, 720, Scaling::None).listed_in(&modes));
    }

    #[test]
    fn whole_hertz_matches_the_exact_rate() {
        let exact = Mode::new(1920, 1080, 179_960);
        assert!(Mode::new(1920, 1080, 180_000).same_as(&exact));
        assert!(!Mode::new(1920, 1080, 165_000).same_as(&exact));
        assert!(!Mode::new(2560, 1440, 180_000).same_as(&exact));
    }
}
