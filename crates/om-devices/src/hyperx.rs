//! HyperX headsets, driven entirely by `om_protocols::hyperx::HyperxSpec`.
//! Adding a sibling headset is one spec there; nothing changes here.

use std::time::{Duration, Instant};

use om_core::{
    Battery, ChargeState, Connection, Device, DeviceInfo, DeviceKey, DeviceKind, Error, Reading,
    Result, SettingDesc, SettingId, Settings, Support, Value,
};
use om_hid::{HidInfo, Transport};
use om_protocols::hyperx::{self, HyperxSpec, Query};

use crate::{DeviceEvent, Driver, Endpoint, Siblings};

const REPLY_TIMEOUT: Duration = Duration::from_millis(1000);

#[derive(Debug)]
pub struct HyperxDriver;

pub static HYPERX: HyperxDriver = HyperxDriver;

impl Driver for HyperxDriver {
    fn name(&self) -> &'static str {
        "hyperx"
    }

    fn matches(&self, info: &HidInfo) -> bool {
        hyperx::find(info.vid, info.pid, info.usage_page, info.usage).is_some()
    }

    fn open(
        &self,
        transport: Box<dyn Transport>,
        _siblings: &mut Siblings<'_>,
    ) -> Result<Box<dyn Endpoint>> {
        let i = transport.info();
        let spec = hyperx::find(i.vid, i.pid, i.usage_page, i.usage).ok_or(Error::Unsupported)?;
        Ok(Box::new(HyperxEndpoint::new(spec, transport)))
    }
}

/// The headset (one per dongle).
pub struct HyperxDevice {
    spec: &'static HyperxSpec,
    t: Box<dyn Transport>,
    info: DeviceInfo,
    connection: Connection,
    last_charge: Option<ChargeState>,
    /// The spec's setting descriptions, contiguous for `Settings::describe`.
    descs: Vec<SettingDesc>,
}

impl std::fmt::Debug for HyperxDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HyperxDevice")
            .field("spec", &self.spec.name)
            .field("info", &self.info)
            .field("connection", &self.connection)
            .finish_non_exhaustive()
    }
}

impl HyperxDevice {
    fn new(spec: &'static HyperxSpec, t: Box<dyn Transport>) -> Self {
        let hid = t.info();
        let disc = hid.serial.clone().unwrap_or_else(|| "hid".into());
        let info = DeviceInfo {
            key: DeviceKey::from_parts(hid.vid, hid.pid, &disc),
            name: spec.name.into(),
            vendor: "HyperX",
            kind: DeviceKind::Headset,
            vid: hid.vid,
            pid: hid.pid,
            support: if spec.confirmed {
                Support::Verified
            } else {
                Support::Untested
            },
        };
        Self {
            spec,
            t,
            info,
            connection: Connection::Connected,
            last_charge: None,
            descs: spec.settings.iter().map(|s| s.desc).collect(),
        }
    }

    pub fn spec(&self) -> &'static HyperxSpec {
        self.spec
    }

    /// Sends `q` and waits for its reply. Returns the value byte and the whole report.
    fn query(&mut self, q: &Query) -> Result<(u8, Vec<u8>)> {
        // Drop queued pushes so a stale one is not taken for the answer.
        let mut junk = [0u8; 128];
        for _ in 0..64 {
            match self.t.read_timeout(&mut junk, Duration::ZERO) {
                Ok(n) if n > 0 => {}
                _ => break,
            }
        }
        let out = hyperx::padded(self.spec, q.request);
        if crate::trace_enabled() {
            eprintln!("-> {}", om_hid::hex(&out));
        }
        self.t.write(&out)?;
        let deadline = Instant::now() + REPLY_TIMEOUT;
        let mut buf = [0u8; 128];
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(Error::Timeout);
            }
            let n = self
                .t
                .read_timeout(&mut buf, (deadline - now).min(Duration::from_millis(50)))?;
            if n > 0 && crate::trace_enabled() {
                eprintln!("<- {}", om_hid::hex(&buf[..n]));
            }
            if n > 0
                && let Some(v) = q.value(&buf[..n])
            {
                return Ok((v, buf[..n].to_vec()));
            }
        }
    }
}

impl HyperxDevice {
    /// A battery value this spec treats as "no reading" (headset off).
    fn battery_is_off(&self, v: u8) -> bool {
        self.spec.battery_max.is_some_and(|max| v > max)
    }

    fn off(&mut self) -> Result<Reading> {
        self.connection = Connection::Asleep;
        Err(Error::Asleep)
    }
}

impl Battery for HyperxDevice {
    fn read(&mut self) -> Result<Reading> {
        let spec = self.spec;
        let battery = spec.battery.ok_or(Error::Unsupported)?;
        if let Some(link) = spec.link {
            let (v, _) = self.query(&link)?;
            if !spec.link_rule.connected(v) {
                return self.off();
            }
        }
        let (pct, report) = match self.query(&battery) {
            Ok(r) => r,
            // No link query: silence most likely means the headset is off.
            Err(Error::Timeout) if spec.link.is_none() => return self.off(),
            Err(e) => return Err(e),
        };
        if self.battery_is_off(pct) {
            return self.off();
        }
        self.connection = Connection::Connected;
        if let Some(c) = spec.charging {
            self.last_charge = self.query(&c).ok().map(|(v, _)| spec.charge_map.state(v));
        }
        let mut r = hyperx::reading(pct, self.last_charge);
        r.millivolts = spec.millivolts(&report);
        Ok(r)
    }
}

impl Device for HyperxDevice {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn connection(&self) -> Connection {
        self.connection
    }

    fn battery(&mut self) -> Option<&mut dyn Battery> {
        if self.spec.battery.is_some() {
            Some(self)
        } else {
            None
        }
    }

    fn settings(&mut self) -> Option<&mut dyn Settings> {
        if self.descs.is_empty() {
            None
        } else {
            Some(self)
        }
    }
}

impl Settings for HyperxDevice {
    fn describe(&self) -> &[SettingDesc] {
        &self.descs
    }

    fn get(&mut self, id: SettingId) -> Result<Value> {
        let s = *self
            .spec
            .settings
            .iter()
            .find(|s| s.desc.id == id)
            .ok_or(Error::Unsupported)?;
        // Write-only (EQ bands): the headset can't say.
        let get = s.get.ok_or(Error::Unsupported)?;
        let (_, report) = self.query(&get)?;
        s.decode(&report)
            .ok_or_else(|| Error::Protocol(format!("{id}: reply too short")))
    }

    /// Writes the value. The caller (engine, `om set`) reads it back.
    fn set(&mut self, id: SettingId, value: Value) -> Result<()> {
        let s = *self
            .spec
            .settings
            .iter()
            .find(|s| s.desc.id == id)
            .ok_or(Error::Unsupported)?;
        s.desc.validate(value)?;
        let bytes = s
            .encode(value)
            .ok_or_else(|| Error::InvalidValue(format!("{id}: {value:?}")))?;
        let out = hyperx::padded(self.spec, &bytes);
        if crate::trace_enabled() {
            eprintln!("-> {}", om_hid::hex(&out));
        }
        self.t.write(&out)?;
        Ok(())
    }
}

pub struct HyperxEndpoint {
    hid: HidInfo,
    device: HyperxDevice,
}

impl std::fmt::Debug for HyperxEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HyperxEndpoint")
            .field("device", &self.device)
            .finish_non_exhaustive()
    }
}

impl HyperxEndpoint {
    pub fn new(spec: &'static HyperxSpec, t: Box<dyn Transport>) -> Self {
        let hid = t.info().clone();
        Self {
            hid,
            device: HyperxDevice::new(spec, t),
        }
    }

    pub fn device(&self) -> &HyperxDevice {
        &self.device
    }
}

impl Endpoint for HyperxEndpoint {
    fn info(&self) -> &HidInfo {
        &self.hid
    }

    fn devices(&mut self) -> Vec<&mut dyn Device> {
        vec![&mut self.device]
    }

    fn on_input(&mut self, report: &[u8]) -> Vec<DeviceEvent> {
        let d = &mut self.device;
        if let Some(v) = d.spec.link_push.and_then(|r| r.value(report)) {
            let state = if d.spec.link_push_rule.connected(v) {
                Connection::Connected
            } else {
                Connection::Asleep
            };
            d.connection = state;
            return vec![DeviceEvent::Connection {
                key: d.info.key.clone(),
                state,
            }];
        }
        if let Some(c) = d.spec.charging.and_then(|q| q.value(report)) {
            d.last_charge = Some(d.spec.charge_map.state(c));
        }
        match d.spec.battery.and_then(|q| q.value(report)) {
            Some(pct) if !d.battery_is_off(pct) => {
                d.connection = Connection::Connected;
                let mut reading = hyperx::reading(pct, d.last_charge);
                reading.millivolts = d.spec.millivolts(report);
                vec![DeviceEvent::Battery {
                    key: d.info.key.clone(),
                    reading,
                }]
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use om_core::ChargeState;
    use om_hid::MockTransport;

    fn hid(pid: u16, page: u16, usage: u16) -> HidInfo {
        HidInfo {
            vid: 0x03F0,
            pid,
            usage_page: page,
            usage,
            serial: Some("SER1".into()),
            ..Default::default()
        }
    }

    fn open(m: MockTransport) -> Box<dyn Endpoint> {
        HYPERX.open(Box::new(m), &mut crate::no_siblings).unwrap()
    }

    #[test]
    fn alpha_reads_link_battery_charging() {
        let m = MockTransport::new(hid(0x098D, 0xFF43, 0x0202))
            .exchange(&[0x21, 0xBB, 0x03], &[0x21, 0xBB, 0x03, 0x01])
            .exchange(&[0x21, 0xBB, 0x0B], &[0x21, 0xBB, 0x0B, 0x47])
            .exchange(&[0x21, 0xBB, 0x0C], &[0x21, 0xBB, 0x0C, 0x01]);
        let mut ep = open(m);
        let mut devs = ep.devices();
        let d = &mut devs[0];
        assert_eq!(d.info().name, "HyperX Cloud Alpha Wireless");
        assert_eq!(d.info().key.as_str(), "03f0:098d/SER1");
        assert_eq!(d.info().support, Support::Untested);
        let r = d.battery().unwrap().read().unwrap();
        assert_eq!((r.percent, r.charge), (0x47, ChargeState::Charging));
        assert_eq!(d.connection(), Connection::Connected);
    }

    #[test]
    fn alpha_headset_off() {
        let m = MockTransport::new(hid(0x098D, 0xFF43, 0x0202))
            .exchange(&[0x21, 0xBB, 0x03], &[0x21, 0xBB, 0x03, 0x00]);
        let mut ep = open(m);
        let mut devs = ep.devices();
        assert_eq!(devs[0].battery().unwrap().read(), Err(Error::Asleep));
        assert_eq!(devs[0].connection(), Connection::Asleep);
    }

    #[test]
    fn cloud_iii_push_and_off() {
        let m = MockTransport::new(hid(0x05B7, 0xFF13, 0x0001))
            .expect(&[0x66, 0x89])
            .silence();
        let mut ep = open(m);
        // Unsolicited battery report.
        let ev = ep.on_input(&[0x66, 0x0D, 0x00, 0x00, 0x3C]);
        match &ev[..] {
            [DeviceEvent::Battery { reading, .. }] => assert_eq!(reading.percent, 60),
            other => panic!("unexpected {other:?}"),
        }
        assert!(ep.on_input(&[0x07, 0x01]).is_empty());
        // No link query: a silent battery query means the headset is off.
        let mut devs = ep.devices();
        assert_eq!(devs[0].battery().unwrap().read(), Err(Error::Asleep));
        assert_eq!(devs[0].connection(), Connection::Asleep);
    }

    fn c3s_req(cmd: u8) -> Vec<u8> {
        vec![0x0C, 0x02, 0x03, 0x01, 0x00, cmd]
    }

    fn c3s_reply(cmd: u8, rest: &[u8]) -> Vec<u8> {
        let mut v = c3s_req(cmd);
        v.extend_from_slice(rest);
        v.resize(64, 0);
        v
    }

    #[test]
    fn cloud_iii_s_reads_link_battery_voltage_charging() {
        let m = MockTransport::new(hid(0x06BE, 0x01C0, 1))
            .exchange(&c3s_req(0x02), &c3s_reply(0x02, &[0x02]))
            .exchange(&c3s_req(0x06), &c3s_reply(0x06, &[0x47, 0x0F, 0x40]))
            .exchange(&c3s_req(0x48), &c3s_reply(0x48, &[0x01]));
        let mut ep = open(m);
        let mut devs = ep.devices();
        assert_eq!(devs[0].info().name, "HyperX Cloud III S Wireless");
        let r = devs[0].battery().unwrap().read().unwrap();
        assert_eq!(
            (r.percent, r.charge, r.millivolts),
            (71, ChargeState::Charging, Some(3904))
        );
        assert_eq!(devs[0].connection(), Connection::Connected);
    }

    #[test]
    fn cloud_iii_s_headset_off() {
        // Dongle says "not connected" (value 1, connected is 2).
        let m = MockTransport::new(hid(0x06BE, 0x01C0, 1))
            .exchange(&c3s_req(0x02), &c3s_reply(0x02, &[0x01]))
            // Linked, but the battery answer is 0xFF: no reading.
            .exchange(&c3s_req(0x02), &c3s_reply(0x02, &[0x02]))
            .exchange(&c3s_req(0x06), &c3s_reply(0x06, &[0xFF]));
        let mut ep = open(m);
        let mut devs = ep.devices();
        assert_eq!(devs[0].battery().unwrap().read(), Err(Error::Asleep));
        assert_eq!(devs[0].connection(), Connection::Asleep);
        assert_eq!(devs[0].battery().unwrap().read(), Err(Error::Asleep));
    }

    #[test]
    fn cloud_iii_s_settings_read_and_write() {
        use om_core::{Value, ids};
        let m = MockTransport::new(hid(0x06BE, 0x01C0, 1))
            .exchange(&c3s_req(0x16), &c3s_reply(0x16, &[0x01]))
            .exchange(&c3s_req(0x4B), &c3s_reply(0x4B, &[0x07, 0x08]))
            .expect(&[0x0C, 0x02, 0x03, 0x00, 0x00, 0x0D, 0x00])
            .exchange(&c3s_req(0x16), &c3s_reply(0x16, &[0x00]))
            // EQ: 250 Hz to +4.5 dB = 450 = 01 C2, one band per report.
            .expect(&[0x0C, 0x02, 0x03, 0x00, 0x00, 0x5F, 0x03, 0x01, 0xC2]);
        let mut ep = open(m);
        let mut devs = ep.devices();
        let s = devs[0].settings().unwrap();
        let ids_: Vec<_> = s.describe().iter().map(|d| d.id).collect();
        let mut want = vec![
            ids::SIDETONE,
            ids::MIC_MUTE,
            ids::VOICE_PROMPTS,
            ids::AUTO_OFF_MINUTES,
        ];
        want.extend(ids::EQ_BANDS);
        assert_eq!(ids_, want);
        assert_eq!(s.get(ids::SIDETONE).unwrap(), Value::Bool(true));
        assert_eq!(s.get(ids::AUTO_OFF_MINUTES).unwrap(), Value::Int(30));
        // Invalid values never reach the wire.
        assert!(s.set(ids::AUTO_OFF_MINUTES, Value::Int(15)).is_err());
        assert!(s.set(ids::SIDETONE, Value::Int(1)).is_err());
        s.set(ids::SIDETONE, Value::Bool(false)).unwrap();
        assert_eq!(s.get(ids::SIDETONE).unwrap(), Value::Bool(false));
        assert_eq!(s.get(ids::SIDETONE_LEVEL), Err(Error::Unsupported));
        // EQ bands are write-only: reading one asks nothing of the headset.
        assert_eq!(s.get(ids::EQ_BANDS[3]), Err(Error::Unsupported));
        assert!(s.set(ids::EQ_BANDS[3], Value::Int(47)).is_err(), "off-step");
        s.set(ids::EQ_BANDS[3], Value::Int(45)).unwrap();
    }

    #[test]
    fn cloud_iii_s_pushes() {
        let mut ep = open(MockTransport::new(hid(0x06BE, 0x01C0, 1)));
        // Charging push (type 10), then battery push (type 1).
        assert!(ep.on_input(&[0x0D, 0, 0, 0, 0x0A, 0x01]).is_empty());
        match &ep.on_input(&[0x0D, 0, 0, 0, 0x01, 0x40])[..] {
            [DeviceEvent::Battery { reading, .. }] => {
                assert_eq!(
                    (reading.percent, reading.charge),
                    (64, ChargeState::Charging)
                );
            }
            other => panic!("unexpected {other:?}"),
        }
        // A 0xFF battery push is not a reading.
        assert!(ep.on_input(&[0x0D, 0, 0, 0, 0x01, 0xFF]).is_empty());
        // Link pushes (type 12): 0 = headset off, 1 = on again.
        assert!(matches!(
            &ep.on_input(&[0x0D, 0, 0, 0, 0x0C, 0x00])[..],
            [DeviceEvent::Connection {
                state: Connection::Asleep,
                ..
            }]
        ));
        assert_eq!(ep.devices()[0].connection(), Connection::Asleep);
        assert!(matches!(
            &ep.on_input(&[0x0D, 0, 0, 0, 0x0C, 0x01])[..],
            [DeviceEvent::Connection {
                state: Connection::Connected,
                ..
            }]
        ));
    }
}

#[cfg(test)]
mod fixture_tests {
    use super::*;
    use om_hid::MockTransport;

    #[test]
    fn replays_captured_cloud_iii_s_read() {
        let text = include_str!("../../../tests/fixtures/hyperx/cloud-iii-s-06be-read.txt");
        let info = HidInfo {
            vid: 0x03F0,
            pid: 0x06BE,
            usage_page: 0x01C0,
            usage: 1,
            ..Default::default()
        };
        let mut m = MockTransport::new(info);
        for line in text.lines() {
            let Some((dir @ ("->" | "<-"), hex)) = line.split_once(' ') else {
                continue;
            };
            let mut bytes: Vec<u8> = hex
                .split_whitespace()
                .map(|b| u8::from_str_radix(b, 16).unwrap())
                .collect();
            bytes.resize(64, 0);
            m = match dir {
                "->" => m.expect(&bytes),
                "<-" => m.reply(&bytes),
                _ => m,
            };
        }
        let mut ep = HYPERX.open(Box::new(m), &mut crate::no_siblings).unwrap();
        let mut devs = ep.devices();
        let r = devs[0].battery().unwrap().read().unwrap();
        assert_eq!(
            (r.percent, r.charge, r.millivolts),
            (31, ChargeState::Discharging, Some(3765))
        );
    }
}
