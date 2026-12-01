use crate::Result;

/// An RGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// `0xRRGGBB` (as a colour setting stores it).
    pub fn to_int(self) -> i32 {
        (i32::from(self.0) << 16) | (i32::from(self.1) << 8) | i32::from(self.2)
    }

    /// From `0xRRGGBB`; higher bits are ignored.
    pub fn from_int(v: i32) -> Self {
        let [_, r, g, b] = v.to_be_bytes();
        Self(r, g, b)
    }

    /// From hue (degrees, any value; taken mod 360), saturation and value
    /// (percent, 0–100).
    pub fn from_hsv(hue: i32, sat: u8, val: u8) -> Self {
        let h = f64::from(hue.rem_euclid(360)) / 60.0;
        let s = f64::from(sat.min(100)) / 100.0;
        let v = f64::from(val.min(100)) / 100.0;
        let c = v * s;
        let x = c * (1.0 - (h % 2.0 - 1.0).abs());
        let (r, g, b) = match h as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = v - c;
        let byte = |f: f64| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
        Self(byte(r), byte(g), byte(b))
    }

    /// `(hue°, saturation %, value %)`; a grey has hue 0.
    pub fn to_hsv(self) -> (i32, u8, u8) {
        let (r, g, b) = (
            f64::from(self.0) / 255.0,
            f64::from(self.1) / 255.0,
            f64::from(self.2) / 255.0,
        );
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let d = max - min;
        let h = if d == 0.0 {
            0.0
        } else if max == r {
            60.0 * ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        let s = if max == 0.0 { 0.0 } else { d / max };
        (
            (h.round() as i32).rem_euclid(360),
            (s * 100.0).round() as u8,
            (max * 100.0).round() as u8,
        )
    }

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
    fn hsv_round_trips() {
        assert_eq!(Rgb::from_hsv(0, 100, 100), Rgb(255, 0, 0));
        assert_eq!(Rgb::from_hsv(120, 100, 100), Rgb(0, 255, 0));
        assert_eq!(Rgb::from_hsv(240, 100, 100), Rgb(0, 0, 255));
        assert_eq!(Rgb::from_hsv(-120, 100, 100), Rgb(0, 0, 255), "wraps");
        assert_eq!(Rgb::from_hsv(30, 0, 100), Rgb(255, 255, 255));
        assert_eq!(Rgb(0xFF, 0x80, 0).to_hsv(), (30, 100, 100));
        assert_eq!(Rgb(0x80, 0x80, 0x80).to_hsv(), (0, 0, 50));
        // Every hue at full saturation and value comes back to itself.
        for h in 0..360 {
            let c = Rgb::from_hsv(h, 100, 100);
            let (h2, s, v) = c.to_hsv();
            assert!((h2 - h).abs() <= 1 || (h2 - h).abs() >= 359, "{h} -> {h2}");
            assert_eq!((s, v), (100, 100));
        }
        assert_eq!(Rgb::from_int(0x12_34_56), Rgb(0x12, 0x34, 0x56));
        assert_eq!(Rgb(0x12, 0x34, 0x56).to_int(), 0x12_34_56);
    }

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
