//! The Command/Event API as plain data, for the control-window process
//! (DECISIONS #8) and other tools: newline-delimited JSON over two named pipes.
//!
//! - `…-events`: the server writes one [`Event`] per line (every snapshot);
//!   the client only reads.
//! - `…-commands`: the client writes one [`Request`], the server answers one
//!   [`Reply`]; strictly alternating.
//!
//! Two pipes, because synchronous I/O on one Windows pipe handle is
//! serialised: a pending read would block the writes.

use serde::{Deserialize, Serialize};

use om_core::{
    ButtonAction, ChargeState, Connection, DeviceKind, DpiStage, Group, SettingKind, Support, Unit,
    Value,
};

use crate::{DeviceState, Engine, Snapshot};

/// Bumped when the wire format changes incompatibly.
pub const PROTOCOL_VERSION: u32 = 1;

// ---------------------------------------------------------------- DTOs

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatteryDto {
    pub percent: u8,
    pub approximate: bool,
    /// discharging | charging | charging_slow | full | unknown
    pub charge: String,
    pub millivolts: Option<u16>,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DpiDto {
    pub x: u32,
    pub y: u32,
    pub min: u32,
    pub max: u32,
    /// `[min, max, step]` per segment (step 0 = single value).
    pub ranges: Vec<[u32; 3]>,
    pub separate_xy: bool,
}

impl DpiDto {
    /// The valid value closest to `v`.
    pub fn nearest(&self, v: u32) -> u32 {
        self.caps().nearest(v)
    }

    pub fn caps(&self) -> om_core::DpiCaps {
        om_core::DpiCaps {
            ranges: self
                .ranges
                .iter()
                .map(|r| om_core::DpiRange {
                    min: r[0],
                    max: r[1],
                    step: r[2],
                })
                .collect(),
            max_stages: 1,
            separate_xy: self.separate_xy,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum KindDto {
    Toggle,
    Range {
        min: i32,
        max: i32,
        step: i32,
        unit: String,
    },
    /// Any `0xRRGGBB` colour; `presets` are named swatches.
    Color {
        presets: Vec<(i32, String)>,
    },
    Choice {
        choices: Vec<(i32, String)>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ValueDto {
    Bool(bool),
    Int(i32),
}

impl From<Value> for ValueDto {
    fn from(v: Value) -> Self {
        match v {
            Value::Bool(b) => ValueDto::Bool(b),
            Value::Int(i) => ValueDto::Int(i),
        }
    }
}

impl From<ValueDto> for Value {
    fn from(v: ValueDto) -> Self {
        match v {
            ValueDto::Bool(b) => Value::Bool(b),
            ValueDto::Int(i) => Value::Int(i),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingDto {
    pub id: String,
    pub label: String,
    /// performance | audio | power | lighting | equalizer | other
    pub group: String,
    #[serde(flatten)]
    pub kind: KindDto,
    /// For a write-only setting: the value OpenMode last sent, if any.
    pub value: Option<ValueDto>,
    pub write_only: bool,
    /// Not confirmed on this model yet: ask before the first write.
    #[serde(default)]
    pub untested: bool,
    /// Only matters while another setting has certain values; the window
    /// greys it out otherwise.
    #[serde(default)]
    pub depends_on: Option<DependsOnDto>,
}

/// See `om_core::DependsOn`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependsOnDto {
    /// The setting it depends on.
    pub id: String,
    /// Its `Int` values that make this one matter.
    pub values: Vec<i32>,
    /// Shown while it doesn't matter.
    pub hint: String,
}

impl DependsOnDto {
    /// True if `other` (the value of the setting it depends on) makes it matter.
    pub fn met_by(&self, other: Option<&ValueDto>) -> bool {
        matches!(other, Some(ValueDto::Int(v)) if self.values.contains(v))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceDto {
    pub key: String,
    pub name: String,
    pub vendor: String,
    /// mouse | keyboard | headset | receiver | monitor | other
    pub kind: String,
    /// verified | untested | read_only
    pub support: String,
    /// connected | asleep | disconnected
    pub connection: String,
    pub battery: Option<BatteryDto>,
    pub error: Option<String>,
    pub has_battery: bool,
    pub dpi: Option<DpiDto>,
    pub settings: Vec<SettingDto>,
    /// DPI stages in use, if a profile with a DPI button is applied.
    #[serde(default)]
    pub stages: Option<StagesDto>,
    /// Remappable buttons and what each does now (mice with 0x1B04 or 0x8110).
    #[serde(default)]
    pub buttons: Option<ButtonsDto>,
    /// The bindings and DPI stages set for it (mice).
    #[serde(default)]
    pub setup: crate::bindings::DeviceSetup,
    /// Resolution, refresh rate and gamma state (monitors).
    #[serde(default)]
    pub display: Option<DisplayDto>,
}

/// A monitor's display state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayDto {
    pub current: ModeDto,
    /// Every mode the driver lists, largest first.
    pub modes: Vec<ModeDto>,
    pub gpu: String,
    /// Windows' name for the output, e.g. `\\.\DISPLAY1`.
    pub output: String,
    /// How far the gamma ramp is from neutral (0 = neutral), if it could be read.
    pub ramp_offset: Option<u16>,
    /// The desktop size and scaling OpenMode set; `None`: Windows' own layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop: Option<crate::profiles::DesktopEntry>,
}

/// One display mode; the refresh rate in millihertz.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModeDto {
    pub width: u32,
    pub height: u32,
    pub refresh_mhz: u32,
}

impl From<om_core::Mode> for ModeDto {
    fn from(m: om_core::Mode) -> Self {
        Self {
            width: m.width,
            height: m.height,
            refresh_mhz: m.refresh_mhz,
        }
    }
}

impl From<&crate::state::DisplayInfo> for DisplayDto {
    fn from(d: &crate::state::DisplayInfo) -> Self {
        Self {
            current: d.current.into(),
            modes: d.modes.iter().copied().map(ModeDto::from).collect(),
            gpu: d.gpu.clone(),
            output: d.output.clone(),
            ramp_offset: d.ramp_offset,
            desktop: d.desktop.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagesDto {
    pub list: Vec<u32>,
    pub index: usize,
    /// The button (its `ButtonDto::id`) that cycles them.
    pub button: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ButtonsDto {
    pub controls: Vec<ButtonDto>,
}

/// One button and what it does now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ButtonDto {
    pub id: u16,
    pub name: String,
    /// Ids it can act as, with names; its own first.
    pub targets: Vec<(u16, String)>,
    pub can_off: bool,
    pub can_divert: bool,
    /// default | remap | off | divert
    pub action: String,
    /// For `remap`: the id it acts as.
    #[serde(default)]
    pub target: Option<u16>,
}

impl ButtonDto {
    /// What it sends now as a target id: its own id, the remap, or 0 (off
    /// or diverted).
    pub fn sends(&self) -> u16 {
        match self.action.as_str() {
            "remap" => self.target.unwrap_or(self.id),
            "off" | "divert" => 0,
            _ => self.id,
        }
    }

    /// The name of what it sends now.
    pub fn sends_name(&self) -> String {
        match self.action.as_str() {
            "off" => "Off".into(),
            "divert" => "To OpenMode".into(),
            _ => {
                let t = self.sends();
                self.targets
                    .iter()
                    .find(|(id, _)| *id == t)
                    .map_or_else(|| format!("Button {t}"), |(_, n)| n.clone())
            }
        }
    }
}

fn buttons_dto(b: &crate::state::ButtonsInfo) -> ButtonsDto {
    ButtonsDto {
        controls: b
            .controls
            .iter()
            .map(|c| {
                let action = b
                    .actions
                    .iter()
                    .find(|(id, _)| *id == c.id)
                    .map_or(ButtonAction::Default, |(_, a)| *a);
                let (action, target) = match action {
                    ButtonAction::Default => ("default", None),
                    ButtonAction::Remap(t) => ("remap", Some(t)),
                    ButtonAction::Off => ("off", None),
                    ButtonAction::Divert => ("divert", None),
                };
                ButtonDto {
                    id: c.id,
                    name: c.name.clone(),
                    targets: c.targets.clone(),
                    can_off: c.can_off,
                    can_divert: c.can_divert,
                    action: action.to_owned(),
                    target,
                }
            })
            .collect(),
    }
}

fn charge_str(c: ChargeState) -> &'static str {
    match c {
        ChargeState::Discharging => "discharging",
        ChargeState::Charging => "charging",
        ChargeState::ChargingSlow => "charging_slow",
        ChargeState::Full => "full",
        _ => "unknown",
    }
}

fn group_str(g: Group) -> &'static str {
    match g {
        Group::Performance => "performance",
        Group::Audio => "audio",
        Group::Power => "power",
        Group::Lighting => "lighting",
        Group::Equalizer => "equalizer",
        _ => "other",
    }
}

fn unit_str(u: Unit) -> &'static str {
    match u {
        Unit::Percent => "%",
        Unit::Minutes => "min",
        Unit::Milliseconds => "ms",
        Unit::Hertz => "Hz",
        Unit::Millimeters => "mm",
        Unit::DecibelTenths => "dB/10",
        _ => "",
    }
}

impl From<&DeviceState> for DeviceDto {
    fn from(d: &DeviceState) -> Self {
        DeviceDto {
            key: d.key.to_string(),
            name: d.name.clone(),
            vendor: d.vendor.to_owned(),
            kind: crate::config::kind_to_str(d.kind).to_owned(),
            support: match d.support {
                Support::Verified => "verified",
                Support::Untested => "untested",
                Support::ReadOnly => "read_only",
            }
            .to_owned(),
            connection: match d.connection {
                Connection::Connected => "connected",
                Connection::Asleep => "asleep",
                Connection::Disconnected => "disconnected",
            }
            .to_owned(),
            battery: d.battery.map(|r| BatteryDto {
                percent: r.percent,
                approximate: r.approximate,
                charge: charge_str(r.charge).to_owned(),
                millivolts: r.millivolts,
                source: r.source.to_owned(),
            }),
            error: d.error.clone(),
            has_battery: d.has_battery,
            dpi: d.dpi.as_ref().map(|i| DpiDto {
                x: i.current.x,
                y: i.current.y,
                min: i.caps.min(),
                max: i.caps.max(),
                ranges: i
                    .caps
                    .ranges
                    .iter()
                    .map(|r| [r.min, r.max, r.step])
                    .collect(),
                separate_xy: i.caps.separate_xy,
            }),
            settings: d
                .settings
                .iter()
                .map(|s| SettingDto {
                    id: s.desc.id.as_str().to_owned(),
                    label: s.desc.label.to_owned(),
                    group: group_str(s.desc.group).to_owned(),
                    kind: match s.desc.kind {
                        SettingKind::Toggle => KindDto::Toggle,
                        SettingKind::Range {
                            min,
                            max,
                            step,
                            unit,
                        } => KindDto::Range {
                            min,
                            max,
                            step,
                            unit: unit_str(unit).to_owned(),
                        },
                        SettingKind::Color { presets } => KindDto::Color {
                            presets: presets.iter().map(|(k, l)| (*k, (*l).to_owned())).collect(),
                        },
                        SettingKind::Choice(c) => KindDto::Choice {
                            choices: c.iter().map(|(k, l)| (*k, (*l).to_owned())).collect(),
                        },
                    },
                    value: s.value.map(Into::into),
                    write_only: s.desc.write_only,
                    untested: s.desc.untested,
                    depends_on: s.desc.depends_on.map(|d| DependsOnDto {
                        id: d.id.to_string(),
                        values: d.values.to_vec(),
                        hint: d.hint.to_owned(),
                    }),
                })
                .collect(),
            stages: d.stages.as_ref().map(|s| StagesDto {
                list: s.list.clone(),
                index: s.index,
                button: s.button,
            }),
            buttons: d.buttons.as_ref().map(buttons_dto),
            setup: d.setup.clone(),
            display: d.display.as_ref().map(DisplayDto::from),
        }
    }
}

impl DeviceDto {
    pub fn kind_enum(&self) -> DeviceKind {
        crate::config::kind_from_str(&self.kind)
    }
}

// ---------------------------------------------------------------- messages

/// Server → client on the events pipe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Hello {
        protocol: u32,
        app_version: String,
    },
    Snapshot {
        generation: u64,
        devices: Vec<DeviceDto>,
        /// The profile in force, if any.
        #[serde(default)]
        profile: Option<ProfileDto>,
        /// Id of the profile picked by hand (what an app rule returns to).
        #[serde(default)]
        base_profile: Option<String>,
        /// Windows' pointer speed and precision now (one for every mouse).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pointer: Option<crate::pointer::PointerSettings>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileDto {
    pub id: String,
    pub name: String,
    pub by_rule: bool,
}

impl Event {
    pub fn snapshot(s: &Snapshot) -> Self {
        Event::Snapshot {
            generation: s.generation,
            devices: s.devices.iter().map(DeviceDto::from).collect(),
            profile: s.profile.as_ref().map(|p| ProfileDto {
                id: p.id.clone(),
                name: p.name.clone(),
                by_rule: p.by_rule,
            }),
            base_profile: s.base_profile.clone(),
            pointer: s.pointer,
        }
    }
}

/// Client → server on the commands pipe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Refresh,
    Set {
        device: String,
        setting: String,
        value: ValueDto,
    },
    SetDpi {
        device: String,
        x: u32,
        y: u32,
    },
    /// Use a saved profile (by file id), or none. `by_rule`: for a while,
    /// like an app rule (`om run`); `None` with it ends that.
    ApplyProfile {
        id: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        by_rule: bool,
    },
    /// What one button does (`binding` as in profile files).
    SetButton {
        device: String,
        button: u16,
        binding: crate::bindings::Binding,
    },
    ResetButtons {
        device: String,
    },
    SetStages {
        device: String,
        stages: Vec<u32>,
    },
}

/// Server → client on the commands pipe, one per request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Reply {
    Ok,
    Value { value: ValueDto },
    Dpi { x: u32, y: u32 },
    Error { message: String },
}

/// Runs one request against the engine.
pub fn handle(engine: &Engine, latest: Option<&Snapshot>, req: Request) -> Reply {
    let err = |e: om_core::Error| Reply::Error {
        message: e.to_string(),
    };
    match req {
        Request::Refresh => match engine.refresh() {
            Ok(()) => Reply::Ok,
            Err(e) => err(e),
        },
        Request::SetButton {
            device,
            button,
            binding,
        } => match engine.set_button(om_core::DeviceKey::new(device), button, binding) {
            Ok(()) => Reply::Ok,
            Err(e) => err(e),
        },
        Request::ResetButtons { device } => {
            match engine.reset_buttons(om_core::DeviceKey::new(device)) {
                Ok(()) => Reply::Ok,
                Err(e) => err(e),
            }
        }
        Request::SetStages { device, stages } => {
            match engine.set_stages(om_core::DeviceKey::new(device), stages) {
                Ok(()) => Reply::Ok,
                Err(e) => err(e),
            }
        }
        Request::Set {
            device,
            setting,
            value,
        } => {
            // Map the string id back to the device's own static SettingId.
            let id = latest
                .and_then(|s| s.devices.iter().find(|d| d.key.as_str() == device))
                .and_then(|d| d.settings.iter().find(|s| s.desc.id.as_str() == setting))
                .map(|s| s.desc.id);
            let Some(id) = id else {
                return Reply::Error {
                    message: format!("{device} has no setting `{setting}`"),
                };
            };
            match engine.set(om_core::DeviceKey::new(device), id, value.into()) {
                Ok(v) => Reply::Value { value: v.into() },
                Err(e) => err(e),
            }
        }
        Request::ApplyProfile { id, by_rule } => {
            let profile = match id {
                Some(id) => {
                    let Some(dir) = crate::profiles::default_dir() else {
                        return Reply::Error {
                            message: "APPDATA isn't set".into(),
                        };
                    };
                    match crate::profiles::load(&dir, &id) {
                        Ok(p) => Some(p),
                        Err(e) => return err(e),
                    }
                }
                None => None,
            };
            match engine.apply_profile(profile, by_rule) {
                Ok(errors) if errors.is_empty() => Reply::Ok,
                Ok(errors) => Reply::Error {
                    message: errors.join("; "),
                },
                Err(e) => err(e),
            }
        }
        Request::SetDpi { device, x, y } => {
            match engine.set_dpi(om_core::DeviceKey::new(device), DpiStage { x, y }) {
                Ok(s) => Reply::Dpi { x: s.x, y: s.y },
                Err(e) => err(e),
            }
        }
    }
}

/// One JSON line (no trailing newline).
pub fn to_line<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

pub fn from_line<'a, T: Deserialize<'a>>(line: &'a str) -> Option<T> {
    serde_json::from_str(line.trim()).ok()
}

#[cfg(windows)]
pub mod pipe;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DpiInfo, SettingState};
    use om_core::{DeviceKey, DpiCaps, DpiRange, Reading, SettingDesc, ids};

    fn device() -> DeviceState {
        DeviceState {
            key: DeviceKey::new("046d:c54d/x.1"),
            name: "PRO X 2".into(),
            vendor: "Logitech",
            kind: DeviceKind::Mouse,
            support: Support::Untested,
            connection: Connection::Connected,
            battery: Some(Reading::new(47, ChargeState::Discharging, "hidpp 0x1004")),
            error: None,
            has_battery: true,
            display: None,
            dpi: Some(DpiInfo {
                current: DpiStage::uniform(1600),
                caps: DpiCaps {
                    ranges: vec![
                        DpiRange {
                            min: 100,
                            max: 200,
                            step: 1,
                        },
                        DpiRange {
                            min: 200,
                            max: 44_000,
                            step: 50,
                        },
                    ],
                    max_stages: 1,
                    separate_xy: true,
                },
            }),
            settings: vec![SettingState {
                desc: SettingDesc {
                    id: ids::REPORT_RATE,
                    label: "Polling rate",
                    group: Group::Performance,
                    kind: SettingKind::Choice(&[(500, "500 Hz"), (1000, "1000 Hz")]),
                    write_only: false,
                    untested: false,
                    depends_on: None,
                },
                value: Some(Value::Int(1000)),
            }],
            stages: None,
            buttons: None,
            setup: Default::default(),
        }
    }

    #[test]
    fn a_dependency_reaches_the_window() {
        let mut dev = device();
        dev.settings[0].desc.depends_on = Some(om_core::DependsOn {
            id: om_core::SettingId("lighting.effect"),
            values: &[1, 2],
            hint: "Used by Static and Breathing",
        });
        let dto = DeviceDto::from(&dev);
        let dep = dto.settings[0].depends_on.clone().unwrap();
        assert_eq!(dep.id, "lighting.effect");
        assert!(dep.met_by(Some(&ValueDto::Int(2))));
        assert!(!dep.met_by(Some(&ValueDto::Int(3))));
        assert!(!dep.met_by(None));
        // A setting sent without the field (an older app) still parses.
        let mut json: serde_json::Value = serde_json::to_value(&dto.settings[0]).unwrap();
        json.as_object_mut().unwrap().remove("depends_on");
        let back: SettingDto = serde_json::from_value(json).unwrap();
        assert_eq!(back.depends_on, None);
    }

    #[test]
    fn snapshot_round_trips_as_json() {
        let s = Snapshot {
            generation: 7,
            devices: vec![device()],
            ..Snapshot::default()
        };
        let line = to_line(&Event::snapshot(&s));
        assert!(!line.contains('\n'));
        let back: Event = from_line(&line).unwrap();
        let Event::Snapshot {
            generation,
            devices,
            ..
        } = back
        else {
            panic!()
        };
        assert_eq!(generation, 7);
        let d = &devices[0];
        assert_eq!(
            (d.name.as_str(), d.kind.as_str(), d.connection.as_str()),
            ("PRO X 2", "mouse", "connected")
        );
        assert_eq!(d.battery.as_ref().unwrap().percent, 47);
        let dpi = d.dpi.as_ref().unwrap();
        assert_eq!((dpi.x, dpi.min, dpi.max), (1600, 100, 44_000));
        assert_eq!(dpi.nearest(803), 800);
        assert_eq!(d.settings[0].id, "report_rate");
        assert_eq!(d.settings[0].value, Some(ValueDto::Int(1000)));
        assert_eq!(
            d.settings[0].kind,
            KindDto::Choice {
                choices: vec![(500, "500 Hz".into()), (1000, "1000 Hz".into())]
            }
        );
        assert_eq!(d.kind_enum(), DeviceKind::Mouse);
    }

    #[test]
    fn the_pointer_settings_reach_the_window() {
        let p = crate::pointer::PointerSettings {
            speed: 12,
            enhance_precision: false,
        };
        let s = Snapshot {
            generation: 1,
            pointer: Some(p),
            ..Snapshot::default()
        };
        let line = to_line(&Event::snapshot(&s));
        assert!(line.contains(r#""pointer":{"speed":12,"enhance_precision":false}"#));
        let Some(Event::Snapshot { pointer, .. }) = from_line(&line) else {
            panic!()
        };
        assert_eq!(pointer, Some(p));
        // An older engine sends none.
        let Some(Event::Snapshot { pointer, .. }) =
            from_line::<Event>(r#"{"type":"snapshot","generation":1,"devices":[]}"#)
        else {
            panic!()
        };
        assert_eq!(pointer, None);
    }

    #[test]
    fn requests_and_replies_are_stable_json() {
        let r = Request::Set {
            device: "k".into(),
            setting: "sidetone".into(),
            value: ValueDto::Bool(true),
        };
        assert_eq!(
            to_line(&r),
            r#"{"type":"set","device":"k","setting":"sidetone","value":true}"#
        );
        assert_eq!(
            from_line::<Request>(r#"{"type":"set_dpi","device":"k","x":800,"y":800}"#),
            Some(Request::SetDpi {
                device: "k".into(),
                x: 800,
                y: 800
            })
        );
        assert_eq!(
            to_line(&Reply::Value {
                value: ValueDto::Int(10)
            }),
            r#"{"type":"value","value":10}"#
        );
        assert_eq!(from_line::<Request>("garbage"), None);
        assert_eq!(to_line(&Request::Refresh), r#"{"type":"refresh"}"#);
        // Older clients send no `by_rule`.
        assert_eq!(
            from_line::<Request>(r#"{"type":"apply_profile","id":"cs2"}"#),
            Some(Request::ApplyProfile {
                id: Some("cs2".into()),
                by_rule: false
            })
        );
    }
}
