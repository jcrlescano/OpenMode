//! HyperX headsets as data (docs/protocols/hyperx.md). Each headset is one
//! [`HyperxSpec`]: where its vendor interface lives and which query bytes
//! give battery, charging and link state.

use op_core::{ChargeState, Reading};

/// One request with the reply that answers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Query {
    /// Bytes to send, report id first. Zero-padded to the report length.
    pub request: &'static [u8],
    /// Reply prefixes that carry the value: the echo of the request, plus any
    /// unsolicited (push) variant the dongle sends on its own.
    pub replies: &'static [&'static [u8]],
    /// Offset of the value byte in the reply.
    pub value_at: usize,
}

impl Query {
    /// Returns the value byte if `report` answers this query.
    pub fn value(&self, report: &[u8]) -> Option<u8> {
        self.replies
            .iter()
            .any(|p| report.starts_with(p))
            .then(|| report.get(self.value_at).copied())
            .flatten()
    }
}

/// Everything the driver needs to know about one headset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HyperxSpec {
    pub name: &'static str,
    pub vid: u16,
    pub pids: &'static [u16],
    pub usage_page: u16,
    pub usage: u16,
    /// Output report length in bytes, including the report id.
    pub report_len: u16,
    pub battery: Option<Query>,
    pub charging: Option<Query>,
    /// Headset-connected query; a value of 0 means the headset is off and the
    /// other queries are skipped.
    pub link: Option<Query>,
    /// The bytes were confirmed on this exact model.
    pub confirmed: bool,
}

impl HyperxSpec {
    pub fn matches(&self, vid: u16, pid: u16, usage_page: u16, usage: u16) -> bool {
        self.vid == vid
            && self.pids.contains(&pid)
            && self.usage_page == usage_page
            && self.usage == usage
    }
}

pub const HP_VID: u16 = 0x03F0;

/// Cloud III S Wireless. Report ids are confirmed from its descriptor
/// (output `0x06`, input `0x07`, 62 bytes on `FF13:0001`); the battery and
/// charging commands still have to be captured from NGENUITY.
pub const CLOUD_III_S_WIRELESS: HyperxSpec = HyperxSpec {
    name: "HyperX Cloud III S Wireless",
    vid: HP_VID,
    pids: &[0x06BE],
    usage_page: 0xFF13,
    usage: 0x0001,
    report_len: 62,
    battery: None,
    charging: None,
    link: None,
    confirmed: false,
};

/// Cloud III Wireless (bytes from public notes, not confirmed here).
pub const CLOUD_III_WIRELESS: HyperxSpec = HyperxSpec {
    name: "HyperX Cloud III Wireless",
    vid: HP_VID,
    pids: &[0x05B7, 0x06B7],
    usage_page: 0xFF13,
    usage: 0x0001,
    report_len: 62,
    battery: Some(Query {
        request: &[0x66, 0x89],
        replies: &[&[0x66, 0x89], &[0x66, 0x0D]],
        value_at: 4,
    }),
    charging: Some(Query {
        request: &[0x66, 0x8A],
        replies: &[&[0x66, 0x8A], &[0x66, 0x0C]],
        value_at: 2,
    }),
    link: None,
    confirmed: false,
};

/// Cloud Alpha Wireless (bytes from public notes, not confirmed here).
pub const CLOUD_ALPHA_WIRELESS: HyperxSpec = HyperxSpec {
    name: "HyperX Cloud Alpha Wireless",
    vid: HP_VID,
    pids: &[0x098D],
    usage_page: 0xFF43,
    usage: 0x0202,
    report_len: 31,
    battery: Some(Query {
        request: &[0x21, 0xBB, 0x0B],
        replies: &[&[0x21, 0xBB, 0x0B]],
        value_at: 3,
    }),
    charging: Some(Query {
        request: &[0x21, 0xBB, 0x0C],
        replies: &[&[0x21, 0xBB, 0x0C]],
        value_at: 3,
    }),
    link: Some(Query {
        request: &[0x21, 0xBB, 0x03],
        replies: &[&[0x21, 0xBB, 0x03]],
        value_at: 3,
    }),
    confirmed: false,
};

/// Every known headset. Add a sibling by adding a spec here.
pub static SPECS: &[HyperxSpec] = &[
    CLOUD_III_S_WIRELESS,
    CLOUD_III_WIRELESS,
    CLOUD_ALPHA_WIRELESS,
];

/// Finds the spec for an interface.
pub fn find(vid: u16, pid: u16, usage_page: u16, usage: u16) -> Option<&'static HyperxSpec> {
    SPECS
        .iter()
        .find(|s| s.matches(vid, pid, usage_page, usage))
}

pub const SOURCE: &str = "hyperx";

/// Builds a reading from a battery byte and an optional charging byte
/// (non-zero = charging).
pub fn reading(battery: u8, charging: Option<u8>) -> Reading {
    let charge = match charging {
        Some(0) => ChargeState::Discharging,
        Some(_) => ChargeState::Charging,
        None => ChargeState::Unknown,
    };
    Reading::new(battery, charge, SOURCE)
}

/// Zero-pads a request to the spec's report length.
pub fn padded(spec: &HyperxSpec, request: &[u8]) -> Vec<u8> {
    let mut v = request.to_vec();
    v.resize(usize::from(spec.report_len).max(request.len()), 0);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_specs_by_interface() {
        assert_eq!(
            find(HP_VID, 0x06BE, 0xFF13, 1).map(|s| s.name),
            Some(CLOUD_III_S_WIRELESS.name)
        );
        assert_eq!(
            find(HP_VID, 0x05B7, 0xFF13, 1).map(|s| s.name),
            Some(CLOUD_III_WIRELESS.name)
        );
        assert_eq!(
            find(HP_VID, 0x098D, 0xFF43, 0x0202).map(|s| s.name),
            Some(CLOUD_ALPHA_WIRELESS.name)
        );
        // Right PID, wrong collection.
        assert!(find(HP_VID, 0x06BE, 0xFFC0, 0x0202).is_none());
        assert!(find(0x046D, 0x06BE, 0xFF13, 1).is_none());
    }

    #[test]
    fn query_matches_echo_and_push() {
        let q = CLOUD_III_WIRELESS.battery.unwrap();
        assert_eq!(q.value(&[0x66, 0x89, 0x00, 0x00, 77]), Some(77));
        assert_eq!(q.value(&[0x66, 0x0D, 0x00, 0x00, 42]), Some(42));
        assert_eq!(q.value(&[0x66, 0x8A, 0x01]), None);
        assert_eq!(q.value(&[0x66, 0x89]), None); // too short for the value
    }

    #[test]
    fn alpha_queries() {
        let s = CLOUD_ALPHA_WIRELESS;
        assert_eq!(
            s.battery.unwrap().value(&[0x21, 0xBB, 0x0B, 0x55]),
            Some(0x55)
        );
        assert_eq!(s.link.unwrap().value(&[0x21, 0xBB, 0x03, 0x00]), Some(0));
        assert_eq!(
            s.charging.unwrap().value(&[0x21, 0xBB, 0x0C, 0x01]),
            Some(1)
        );
        assert_eq!(padded(&s, s.battery.unwrap().request).len(), 31);
    }

    #[test]
    fn readings() {
        let r = reading(80, Some(1));
        assert_eq!(
            (r.percent, r.charge, r.source),
            (80, ChargeState::Charging, SOURCE)
        );
        assert_eq!(reading(80, Some(0)).charge, ChargeState::Discharging);
        assert_eq!(reading(120, None).percent, 100);
        assert_eq!(reading(5, None).charge, ChargeState::Unknown);
    }

    #[test]
    fn cloud_iii_s_has_no_unconfirmed_commands() {
        let s = CLOUD_III_S_WIRELESS;
        assert!(s.battery.is_none() && s.charging.is_none() && s.link.is_none());
        assert!(!s.confirmed);
    }
}
