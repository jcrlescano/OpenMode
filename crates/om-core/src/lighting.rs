use crate::Result;

/// An RGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// `RRGGBB` (with or without `#`).
    pub fn parse(s: &str) -> Option<Self> {
        let h = s.strip_prefix('#').unwrap_or(s);
        if h.len() != 6 || !h.is_ascii() {
            return None;
        }
        let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        Some(Self(b(0)?, b(2)?, b(4)?))
    }
}

impl std::fmt::Display for Rgb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:02X}{:02X}{:02X}", self.0, self.1, self.2)
    }
}

/// One lighting effect with its parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LightEffect {
    Off,
    Static(Rgb),
    /// Fades in and out; `period_ms` per cycle, `intensity` 1–100 (0 = default).
    Breathe {
        color: Rgb,
        period_ms: u16,
        intensity: u8,
    },
    /// Runs through the colours.
    Cycle {
        period_ms: u16,
        intensity: u8,
    },
    /// An effect we don't decode: the device's own effect id.
    Other(u16),
}

impl LightEffect {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Static(_) => "static",
            Self::Breathe { .. } => "breathe",
            Self::Cycle { .. } => "cycle",
            Self::Other(_) => "other",
        }
    }
}

/// One lighting zone (logo, primary, sides, …).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LightZone {
    pub index: u8,
    pub location: &'static str,
    /// Effects the zone offers, by name (`LightEffect::name`), plus the raw
    /// ids of those we don't decode.
    pub effects: Vec<String>,
    /// The current effect can be read back (otherwise writes are unverified).
    pub readable: bool,
}

/// Lighting zones and effects (HID++ 0x8070 ColorLedEffects / 0x8071
/// RgbEffects). Not checked on hardware yet: the test mice have none.
pub trait Lighting {
    fn zones(&mut self) -> Result<Vec<LightZone>>;

    /// The zone's current effect, if the device can report it.
    fn get(&mut self, zone: u8) -> Result<Option<LightEffect>>;

    /// Sets the zone's effect, and reads it back where the device allows.
    fn set(&mut self, zone: u8, effect: &LightEffect) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours() {
        assert_eq!(Rgb::parse("#FF8000"), Some(Rgb(0xFF, 0x80, 0)));
        assert_eq!(Rgb::parse("00ff00"), Some(Rgb(0, 0xFF, 0)));
        assert_eq!(Rgb::parse("abc"), None);
        assert_eq!(Rgb::parse("zz0000"), None);
        assert_eq!(Rgb(1, 2, 255).to_string(), "0102FF");
        assert_eq!(LightEffect::Static(Rgb::default()).name(), "static");
    }
}
