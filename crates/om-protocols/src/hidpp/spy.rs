//! 0x8110 MouseButtonSpy: raw physical button events, and a mapping that can
//! turn a button's normal click off (docs/protocols/logitech-hidpp.md).
//!
//! | Fn | Name | Params → reply |
//! |---|---|---|
//! | 0 | GetMouseButtonCount | → `[count]` |
//! | 1 | StartMouseButtonSpy | starts the events |
//! | 2 | StopMouseButtonSpy | stops them |
//! | 3 | GetMouseButtonMapping | → one byte per physical button: the HID button it reports as (1–16), 0 = off |
//! | 4 | SetMouseButtonMapping | the same layout |
//!
//! Event 0 (software id 0): big-endian u16, bit *n* set while physical button
//! *n + 1* is held. Seen on the PRO X SUPERLIGHT 2 at feature index 0x0E:
//! `11 01 0E 00 00 02` = button 2 down.

use om_core::{Error, Result};

use super::{REPORT_LONG, REPORT_SHORT};

pub const FEATURE: u16 = 0x8110;
pub const FN_COUNT: u8 = 0;
pub const FN_START: u8 = 1;
pub const FN_STOP: u8 = 2;
pub const FN_GET_MAPPING: u8 = 3;
pub const FN_SET_MAPPING: u8 = 4;

/// The most buttons the mapping can hold.
pub const MAX_BUTTONS: usize = 16;

/// Button count from the GetMouseButtonCount reply.
pub fn parse_count(params: &[u8]) -> Result<usize> {
    match params.first() {
        Some(&n) if (1..=MAX_BUTTONS as u8).contains(&n) => Ok(usize::from(n)),
        _ => Err(Error::Protocol(format!(
            "0x8110: odd button count {params:02X?}"
        ))),
    }
}

/// The first `count` bytes of the GetMouseButtonMapping reply.
pub fn parse_mapping(params: &[u8], count: usize) -> Result<Vec<u8>> {
    let m = params
        .get(..count)
        .ok_or_else(|| Error::Protocol("0x8110: short mapping reply".into()))?;
    if m.iter().any(|&b| usize::from(b) > MAX_BUTTONS) {
        return Err(Error::Protocol(format!("0x8110: odd mapping {m:02X?}")));
    }
    Ok(m.to_vec())
}

/// `mapping` with physical button `button` (1-based) turned off.
pub fn without(mapping: &[u8], button: usize) -> Result<Vec<u8>> {
    if button == 0 || button > mapping.len() {
        return Err(Error::InvalidValue(format!(
            "button {button}: this mouse has buttons 1 to {}",
            mapping.len()
        )));
    }
    let mut m = mapping.to_vec();
    m[button - 1] = 0;
    Ok(m)
}

/// The button mask of a spy event from feature index `feature`, if `report`
/// is one (event 0, software id 0, short or long report).
pub fn parse_event(report: &[u8], feature: u8) -> Option<u16> {
    let rid = *report.first()?;
    if rid != REPORT_LONG && rid != REPORT_SHORT {
        return None;
    }
    if report.get(2) != Some(&feature) || report.get(3) != Some(&0) {
        return None;
    }
    Some(u16::from_be_bytes([*report.get(4)?, *report.get(5)?]))
}

/// The buttons (1-based) whose state differs between two masks, with `true`
/// for pressed.
pub fn changes(before: u16, after: u16) -> Vec<(usize, bool)> {
    (0..16)
        .filter(|b| (before ^ after) & (1 << b) != 0)
        .map(|b| (b + 1, after & (1 << b) != 0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_and_mapping() {
        assert_eq!(parse_count(&[5, 0, 0]).unwrap(), 5);
        assert!(parse_count(&[0]).is_err());
        assert!(parse_count(&[17]).is_err());
        let mut reply = [0u8; 16];
        reply[..5].copy_from_slice(&[1, 2, 3, 4, 5]);
        assert_eq!(parse_mapping(&reply, 5).unwrap(), vec![1, 2, 3, 4, 5]);
        assert!(parse_mapping(&[1, 2], 5).is_err());
        assert!(parse_mapping(&[1, 2, 40, 4, 5], 5).is_err());
    }

    #[test]
    fn turning_one_button_off() {
        assert_eq!(without(&[1, 2, 3, 4, 5], 5).unwrap(), vec![1, 2, 3, 4, 0]);
        assert!(without(&[1, 2, 3, 4, 5], 0).is_err());
        assert!(without(&[1, 2, 3, 4, 5], 6).is_err());
    }

    #[test]
    fn events_as_seen_on_the_superlight_2() {
        let mut down = [0u8; 20];
        down[..6].copy_from_slice(&[0x11, 0x01, 0x0E, 0x00, 0x00, 0x02]);
        let mut up = down;
        up[5] = 0;
        assert_eq!(parse_event(&down, 0x0E), Some(0x0002));
        assert_eq!(parse_event(&up, 0x0E), Some(0));
        // Another feature, a reply with our software id, or another report.
        assert_eq!(parse_event(&down, 0x0D), None);
        let mut reply = down;
        reply[3] = 0x1A;
        assert_eq!(parse_event(&reply, 0x0E), None);
        assert_eq!(
            parse_event(&[0x02, 0x01, 0x0E, 0x00, 0x00, 0x02], 0x0E),
            None
        );
        assert_eq!(changes(0, 0x0002), vec![(2, true)]);
        assert_eq!(changes(0x0012, 0x0002), vec![(5, false)]);
    }
}
