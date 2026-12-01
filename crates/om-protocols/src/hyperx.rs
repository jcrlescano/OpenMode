//! HyperX headsets as data (docs/protocols/hyperx.md). Each headset is one
//! [`HyperxSpec`]: where its vendor interface lives, which query bytes give
//! battery, charging and link state, and how to read the replies (including
//! the unsolicited reports the dongle pushes on its own).

use om_core::{ChargeState, Group, Reading, SettingDesc, SettingKind, Unit, Value, ids};

/// A reply shape: required bytes at fixed offsets, and where the value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reply {
    /// `(offset, byte)` pairs that must all match.
    pub at: &'static [(usize, u8)],
    /// Offset of the value byte.
    pub value_at: usize,
}

impl Reply {
    pub fn value(&self, report: &[u8]) -> Option<u8> {
        if self.at.iter().all(|&(i, b)| report.get(i) == Some(&b)) {
            report.get(self.value_at).copied()
        } else {
            None
        }
    }
}

/// One request with the replies that answer it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Query {
    /// Bytes to send, report id first. Zero-padded to the report length.
    pub request: &'static [u8],
    /// The answer to the request, plus any unsolicited (push) variant.
    pub replies: &'static [Reply],
}

impl Query {
    /// Returns the value byte if `report` answers this query or is its push variant.
    pub fn value(&self, report: &[u8]) -> Option<u8> {
        self.replies.iter().find_map(|r| r.value(report))
    }
}

/// How a charging byte maps to a state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChargeMap {
    /// 0 = not charging, anything else = charging.
    NonZero,
    /// 0 = not charging, 1 = charging, 2 = full, other = error/unknown.
    ZeroOneTwo,
}

impl ChargeMap {
    pub fn state(self, v: u8) -> ChargeState {
        match (self, v) {
            (_, 0) => ChargeState::Discharging,
            (ChargeMap::NonZero, _) | (ChargeMap::ZeroOneTwo, 1) => ChargeState::Charging,
            (ChargeMap::ZeroOneTwo, 2) => ChargeState::Full,
            _ => ChargeState::Unknown,
        }
    }
}

/// How a link byte says "headset on and connected".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkRule {
    NonZero,
    Equals(u8),
}

impl LinkRule {
    pub fn connected(self, v: u8) -> bool {
        match self {
            LinkRule::NonZero => v != 0,
            LinkRule::Equals(x) => v == x,
        }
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
    /// Battery values above this mean "no reading" (headset off). `None` = any value is valid.
    pub battery_max: Option<u8>,
    /// Offset of a big-endian millivolt value in the battery reply.
    pub battery_mv_at: Option<usize>,
    pub charging: Option<Query>,
    pub charge_map: ChargeMap,
    /// Headset-connected query. When it says "not connected" the other
    /// queries are skipped and the headset is shown as off.
    pub link: Option<Query>,
    pub link_rule: LinkRule,
    /// Unsolicited "headset connected or disconnected" report, and how to read it.
    pub link_push: Option<Reply>,
    pub link_push_rule: LinkRule,
    /// Scalar settings (sidetone, auto-off, …) with their get and set bytes.
    pub settings: &'static [HyperxSetting],
    /// The bytes were confirmed on this exact model by someone with the hardware.
    pub confirmed: bool,
}

impl HyperxSpec {
    pub fn matches(&self, vid: u16, pid: u16, usage_page: u16, usage: u16) -> bool {
        self.vid == vid
            && self.pids.contains(&pid)
            && self.usage_page == usage_page
            && self.usage == usage
    }

    /// Millivolts from a battery reply, if the spec has them and they look sane.
    /// Only the direct answer to the battery query carries them, not pushes.
    pub fn millivolts(&self, report: &[u8]) -> Option<u16> {
        let i = self.battery_mv_at?;
        self.battery?.replies.first()?.value(report)?;
        let mv = u16::from_be_bytes([*report.get(i)?, *report.get(i + 1)?]);
        (2500..=5000).contains(&mv).then_some(mv)
    }
}

/// How a setting's value travels on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// One byte, 0 = off, 1 = on.
    Bool,
    /// The setting is in minutes; the wire carries seconds, 16-bit big-endian.
    MinutesAsSecondsBe,
    /// One equalizer band: the band index, then the gain in hundredths of a
    /// dB as a signed 16-bit big-endian number. The setting is in tenths.
    EqBand(u8),
}

/// One scalar setting: how to read it, how to write it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HyperxSetting {
    pub desc: SettingDesc,
    /// Read: request and reply; the value starts at the reply's `value_at`.
    /// `None` for a write-only setting (`desc.write_only`).
    pub get: Option<Query>,
    /// Write: these bytes, then the encoded value.
    pub set: &'static [u8],
    pub encoding: Encoding,
}

impl HyperxSetting {
    /// Decodes the value from a report that answers `get`.
    pub fn decode(&self, report: &[u8]) -> Option<Value> {
        let reply = self
            .get?
            .replies
            .iter()
            .find(|r| r.value(report).is_some())?;
        let i = reply.value_at;
        match self.encoding {
            Encoding::Bool => Some(Value::Bool(*report.get(i)? != 0)),
            Encoding::MinutesAsSecondsBe => {
                let secs = u16::from_be_bytes([*report.get(i)?, *report.get(i + 1)?]);
                Some(Value::Int(i32::from(secs) / 60))
            }
            Encoding::EqBand(_) => None,
        }
    }

    /// The write request for `v` (unpadded).
    pub fn encode(&self, v: Value) -> Option<Vec<u8>> {
        let mut out = self.set.to_vec();
        match (self.encoding, v) {
            (Encoding::Bool, Value::Bool(b)) => out.push(u8::from(b)),
            (Encoding::MinutesAsSecondsBe, Value::Int(min)) => {
                let secs = u16::try_from(min.checked_mul(60)?).ok()?;
                out.extend_from_slice(&secs.to_be_bytes());
            }
            (Encoding::EqBand(band), Value::Int(tenths)) => {
                let hundredths = i16::try_from(tenths.checked_mul(10)?).ok()?;
                out.push(band);
                out.extend_from_slice(&hundredths.to_be_bytes());
            }
            _ => return None,
        }
        Some(out)
    }
}

/// Cloud III S GET: `0C 02 03 01 00 <cmd>`; reply `0C … [5]=cmd [6..]=value`.
const fn c3s_get(cmd: u8) -> Query {
    Query {
        request: match cmd {
            0x16 => &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x16],
            0x14 => &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x14],
            0x04 => &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x04],
            _ => &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x4B],
        },
        replies: match cmd {
            0x16 => &[Reply {
                at: &[(0, 0x0C), (5, 0x16)],
                value_at: 6,
            }],
            0x14 => &[Reply {
                at: &[(0, 0x0C), (5, 0x14)],
                value_at: 6,
            }],
            0x04 => &[Reply {
                at: &[(0, 0x0C), (5, 0x04)],
                value_at: 6,
            }],
            _ => &[Reply {
                at: &[(0, 0x0C), (5, 0x4B)],
                value_at: 6,
            }],
        },
    }
}

/// One Cloud III S equalizer band: `0C 02 03 00 00 5F <band> <gain hi, lo>`,
/// one band per report (the headset ignores more). It has no way to read
/// the bands back. Confirmed by ear on the Cloud III S (03F0:06BE), 2026-11-30.
const fn c3s_eq(band: u8, label: &'static str) -> HyperxSetting {
    HyperxSetting {
        desc: SettingDesc {
            id: ids::EQ_BANDS[band as usize],
            label,
            group: Group::Equalizer,
            kind: SettingKind::Range {
                min: -120,
                max: 120,
                step: 5,
                unit: Unit::DecibelTenths,
            },
            write_only: true,
            untested: false,
            depends_on: None,
        },
        get: None,
        set: &[0x0C, 0x02, 0x03, 0x00, 0x00, 0x5F],
        encoding: Encoding::EqBand(band),
    }
}

/// Cloud III S settings. Bytes from HyperHeadset (MIT); SET requests use
/// `0C 02 03 00 00 <cmd> <value…>` (byte 3 is 00 for writes, 01 for reads).
pub const CLOUD_III_S_SETTINGS: &[HyperxSetting] = &[
    HyperxSetting {
        desc: SettingDesc {
            id: ids::SIDETONE,
            label: "Sidetone (hear your own voice)",
            group: Group::Audio,
            kind: SettingKind::Toggle,
            write_only: false,
            untested: false,
            depends_on: None,
        },
        get: Some(c3s_get(0x16)),
        set: &[0x0C, 0x02, 0x03, 0x00, 0x00, 0x0D],
        encoding: Encoding::Bool,
    },
    HyperxSetting {
        desc: SettingDesc {
            id: ids::MIC_MUTE,
            label: "Microphone muted",
            group: Group::Audio,
            kind: SettingKind::Toggle,
            write_only: false,
            untested: false,
            depends_on: None,
        },
        get: Some(c3s_get(0x04)),
        set: &[0x0C, 0x02, 0x03, 0x00, 0x00, 0x01],
        encoding: Encoding::Bool,
    },
    HyperxSetting {
        desc: SettingDesc {
            id: ids::VOICE_PROMPTS,
            label: "Voice prompts",
            group: Group::Audio,
            kind: SettingKind::Toggle,
            write_only: false,
            untested: false,
            depends_on: None,
        },
        get: Some(c3s_get(0x14)),
        set: &[0x0C, 0x02, 0x03, 0x00, 0x00, 0x0B],
        encoding: Encoding::Bool,
    },
    HyperxSetting {
        desc: SettingDesc {
            id: ids::AUTO_OFF_MINUTES,
            label: "Auto power-off",
            group: Group::Power,
            kind: SettingKind::Choice(&[
                (0, "Never"),
                (10, "10 min"),
                (20, "20 min"),
                (30, "30 min"),
            ]),
            write_only: false,
            untested: false,
            depends_on: None,
        },
        get: Some(c3s_get(0x4B)),
        set: &[0x0C, 0x02, 0x03, 0x00, 0x00, 0x4A],
        encoding: Encoding::MinutesAsSecondsBe,
    },
    c3s_eq(0, "EQ 32 Hz"),
    c3s_eq(1, "EQ 64 Hz"),
    c3s_eq(2, "EQ 125 Hz"),
    c3s_eq(3, "EQ 250 Hz"),
    c3s_eq(4, "EQ 500 Hz"),
    c3s_eq(5, "EQ 1 kHz"),
    c3s_eq(6, "EQ 2 kHz"),
    c3s_eq(7, "EQ 4 kHz"),
    c3s_eq(8, "EQ 8 kHz"),
    c3s_eq(9, "EQ 16 kHz"),
];

pub const HP_VID: u16 = 0x03F0;

/// Cloud III S Wireless (dongle PIDs `06BE`, `02CC`). Requests are
/// `0C 02 03 01 00 <cmd>` on `01C0:0001`; replies are report `0x0C` with the
/// command at byte 5 and the value at byte 6 (`0xFF` = no answer). The dongle
/// pushes changes as report `0x0D`: type at byte 4, value at byte 5.
/// Bytes from HyperHeadset and HyperX-Battery-Tray (both MIT).
pub const CLOUD_III_S_WIRELESS: HyperxSpec = HyperxSpec {
    name: "HyperX Cloud III S Wireless",
    vid: HP_VID,
    pids: &[0x06BE, 0x02CC],
    usage_page: 0x01C0,
    usage: 0x0001,
    report_len: 64,
    battery: Some(Query {
        request: &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x06],
        replies: &[
            Reply {
                at: &[(0, 0x0C), (5, 0x06)],
                value_at: 6,
            },
            Reply {
                at: &[(0, 0x0D), (4, 0x01)],
                value_at: 5,
            },
        ],
    }),
    battery_max: Some(100),
    battery_mv_at: Some(7),
    charging: Some(Query {
        request: &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x48],
        replies: &[
            Reply {
                at: &[(0, 0x0C), (5, 0x48)],
                value_at: 6,
            },
            Reply {
                at: &[(0, 0x0D), (4, 0x0A)],
                value_at: 5,
            },
        ],
    }),
    charge_map: ChargeMap::ZeroOneTwo,
    link: Some(Query {
        request: &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x02],
        replies: &[Reply {
            at: &[(0, 0x0C), (5, 0x02)],
            value_at: 6,
        }],
    }),
    link_rule: LinkRule::Equals(2),
    link_push: Some(Reply {
        at: &[(0, 0x0D), (4, 0x0C)],
        value_at: 5,
    }),
    link_push_rule: LinkRule::Equals(1),
    settings: CLOUD_III_S_SETTINGS,
    confirmed: true, // Verified on the user's headset (03F0:06BE).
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
        replies: &[
            Reply {
                at: &[(0, 0x66), (1, 0x89)],
                value_at: 4,
            },
            Reply {
                at: &[(0, 0x66), (1, 0x0D)],
                value_at: 4,
            },
        ],
    }),
    battery_max: None,
    battery_mv_at: None,
    charging: Some(Query {
        request: &[0x66, 0x8A],
        replies: &[
            Reply {
                at: &[(0, 0x66), (1, 0x8A)],
                value_at: 2,
            },
            Reply {
                at: &[(0, 0x66), (1, 0x0C)],
                value_at: 2,
            },
        ],
    }),
    charge_map: ChargeMap::NonZero,
    link: None,
    link_rule: LinkRule::NonZero,
    link_push: None,
    link_push_rule: LinkRule::NonZero,
    settings: &[],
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
        replies: &[Reply {
            at: &[(0, 0x21), (1, 0xBB), (2, 0x0B)],
            value_at: 3,
        }],
    }),
    battery_max: None,
    battery_mv_at: None,
    charging: Some(Query {
        request: &[0x21, 0xBB, 0x0C],
        replies: &[Reply {
            at: &[(0, 0x21), (1, 0xBB), (2, 0x0C)],
            value_at: 3,
        }],
    }),
    charge_map: ChargeMap::NonZero,
    link: Some(Query {
        request: &[0x21, 0xBB, 0x03],
        replies: &[Reply {
            at: &[(0, 0x21), (1, 0xBB), (2, 0x03)],
            value_at: 3,
        }],
    }),
    link_rule: LinkRule::NonZero,
    link_push: None,
    link_push_rule: LinkRule::NonZero,
    settings: &[],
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

/// Builds a reading from a battery byte and an optional charging state.
pub fn reading(battery: u8, charge: Option<ChargeState>) -> Reading {
    Reading::new(battery, charge.unwrap_or(ChargeState::Unknown), SOURCE)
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
        let name = |pid, page, usage| find(HP_VID, pid, page, usage).map(|s| s.name);
        assert_eq!(name(0x06BE, 0x01C0, 1), Some(CLOUD_III_S_WIRELESS.name));
        assert_eq!(name(0x02CC, 0x01C0, 1), Some(CLOUD_III_S_WIRELESS.name));
        assert_eq!(name(0x05B7, 0xFF13, 1), Some(CLOUD_III_WIRELESS.name));
        assert_eq!(
            name(0x098D, 0xFF43, 0x0202),
            Some(CLOUD_ALPHA_WIRELESS.name)
        );
        // Right PID, wrong collection.
        assert!(find(HP_VID, 0x06BE, 0xFF13, 1).is_none());
        assert!(find(0x046D, 0x06BE, 0x01C0, 1).is_none());
    }

    #[test]
    fn cloud_iii_s_battery_reply_and_push() {
        // Millivolts only come from the direct answer, never from a push.
        assert_eq!(
            CLOUD_III_S_WIRELESS.millivolts(&[0x0D, 0, 0, 0, 0x01, 0x40, 0, 0x0F, 0x40]),
            None
        );
        let s = CLOUD_III_S_WIRELESS;
        let q = s.battery.unwrap();
        // Published capture: 71 %, 3904 mV.
        let reply = [0x0C, 0x02, 0x03, 0x01, 0x00, 0x06, 0x47, 0x0F, 0x40];
        assert_eq!(q.value(&reply), Some(71));
        assert_eq!(s.millivolts(&reply), Some(3904));
        // Implausible voltage is dropped.
        assert_eq!(s.millivolts(&[0x0C, 2, 3, 1, 0, 6, 50, 0, 1]), None);
        assert_eq!(s.millivolts(&[0x0C, 2, 3, 1, 0, 6, 50]), None);
        // Push: report 0x0D, type 1 = battery, value at 5.
        assert_eq!(q.value(&[0x0D, 0, 0, 0, 0x01, 0x30]), Some(0x30));
        // Other commands are not battery.
        assert_eq!(q.value(&[0x0C, 0x02, 0x03, 0x01, 0x00, 0x48, 0x01]), None);
        assert_eq!(q.value(&[0x0D, 0, 0, 0, 0x0A, 0x01]), None);
    }

    #[test]
    fn cloud_iii_s_charging_and_link() {
        let s = CLOUD_III_S_WIRELESS;
        let c = s.charging.unwrap();
        assert_eq!(c.value(&[0x0C, 2, 3, 1, 0, 0x48, 0x01]), Some(1));
        assert_eq!(c.value(&[0x0D, 0, 0, 0, 0x0A, 0x02]), Some(2));
        assert_eq!(s.charge_map.state(0), ChargeState::Discharging);
        assert_eq!(s.charge_map.state(1), ChargeState::Charging);
        assert_eq!(s.charge_map.state(2), ChargeState::Full);
        assert_eq!(s.charge_map.state(7), ChargeState::Unknown);
        let l = s.link.unwrap();
        assert_eq!(l.value(&[0x0C, 2, 3, 1, 0, 0x02, 0x02]), Some(2));
        assert!(s.link_rule.connected(2));
        assert!(!s.link_rule.connected(1));
        assert_eq!(padded(&s, l.request).len(), 64);
    }

    #[test]
    fn older_specs() {
        let q = CLOUD_III_WIRELESS.battery.unwrap();
        assert_eq!(q.value(&[0x66, 0x89, 0x00, 0x00, 77]), Some(77));
        assert_eq!(q.value(&[0x66, 0x0D, 0x00, 0x00, 42]), Some(42));
        assert_eq!(q.value(&[0x66, 0x89]), None); // too short for the value
        let a = CLOUD_ALPHA_WIRELESS;
        assert_eq!(
            a.battery.unwrap().value(&[0x21, 0xBB, 0x0B, 0x55]),
            Some(0x55)
        );
        assert_eq!(a.link.unwrap().value(&[0x21, 0xBB, 0x03, 0x00]), Some(0));
        assert!(!a.link_rule.connected(0));
        assert_eq!(a.charge_map.state(1), ChargeState::Charging);
        assert_eq!(padded(&a, a.battery.unwrap().request).len(), 31);
    }

    #[test]
    fn cloud_iii_s_settings_encode_and_decode() {
        let s = CLOUD_III_S_WIRELESS.settings;
        let by_id = |id| s.iter().find(|x| x.desc.id == id).unwrap();
        let side = by_id(ids::SIDETONE);
        assert_eq!(
            side.get.unwrap().request,
            &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x16]
        );
        assert_eq!(
            side.decode(&[0x0C, 2, 3, 1, 0, 0x16, 0x01]),
            Some(Value::Bool(true))
        );
        assert_eq!(
            side.decode(&[0x0C, 2, 3, 1, 0, 0x16, 0x00]),
            Some(Value::Bool(false))
        );
        assert_eq!(
            side.decode(&[0x0C, 2, 3, 1, 0, 0x14, 0x01]),
            None,
            "another command"
        );
        assert_eq!(
            side.encode(Value::Bool(true)).unwrap(),
            vec![0x0C, 0x02, 0x03, 0x00, 0x00, 0x0D, 0x01]
        );
        assert!(side.encode(Value::Int(1)).is_none());
        let mute = by_id(ids::MIC_MUTE);
        assert_eq!(
            mute.encode(Value::Bool(false)).unwrap(),
            vec![0x0C, 2, 3, 0, 0, 0x01, 0x00]
        );
        let off = by_id(ids::AUTO_OFF_MINUTES);
        // 10 min = 600 s = 02 58; 30 min = 07 08; never = 00 00.
        assert_eq!(
            off.encode(Value::Int(10)).unwrap(),
            vec![0x0C, 2, 3, 0, 0, 0x4A, 0x02, 0x58]
        );
        assert_eq!(
            off.encode(Value::Int(0)).unwrap(),
            vec![0x0C, 2, 3, 0, 0, 0x4A, 0x00, 0x00]
        );
        assert_eq!(
            off.decode(&[0x0C, 2, 3, 1, 0, 0x4B, 0x07, 0x08]),
            Some(Value::Int(30))
        );
        assert_eq!(
            off.decode(&[0x0C, 2, 3, 1, 0, 0x4B, 0x07]),
            None,
            "too short"
        );
        assert!(off.desc.validate(Value::Int(10)).is_ok());
        assert!(off.desc.validate(Value::Int(15)).is_err());
        assert_eq!(s.len(), 14);
        assert!(CLOUD_ALPHA_WIRELESS.settings.is_empty());
    }

    #[test]
    fn cloud_iii_s_eq_bands() {
        let s = CLOUD_III_S_WIRELESS.settings;
        let bands: Vec<_> = s
            .iter()
            .filter(|x| x.desc.group == Group::Equalizer)
            .collect();
        assert_eq!(bands.len(), 10);
        for (i, b) in bands.iter().enumerate() {
            assert_eq!(b.desc.id, ids::EQ_BANDS[i]);
            assert!(b.desc.write_only && !b.desc.untested && b.get.is_none());
        }
        let band = |id| bands.iter().find(|b| b.desc.id == id).unwrap();
        // +6.0 dB on 32 Hz = 600 = 02 58.
        assert_eq!(
            band(ids::EQ_BANDS[0]).encode(Value::Int(60)).unwrap(),
            vec![0x0C, 0x02, 0x03, 0x00, 0x00, 0x5F, 0x00, 0x02, 0x58]
        );
        // -3.5 dB on 16 kHz = -350 = FE A2.
        assert_eq!(
            band(ids::EQ_BANDS[9]).encode(Value::Int(-35)).unwrap(),
            vec![0x0C, 2, 3, 0, 0, 0x5F, 0x09, 0xFE, 0xA2]
        );
        // -12 dB = -1200 = FB 50; flat = 00 00.
        assert_eq!(
            band(ids::EQ_BANDS[5]).encode(Value::Int(-120)).unwrap()[6..],
            [0x05, 0xFB, 0x50]
        );
        assert_eq!(
            band(ids::EQ_BANDS[5]).encode(Value::Int(0)).unwrap()[6..],
            [0x05, 0x00, 0x00]
        );
        let b = band(ids::EQ_BANDS[1]);
        assert!(b.encode(Value::Bool(true)).is_none());
        assert!(
            b.decode(&[0x0C, 2, 3, 1, 0, 0x5F, 0x01, 0x02, 0x58])
                .is_none()
        );
        assert!(b.desc.validate(Value::Int(125)).is_err(), "above +12 dB");
        assert!(b.desc.validate(Value::Int(33)).is_err(), "not on 0.5 dB");
        assert!(b.desc.validate(Value::Int(-115)).is_ok());
    }

    #[test]
    fn readings() {
        let r = reading(80, Some(ChargeState::Charging));
        assert_eq!(
            (r.percent, r.charge, r.source),
            (80, ChargeState::Charging, SOURCE)
        );
        assert_eq!(reading(120, None).percent, 100);
        assert_eq!(reading(5, None).charge, ChargeState::Unknown);
    }
}
