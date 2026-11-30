//! 0x1B04 ReprogControlsV4: list a mouse's controls, remap one onto another,
//! divert one to the host, and put them back (docs/protocols/logitech-hidpp.md).
//!
//! | Fn | Name | Params → reply |
//! |---|---|---|
//! | 0 | getCount | → `[count]` |
//! | 1 | getCidInfo(index) | → `[cid(2), tid(2), flags, pos, group, gmask, flags2]` |
//! | 2 | getCidReporting(cid(2)) | → `[cid(2), flags, remap(2), flags2?]` |
//! | 3 | setCidReporting(cid(2), flags, remap(2)) | echoes the request |
//!
//! - Every reporting flag is written together with a "valid" bit one place
//!   above it; a flag whose valid bit is clear is left as it is.
//! - remap `0` keeps the current target; remapping a control to its own CID
//!   puts it back to default. A `0` read back also means "itself".
//! - A control can be remapped onto every control whose `group` is one of
//!   the groups set in its `gmask` (bit *n* = group *n + 1*).
//! - Event 0 (software id 0) while controls are diverted: up to four held
//!   CIDs, big-endian u16, `0` padded.
//!
//! Facts from Solaar (GPL-2.0, facts only). Not seen on our own hardware:
//! the PRO X SUPERLIGHT 2 has no 0x1B04.

use om_core::{Error, Result};

pub const FEATURE: u16 = 0x1B04;
pub const FN_COUNT: u8 = 0;
pub const FN_INFO: u8 = 1;
pub const FN_GET_REPORTING: u8 = 2;
pub const FN_SET_REPORTING: u8 = 3;

/// Capability flags of a control (getCidInfo, `flags | flags2 << 8`).
pub mod key {
    pub const MOUSE: u16 = 0x0001;
    pub const FN: u16 = 0x0002;
    pub const REPROGRAMMABLE: u16 = 0x0010;
    pub const DIVERTABLE: u16 = 0x0020;
    pub const PERSISTENTLY_DIVERTABLE: u16 = 0x0040;
    pub const VIRTUAL: u16 = 0x0080;
    pub const RAW_XY: u16 = 0x0100;
}

/// Reporting flags (getCidReporting / setCidReporting low byte).
pub mod report {
    pub const DIVERTED: u8 = 0x01;
    pub const PERSISTENTLY_DIVERTED: u8 = 0x04;
    pub const RAW_XY: u8 = 0x10;
}

/// One control as getCidInfo reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlInfo {
    pub cid: u16,
    /// The task it does by default.
    pub tid: u16,
    pub flags: u16,
    pub group: u8,
    pub gmask: u8,
}

impl ControlInfo {
    pub fn remappable(&self) -> bool {
        self.flags & key::REPROGRAMMABLE != 0 && self.gmask != 0
    }

    pub fn divertable(&self) -> bool {
        self.flags & key::DIVERTABLE != 0
    }
}

/// Where a control is mapped now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reporting {
    pub cid: u16,
    pub flags: u8,
    /// The control it acts as (its own CID when not remapped).
    pub target: u16,
}

impl Reporting {
    pub fn diverted(&self) -> bool {
        self.flags & report::DIVERTED != 0
    }

    pub fn persistently_diverted(&self) -> bool {
        self.flags & report::PERSISTENTLY_DIVERTED != 0
    }

    /// Neither remapped nor diverted (temporarily or persistently).
    pub fn is_default(&self) -> bool {
        self.target == self.cid
            && self.flags & (report::DIVERTED | report::PERSISTENTLY_DIVERTED) == 0
    }
}

pub fn parse_count(p: &[u8]) -> Result<usize> {
    p.first()
        .map(|&n| usize::from(n))
        .ok_or_else(|| Error::Protocol("0x1B04: empty count reply".into()))
}

pub fn parse_info(p: &[u8]) -> Result<ControlInfo> {
    let p = p
        .get(..9)
        .ok_or_else(|| Error::Protocol("0x1B04: short control info".into()))?;
    let cid = u16::from_be_bytes([p[0], p[1]]);
    if cid == 0 {
        return Err(Error::Protocol("0x1B04: control id 0".into()));
    }
    Ok(ControlInfo {
        cid,
        tid: u16::from_be_bytes([p[2], p[3]]),
        flags: u16::from(p[4]) | u16::from(p[8]) << 8,
        group: p[6],
        gmask: p[7],
    })
}

/// Parameters for getCidReporting.
pub fn reporting_params(cid: u16) -> [u8; 2] {
    cid.to_be_bytes()
}

pub fn parse_reporting(p: &[u8], cid: u16) -> Result<Reporting> {
    let p = p
        .get(..5)
        .ok_or_else(|| Error::Protocol("0x1B04: short reporting reply".into()))?;
    let got = u16::from_be_bytes([p[0], p[1]]);
    if got != cid {
        return Err(Error::Protocol(format!(
            "0x1B04: asked for control 0x{cid:04X}, got 0x{got:04X}"
        )));
    }
    let target = match u16::from_be_bytes([p[3], p[4]]) {
        0 => cid,
        t => t,
    };
    Ok(Reporting {
        cid,
        flags: p[2],
        target,
    })
}

/// What to change with setCidReporting. `None` leaves that part alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Change {
    pub divert: Option<bool>,
    pub persist: Option<bool>,
    /// The control to act as (its own CID = default).
    pub remap: Option<u16>,
}

/// setCidReporting parameters: each flag with its valid bit.
pub fn set_params(cid: u16, change: Change) -> [u8; 5] {
    let mut flags = 0u8;
    for (value, bit) in [
        (change.divert, report::DIVERTED),
        (change.persist, report::PERSISTENTLY_DIVERTED),
    ] {
        if let Some(on) = value {
            flags |= bit << 1;
            if on {
                flags |= bit;
            }
        }
    }
    let [ch, cl] = cid.to_be_bytes();
    let [rh, rl] = change.remap.unwrap_or(0).to_be_bytes();
    [ch, cl, flags, rh, rl]
}

/// The CIDs `control` can be remapped onto: itself, plus every control in
/// one of the groups of its group mask.
pub fn targets(control: &ControlInfo, all: &[ControlInfo]) -> Vec<u16> {
    let mut out = vec![control.cid];
    if !control.remappable() {
        return out;
    }
    for c in all {
        if c.cid != control.cid
            && (1..=8).contains(&c.group)
            && control.gmask & (1 << (c.group - 1)) != 0
        {
            out.push(c.cid);
        }
    }
    out
}

/// The CIDs held, if `report` is a diverted-buttons event from feature
/// index `feature` (event 0, software id 0).
pub fn parse_diverted(report: &[u8], feature: u8) -> Option<Vec<u16>> {
    if report.first() != Some(&super::REPORT_LONG)
        || report.get(2) != Some(&feature)
        || report.get(3) != Some(&0)
    {
        return None;
    }
    let p = report.get(4..12)?;
    Some(
        p.chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .filter(|&c| c != 0)
            .collect(),
    )
}

/// Names of well-known control ids (Solaar's control table).
pub fn name(cid: u16) -> Option<&'static str> {
    Some(match cid {
        0x0050 => "Left click",
        0x0051 => "Right click",
        0x0052 => "Middle click",
        0x0053 | 0x0054 => "Back",
        0x0056 | 0x0057 => "Forward",
        0x005A | 0x005B => "Scroll left",
        0x005C | 0x005D => "Scroll right",
        0x00C3 | 0x00D0 | 0x00D7 => "Gesture button",
        0x00C4 => "Smart Shift",
        0x00ED => "DPI change",
        0x00FD => "DPI switch",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(cid: u16, flags: u16, group: u8, gmask: u8) -> ControlInfo {
        ControlInfo {
            cid,
            tid: cid,
            flags,
            group,
            gmask,
        }
    }

    #[test]
    fn control_info_layout() {
        // Back: cid 0x0053, tid 0x0056, mouse + reprogrammable + divertable
        // + persistently divertable, group 1, gmask 0x03, flags2 raw XY.
        let p = [
            0x00, 0x53, 0x00, 0x56, 0x71, 0x00, 0x01, 0x03, 0x01, 0, 0, 0,
        ];
        let c = parse_info(&p).unwrap();
        assert_eq!(c.cid, 0x0053);
        assert_eq!(c.tid, 0x0056);
        assert_eq!(
            c.flags,
            key::MOUSE
                | key::REPROGRAMMABLE
                | key::DIVERTABLE
                | key::PERSISTENTLY_DIVERTABLE
                | key::RAW_XY
        );
        assert_eq!((c.group, c.gmask), (1, 3));
        assert!(c.remappable() && c.divertable());
        assert!(parse_info(&p[..8]).is_err());
        assert!(parse_info(&[0; 9]).is_err());
        assert_eq!(parse_count(&[7, 0]).unwrap(), 7);
        assert!(parse_count(&[]).is_err());
    }

    #[test]
    fn reporting_layout() {
        // Not remapped: target 0 means itself.
        let r = parse_reporting(&[0x00, 0x56, 0x00, 0x00, 0x00, 0], 0x0056).unwrap();
        assert!(r.is_default());
        assert_eq!(r.target, 0x0056);
        // Forward acting as back, and diverted.
        let r = parse_reporting(&[0x00, 0x56, 0x01, 0x00, 0x53], 0x0056).unwrap();
        assert_eq!(r.target, 0x0053);
        assert!(r.diverted() && !r.persistently_diverted() && !r.is_default());
        assert!(parse_reporting(&[0x00, 0x53, 0, 0, 0], 0x0056).is_err());
        assert!(parse_reporting(&[0x00, 0x56, 0], 0x0056).is_err());
        assert_eq!(reporting_params(0x00FD), [0x00, 0xFD]);
    }

    #[test]
    fn set_reporting_sets_valid_bits() {
        let divert = Change {
            divert: Some(true),
            ..Change::default()
        };
        assert_eq!(set_params(0x00FD, divert), [0x00, 0xFD, 0x03, 0, 0]);
        let undivert = Change {
            divert: Some(false),
            ..Change::default()
        };
        assert_eq!(set_params(0x00FD, undivert), [0x00, 0xFD, 0x02, 0, 0]);
        let remap = Change {
            remap: Some(0x0053),
            ..Change::default()
        };
        assert_eq!(set_params(0x0056, remap), [0x00, 0x56, 0x00, 0x00, 0x53]);
        let reset = Change {
            divert: Some(false),
            persist: Some(false),
            remap: Some(0x0056),
        };
        assert_eq!(set_params(0x0056, reset), [0x00, 0x56, 0x0A, 0x00, 0x56]);
    }

    #[test]
    fn targets_follow_the_group_mask() {
        let back = info(0x53, key::REPROGRAMMABLE, 1, 0b11);
        let fwd = info(0x56, key::REPROGRAMMABLE, 1, 0b11);
        let mid = info(0x52, key::REPROGRAMMABLE, 2, 0b10);
        let left = info(0x50, 0, 0, 0);
        let all = [left, mid, back, fwd];
        assert_eq!(targets(&back, &all), vec![0x53, 0x52, 0x56]);
        assert_eq!(targets(&mid, &all), vec![0x52]);
        assert_eq!(targets(&left, &all), vec![0x50]);
    }

    #[test]
    fn diverted_events() {
        let mut r = [0u8; 20];
        r[..8].copy_from_slice(&[0x11, 0x01, 0x07, 0x00, 0x00, 0xFD, 0x00, 0x00]);
        assert_eq!(parse_diverted(&r, 0x07), Some(vec![0x00FD]));
        r[5] = 0;
        assert_eq!(parse_diverted(&r, 0x07), Some(vec![]));
        assert_eq!(parse_diverted(&r, 0x08), None);
        r[3] = 0x1A;
        assert_eq!(parse_diverted(&r, 0x07), None);
        assert_eq!(name(0x00FD), Some("DPI switch"));
        assert_eq!(name(0x1234), None);
    }
}
