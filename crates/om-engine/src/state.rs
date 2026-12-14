//! What the engine knows about each device, published as immutable snapshots.

use om_core::{
    ButtonAction, ButtonControl, Connection, DeviceKey, DeviceKind, DpiCaps, DpiStage, Mode,
    Reading, SettingDesc, Support, Value,
};

/// Current DPI and what the sensor supports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DpiInfo {
    pub current: DpiStage,
    pub caps: DpiCaps,
}

/// One generic setting and its last known value (`None` if it could not be read).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingState {
    pub desc: SettingDesc,
    pub value: Option<Value>,
}

/// Last known state of one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceState {
    pub key: DeviceKey,
    pub name: String,
    pub vendor: &'static str,
    pub kind: DeviceKind,
    pub support: Support,
    pub connection: Connection,
    /// Last good battery reading. Kept while the device sleeps, so the UI can
    /// show "last known".
    pub battery: Option<Reading>,
    /// Last battery error that was not "asleep".
    pub error: Option<String>,
    /// The device has a battery capability at all.
    pub has_battery: bool,
    /// DPI, if the device has a DPI capability and it could be read.
    pub dpi: Option<DpiInfo>,
    /// Generic settings with their values (empty if none).
    pub settings: Vec<SettingState>,
    /// DPI stages in use (a profile with a DPI button is applied).
    pub stages: Option<StagesInfo>,
    /// Button controls and what each does now, if the device can remap them.
    pub buttons: Option<ButtonsInfo>,
    /// What the user set for its buttons and DPI stages (kept in cache.toml).
    pub setup: crate::bindings::DeviceSetup,
    /// Resolution, refresh rate and colour state (monitors).
    pub display: Option<DisplayInfo>,
}

/// A monitor's display state (MONITORS-PLAN.md, phase A: read-only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayInfo {
    /// The mode in use, with its exact refresh rate.
    pub current: Mode,
    /// Every mode the driver lists, largest first.
    pub modes: Vec<Mode>,
    /// The GPU driving it.
    pub gpu: String,
    /// Windows' name for its output, e.g. `\\.\DISPLAY1`.
    pub output: String,
    /// How far the gamma ramp is from neutral, in 16-bit levels (0 =
    /// neutral); `None` if it couldn't be read.
    pub ramp_offset: Option<u16>,
    /// The desktop size and scaling OpenMode set (Windows can't report the
    /// scaling back); `None`: Windows' own layout.
    pub desktop: Option<om_core::Desktop>,
}

/// DPI stages cycled by a button (docs/protocols/logitech-hidpp.md).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagesInfo {
    pub list: Vec<u32>,
    /// The stage in use (index into `list`).
    pub index: usize,
    /// The physical button that cycles them (1-based).
    pub button: u16,
}

/// Everything the engine knows, at one moment. Cheap to share (`Arc`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Snapshot {
    /// Increases by one every time anything in the snapshot changes.
    pub generation: u64,
    /// Sorted by key.
    pub devices: Vec<DeviceState>,
    /// The profile in force (an app rule's, else the one picked by hand).
    pub profile: Option<ActiveProfile>,
    /// Id of the profile picked by hand, if any (what to return to).
    pub base_profile: Option<String>,
    /// Windows' pointer speed and precision now (one for every mouse);
    /// `None` if they can't be read.
    pub pointer: Option<crate::pointer::PointerSettings>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveProfile {
    pub id: String,
    pub name: String,
    /// An app rule switched to it.
    pub by_rule: bool,
}

impl Snapshot {
    pub fn device(&self, key: &DeviceKey) -> Option<&DeviceState> {
        self.devices.iter().find(|d| &d.key == key)
    }

    /// The same snapshot without monitors. The tray and the window use this
    /// until they have a monitor page (MONITORS-PLAN phase D).
    pub fn without_monitors(&self) -> Snapshot {
        Snapshot {
            devices: self
                .devices
                .iter()
                .filter(|d| d.kind != DeviceKind::Monitor)
                .cloned()
                .collect(),
            ..self.clone()
        }
    }
}

/// A mouse's remappable buttons and what each does now (docs/protocols/logitech-hidpp.md).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonsInfo {
    pub controls: Vec<ButtonControl>,
    pub actions: Vec<(u16, ButtonAction)>,
}
