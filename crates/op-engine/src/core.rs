//! The engine's logic without threads: endpoints, state store, poll schedule,
//! backoff and commands. The worker loop (`worker.rs`) drives it; tests drive
//! it directly with mock transports and an explicit clock.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use op_core::{Connection, Device, DeviceKey, DpiStage, DpiState, Error, Result, SettingId, Value};
use op_devices::{DeviceEvent, Endpoint, driver_for, find_sibling};
use op_hid::{HidInfo, Transport};

use crate::config::{Cache, CachedDevice, Config, kind_from_str, kind_to_str};
use crate::state::{DeviceState, DpiInfo, SettingState, Snapshot};

/// Backoff for sleeping devices: 60 s, then 2 min, then 5 min.
const ASLEEP_BACKOFF: [Duration; 3] = [
    Duration::from_secs(60),
    Duration::from_secs(120),
    Duration::from_secs(300),
];
/// Deadline used when nothing is scheduled.
pub(crate) const IDLE: Duration = Duration::from_secs(3600);

/// Lists and opens HID interfaces (hidapi in production, mocks in tests).
pub trait Backend {
    fn enumerate(&mut self) -> Result<Vec<HidInfo>>;
    fn open(&mut self, info: &HidInfo) -> Result<Box<dyn Transport>>;
}

/// Starts and stops the per-endpoint input readers.
pub trait Readers {
    /// Forward input reports from these interfaces, tagged with `endpoint`.
    fn start(&mut self, endpoint: usize, interfaces: &[HidInfo]);
    fn stop(&mut self, endpoint: usize);
}

struct Entry {
    id: usize,
    /// Primary interface path (identity of the endpoint).
    path: String,
    ep: Box<dyn Endpoint>,
}

struct Tracked {
    endpoint: usize,
    state: DeviceState,
    next_poll: Instant,
    /// Consecutive "asleep" polls.
    asleep_polls: usize,
    /// DPI and settings should be read again at the next successful poll
    /// (the device woke up, or a refresh was asked for).
    controls_stale: bool,
}

/// Reads DPI and every setting value. A value that fails to read stays `None`.
fn read_controls(d: &mut dyn Device) -> (Option<DpiInfo>, Vec<SettingState>) {
    let dpi = d.dpi().and_then(|dpi| {
        let caps = dpi.caps();
        let current = dpi.get().ok()?.current()?;
        Some(DpiInfo { current, caps })
    });
    let settings = match d.settings() {
        Some(s) => {
            let descs = s.describe().to_vec();
            descs
                .into_iter()
                .map(|desc| SettingState {
                    desc,
                    value: s.get(desc.id).ok(),
                })
                .collect()
        }
        None => Vec::new(),
    };
    (dpi, settings)
}

pub struct Core {
    backend: Box<dyn Backend>,
    readers: Box<dyn Readers>,
    config: Config,
    entries: Vec<Entry>,
    next_id: usize,
    devices: BTreeMap<DeviceKey, Tracked>,
    generation: u64,
    dirty: bool,
    cache: Cache,
    cache_path: Option<PathBuf>,
    /// Matching interfaces that could not be opened in the last rescan.
    failed_opens: usize,
}

impl std::fmt::Debug for Core {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Core")
            .field("endpoints", &self.entries.len())
            .field("devices", &self.devices.len())
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

impl Core {
    pub fn new(
        backend: Box<dyn Backend>,
        readers: Box<dyn Readers>,
        config: Config,
        cache_path: Option<PathBuf>,
    ) -> Self {
        let cache = cache_path.as_deref().map(Cache::load).unwrap_or_default();
        Self {
            backend,
            readers,
            config,
            entries: Vec::new(),
            next_id: 1,
            devices: BTreeMap::new(),
            generation: 0,
            dirty: true,
            cache,
            cache_path,
            failed_opens: 0,
        }
    }

    /// True if the last rescan skipped a supported interface that failed to
    /// open (often just not ready yet, right after it was plugged in).
    pub fn wants_retry(&self) -> bool {
        self.failed_opens > 0
    }

    /// Re-enumerates: drops endpoints whose interface is gone, opens new ones.
    pub fn rescan(&mut self, now: Instant) -> Result<()> {
        let list = self.backend.enumerate()?;
        self.failed_opens = 0;
        let trace = op_devices::trace_engine();

        let gone: Vec<usize> = self
            .entries
            .iter()
            .filter(|e| !list.iter().any(|i| i.path == e.path))
            .map(|e| e.id)
            .collect();
        for id in gone {
            self.drop_endpoint(id);
        }

        for info in &list {
            if self.entries.iter().any(|e| e.path == info.path) {
                continue;
            }
            let Some(driver) = driver_for(info) else {
                continue;
            };
            let t = match self.backend.open(info) {
                Ok(t) => t,
                Err(e) => {
                    // Not ready yet, or held exclusively: the worker retries.
                    if trace {
                        eprintln!(
                            "engine: open {:04X}:{:04X} {:04X}:{:04X} failed: {e}",
                            info.vid, info.pid, info.usage_page, info.usage
                        );
                    }
                    self.failed_opens += 1;
                    continue;
                }
            };
            let mut opened = vec![info.clone()];
            let backend = &mut self.backend;
            let mut siblings = |page: u16, usage: u16| -> Option<Box<dyn Transport>> {
                let s = find_sibling(&list, info, page, usage)?;
                let t = backend.open(s).ok()?;
                opened.push(s.clone());
                Some(t)
            };
            let ep = match driver.open(t, &mut siblings) {
                Ok(ep) => ep,
                Err(e) => {
                    if trace {
                        eprintln!(
                            "engine: {} on {:04X}:{:04X} not ready: {e}",
                            driver.name(),
                            info.vid,
                            info.pid
                        );
                    }
                    self.failed_opens += 1;
                    continue;
                }
            };
            if trace {
                eprintln!(
                    "engine: opened {} on {:04X}:{:04X} {:04X}:{:04X} ({} collections)",
                    driver.name(),
                    info.vid,
                    info.pid,
                    info.usage_page,
                    info.usage,
                    opened.len()
                );
            }
            let id = self.next_id;
            self.next_id += 1;
            self.readers.start(id, &opened);
            self.entries.push(Entry {
                id,
                path: info.path.clone(),
                ep,
            });
            self.sync_devices(id, now);
        }
        Ok(())
    }

    fn drop_endpoint(&mut self, id: usize) {
        self.readers.stop(id);
        self.entries.retain(|e| e.id != id);
        let before = self.devices.len();
        self.devices.retain(|_, t| t.endpoint != id);
        if self.devices.len() != before {
            self.dirty = true;
        }
    }

    /// Reads the endpoint's device list into the state store.
    fn sync_devices(&mut self, id: usize, now: Instant) {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) else {
            return;
        };
        let mut seen = Vec::new();
        for d in entry.ep.devices() {
            let info = d.info().clone();
            let connection = d.connection();
            let has_battery = d.battery().is_some();
            let (name, kind) = if connection == Connection::Connected {
                // Remember real names for next time the device is asleep at startup.
                let cached = CachedDevice {
                    name: info.name.clone(),
                    kind: kind_to_str(info.kind).into(),
                };
                if self.cache.devices.get(info.key.as_str()) != Some(&cached) {
                    self.cache.devices.insert(info.key.to_string(), cached);
                    if let Some(p) = &self.cache_path {
                        let _ = self.cache.save(p);
                    }
                }
                (info.name.clone(), info.kind)
            } else {
                match self.cache.devices.get(info.key.as_str()) {
                    Some(c) => (c.name.clone(), kind_from_str(&c.kind)),
                    None => (info.name.clone(), info.kind),
                }
            };
            seen.push(info.key.clone());
            let t = self
                .devices
                .entry(info.key.clone())
                .or_insert_with(|| Tracked {
                    endpoint: id,
                    state: DeviceState {
                        key: info.key.clone(),
                        name: name.clone(),
                        vendor: info.vendor,
                        kind,
                        support: info.support,
                        connection,
                        battery: None,
                        error: None,
                        has_battery,
                        dpi: None,
                        settings: Vec::new(),
                    },
                    next_poll: now,
                    asleep_polls: 0,
                    controls_stale: true,
                });
            let mut new = DeviceState {
                name,
                kind,
                vendor: info.vendor,
                support: info.support,
                connection,
                has_battery,
                ..t.state.clone()
            };
            if connection == Connection::Connected {
                (new.dpi, new.settings) = read_controls(d);
                t.controls_stale = false;
            }
            if new != t.state {
                t.state = new;
                self.dirty = true;
            }
            t.endpoint = id;
            if connection == Connection::Connected {
                t.next_poll = now;
                t.asleep_polls = 0;
            }
        }
        let before = self.devices.len();
        self.devices
            .retain(|k, t| t.endpoint != id || seen.contains(k));
        if self.devices.len() != before {
            self.dirty = true;
        }
    }

    /// Polls every device whose time has come.
    pub fn poll_due(&mut self, now: Instant) {
        let interval = self.config.poll_interval();
        for entry in &mut self.entries {
            for d in entry.ep.devices() {
                let key = d.info().key.clone();
                let Some(t) = self.devices.get_mut(&key) else {
                    continue;
                };
                if t.next_poll > now {
                    continue;
                }
                let mut new = t.state.clone();
                match d.battery().map(|b| b.read()) {
                    Some(Ok(r)) => {
                        new.battery = Some(r);
                        new.error = None;
                        t.asleep_polls = 0;
                        t.next_poll = now + interval;
                        if t.controls_stale {
                            (new.dpi, new.settings) = read_controls(d);
                            t.controls_stale = false;
                        }
                    }
                    Some(Err(Error::Asleep)) => {
                        t.next_poll =
                            now + ASLEEP_BACKOFF[t.asleep_polls.min(ASLEEP_BACKOFF.len() - 1)];
                        t.asleep_polls += 1;
                    }
                    Some(Err(e)) => {
                        new.error = Some(e.to_string());
                        t.next_poll = now + interval;
                    }
                    None => {
                        // No battery to ask: wait for a connection event instead.
                        t.next_poll = now
                            + if d.connection() == Connection::Connected {
                                interval
                            } else {
                                IDLE
                            };
                    }
                }
                new.connection = d.connection();
                if new != t.state {
                    t.state = new;
                    self.dirty = true;
                }
            }
        }
    }

    /// Handles one input report from an endpoint's reader.
    pub fn input(&mut self, endpoint: usize, report: &[u8], now: Instant) {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == endpoint) else {
            return;
        };
        let events = entry.ep.on_input(report);
        let interval = self.config.poll_interval();
        for ev in events {
            match ev {
                DeviceEvent::Battery { key, reading } => {
                    if let Some(t) = self.devices.get_mut(&key) {
                        let new = DeviceState {
                            battery: Some(reading),
                            error: None,
                            connection: Connection::Connected,
                            ..t.state.clone()
                        };
                        t.asleep_polls = 0;
                        t.next_poll = now + interval;
                        if new != t.state {
                            t.state = new;
                            self.dirty = true;
                        }
                    }
                }
                DeviceEvent::Connection { key, state } => {
                    if let Some(t) = self.devices.get_mut(&key) {
                        if state == Connection::Connected {
                            // Woke up: read it now (and its settings) and forget the backoff.
                            t.asleep_polls = 0;
                            t.next_poll = now;
                            t.controls_stale = true;
                        }
                        if t.state.connection != state {
                            t.state.connection = state;
                            self.dirty = true;
                        }
                    }
                }
                DeviceEvent::DevicesChanged => self.sync_devices(endpoint, now),
            }
        }
    }

    /// Asks every device again now.
    pub fn refresh(&mut self, now: Instant) {
        for t in self.devices.values_mut() {
            t.next_poll = now;
            t.controls_stale = true;
        }
        self.poll_due(now);
    }

    pub fn get(&mut self, key: &DeviceKey, id: SettingId) -> Result<Value> {
        let d = self.device_mut(key)?;
        d.settings().ok_or(Error::Unsupported)?.get(id)
    }

    /// Writes a setting, reads it back, and fails if the device disagrees.
    pub fn set(&mut self, key: &DeviceKey, id: SettingId, value: Value) -> Result<Value> {
        let d = self.device_mut(key)?;
        let s = d.settings().ok_or(Error::Unsupported)?;
        let desc = *s.find(id).ok_or(Error::Unsupported)?;
        desc.validate(value)?;
        s.set(id, value)?;
        if desc.write_only {
            return Ok(value);
        }
        let back = s.get(id)?;
        self.reload_controls(key);
        if back != value {
            return Err(Error::Protocol(format!(
                "{id}: wrote {value:?}, device reports {back:?}"
            )));
        }
        Ok(back)
    }

    /// Sets the current DPI (validated against the sensor, read back by the driver).
    pub fn set_dpi(&mut self, key: &DeviceKey, stage: DpiStage) -> Result<DpiStage> {
        let d = self.device_mut(key)?;
        let dpi = d.dpi().ok_or(Error::Unsupported)?;
        dpi.set(&DpiState {
            stages: vec![stage],
            active: 0,
        })?;
        let back = dpi.get()?.current().ok_or(Error::Unsupported)?;
        self.reload_controls(key);
        Ok(back)
    }

    /// Re-reads one device's DPI and settings into the state store.
    fn reload_controls(&mut self, key: &DeviceKey) {
        let Ok(d) = self.device_mut(key) else { return };
        let (dpi, settings) = read_controls(d);
        if let Some(t) = self.devices.get_mut(key)
            && (t.state.dpi != dpi || t.state.settings != settings)
        {
            t.state.dpi = dpi;
            t.state.settings = settings;
            self.dirty = true;
        }
    }

    fn device_mut(&mut self, key: &DeviceKey) -> Result<&mut dyn op_core::Device> {
        let endpoint = self.devices.get(key).ok_or(Error::Disconnected)?.endpoint;
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.id == endpoint)
            .ok_or(Error::Disconnected)?;
        entry
            .ep
            .devices()
            .into_iter()
            .find(|d| &d.info().key == key)
            .ok_or(Error::Disconnected)
    }

    /// The earliest moment something is scheduled.
    pub fn next_deadline(&self, now: Instant) -> Instant {
        self.devices
            .values()
            .map(|t| t.next_poll)
            .min()
            .unwrap_or(now + IDLE)
    }

    /// A new snapshot if anything changed since the last call.
    pub fn take_snapshot(&mut self) -> Option<Arc<Snapshot>> {
        if !self.dirty {
            return None;
        }
        self.dirty = false;
        self.generation += 1;
        Some(Arc::new(self.snapshot()))
    }

    /// The current state (does not bump the generation).
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            generation: self.generation,
            devices: self.devices.values().map(|t| t.state.clone()).collect(),
        }
    }

    /// Stops every reader (shutdown).
    pub fn stop_all(&mut self) {
        for e in &self.entries {
            self.readers.stop(e.id);
        }
    }
}

#[cfg(test)]
mod tests;
