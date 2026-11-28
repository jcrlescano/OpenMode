//! What the engine knows about each device, published as immutable snapshots.

use op_core::{Connection, DeviceKey, DeviceKind, Reading, Support};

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
}

/// Everything the engine knows, at one moment. Cheap to share (`Arc`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Snapshot {
    /// Increases by one every time anything in the snapshot changes.
    pub generation: u64,
    /// Sorted by key.
    pub devices: Vec<DeviceState>,
}

impl Snapshot {
    pub fn device(&self, key: &DeviceKey) -> Option<&DeviceState> {
        self.devices.iter().find(|d| &d.key == key)
    }
}
