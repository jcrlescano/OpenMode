//! Control features: ExtendedAdjustableDpi (0x2202), ExtendedReportRate
//! (0x8061), and the OnboardProfiles (0x8100) mode switch.
//!
//! Function ids and layouts are from public protocol notes and were confirmed
//! read-only on the PRO X SUPERLIGHT 2 in spike S3 (docs/protocols/logitech-hidpp.md).

use om_core::{DpiRange, Error, Result};

// ---------------------------------------------------------------- 0x2202

/// fn 1: getSensorCapabilities(sensor) -> [sensor, ?, flags]; flags bit 0 = Y, bit 1 = LOD.
pub const DPI_FN_CAPS: u8 = 0x1;
/// fn 2: getSensorDpiRanges(sensor, direction, page) -> [sensor, direction, page, entries…].
pub const DPI_FN_RANGES: u8 = 0x2;
/// fn 5: getSensorDpiParameters(sensor) -> [sensor, x(2), defX(2), y(2), defY(2), lod].
pub const DPI_FN_GET: u8 = 0x5;
/// fn 6: setSensorDpiParameters(sensor, x(2), y(2), lod).
pub const DPI_FN_SET: u8 = 0x6;
/// Pages to ask for at most when reading the ranges.
pub const DPI_MAX_PAGES: u8 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensorCaps {
    pub separate_y: bool,
    pub lod: bool,
}

pub fn parse_sensor_caps(p: &[u8]) -> Result<SensorCaps> {
    let p = need(p, 3, "0x2202 sensor capabilities")?;
    Ok(SensorCaps {
        separate_y: p[2] & 0x01 != 0,
        lod: p[2] & 0x02 != 0,
    })
}

/// Parameters for `getSensorDpiRanges(sensor, X, page)`.
pub fn ranges_params(sensor: u8, page: u8) -> [u8; 3] {
    [sensor, 0x00, page]
}

/// True once the collected range entries contain the `0x0000` terminator.
pub fn ranges_complete(entries: &[u8]) -> bool {
    entries.chunks_exact(2).any(|c| c == [0, 0])
}

/// The entry bytes of one ranges reply (after the 3-byte header).
pub fn ranges_entries(p: &[u8]) -> &[u8] {
    p.get(3..).unwrap_or(&[])
}

/// Decodes concatenated range entries: 16-bit big-endian values; `0b111x…`
/// means "step (low 13 bits) up to the next value"; `0x0000` ends the list.
/// Entries can straddle pages, so pass every page's entries joined together.
pub fn parse_ranges(entries: &[u8]) -> Result<Vec<DpiRange>> {
    let words: Vec<u16> = entries
        .chunks_exact(2)
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .take_while(|&w| w != 0)
        .collect();
    let mut out = Vec::new();
    let mut prev: Option<u32> = None;
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        if w >> 13 == 0b111 {
            let step = u32::from(w & 0x1FFF);
            let (Some(from), Some(&to)) = (prev, words.get(i + 1)) else {
                return Err(Error::Protocol(
                    "0x2202 range step without a start or an end".into(),
                ));
            };
            let to = u32::from(to);
            if step == 0 || to < from {
                return Err(Error::Protocol(format!(
                    "0x2202 bad range {from}..{to} step {step}"
                )));
            }
            // A single value just before a step is the start of that range.
            if out.last() == Some(&DpiRange::single(from)) {
                out.pop();
            }
            out.push(DpiRange {
                min: from,
                max: to,
                step,
            });
            prev = Some(to);
            i += 2;
        } else {
            out.push(DpiRange::single(u32::from(w)));
            prev = Some(u32::from(w));
            i += 1;
        }
    }
    if out.is_empty() {
        return Err(Error::Protocol("0x2202 reported no DPI values".into()));
    }
    Ok(out)
}

/// Current and default DPI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DpiParams {
    pub x: u16,
    pub default_x: u16,
    pub y: u16,
    pub default_y: u16,
    pub lod: u8,
}

pub fn parse_dpi_params(p: &[u8]) -> Result<DpiParams> {
    let p = need(p, 10, "0x2202 DPI parameters")?;
    let w = |i: usize| u16::from_be_bytes([p[i], p[i + 1]]);
    Ok(DpiParams {
        x: w(1),
        default_x: w(3),
        y: w(5),
        default_y: w(7),
        lod: p[9],
    })
}

/// Parameters for `setSensorDpiParameters`. Y and LOD are sent only when the
/// sensor supports them (otherwise 0, as the sensor expects).
pub fn set_dpi_params(sensor: u8, x: u16, y: u16, lod: u8, caps: SensorCaps) -> [u8; 6] {
    let [xh, xl] = x.to_be_bytes();
    let [yh, yl] = if caps.separate_y {
        y.to_be_bytes()
    } else {
        [0, 0]
    };
    [sensor, xh, xl, yh, yl, if caps.lod { lod } else { 0 }]
}

// ---------------------------------------------------------------- 0x8061

/// fn 1: getReportRateList(connection) -> 16-bit BE bitmap, bit i = rate index i.
pub const RATE_FN_LIST: u8 = 0x1;
/// fn 2: getReportRate(connection) -> index.
pub const RATE_FN_GET: u8 = 0x2;

/// The connection argument of the 0x8061 *reads*: rates are per link, and
/// omitting it (0) reads the USB-cable values even over Lightspeed. Found
/// the hard way in S3: the write took effect but the cable rate read back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateLink {
    Wired = 0,
    Wireless = 1,
}

/// The rate-change event: function 0, params `[link, rate index]`.
pub fn parse_rate_event(params: &[u8]) -> Option<(u8, u32)> {
    let (&link, &i) = (params.first()?, params.get(1)?);
    RATES_HZ.get(usize::from(i)).map(|&hz| (link, hz))
}
/// fn 3: setReportRate(index).
pub const RATE_FN_SET: u8 = 0x3;

/// Rate index → Hz (8 ms, 4 ms, 2 ms, 1 ms, 500 µs, 250 µs, 125 µs).
pub const RATES_HZ: [u32; 7] = [125, 250, 500, 1000, 2000, 4000, 8000];

/// Supported rates in Hz, ascending.
pub fn parse_rate_list(p: &[u8]) -> Result<Vec<u32>> {
    let p = need(p, 2, "0x8061 rate list")?;
    let bm = u16::from_be_bytes([p[0], p[1]]);
    let rates: Vec<u32> = RATES_HZ
        .iter()
        .enumerate()
        .filter(|(i, _)| bm & (1 << i) != 0)
        .map(|(_, &hz)| hz)
        .collect();
    if rates.is_empty() {
        return Err(Error::Protocol(format!(
            "0x8061 rate list 0x{bm:04X} names no known rate"
        )));
    }
    Ok(rates)
}

pub fn parse_rate(p: &[u8]) -> Result<u32> {
    let i = need(p, 1, "0x8061 rate")?[0];
    RATES_HZ
        .get(usize::from(i))
        .copied()
        .ok_or_else(|| Error::Protocol(format!("0x8061 unknown rate index {i}")))
}

/// The `setReportRate` index for `hz`.
pub fn rate_index(hz: u32) -> Result<u8> {
    RATES_HZ
        .iter()
        .position(|&r| r == hz)
        .map(|i| i as u8)
        .ok_or_else(|| Error::InvalidValue(format!("{hz} Hz is not a HID++ report rate")))
}

// ---------------------------------------------------------------- 0x8100

/// fn 1: setOnboardMode(mode).
pub const ONBOARD_FN_SET_MODE: u8 = 0x1;
/// fn 2: getOnboardMode -> mode.
pub const ONBOARD_FN_GET_MODE: u8 = 0x2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardMode {
    /// The mouse applies its stored profile (DPI stages, rate, buttons).
    Onboard,
    /// The host (G HUB, or us) applies settings.
    Host,
}

impl OnboardMode {
    pub fn byte(self) -> u8 {
        match self {
            OnboardMode::Onboard => 1,
            OnboardMode::Host => 2,
        }
    }
}

pub fn parse_mode(p: &[u8]) -> Result<OnboardMode> {
    match need(p, 1, "0x8100 mode")?[0] {
        1 => Ok(OnboardMode::Onboard),
        2 => Ok(OnboardMode::Host),
        m => Err(Error::Protocol(format!("0x8100 unknown mode {m}"))),
    }
}

fn need<'a>(p: &'a [u8], n: usize, what: &str) -> Result<&'a [u8]> {
    if p.len() < n {
        Err(Error::Protocol(format!(
            "{what} reply has {} bytes, need {n}",
            p.len()
        )))
    } else {
        Ok(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    #[test]
    fn superlight2_ranges_across_pages() {
        // Captured (S3): four pages of getSensorDpiRanges(0, X, page).
        let pages = [
            "00 00 00 00 64 E0 01 00 C8 E0 02 01 F4 E0 05 03",
            "00 00 01 E8 E0 0A 07 D0 E0 14 13 88 E0 32 27 10",
            "00 00 02 E0 64 4E 20 E0 7D 7D 00 E0 C8 AB E0 00",
            "00 00 03 00 00 00 00 00 00 00 00 00 00 00 00 00",
        ];
        let mut entries = Vec::new();
        for (i, p) in pages.iter().enumerate() {
            entries.extend_from_slice(ranges_entries(&hex(p)));
            // 13 entry bytes per page: the 00 00 terminator straddles pages 2 and 3.
            assert_eq!(ranges_complete(&entries), i >= 3, "page {i}");
        }
        let r = parse_ranges(&entries).unwrap();
        let summary: Vec<_> = r.iter().map(|r| (r.min, r.max, r.step)).collect();
        assert_eq!(
            summary,
            vec![
                (100, 200, 1),
                (200, 500, 2),
                (500, 1000, 5),
                (1000, 2000, 10),
                (2000, 5000, 20),
                (5000, 10_000, 50),
                (10_000, 20_000, 100),
                (20_000, 32_000, 125),
                (32_000, 44_000, 200),
            ]
        );
    }

    #[test]
    fn plain_value_lists_and_bad_ranges() {
        // 400, 800, 1600, end.
        let r = parse_ranges(&[0x01, 0x90, 0x03, 0x20, 0x06, 0x40, 0, 0]).unwrap();
        assert_eq!(
            r,
            vec![
                DpiRange::single(400),
                DpiRange::single(800),
                DpiRange::single(1600)
            ]
        );
        assert!(parse_ranges(&[0, 0]).is_err());
        assert!(
            parse_ranges(&[0xE0, 0x01, 0x00, 0xC8]).is_err(),
            "step without a start"
        );
        assert!(
            parse_ranges(&[0x00, 0x64, 0xE0, 0x01]).is_err(),
            "step without an end"
        );
        assert!(
            parse_ranges(&[0x00, 0xC8, 0xE0, 0x01, 0x00, 0x64]).is_err(),
            "end below start"
        );
    }

    #[test]
    fn sensor_caps_and_params() {
        // Captured (S3).
        let caps = parse_sensor_caps(&hex("00 05 0F 00 00 00 00 00")).unwrap();
        assert_eq!(
            caps,
            SensorCaps {
                separate_y: true,
                lod: true
            }
        );
        let p = parse_dpi_params(&hex("00 06 40 07 D0 06 40 07 D0 02")).unwrap();
        assert_eq!(
            p,
            DpiParams {
                x: 1600,
                default_x: 2000,
                y: 1600,
                default_y: 2000,
                lod: 2
            }
        );
        assert_eq!(
            set_dpi_params(0, 800, 800, 2, caps),
            [0, 0x03, 0x20, 0x03, 0x20, 2]
        );
        let x_only = SensorCaps {
            separate_y: false,
            lod: false,
        };
        assert_eq!(
            set_dpi_params(0, 800, 1600, 2, x_only),
            [0, 0x03, 0x20, 0, 0, 0]
        );
        assert!(parse_dpi_params(&[0; 9]).is_err());
        assert!(parse_sensor_caps(&[0; 2]).is_err());
        assert_eq!(ranges_params(0, 3), [0, 0, 3]);
        assert!(ranges_entries(&[0, 0]).is_empty());
    }

    #[test]
    fn report_rates() {
        // Captured (S3): bitmap 0x007F, current index 3.
        assert_eq!(
            parse_rate_list(&hex("00 7F 00 00")).unwrap(),
            RATES_HZ.to_vec()
        );
        assert_eq!(parse_rate_list(&[0x00, 0x0A]).unwrap(), vec![250, 1000]);
        assert!(parse_rate_list(&[0x00, 0x80]).is_err());
        assert_eq!(parse_rate(&hex("03 00 00 00")).unwrap(), 1000);
        assert!(parse_rate(&[9]).is_err());
        assert_eq!(rate_index(8000).unwrap(), 6);
        assert!(rate_index(300).is_err());
    }

    #[test]
    fn rate_event() {
        assert_eq!(parse_rate_event(&[0x01, 0x02]), Some((1, 500)));
        assert_eq!(parse_rate_event(&[0x01, 0x09]), None);
        assert_eq!(parse_rate_event(&[0x01]), None);
        assert_eq!(RateLink::Wireless as u8, 1);
    }

    #[test]
    fn onboard_mode() {
        // Captured (S3): host mode while G HUB ran.
        assert_eq!(parse_mode(&hex("02 00 00 00")).unwrap(), OnboardMode::Host);
        assert_eq!(parse_mode(&[1]).unwrap(), OnboardMode::Onboard);
        assert!(parse_mode(&[3]).is_err());
        assert_eq!(OnboardMode::Host.byte(), 2);
    }
}
