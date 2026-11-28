//! Colours generated from the design tokens, plus helpers.

/// An sRGB colour with straight (non-premultiplied) alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub fn skia(self) -> tiny_skia::Color {
        tiny_skia::Color::from_rgba8(self.r, self.g, self.b, self.a)
    }

    /// `0x00BBGGRR`, what GDI calls a COLORREF.
    pub fn colorref(self) -> u32 {
        u32::from(self.r) | (u32::from(self.g) << 8) | (u32::from(self.b) << 16)
    }

    /// Blends `self` over `under` (both opaque results), `t` in 0..=1 of self.
    pub fn over(self, under: Rgba, t: f32) -> Rgba {
        let mix = |a: u8, b: u8| (f32::from(a) * t + f32::from(b) * (1.0 - t)).round() as u8;
        Rgba {
            r: mix(self.r, under.r),
            g: mix(self.g, under.g),
            b: mix(self.b, under.b),
            a: 255,
        }
    }
}

include!(concat!(env!("OUT_DIR"), "/theme.rs"));

impl Theme {
    pub fn for_dark(dark: bool) -> &'static Theme {
        if dark { &Theme::DARK } else { &Theme::LIGHT }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_from_tokens() {
        // Spot-check against docs/design/system/tokens.json.
        assert_eq!(
            Theme::LIGHT.ink,
            Rgba {
                r: 0x12,
                g: 0x17,
                b: 0x22,
                a: 255
            }
        );
        assert_eq!(
            Theme::DARK.accent,
            Rgba {
                r: 0x8e,
                g: 0xa9,
                b: 0xff,
                a: 255
            }
        );
        assert_eq!(Theme::LIGHT.scrim.a, 82); // rgba(…, 0.32)
        assert_eq!(
            Theme::DARK.surface_0,
            Rgba {
                r: 0x0e,
                g: 0x11,
                b: 0x17,
                a: 255
            }
        );
    }

    #[test]
    fn colorref_and_blend() {
        assert_eq!(
            Rgba {
                r: 1,
                g: 2,
                b: 3,
                a: 255
            }
            .colorref(),
            0x030201
        );
        let white = Rgba {
            r: 255,
            g: 255,
            b: 255,
            a: 255,
        };
        let black = Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        };
        assert_eq!(white.over(black, 0.5).r, 128);
        assert_eq!(*Theme::for_dark(true), Theme::DARK);
    }
}
