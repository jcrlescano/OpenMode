//! Logitech HID++ 2.0 driver: Lightspeed / Unifying / Bolt receivers and
//! directly connected (wired) devices on the `FF00:0002` long-report interface.

mod buttons;
mod client;
mod control;
mod lighting;
mod onboard;

use std::rc::Rc;

use om_core::{
    Battery, Connection, Device, DeviceInfo, DeviceKey, DeviceKind, Dpi, Error, Reading, Result,
    Settings, Support,
};
use om_hid::{HidInfo, Transport};
use om_protocols::hidpp::{self, Frame, battery, feature, root, spy};

use crate::{DeviceEvent, Driver, Endpoint, Siblings};
use client::Client;

pub use buttons::hid_button_name;
pub use onboard::OnboardDump;

pub const VID: u16 = 0x046D;

/// Receivers and how many devices they pair. Anything else on `FF00:0002`
/// is treated as a directly connected device (index `0xFF`).
const RECEIVERS: &[(u16, u8)] = &[
    (0xC52B, 6), // Unifying
    (0xC532, 6), // Unifying
    (0xC548, 6), // Bolt
    (0xC52E, 1),
    (0xC52F, 1),
    (0xC531, 1),
    (0xC537, 1),
    (0xC539, 1),
    (0xC53A, 1),
    (0xC53D, 1),
    (0xC53F, 1),
    (0xC541, 1),
    (0xC545, 1),
    (0xC547, 1),
    (0xC54D, 1), // Lightspeed (PRO X SUPERLIGHT 2), confirmed in S1
];

/// The PRO X SUPERLIGHT 2, verified on real hardware: through its Lightspeed
/// receiver (C54D) and on its charging cable (C09B).
const VERIFIED_PIDS: [u16; 2] = [0xC54D, 0xC09B];

fn receiver_slots(pid: u16) -> Option<u8> {
    RECEIVERS.iter().find(|(p, _)| *p == pid).map(|(_, s)| *s)
}

/// Battery features in the order we try them.
const BATTERY_ORDER: [u16; 3] = [
    feature::UNIFIED_BATTERY,
    feature::BATTERY_STATUS,
    feature::BATTERY_VOLTAGE,
];

/// The HID++ driver.
#[derive(Debug)]
pub struct HidppDriver;

pub static HIDPP: HidppDriver = HidppDriver;

impl Driver for HidppDriver {
    fn name(&self) -> &'static str {
        "logitech-hidpp"
    }

    fn matches(&self, info: &HidInfo) -> bool {
        info.is(VID, 0xFF00, 0x0002)
    }

    fn open(
        &self,
        transport: Box<dyn Transport>,
        siblings: &mut Siblings<'_>,
    ) -> Result<Box<dyn Endpoint>> {
        let short = siblings(0xFF00, 0x0001);
        // A receiver's "device linked" notices and "unreachable" errors only
        // arrive on its short collection. Right after plug-in that collection
        // may not be ready yet; refuse for now so the engine retries.
        if short.is_none() && receiver_slots(transport.info().pid).is_some() {
            return Err(Error::Io(
                "receiver short-report collection (FF00:0001) not ready".into(),
            ));
        }
        Ok(Box::new(HidppEndpoint::open(transport, short)?))
    }
}

/// One device behind the interface.
pub struct HidppDevice {
    client: Rc<Client>,
    index: u8,
    info: DeviceInfo,
    connection: Connection,
    protocol: (u8, u8),
    /// Feature id → index, discovered once per connection.
    features: Vec<(u16, u8)>,
    battery: Option<(u16, u8)>,
    control: control::Control,
    buttons: buttons::State,
    /// Lighting feature, looked up on first use.
    lighting: Option<lighting::Feature>,
}

impl std::fmt::Debug for HidppDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HidppDevice")
            .field("index", &self.index)
            .field("info", &self.info)
            .field("connection", &self.connection)
            .field("features", &self.features)
            .finish_non_exhaustive()
    }
}

impl HidppDevice {
    pub fn index(&self) -> u8 {
        self.index
    }

    /// HID++ protocol version reported by ping.
    pub fn protocol(&self) -> (u8, u8) {
        self.protocol
    }

    /// The full feature table over IFeatureSet (0x0001): `(index, id, flags, version)`.
    /// Read-only; used by `om features` and when adding a device.
    pub fn list_features(&mut self) -> Result<Vec<(u8, u16, u8, u8)>> {
        let fs = self
            .lookup(feature::FEATURE_SET)?
            .ok_or(Error::Unsupported)?;
        let count = root::parse_feature_count(&self.client.request(
            self.index,
            fs,
            root::FEATURE_SET_FN_COUNT,
            &[],
        )?)?;
        let mut out = vec![(0, feature::ROOT, 0, 0)];
        for i in 1..=count {
            let p = self
                .client
                .request(self.index, fs, root::FEATURE_SET_FN_ID, &[i])?;
            let (id, flags, version) = root::parse_feature_id(&p)?;
            out.push((i, id, flags, version));
        }
        Ok(out)
    }

    /// Calls function `function` of feature `id` and returns the reply's 16
    /// parameter bytes. For developer tools (`om spy`); drivers use the typed
    /// codecs. `Error::Unsupported` if the device lacks the feature.
    pub fn call(&mut self, id: u16, function: u8, params: &[u8]) -> Result<[u8; 16]> {
        let index = self.lookup(id)?.ok_or(Error::Unsupported)?;
        self.client.request(self.index, index, function, params)
    }

    /// Index of a feature, if the device has it.
    pub fn feature_index(&self, id: u16) -> Option<u8> {
        self.features
            .iter()
            .find(|(f, _)| *f == id)
            .map(|(_, i)| *i)
    }

    fn placeholder(client: Rc<Client>, index: u8, key: DeviceKey, hid: &HidInfo) -> Self {
        Self {
            client,
            index,
            info: DeviceInfo {
                key,
                name: "Logitech wireless device".into(),
                vendor: "Logitech",
                kind: DeviceKind::Other,
                vid: hid.vid,
                pid: hid.pid,
                support: if VERIFIED_PIDS.contains(&hid.pid) {
                    Support::Verified
                } else {
                    Support::Untested
                },
            },
            connection: Connection::Asleep,
            protocol: (0, 0),
            features: Vec::new(),
            battery: None,
            control: control::Control::default(),
            buttons: buttons::State::default(),
            lighting: None,
        }
    }

    /// Pings and discovers name, type and battery feature.
    fn discover(client: Rc<Client>, index: u8, key: DeviceKey, hid: &HidInfo) -> Result<Self> {
        let protocol = root::parse_ping(&client.request(
            index,
            root::ROOT_INDEX,
            root::FN_PING,
            &root::ping_params(),
        )?)?;
        let mut dev = Self::placeholder(Rc::clone(&client), index, key, hid);
        dev.connection = Connection::Connected;
        dev.protocol = protocol;
        if protocol.0 < 2 {
            // HID++ 1.0 device: no feature table. Monitoring comes later.
            dev.info.name = "Logitech HID++ 1.0 device".into();
            return Ok(dev);
        }

        if let Some(name_idx) = dev.lookup(feature::DEVICE_NAME)? {
            let total =
                root::parse_name_len(&client.request(index, name_idx, root::NAME_FN_LEN, &[])?)?;
            let mut name = Vec::with_capacity(total);
            while name.len() < total {
                let offset = u8::try_from(name.len()).unwrap_or(u8::MAX);
                let chunk = client.request(index, name_idx, root::NAME_FN_CHUNK, &[offset])?;
                let before = name.len();
                root::push_name_chunk(&mut name, total, &chunk);
                if name.len() == before {
                    break;
                }
            }
            let name = root::finish_name(&name);
            if !name.is_empty() {
                dev.info.name = name;
            }
            if let Ok(p) = client.request(index, name_idx, root::NAME_FN_TYPE, &[]) {
                dev.info.kind = root::parse_device_type(&p)?;
            }
        }

        for id in BATTERY_ORDER {
            if let Some(idx) = dev.lookup(id)? {
                dev.battery = Some((id, idx));
                break;
            }
        }
        dev.discover_controls()?;
        Ok(dev)
    }

    /// IRoot getFeature, cached.
    fn lookup(&mut self, id: u16) -> Result<Option<u8>> {
        if let Some(i) = self.feature_index(id) {
            return Ok(Some(i));
        }
        let p = self.client.request(
            self.index,
            root::ROOT_INDEX,
            root::FN_GET_FEATURE,
            &root::get_feature_params(id),
        )?;
        let found = root::parse_get_feature(&p)?.map(|f| f.index);
        if let Some(i) = found {
            self.features.push((id, i));
        }
        Ok(found)
    }

    fn parse_battery(id: u16, params: &[u8]) -> Result<Reading> {
        match id {
            feature::UNIFIED_BATTERY => battery::parse_unified(params),
            feature::BATTERY_STATUS => battery::parse_status(params),
            _ => battery::parse_voltage(params),
        }
    }
}

impl Battery for HidppDevice {
    fn read(&mut self) -> Result<Reading> {
        let (id, idx) = self.battery.ok_or(Error::Unsupported)?;
        let function = match id {
            feature::UNIFIED_BATTERY => battery::UNIFIED_FN_STATUS,
            feature::BATTERY_STATUS => battery::STATUS_FN_LEVEL,
            _ => battery::VOLTAGE_FN_GET,
        };
        match self.client.request(self.index, idx, function, &[]) {
            Ok(p) => {
                self.connection = Connection::Connected;
                Self::parse_battery(id, &p)
            }
            Err(Error::Asleep) => {
                self.connection = Connection::Asleep;
                Err(Error::Asleep)
            }
            Err(e) => Err(e),
        }
    }
}

impl om_core::ButtonSpy for HidppDevice {
    fn button_count(&mut self) -> Result<usize> {
        let p = self.call(spy::FEATURE, spy::FN_COUNT, &[])?;
        spy::parse_count(&p)
    }

    fn button_mapping(&mut self) -> Result<Vec<u8>> {
        let count = self.button_count()?;
        let p = self.call(spy::FEATURE, spy::FN_GET_MAPPING, &[])?;
        spy::parse_mapping(&p, count)
    }

    fn set_button_mapping(&mut self, mapping: &[u8]) -> Result<()> {
        self.call(spy::FEATURE, spy::FN_SET_MAPPING, mapping)?;
        let back = self.button_mapping()?;
        if back == mapping {
            Ok(())
        } else {
            Err(Error::Protocol(format!(
                "button mapping: wrote {mapping:?}, device reports {back:?}"
            )))
        }
    }

    fn set_spy(&mut self, on: bool) -> Result<()> {
        let f = if on { spy::FN_START } else { spy::FN_STOP };
        self.call(spy::FEATURE, f, &[]).map(|_| ())
    }
}

impl Device for HidppDevice {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn connection(&self) -> Connection {
        self.connection
    }

    fn battery(&mut self) -> Option<&mut dyn Battery> {
        if self.battery.is_some() {
            Some(self)
        } else {
            None
        }
    }

    fn dpi(&mut self) -> Option<&mut dyn Dpi> {
        if self.has_dpi() { Some(self) } else { None }
    }

    fn settings(&mut self) -> Option<&mut dyn Settings> {
        if self.has_settings() {
            Some(self)
        } else {
            None
        }
    }

    /// HID++ 2.0 mice; calls fail with `Unsupported` if 0x8110 is missing.
    fn button_spy(&mut self) -> Option<&mut dyn om_core::ButtonSpy> {
        (self.protocol.0 >= 2 && self.info.kind == DeviceKind::Mouse).then_some(self as _)
    }

    /// HID++ 2.0 mice with 0x1B04 or 0x8110 (looked up on first use; calls
    /// fail with `Unsupported` if neither is there).
    fn buttons(&mut self) -> Option<&mut dyn om_core::Buttons> {
        (self.protocol.0 >= 2 && self.info.kind == DeviceKind::Mouse && self.has_buttons())
            .then_some(self as _)
    }

    /// HID++ 2.0 devices with 0x8070 or 0x8071 (looked up on first use).
    fn lighting(&mut self) -> Option<&mut dyn om_core::Lighting> {
        (self.protocol.0 >= 2 && self.has_lighting()).then_some(self as _)
    }
}

/// A receiver or a wired device.
pub struct HidppEndpoint {
    hid: HidInfo,
    client: Rc<Client>,
    devices: Vec<HidppDevice>,
}

impl std::fmt::Debug for HidppEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HidppEndpoint")
            .field("hid", &self.hid)
            .field("devices", &self.devices)
            .finish_non_exhaustive()
    }
}

impl HidppEndpoint {
    /// Opens the long-report interface, plus the short-report sibling if available.
    pub fn open(transport: Box<dyn Transport>, short: Option<Box<dyn Transport>>) -> Result<Self> {
        let client = Rc::new(Client::new(transport, short));
        let hid = client.info();
        let mut ep = Self {
            hid,
            client,
            devices: Vec::new(),
        };
        match receiver_slots(ep.hid.pid) {
            Some(slots) => {
                for index in 1..=slots {
                    match ep.discover(index) {
                        Ok(d) => ep.devices.push(d),
                        // A single-slot receiver always has its one device;
                        // show it as asleep until it answers.
                        Err(Error::Asleep | Error::Timeout) if slots == 1 => {
                            let key = ep.key(index);
                            ep.devices.push(HidppDevice::placeholder(
                                Rc::clone(&ep.client),
                                index,
                                key,
                                &ep.hid,
                            ));
                        }
                        // Multi-slot: empty or sleeping slots are skipped for now.
                        Err(Error::Asleep | Error::Timeout | Error::Device { .. }) => {}
                        Err(e) => return Err(e),
                    }
                }
            }
            None => ep.devices.push(ep.discover(hidpp::DEVICE_DIRECT)?),
        }
        Ok(ep)
    }

    /// True when the short-report sibling collection is open too.
    pub fn listens_short(&self) -> bool {
        self.client.has_short()
    }

    pub fn hidpp_devices(&self) -> &[HidppDevice] {
        &self.devices
    }

    pub fn hidpp_devices_mut(&mut self) -> &mut [HidppDevice] {
        &mut self.devices
    }

    fn key(&self, index: u8) -> DeviceKey {
        let base = self.hid.serial.clone().unwrap_or_else(|| "hid".into());
        DeviceKey::from_parts(self.hid.vid, self.hid.pid, &format!("{base}.{index}"))
    }

    fn discover(&self, index: u8) -> Result<HidppDevice> {
        HidppDevice::discover(Rc::clone(&self.client), index, self.key(index), &self.hid)
    }

    fn handle(&mut self, report: &[u8], events: &mut Vec<DeviceEvent>) {
        if let Some(notice) = root::parse_connection(report) {
            let Some(pos) = self.devices.iter().position(|d| d.index == notice.device) else {
                if notice.linked
                    && let Ok(d) = self.discover(notice.device)
                {
                    self.devices.push(d);
                    events.push(DeviceEvent::DevicesChanged);
                }
                return;
            };
            if !notice.linked {
                self.devices[pos].connection = Connection::Asleep;
                events.push(DeviceEvent::Connection {
                    key: self.devices[pos].info.key.clone(),
                    state: Connection::Asleep,
                });
                return;
            }
            // Linked again: rediscover (cheap, and the device may have changed).
            if let Ok(d) = self.discover(notice.device) {
                let key = d.info.key.clone();
                self.devices[pos] = d;
                events.push(DeviceEvent::DevicesChanged);
                events.push(DeviceEvent::Connection {
                    key,
                    state: Connection::Connected,
                });
            }
            return;
        }

        let Ok(Frame::Message(m)) = hidpp::decode(report) else {
            return;
        };
        if !m.is_notification() || m.function != 0 {
            return;
        }
        let Some(dev) = self.devices.iter_mut().find(|d| d.index == m.device) else {
            return;
        };
        // Button reports: 0x8110 spy events or 0x1B04 diverted controls,
        // once the feature has been looked up by Buttons / ButtonSpy.
        if let Some(held) = dev.parse_buttons_event(report, m.feature) {
            events.push(DeviceEvent::Buttons {
                key: dev.info.key.clone(),
                held,
            });
            return;
        }
        if let Some((id, idx)) = dev.battery
            && idx == m.feature
            && let Ok(reading) = HidppDevice::parse_battery(id, m.params())
        {
            dev.connection = Connection::Connected;
            events.push(DeviceEvent::Battery {
                key: dev.info.key.clone(),
                reading,
            });
        }
    }
}

impl Endpoint for HidppEndpoint {
    fn info(&self) -> &HidInfo {
        &self.hid
    }

    fn devices(&mut self) -> Vec<&mut dyn Device> {
        self.devices
            .iter_mut()
            .map(|d| d as &mut dyn Device)
            .collect()
    }

    fn on_input(&mut self, report: &[u8]) -> Vec<DeviceEvent> {
        let mut events = Vec::new();
        self.handle(report, &mut events);
        events
    }

    fn pending(&mut self) -> Vec<DeviceEvent> {
        let mut events = Vec::new();
        for report in self.client.take_stash() {
            self.handle(&report, &mut events);
        }
        events
    }
}

#[cfg(test)]
mod tests;
