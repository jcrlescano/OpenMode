//! 0x8100 OnboardProfiles memory, **read-only** (docs/protocols/logitech-hidpp.md). The mode
//! switch (fn 1/2) is in `control.rs`. Facts from Solaar (GPL-2.0) and
//! libratbag (MIT), facts only.
//!
//! | Fn | Name | Params → reply |
//! |---|---|---|
//! | 0 | getDescription | → `[memory, profile fmt, macro fmt, count, oob, buttons, sectors, size(2), shift]` |
//! | 4 | getCurrentProfile | → `[sector(2)]` |
//! | 5 | memoryRead | `[sector(2), offset(2)]` → 16 bytes |
//!
//! - Sectors are read 16 bytes at a time; an offset may not run past the
//!   end, so the last chunk is read at `size - 16` and only its tail kept.
//! - Sector 0 is the directory: 4-byte entries `[sector(2), enabled, 0]`,
//!   ending with `FF FF`.
//! - Every sector ends with a CRC-16/CCITT (poly 0x1021, init 0xFFFF) of
//!   the bytes before it, big-endian.
//!
//! Functions 6–8 write memory. They are deliberately not here: writes need a
//! verified capture from a real mouse first (ARCHITECTURE §7).

use om_core::{Error, Result, Rgb};

pub const FN_DESCRIPTION: u8 = 0;
pub const FN_GET_CURRENT: u8 = 4;
pub const FN_READ: u8 = 5;
/// The directory sector.
pub const DIRECTORY: u16 = 0x0000;
/// Read-only (factory) sectors start here.
pub const ROM_BASE: u16 = 0x0100;
pub const CHUNK: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Description {
    pub memory_model: u8,
    pub profile_format: u8,
    pub macro_format: u8,
    pub profile_count: u8,
    pub profile_count_oob: u8,
    pub button_count: u8,
    pub sector_count: u8,
    pub sector_size: u16,
    pub mechanical_layout: u8,
}

impl Description {
    /// The layout we can decode: memory model 1, profile format 1–5.
    pub fn supported(&self) -> bool {
        self.memory_model == 1 && (1..=5).contains(&self.profile_format)
    }

    /// The mouse has G-shift buttons.
    pub fn has_gshift(&self) -> bool {
        self.mechanical_layout & 0x03 == 0x02
    }
}

pub fn parse_description(p: &[u8]) -> Result<Description> {
    let p = p
        .get(..10)
        .ok_or_else(|| Error::Protocol("0x8100: short description".into()))?;
    let d = Description {
        memory_model: p[0],
        profile_format: p[1],
        macro_format: p[2],
        profile_count: p[3],
        profile_count_oob: p[4],
        button_count: p[5],
        sector_count: p[6],
        sector_size: u16::from_be_bytes([p[7], p[8]]),
        mechanical_layout: p[9],
    };
    if usize::from(d.sector_size) < CHUNK {
        return Err(Error::Protocol(format!(
            "0x8100: sector size {} is below {CHUNK}",
            d.sector_size
        )));
    }
    Ok(d)
}

pub fn parse_current(p: &[u8]) -> Result<u16> {
    p.get(..2)
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
        .ok_or_else(|| Error::Protocol("0x8100: short current-profile reply".into()))
}

pub fn read_params(sector: u16, offset: u16) -> [u8; 4] {
    let [sh, sl] = sector.to_be_bytes();
    let [oh, ol] = offset.to_be_bytes();
    [sh, sl, oh, ol]
}

/// The offsets to read a sector of `size` bytes at, and how many leading
/// bytes of each 16-byte reply to skip (only the last read overlaps).
pub fn read_plan(size: u16) -> Vec<(u16, usize)> {
    let size = usize::from(size);
    let mut plan = Vec::new();
    let mut o = 0;
    while o + CHUNK <= size {
        plan.push((o as u16, 0));
        o += CHUNK;
    }
    if o < size && size >= CHUNK {
        let start = size - CHUNK;
        plan.push((start as u16, o - start));
    }
    plan
}

/// Joins the replies of [`read_plan`] into the sector.
pub fn assemble(size: u16, replies: &[[u8; 16]]) -> Result<Vec<u8>> {
    let plan = read_plan(size);
    if replies.len() != plan.len() {
        return Err(Error::Protocol("0x8100: missing sector chunks".into()));
    }
    let mut out = Vec::with_capacity(usize::from(size));
    for ((_, skip), r) in plan.iter().zip(replies) {
        out.extend_from_slice(&r[*skip..]);
    }
    Ok(out)
}

/// CRC-16/CCITT-FALSE: poly 0x1021, init 0xFFFF, no reflection.
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// True if the sector's last two bytes are the CRC of the rest.
pub fn crc_ok(sector: &[u8]) -> bool {
    let Some(n) = sector.len().checked_sub(2) else {
        return false;
    };
    u16::from_be_bytes([sector[n], sector[n + 1]]) == crc16(&sector[..n])
}

/// One directory entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirEntry {
    pub sector: u16,
    pub enabled: bool,
}

pub fn parse_directory(sector: &[u8]) -> Vec<DirEntry> {
    sector
        .chunks_exact(4)
        .take_while(|e| e[..2] != [0xFF, 0xFF])
        .map(|e| DirEntry {
            sector: u16::from_be_bytes([e[0], e[1]]),
            enabled: e[2] != 0,
        })
        .collect()
}

/// What a button does in an onboard profile (4 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binding {
    /// Unused slot (`FF FF FF FF`) or "no action".
    None,
    /// Sends these mouse buttons (bit 0 left, 1 right, 2 middle, 3 back, 4 forward, …).
    Mouse(u16),
    Key {
        modifiers: u8,
        key: u8,
    },
    Consumer(u16),
    /// A built-in function: 3 next DPI, 4 previous DPI, 5 cycle DPI, 7 DPI
    /// shift, 8 next profile, …
    Function {
        id: u8,
        data: u8,
    },
    Macro {
        sector: u16,
        address: u16,
    },
    Raw([u8; 4]),
}

pub fn parse_binding(b: [u8; 4]) -> Binding {
    if b == [0xFF; 4] {
        return Binding::None;
    }
    match b[0] >> 4 {
        0x0 => Binding::Macro {
            sector: u16::from(b[0] & 0x0F) << 8 | u16::from(b[1]),
            address: u16::from_be_bytes([b[2], b[3]]),
        },
        0x8 => match b[1] {
            0 => Binding::None,
            1 => Binding::Mouse(u16::from_be_bytes([b[2], b[3]])),
            2 => Binding::Key {
                modifiers: b[2],
                key: b[3],
            },
            3 => Binding::Consumer(u16::from_be_bytes([b[2], b[3]])),
            _ => Binding::Raw(b),
        },
        0x9 if b[1] == 0 => Binding::None,
        0x9 => Binding::Function {
            id: b[1],
            data: b[3],
        },
        _ => Binding::Raw(b),
    }
}

/// A readable description of a binding.
pub fn binding_text(b: &Binding) -> String {
    const MOUSE: [&str; 8] = [
        "left",
        "right",
        "middle",
        "back",
        "forward",
        "button 6",
        "scroll left",
        "scroll right",
    ];
    const FUNCS: [&str; 18] = [
        "none",
        "tilt left",
        "tilt right",
        "next DPI",
        "previous DPI",
        "cycle DPI",
        "default DPI",
        "DPI shift",
        "next profile",
        "previous profile",
        "cycle profile",
        "G-shift",
        "battery status",
        "profile select",
        "mode switch",
        "host button",
        "scroll down",
        "scroll up",
    ];
    match b {
        Binding::None => "nothing".into(),
        Binding::Mouse(mask) => {
            let names: Vec<String> = (0..16)
                .filter(|i| mask & (1 << i) != 0)
                .map(|i| {
                    MOUSE
                        .get(i)
                        .map_or_else(|| format!("button {}", i + 1), |s| (*s).to_owned())
                })
                .collect();
            format!("mouse {}", names.join("+"))
        }
        Binding::Key { modifiers, key } => format!("key 0x{key:02X} (modifiers 0x{modifiers:02X})"),
        Binding::Consumer(c) => format!("media key 0x{c:04X}"),
        Binding::Function { id, .. } => FUNCS
            .get(usize::from(*id))
            .map_or_else(|| format!("function {id}"), |s| (*s).to_owned()),
        Binding::Macro { sector, address } => format!("macro @ {sector:04X}:{address:04X}"),
        Binding::Raw(r) => format!("raw {:02X} {:02X} {:02X} {:02X}", r[0], r[1], r[2], r[3]),
    }
}

/// One decoded onboard profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// Raw report-rate byte (on most mice the period in ms: 1 = 1000 Hz).
    pub report_rate: u8,
    pub default_dpi_index: u8,
    pub shift_dpi_index: u8,
    /// The DPI stages that are set (unused slots, 0 or 0xFFFF, left out).
    pub dpi: Vec<u16>,
    pub dpi_led: Rgb,
    pub power_mode: u8,
    pub angle_snap: u8,
    pub write_count: u16,
    pub buttons: Vec<Binding>,
    pub name: String,
    pub crc_ok: bool,
}

impl Profile {
    /// The report rate in Hz, where the byte is a period in ms (1–8).
    pub fn report_rate_hz(&self) -> Option<u32> {
        (1..=8)
            .contains(&self.report_rate)
            .then(|| 1000 / u32::from(self.report_rate))
    }
}

/// Decodes a profile sector (the format of `Description::supported`).
/// `buttons` is how many button slots to decode (getDescription).
pub fn parse_profile(sector: &[u8], buttons: usize) -> Result<Profile> {
    if sector.len() < 0xD0 + 2 {
        return Err(Error::Protocol(format!(
            "0x8100: profile sector of {} bytes is too short",
            sector.len()
        )));
    }
    let le = |i: usize| u16::from_le_bytes([sector[i], sector[i + 1]]);
    let dpi = (0..5)
        .map(|i| le(3 + 2 * i))
        .filter(|&d| d != 0 && d != 0xFFFF)
        .collect();
    let buttons = (0..buttons.min(16))
        .map(|i| {
            let o = 0x20 + 4 * i;
            parse_binding([sector[o], sector[o + 1], sector[o + 2], sector[o + 3]])
        })
        .collect();
    let units: Vec<u16> = (0..24)
        .map(|i| le(0xA0 + 2 * i))
        .take_while(|&u| u != 0 && u != 0xFFFF)
        .collect();
    Ok(Profile {
        report_rate: sector[0],
        default_dpi_index: sector[1],
        shift_dpi_index: sector[2],
        dpi,
        dpi_led: Rgb(sector[13], sector[14], sector[15]),
        power_mode: sector[16],
        angle_snap: sector[17],
        write_count: le(18),
        buttons,
        name: String::from_utf16_lossy(&units),
        crc_ok: crc_ok(sector),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 255-byte profile sector as the layout documents it: 1000 Hz,
    /// stages 400/800/1600/3200 (default 1), red DPI LED, the five buttons
    /// left/right/middle/back/forward, a DPI-cycle function on slot 6,
    /// name "Game", sealed with its CRC.
    fn sample_profile(size: usize) -> Vec<u8> {
        let mut s = vec![0xFF; size];
        s[0] = 1;
        s[1] = 1;
        s[2] = 0;
        for (i, d) in [400u16, 800, 1600, 3200, 0].iter().enumerate() {
            s[3 + 2 * i..5 + 2 * i].copy_from_slice(&d.to_le_bytes());
        }
        s[13..16].copy_from_slice(&[0xFF, 0, 0]);
        s[16] = 0;
        s[17] = 0;
        s[18..20].copy_from_slice(&7u16.to_le_bytes());
        for (i, mask) in [1u16, 2, 4, 8, 16].iter().enumerate() {
            let [h, l] = mask.to_be_bytes();
            s[0x20 + 4 * i..0x24 + 4 * i].copy_from_slice(&[0x80, 0x01, h, l]);
        }
        s[0x34..0x38].copy_from_slice(&[0x90, 0x05, 0xFF, 0x00]);
        for (i, ch) in "Game".encode_utf16().enumerate() {
            s[0xA0 + 2 * i..0xA2 + 2 * i].copy_from_slice(&ch.to_le_bytes());
        }
        s[0xA8..0xD0].fill(0);
        let crc = crc16(&s[..size - 2]);
        s[size - 2..].copy_from_slice(&crc.to_be_bytes());
        s
    }

    #[test]
    fn crc_is_ccitt_false() {
        // The standard check value of CRC-16/CCITT-FALSE.
        assert_eq!(crc16(b"123456789"), 0x29B1);
        let mut s = vec![1, 2, 3, 0, 0];
        let c = crc16(&s[..3]).to_be_bytes();
        s[3..].copy_from_slice(&c);
        assert!(crc_ok(&s));
        s[0] ^= 1;
        assert!(!crc_ok(&s));
        assert!(!crc_ok(&[1]));
    }

    #[test]
    fn description_and_read_plan() {
        // Memory model 1, format 3, 5 profiles, 16 buttons, 16 sectors of 255 bytes.
        let d = parse_description(&[1, 3, 1, 5, 0, 16, 16, 0x00, 0xFF, 0x02]).unwrap();
        assert!(d.supported() && d.has_gshift());
        assert_eq!((d.profile_count, d.sector_size), (5, 255));
        assert!(parse_description(&[1, 3, 1, 5, 0, 16, 16, 0, 8, 0]).is_err());
        assert!(parse_description(&[1, 3]).is_err());
        assert_eq!(read_params(0x0102, 0x00F0), [0x01, 0x02, 0x00, 0xF0]);
        assert_eq!(parse_current(&[0x00, 0x02]).unwrap(), 2);

        let plan = read_plan(255);
        assert_eq!(plan.len(), 16);
        assert_eq!(plan[14], (224, 0));
        // The last read starts at 239 and its first 1 byte is already in.
        assert_eq!(plan[15], (239, 1));
        assert_eq!(read_plan(32), vec![(0, 0), (16, 0)]);

        let sector: Vec<u8> = (0..255u32).map(|i| i as u8).collect();
        let replies: Vec<[u8; 16]> = plan
            .iter()
            .map(|(o, _)| {
                let mut r = [0u8; 16];
                r.copy_from_slice(&sector[usize::from(*o)..usize::from(*o) + 16]);
                r
            })
            .collect();
        assert_eq!(assemble(255, &replies).unwrap(), sector);
        assert!(assemble(255, &replies[..3]).is_err());
    }

    #[test]
    fn directory() {
        let mut s = vec![0xFF; 32];
        s[..8].copy_from_slice(&[0x00, 0x01, 0x01, 0x00, 0x00, 0x02, 0x00, 0x00]);
        assert_eq!(
            parse_directory(&s),
            vec![
                DirEntry {
                    sector: 1,
                    enabled: true
                },
                DirEntry {
                    sector: 2,
                    enabled: false
                }
            ]
        );
    }

    #[test]
    fn profile_layout() {
        let s = sample_profile(255);
        let p = parse_profile(&s, 16).unwrap();
        assert!(p.crc_ok);
        assert_eq!(p.report_rate_hz(), Some(1000));
        assert_eq!(p.dpi, vec![400, 800, 1600, 3200]);
        assert_eq!(p.default_dpi_index, 1);
        assert_eq!(p.dpi_led, Rgb(0xFF, 0, 0));
        assert_eq!(p.write_count, 7);
        assert_eq!(p.name, "Game");
        assert_eq!(p.buttons[0], Binding::Mouse(1));
        assert_eq!(p.buttons[4], Binding::Mouse(0x10));
        assert_eq!(p.buttons[5], Binding::Function { id: 5, data: 0 });
        assert_eq!(p.buttons[6], Binding::None);
        assert_eq!(binding_text(&p.buttons[3]), "mouse back");
        assert_eq!(binding_text(&p.buttons[5]), "cycle DPI");
        let mut bad = s.clone();
        bad[3] ^= 1;
        assert!(!parse_profile(&bad, 16).unwrap().crc_ok);
        assert!(parse_profile(&s[..100], 16).is_err());
    }

    #[test]
    fn bindings() {
        assert_eq!(
            parse_binding([0x80, 0x02, 0x02, 0x04]),
            Binding::Key {
                modifiers: 2,
                key: 4
            }
        );
        assert_eq!(
            parse_binding([0x80, 0x03, 0x00, 0xE9]),
            Binding::Consumer(0xE9)
        );
        assert_eq!(
            parse_binding([0x01, 0x02, 0x00, 0x10]),
            Binding::Macro {
                sector: 0x102,
                address: 0x10
            }
        );
        assert_eq!(parse_binding([0x90, 0x00, 0xFF, 0x00]), Binding::None);
        assert_eq!(
            binding_text(&parse_binding([0xA0, 1, 2, 3])),
            "raw A0 01 02 03"
        );
        assert_eq!(binding_text(&Binding::Mouse(0x0003)), "mouse left+right");
    }
}
