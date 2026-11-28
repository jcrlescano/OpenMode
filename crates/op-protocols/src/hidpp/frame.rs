use op_core::{Error, Result};

pub const REPORT_SHORT: u8 = 0x10;
pub const REPORT_LONG: u8 = 0x11;
pub const SHORT_LEN: usize = 7;
pub const LONG_LEN: usize = 20;
/// Our software id. `0` is reserved for notifications the device sends itself.
pub const SW_ID: u8 = 0x0A;
/// Device index of a directly connected (wired / Bluetooth) device.
pub const DEVICE_DIRECT: u8 = 0xFF;

/// HID++ 1.0 sub-id of an error reply.
const SUB_ID_ERROR_10: u8 = 0x8F;
/// HID++ 2.0 feature index of an error reply.
const FEATURE_ERROR_20: u8 = 0xFF;

/// Builds a long request frame. Up to 16 parameter bytes; the rest is zero.
pub fn encode(device: u8, feature: u8, function: u8, params: &[u8]) -> [u8; LONG_LEN] {
    encode_with(device, feature, function, SW_ID, params)
}

pub(crate) fn encode_with(
    device: u8,
    feature: u8,
    function: u8,
    sw_id: u8,
    params: &[u8],
) -> [u8; LONG_LEN] {
    let mut f = [0u8; LONG_LEN];
    f[0] = REPORT_LONG;
    f[1] = device;
    f[2] = feature;
    f[3] = ((function & 0x0F) << 4) | (sw_id & 0x0F);
    let n = params.len().min(LONG_LEN - 4);
    f[4..4 + n].copy_from_slice(&params[..n]);
    f
}

/// A normal (non-error) HID++ message: a reply or a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Message {
    pub report: u8,
    pub device: u8,
    /// Feature index (HID++ 2.0) or sub-id (HID++ 1.0 receiver messages).
    pub feature: u8,
    pub function: u8,
    pub sw_id: u8,
    /// Parameter bytes; only the first `len` are from the wire.
    pub params: [u8; 16],
    pub len: usize,
}

impl Message {
    pub fn params(&self) -> &[u8] {
        &self.params[..self.len]
    }

    /// Unsolicited: sent by the device itself, not a reply to anyone.
    pub fn is_notification(&self) -> bool {
        self.sw_id == 0
    }

    /// True if this is the reply to `request` (same device, feature, function, sw_id).
    pub fn answers(&self, request: &[u8]) -> bool {
        request.len() >= 4
            && self.device == request[1]
            && self.feature == request[2]
            && (self.function << 4 | self.sw_id) == request[3]
    }
}

/// An error reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ErrorReply {
    pub device: u8,
    /// Feature index (2.0) or sub-id (1.0) of the failed request.
    pub feature: u8,
    /// The failed request's `fn<<4 | sw_id` byte.
    pub fn_sw: u8,
    pub code: u8,
    /// HID++ 1.0 error (`0x8F`) rather than 2.0 (`0xFF`).
    pub v1: bool,
}

impl ErrorReply {
    pub fn answers(&self, request: &[u8]) -> bool {
        request.len() >= 4
            && self.device == request[1]
            && self.feature == request[2]
            && self.fn_sw == request[3]
    }

    /// The device is asleep, off or out of range. A connection state, not a failure.
    ///
    /// - HID++ 2.0 `0x09` (unsupported/unreachable) as the docs note it.
    /// - HID++ 1.0 from the receiver: `0x08` unknown device, `0x09` resource
    ///   error (slot paired but no link).
    pub fn is_unreachable(&self) -> bool {
        if self.v1 {
            matches!(self.code, 0x08 | 0x09)
        } else {
            self.code == 0x09
        }
    }

    /// Maps to the shared error type.
    pub fn to_error(self) -> Error {
        if self.is_unreachable() {
            Error::Asleep
        } else {
            Error::Device { code: self.code }
        }
    }
}

/// One decoded input report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    Message(Message),
    Error(ErrorReply),
}

/// Decodes an HID++ short or long report.
pub fn decode(bytes: &[u8]) -> Result<Frame> {
    let report = *bytes
        .first()
        .ok_or_else(|| Error::Protocol("empty report".into()))?;
    let want = match report {
        REPORT_SHORT => SHORT_LEN,
        REPORT_LONG => LONG_LEN,
        other => {
            return Err(Error::Protocol(format!(
                "not an HID++ report id: 0x{other:02X}"
            )));
        }
    };
    if bytes.len() < want {
        return Err(Error::Protocol(format!(
            "HID++ report 0x{report:02X} is {} bytes, expected {want}",
            bytes.len()
        )));
    }
    let b = &bytes[..want];
    if b[2] == FEATURE_ERROR_20 && report == REPORT_LONG
        || b[2] == SUB_ID_ERROR_10 && report == REPORT_SHORT
        || b[2] == FEATURE_ERROR_20 && report == REPORT_SHORT
    {
        return Ok(Frame::Error(ErrorReply {
            device: b[1],
            feature: b[3],
            fn_sw: b[4],
            code: b[5],
            v1: b[2] == SUB_ID_ERROR_10,
        }));
    }
    let mut params = [0u8; 16];
    let len = want - 4;
    params[..len].copy_from_slice(&b[4..]);
    Ok(Frame::Message(Message {
        report,
        device: b[1],
        feature: b[2],
        function: b[3] >> 4,
        sw_id: b[3] & 0x0F,
        params,
        len,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn long(bytes: &[u8]) -> Vec<u8> {
        let mut v = bytes.to_vec();
        v.resize(LONG_LEN, 0);
        v
    }

    #[test]
    fn encodes_get_feature_1004() {
        let f = encode(0x01, 0x00, 0x0, &[0x10, 0x04]);
        assert_eq!(&f[..6], &[0x11, 0x01, 0x00, 0x0A, 0x10, 0x04]);
        assert!(f[6..].iter().all(|&b| b == 0));
    }

    #[test]
    fn encode_truncates_long_params() {
        let f = encode(0xFF, 0x05, 0x1, &[0xAB; 20]);
        assert_eq!(f.len(), LONG_LEN);
        assert_eq!(f[3], 0x1A);
        assert_eq!(f[19], 0xAB);
    }

    #[test]
    fn decodes_reply_and_matches_request() {
        // Captured (S1): getFeature(0x1004) reply on the SUPERLIGHT 2.
        let req = encode(0x01, 0x00, 0x0, &[0x10, 0x04]);
        let Frame::Message(m) = decode(&long(&[0x11, 0x01, 0x00, 0x0A, 0x06, 0x00, 0x05])).unwrap()
        else {
            panic!("expected message")
        };
        assert!(m.answers(&req));
        assert!(!m.is_notification());
        assert_eq!(&m.params()[..3], &[0x06, 0x00, 0x05]);
        assert_eq!(m.params().len(), 16);
    }

    #[test]
    fn decodes_short_message_and_notification() {
        let Frame::Message(m) = decode(&[0x10, 0x01, 0x41, 0x04, 0x61, 0x4D, 0xC5]).unwrap() else {
            panic!()
        };
        assert_eq!(m.feature, 0x41);
        assert_eq!(m.len, 3);
        assert_eq!(m.params(), &[0x61, 0x4D, 0xC5]);
    }

    #[test]
    fn decodes_v2_error() {
        let req = encode(0x01, 0x06, 0x1, &[]);
        let Frame::Error(e) = decode(&long(&[0x11, 0x01, 0xFF, 0x06, 0x1A, 0x09])).unwrap() else {
            panic!()
        };
        assert!(!e.v1);
        assert!(e.answers(&req));
        assert!(e.is_unreachable());
        assert_eq!(e.to_error(), Error::Asleep);
    }

    #[test]
    fn decodes_v1_error_from_receiver() {
        let req = encode(0x01, 0x00, 0x1, &[0, 0, 0xAA]);
        let Frame::Error(e) = decode(&[0x10, 0x01, 0x8F, 0x00, 0x1A, 0x09, 0x00]).unwrap() else {
            panic!()
        };
        assert!(e.v1);
        assert!(e.answers(&req));
        assert_eq!(e.to_error(), Error::Asleep);

        let Frame::Error(e) = decode(&[0x10, 0x01, 0x8F, 0x00, 0x1A, 0x01, 0x00]).unwrap() else {
            panic!()
        };
        assert!(!e.is_unreachable());
        assert_eq!(e.to_error(), Error::Device { code: 0x01 });
    }

    #[test]
    fn rejects_bad_reports() {
        assert!(decode(&[]).is_err());
        assert!(decode(&[0x21, 0xBB, 0x0B]).is_err());
        assert!(decode(&[0x11, 0x01, 0x00]).is_err());
        assert!(decode(&[0x10, 0x01]).is_err());
    }
}
