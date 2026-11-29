//! IRoot (0x0000), IFeatureSet (0x0001), DeviceNameType (0x0005), and the
//! receiver's HID++ 1.0 device-connection notice (sub-id 0x41).

use om_core::{DeviceKind, Error, Result};

/// IRoot is always at feature index 0.
pub const ROOT_INDEX: u8 = 0x00;
/// IRoot fn 0: getFeature(id) -> index, type, version.
pub const FN_GET_FEATURE: u8 = 0x0;
/// IRoot fn 1: ping(0, 0, data) -> protocol major, minor, data.
pub const FN_PING: u8 = 0x1;
/// Byte echoed by ping so we can recognise our reply.
pub const PING_DATA: u8 = 0xAA;

/// Where a feature lives on this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeatureInfo {
    pub index: u8,
    /// Flags: bit 7 obsolete, bit 6 hidden, bit 5 engineering.
    pub flags: u8,
    pub version: u8,
}

/// Parameters for `getFeature(id)`.
pub fn get_feature_params(id: u16) -> [u8; 2] {
    id.to_be_bytes()
}

/// Parses the `getFeature` reply. `None` = the device does not have it.
pub fn parse_get_feature(params: &[u8]) -> Result<Option<FeatureInfo>> {
    let p = need(params, 3, "getFeature")?;
    Ok((p[0] != 0).then_some(FeatureInfo {
        index: p[0],
        flags: p[1],
        version: p[2],
    }))
}

/// Parameters for `ping`.
pub fn ping_params() -> [u8; 3] {
    [0, 0, PING_DATA]
}

/// Parses the ping reply into (major, minor) protocol version.
pub fn parse_ping(params: &[u8]) -> Result<(u8, u8)> {
    let p = need(params, 3, "ping")?;
    if p[2] != PING_DATA {
        return Err(Error::Protocol(format!(
            "ping echo 0x{:02X}, sent 0x{PING_DATA:02X}",
            p[2]
        )));
    }
    Ok((p[0], p[1]))
}

/// IFeatureSet fn 0: number of features (not counting IRoot).
pub const FEATURE_SET_FN_COUNT: u8 = 0x0;
/// IFeatureSet fn 1: getFeatureId(index) -> id, type, version.
pub const FEATURE_SET_FN_ID: u8 = 0x1;

pub fn parse_feature_count(params: &[u8]) -> Result<u8> {
    Ok(need(params, 1, "feature count")?[0])
}

/// Parses `getFeatureId(index)` into (feature id, flags, version).
pub fn parse_feature_id(params: &[u8]) -> Result<(u16, u8, u8)> {
    let p = need(params, 4, "getFeatureId")?;
    Ok((u16::from_be_bytes([p[0], p[1]]), p[2], p[3]))
}

/// DeviceNameType fn 0: name length.
pub const NAME_FN_LEN: u8 = 0x0;
/// DeviceNameType fn 1: name chunk at offset.
pub const NAME_FN_CHUNK: u8 = 0x1;
/// DeviceNameType fn 2: device type.
pub const NAME_FN_TYPE: u8 = 0x2;

pub fn parse_name_len(params: &[u8]) -> Result<usize> {
    Ok(usize::from(need(params, 1, "name length")?[0]))
}

/// Appends a name chunk, taking only what is still missing.
pub fn push_name_chunk(name: &mut Vec<u8>, total: usize, chunk: &[u8]) {
    let take = total.saturating_sub(name.len()).min(chunk.len());
    name.extend_from_slice(&chunk[..take]);
}

/// Finishes a name: stops at the first NUL, lossy UTF-8, trimmed.
pub fn finish_name(name: &[u8]) -> String {
    let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
    String::from_utf8_lossy(&name[..end]).trim().to_owned()
}

/// Maps the 0x0005 device-type byte.
pub fn parse_device_type(params: &[u8]) -> Result<DeviceKind> {
    Ok(match need(params, 1, "device type")?[0] {
        0 => DeviceKind::Keyboard,
        3..=5 => DeviceKind::Mouse, // mouse, trackpad, trackball
        7 => DeviceKind::Receiver,
        8 => DeviceKind::Headset,
        _ => DeviceKind::Other,
    })
}

/// HID++ 1.0 receiver notice: a paired device connected or lost its link.
pub const SUB_ID_DEVICE_CONNECTION: u8 = 0x41;

/// Parsed `0x41` notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectionNotice {
    pub device: u8,
    /// False when the flags say "link not established" (device off or asleep).
    pub linked: bool,
    /// Wireless PID of the device in that slot.
    pub wpid: u16,
}

/// Parses `[0x10, index, 0x41, protocol, flags, wpid_lo, wpid_hi]`.
pub fn parse_connection(report: &[u8]) -> Option<ConnectionNotice> {
    if report.len() < 7 || report[0] != super::REPORT_SHORT || report[2] != SUB_ID_DEVICE_CONNECTION
    {
        return None;
    }
    Some(ConnectionNotice {
        device: report[1],
        linked: report[4] & 0x40 == 0,
        wpid: u16::from_le_bytes([report[5], report[6]]),
    })
}

fn need<'a>(params: &'a [u8], n: usize, what: &str) -> Result<&'a [u8]> {
    if params.len() < n {
        Err(Error::Protocol(format!(
            "{what} reply has {} bytes, need {n}",
            params.len()
        )))
    } else {
        Ok(params)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_feature_present_and_absent() {
        assert_eq!(get_feature_params(0x1004), [0x10, 0x04]);
        // Captured (S1, SUPERLIGHT 2): 0x1004 at index 6, version 5.
        assert_eq!(
            parse_get_feature(&[0x06, 0x00, 0x05, 0]).unwrap(),
            Some(FeatureInfo {
                index: 6,
                flags: 0,
                version: 5
            })
        );
        // Captured (S3): 0x2201 is absent.
        assert_eq!(parse_get_feature(&[0, 0, 0]).unwrap(), None);
        assert!(parse_get_feature(&[0x06]).is_err());
    }

    #[test]
    fn ping_version() {
        // Captured (S1): HID++ 4.2.
        assert_eq!(parse_ping(&[0x04, 0x02, 0xAA]).unwrap(), (4, 2));
        assert!(parse_ping(&[0x04, 0x02, 0x00]).is_err());
        assert!(parse_ping(&[0x04]).is_err());
        assert_eq!(ping_params(), [0, 0, 0xAA]);
    }

    #[test]
    fn feature_set() {
        assert_eq!(parse_feature_count(&[0x1D]).unwrap(), 0x1D);
        assert_eq!(
            parse_feature_id(&[0x22, 0x02, 0x00, 0x00]).unwrap(),
            (0x2202, 0, 0)
        );
        assert!(parse_feature_id(&[0x22]).is_err());
        assert!(parse_feature_count(&[]).is_err());
    }

    #[test]
    fn name_chunks() {
        let total = parse_name_len(&[7]).unwrap();
        let mut name = Vec::new();
        push_name_chunk(&mut name, total, b"PRO X 2\0\0\0\0\0\0\0\0\0");
        push_name_chunk(&mut name, total, b"extra");
        assert_eq!(finish_name(&name), "PRO X 2");
        assert_eq!(finish_name(b"G502\0junk"), "G502");
        assert!(parse_name_len(&[]).is_err());
    }

    #[test]
    fn device_types() {
        assert_eq!(parse_device_type(&[3]).unwrap(), DeviceKind::Mouse);
        assert_eq!(parse_device_type(&[0]).unwrap(), DeviceKind::Keyboard);
        assert_eq!(parse_device_type(&[7]).unwrap(), DeviceKind::Receiver);
        assert_eq!(parse_device_type(&[8]).unwrap(), DeviceKind::Headset);
        assert_eq!(parse_device_type(&[6]).unwrap(), DeviceKind::Other);
        assert!(parse_device_type(&[]).is_err());
    }

    #[test]
    fn connection_notice() {
        let on = parse_connection(&[0x10, 0x01, 0x41, 0x0E, 0x02, 0x9B, 0x40]).unwrap();
        assert_eq!(
            on,
            ConnectionNotice {
                device: 1,
                linked: true,
                wpid: 0x409B
            }
        );
        let off = parse_connection(&[0x10, 0x01, 0x41, 0x0E, 0x42, 0x9B, 0x40]).unwrap();
        assert!(!off.linked);
        assert!(parse_connection(&[0x10, 0x01, 0x40, 0, 0, 0, 0]).is_none());
        assert!(parse_connection(&[0x11, 0x01, 0x41, 0, 0, 0, 0]).is_none());
        assert!(parse_connection(&[0x10, 0x01, 0x41]).is_none());
    }
}
