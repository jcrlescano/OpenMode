//! Device drivers: turn protocol features into `om_core` capabilities.
//!
//! A [`Driver`] recognises an HID interface and opens it as an [`Endpoint`].
//! One endpoint is one open interface; a receiver endpoint holds several
//! devices. Everything runs on the engine's single worker thread, so drivers
//! share transports through `Rc<RefCell<…>>` and need no locks.
//!
//! To add a vendor: write a codec in `om-protocols`, a driver module here,
//! and add one line to [`DRIVERS`].

pub mod hyperx;
pub mod logitech;
pub mod razer;

use om_core::{ChargeState, Connection, Device, DeviceKey, Reading, Result};
use om_hid::{HidInfo, Transport};

/// Something that happened on an endpoint, reported by [`Endpoint::on_input`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceEvent {
    /// A device's link state changed (woke up, went to sleep, switched off).
    Connection { key: DeviceKey, state: Connection },
    /// The device pushed a new battery reading.
    Battery { key: DeviceKey, reading: Reading },
    /// The endpoint's device list changed (a device was discovered or
    /// replaced); callers should list `devices()` again.
    DevicesChanged,
    /// Buttons held now, by `ButtonControl::id`, while some are diverted
    /// (0x8110 spy: physical button numbers; 0x1B04: control ids).
    Buttons { key: DeviceKey, held: Vec<u16> },
}

/// Recognises and opens one kind of HID interface.
pub trait Driver: Sync {
    fn name(&self) -> &'static str;

    /// True if this driver handles the interface.
    fn matches(&self, info: &HidInfo) -> bool;

    /// Takes ownership of an open transport and discovers its devices.
    /// `siblings` opens another collection of the same USB interface by
    /// (usage page, usage), for protocols split across collections.
    fn open(
        &self,
        transport: Box<dyn Transport>,
        siblings: &mut Siblings<'_>,
    ) -> Result<Box<dyn Endpoint>>;
}

/// Opens a sibling collection by (usage page, usage); `None` if absent.
pub type Siblings<'a> = dyn FnMut(u16, u16) -> Option<Box<dyn Transport>> + 'a;

/// A `Siblings` that never finds anything (tests, single-collection devices).
pub fn no_siblings(_: u16, _: u16) -> Option<Box<dyn Transport>> {
    None
}

/// Finds the sibling collection of `of` with the given usage in `list`:
/// same VID, PID, serial and USB interface number.
pub fn find_sibling<'a>(
    list: &'a [HidInfo],
    of: &HidInfo,
    usage_page: u16,
    usage: u16,
) -> Option<&'a HidInfo> {
    list.iter().find(|i| {
        i.vid == of.vid
            && i.pid == of.pid
            && i.serial == of.serial
            && i.interface == of.interface
            && i.usage_page == usage_page
            && i.usage == usage
            && i.path != of.path
    })
}

/// One open HID interface.
pub trait Endpoint {
    fn info(&self) -> &HidInfo;

    /// The devices behind this interface.
    fn devices(&mut self) -> Vec<&mut dyn Device>;

    /// Handles one unsolicited input report (battery push, connection change).
    fn on_input(&mut self, report: &[u8]) -> Vec<DeviceEvent>;

    /// Handles reports that arrived while the endpoint was waiting for a
    /// reply to its own request.
    fn pending(&mut self) -> Vec<DeviceEvent> {
        Vec::new()
    }
}

/// `OP_TRACE=1` prints every frame sent and received to stderr (for
/// debugging and for capturing test fixtures). `OP_TRACE=engine` prints only
/// the engine's decisions (opens, retries), see [`trace_engine`].
pub fn trace_enabled() -> bool {
    std::env::var_os("OP_TRACE").is_some_and(|v| !v.is_empty() && v != "0" && v != "engine")
}

/// Engine decisions are traced for `OP_TRACE=engine` and for full tracing.
pub fn trace_engine() -> bool {
    std::env::var_os("OP_TRACE").is_some_and(|v| !v.is_empty() && v != "0")
}

/// Every driver, in match order. Add new vendors here.
pub static DRIVERS: &[&dyn Driver] = &[&logitech::HIDPP, &hyperx::HYPERX, &razer::RAZER];

/// The first driver that handles `info`.
pub fn driver_for(info: &HidInfo) -> Option<&'static dyn Driver> {
    DRIVERS.iter().copied().find(|d| d.matches(info))
}

/// Short words for the CLI and logs.
pub fn charge_word(c: ChargeState) -> &'static str {
    match c {
        ChargeState::Discharging => "discharging",
        ChargeState::Charging => "charging",
        ChargeState::ChargingSlow => "charging (slow)",
        ChargeState::Full => "full",
        _ => "unknown",
    }
}

pub fn connection_word(c: Connection) -> &'static str {
    match c {
        Connection::Connected => "connected",
        Connection::Asleep => "asleep",
        Connection::Disconnected => "disconnected",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_routes_interfaces() {
        let logi = HidInfo {
            vid: 0x046D,
            pid: 0xC54D,
            usage_page: 0xFF00,
            usage: 2,
            ..Default::default()
        };
        let short = HidInfo {
            usage: 1,
            ..logi.clone()
        };
        let c3s = HidInfo {
            vid: 0x03F0,
            pid: 0x06BE,
            usage_page: 0x01C0,
            usage: 1,
            ..Default::default()
        };
        let mouse = HidInfo {
            vid: 0x046D,
            pid: 0xC54D,
            usage_page: 1,
            usage: 2,
            ..Default::default()
        };
        assert_eq!(driver_for(&logi).map(|d| d.name()), Some("logitech-hidpp"));
        assert_eq!(driver_for(&c3s).map(|d| d.name()), Some("hyperx"));
        let ornata = HidInfo {
            vid: 0x1532,
            pid: 0x02A3,
            usage_page: 1,
            usage: 2,
            ..Default::default()
        };
        let ornata_keys = HidInfo {
            usage: 6,
            ..ornata.clone()
        };
        assert_eq!(driver_for(&ornata).map(|d| d.name()), Some("razer"));
        assert!(driver_for(&ornata_keys).is_none());
        assert!(driver_for(&short).is_none());
        assert!(driver_for(&mouse).is_none());
    }

    #[test]
    fn words() {
        assert_eq!(charge_word(ChargeState::ChargingSlow), "charging (slow)");
        assert_eq!(connection_word(Connection::Asleep), "asleep");
    }
}
