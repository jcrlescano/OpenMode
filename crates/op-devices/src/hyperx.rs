//! HyperX headsets, driven entirely by `op_protocols::hyperx::HyperxSpec`.
//! Adding a sibling headset is one spec there; nothing changes here.

use std::time::{Duration, Instant};

use op_core::{
    Battery, Connection, Device, DeviceInfo, DeviceKey, DeviceKind, Error, Reading, Result, Support,
};
use op_hid::{HidInfo, Transport};
use op_protocols::hyperx::{self, HyperxSpec, Query};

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
    last_charging: Option<u8>,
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
            last_charging: None,
        }
    }

    pub fn spec(&self) -> &'static HyperxSpec {
        self.spec
    }

    /// Sends `q` and waits for its reply value.
    fn query(&mut self, q: &Query) -> Result<u8> {
        let out = hyperx::padded(self.spec, q.request);
        if crate::trace_enabled() {
            eprintln!("-> {}", op_hid::hex(&out));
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
                eprintln!("<- {}", op_hid::hex(&buf[..n]));
            }
            if n > 0
                && let Some(v) = q.value(&buf[..n])
            {
                return Ok(v);
            }
        }
    }
}

impl Battery for HyperxDevice {
    fn read(&mut self) -> Result<Reading> {
        let spec = self.spec;
        let battery = spec.battery.ok_or(Error::Unsupported)?;
        if let Some(link) = spec.link {
            if self.query(&link)? == 0 {
                self.connection = Connection::Asleep;
                return Err(Error::Asleep);
            }
        }
        let pct = match self.query(&battery) {
            Ok(v) => v,
            Err(Error::Timeout) if spec.link.is_none() => {
                // No link query: silence most likely means the headset is off.
                self.connection = Connection::Asleep;
                return Err(Error::Asleep);
            }
            Err(e) => return Err(e),
        };
        self.connection = Connection::Connected;
        if let Some(c) = spec.charging {
            self.last_charging = self.query(&c).ok();
        }
        Ok(hyperx::reading(pct, self.last_charging))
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
        if let Some(c) = d.spec.charging.and_then(|q| q.value(report)) {
            d.last_charging = Some(c);
        }
        match d.spec.battery.and_then(|q| q.value(report)) {
            Some(pct) => {
                d.connection = Connection::Connected;
                vec![DeviceEvent::Battery {
                    key: d.info.key.clone(),
                    reading: hyperx::reading(pct, d.last_charging),
                }]
            }
            None => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use op_core::ChargeState;
    use op_hid::MockTransport;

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

    #[test]
    fn cloud_iii_s_lists_without_battery() {
        let mut ep = open(MockTransport::new(hid(0x06BE, 0xFF13, 1)));
        let mut devs = ep.devices();
        assert_eq!(devs[0].info().name, "HyperX Cloud III S Wireless");
        assert!(devs[0].battery().is_none());
    }
}
