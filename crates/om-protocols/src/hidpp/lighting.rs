//! 0x8070 ColorLedEffects and 0x8071 RgbEffects: zones and their effects
//! (docs/protocols/logitech-hidpp.md). Facts from Solaar (GPL-2.0, facts only); **not seen
//! on our own hardware** (the PRO X SUPERLIGHT 2 has no lighting).
//!
//! | | 0x8070 | 0x8071 |
//! |---|---|---|
//! | info | fn 0, `[]` → `[count, …]` | fn 0, `[FF, FF, 00]` → `[_, _, count, …]` |
//! | zone info | fn 1, `[zone, FF, 00]` → `[_, location(2), effects]` | fn 0, `[zone, FF, 00]` → `[_, _, location(2), effects]` |
//! | effect info | fn 2, `[zone, i, 00]` → `[zone, i, id(2), caps(2), period(2)]` | fn 0, same |
//! | set effect | fn 3, `[zone, i, params(10)]` | fn 1, `[zone, i, params(10), 01]` |
//! | current effect | fn 14, `[zone]` → `[zone, i, params(10)]` | none |
//!
//! `i` is the effect's index in the zone's own list, not its id. Parameter
//! offsets inside the 10 bytes: Static color@0; Pulse color@0, speed@3;
//! Cycle period@5 (u16 BE), intensity@7; Breathe color@0, period@3, form@5,
//! intensity@6.

use om_core::{Error, LightEffect, Result, Rgb};

/// Which of the two features.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Color8070,
    Rgb8071,
}

pub const ID_OFF: u16 = 0x00;
pub const ID_STATIC: u16 = 0x01;
pub const ID_PULSE: u16 = 0x02;
pub const ID_CYCLE: u16 = 0x03;
pub const ID_BREATHE: u16 = 0x0A;

/// fn 14 (0x8070): the zone's current effect.
pub const FN_GET_EFFECT: u8 = 14;

impl Kind {
    pub fn fn_info(self) -> u8 {
        0
    }
    pub fn fn_zone(self) -> u8 {
        match self {
            Self::Color8070 => 1,
            Self::Rgb8071 => 0,
        }
    }
    pub fn fn_effect(self) -> u8 {
        match self {
            Self::Color8070 => 2,
            Self::Rgb8071 => 0,
        }
    }
    pub fn fn_set(self) -> u8 {
        match self {
            Self::Color8070 => 3,
            Self::Rgb8071 => 1,
        }
    }
    /// 0x8071 can't report the current effect.
    pub fn readable(self) -> bool {
        self == Self::Color8070
    }

    pub fn info_params(self) -> &'static [u8] {
        match self {
            Self::Color8070 => &[],
            Self::Rgb8071 => &[0xFF, 0xFF, 0x00],
        }
    }

    pub fn parse_zone_count(self, p: &[u8]) -> Result<u8> {
        let i = match self {
            Self::Color8070 => 0,
            Self::Rgb8071 => 2,
        };
        p.get(i)
            .copied()
            .ok_or_else(|| Error::Protocol("lighting: short info reply".into()))
    }

    /// (location, effect count) from the zone info reply.
    pub fn parse_zone(self, p: &[u8]) -> Result<(u16, u8)> {
        let o = match self {
            Self::Color8070 => 1,
            Self::Rgb8071 => 2,
        };
        let p = p
            .get(o..o + 3)
            .ok_or_else(|| Error::Protocol("lighting: short zone info".into()))?;
        Ok((u16::from_be_bytes([p[0], p[1]]), p[2]))
    }

    /// setZoneEffect parameters.
    pub fn set_params(self, zone: u8, index: u8, params: &[u8; 10]) -> Vec<u8> {
        let mut v = vec![zone, index];
        v.extend_from_slice(params);
        if self == Self::Rgb8071 {
            v.push(0x01);
        }
        v
    }
}

pub fn zone_params(zone: u8) -> [u8; 3] {
    [zone, 0xFF, 0x00]
}

pub fn effect_params(zone: u8, index: u8) -> [u8; 3] {
    [zone, index, 0x00]
}

/// One effect a zone offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectInfo {
    pub index: u8,
    pub id: u16,
    pub caps: u16,
    pub period: u16,
}

pub fn parse_effect_info(p: &[u8]) -> Result<EffectInfo> {
    let p = p
        .get(..8)
        .ok_or_else(|| Error::Protocol("lighting: short effect info".into()))?;
    Ok(EffectInfo {
        index: p[1],
        id: u16::from_be_bytes([p[2], p[3]]),
        caps: u16::from_be_bytes([p[4], p[5]]),
        period: u16::from_be_bytes([p[6], p[7]]),
    })
}

/// Zone location names.
pub fn location_name(code: u16) -> &'static str {
    match code {
        1 => "Primary",
        2 => "Logo",
        3 => "Left side",
        4 => "Right side",
        5 => "Combined",
        6..=11 => "Primary (part)",
        _ => "Unknown",
    }
}

/// The effect id an effect needs.
pub fn effect_id(e: &LightEffect) -> u16 {
    match e {
        LightEffect::Off => ID_OFF,
        LightEffect::Static(_) => ID_STATIC,
        LightEffect::Breathe { .. } => ID_BREATHE,
        LightEffect::Cycle { .. } => ID_CYCLE,
        LightEffect::Other(id) => *id,
    }
}

/// The 10 parameter bytes for `e`. `Other` has none we know (all zero).
pub fn encode_effect(e: &LightEffect) -> [u8; 10] {
    let mut p = [0u8; 10];
    let rgb = |p: &mut [u8; 10], c: &Rgb| p[..3].copy_from_slice(&[c.0, c.1, c.2]);
    match e {
        LightEffect::Off | LightEffect::Other(_) => {}
        LightEffect::Static(c) => rgb(&mut p, c),
        LightEffect::Breathe {
            color,
            period_ms,
            intensity,
        } => {
            rgb(&mut p, color);
            p[3..5].copy_from_slice(&period_ms.to_be_bytes());
            p[6] = *intensity;
        }
        LightEffect::Cycle {
            period_ms,
            intensity,
        } => {
            p[5..7].copy_from_slice(&period_ms.to_be_bytes());
            p[7] = *intensity;
        }
    }
    p
}

/// Decodes the effect with id `id` from its 10 parameter bytes.
pub fn decode_effect(id: u16, p: &[u8]) -> Result<LightEffect> {
    let p = p
        .get(..10)
        .ok_or_else(|| Error::Protocol("lighting: short effect parameters".into()))?;
    let rgb = Rgb(p[0], p[1], p[2]);
    let w = |i: usize| u16::from_be_bytes([p[i], p[i + 1]]);
    Ok(match id {
        ID_OFF => LightEffect::Off,
        ID_STATIC => LightEffect::Static(rgb),
        ID_BREATHE => LightEffect::Breathe {
            color: rgb,
            period_ms: w(3),
            intensity: p[6],
        },
        ID_CYCLE => LightEffect::Cycle {
            period_ms: w(5),
            intensity: p[7],
        },
        other => LightEffect::Other(other),
    })
}

/// The name of an effect id, for listing a zone's effects.
pub fn effect_name(id: u16) -> String {
    match id {
        ID_OFF => "off".into(),
        ID_STATIC => "static".into(),
        ID_PULSE => "pulse".into(),
        ID_CYCLE => "cycle".into(),
        ID_BREATHE => "breathe".into(),
        other => format!("effect 0x{other:02X}"),
    }
}

/// 0x8070 current-effect reply: (effect index in the zone, parameters).
pub fn parse_current(p: &[u8], zone: u8) -> Result<(u8, [u8; 10])> {
    let p = p
        .get(..12)
        .ok_or_else(|| Error::Protocol("lighting: short current effect".into()))?;
    if p[0] != zone {
        return Err(Error::Protocol(format!(
            "lighting: asked for zone {zone}, got {}",
            p[0]
        )));
    }
    let mut params = [0u8; 10];
    params.copy_from_slice(&p[2..12]);
    Ok((p[1], params))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_layouts_differ_between_the_two_features() {
        let k = Kind::Color8070;
        assert_eq!(k.parse_zone_count(&[2, 0, 0]).unwrap(), 2);
        assert_eq!(k.parse_zone(&[0, 0x00, 0x02, 4]).unwrap(), (2, 4));
        let r = Kind::Rgb8071;
        assert_eq!(r.info_params(), &[0xFF, 0xFF, 0x00]);
        assert_eq!(r.parse_zone_count(&[0xFF, 0xFF, 3]).unwrap(), 3);
        assert_eq!(r.parse_zone(&[0, 0xFF, 0x00, 0x01, 5]).unwrap(), (1, 5));
        assert!(k.parse_zone(&[0, 1]).is_err());
        assert_eq!((k.fn_zone(), k.fn_effect(), k.fn_set()), (1, 2, 3));
        assert_eq!((r.fn_zone(), r.fn_effect(), r.fn_set()), (0, 0, 1));
        assert_eq!(zone_params(1), [1, 0xFF, 0]);
        assert_eq!(location_name(2), "Logo");
    }

    #[test]
    fn effect_info_layout() {
        // Zone 0, effect 2 = breathe (0x0A), readable, default period 5000.
        let e = parse_effect_info(&[0, 2, 0x00, 0x0A, 0x00, 0x01, 0x13, 0x88]).unwrap();
        assert_eq!(
            e,
            EffectInfo {
                index: 2,
                id: ID_BREATHE,
                caps: 1,
                period: 5000
            }
        );
        assert!(parse_effect_info(&[0; 7]).is_err());
        assert_eq!(effect_name(0x0A), "breathe");
        assert_eq!(effect_name(0x17), "effect 0x17");
    }

    #[test]
    fn effects_round_trip_at_their_offsets() {
        let red = Rgb(0xFF, 0, 0);
        assert_eq!(
            encode_effect(&LightEffect::Static(red)),
            [0xFF, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        let breathe = LightEffect::Breathe {
            color: Rgb(0, 0x80, 0xFF),
            period_ms: 5000,
            intensity: 100,
        };
        let p = encode_effect(&breathe);
        assert_eq!(p, [0, 0x80, 0xFF, 0x13, 0x88, 0, 100, 0, 0, 0]);
        assert_eq!(decode_effect(ID_BREATHE, &p).unwrap(), breathe);
        let cycle = LightEffect::Cycle {
            period_ms: 10000,
            intensity: 50,
        };
        let p = encode_effect(&cycle);
        assert_eq!(p, [0, 0, 0, 0, 0, 0x27, 0x10, 50, 0, 0]);
        assert_eq!(decode_effect(ID_CYCLE, &p).unwrap(), cycle);
        assert_eq!(decode_effect(0, &[0; 10]).unwrap(), LightEffect::Off);
        assert_eq!(
            decode_effect(0x17, &[0; 10]).unwrap(),
            LightEffect::Other(0x17)
        );
        assert!(decode_effect(1, &[0; 9]).is_err());
        assert_eq!(effect_id(&cycle), ID_CYCLE);
    }

    #[test]
    fn set_and_current_frames() {
        let p = encode_effect(&LightEffect::Static(Rgb(1, 2, 3)));
        assert_eq!(
            Kind::Color8070.set_params(0, 1, &p),
            vec![0, 1, 1, 2, 3, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(Kind::Rgb8071.set_params(1, 1, &p).last(), Some(&0x01));
        assert_eq!(Kind::Rgb8071.set_params(1, 1, &p).len(), 13);
        let mut reply = [0u8; 16];
        reply[..5].copy_from_slice(&[0, 1, 1, 2, 3]);
        assert_eq!(parse_current(&reply, 0).unwrap(), (1, p));
        assert!(parse_current(&reply, 1).is_err());
    }
}
