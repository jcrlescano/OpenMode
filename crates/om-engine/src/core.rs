//! The engine's logic without threads: endpoints, state store, poll schedule,
//! backoff and commands. The worker loop (`worker.rs`) drives it; tests drive
//! it directly with mock transports and an explicit clock.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use om_core::{
    ButtonAction, Connection, Desktop, Device, DeviceKey, DpiStage, DpiState, Error, Result,
    SettingId, Value,
};
use om_devices::{DeviceEvent, Endpoint, driver_for, find_sibling};
use om_hid::{HidInfo, Transport};

use crate::bindings::{Binding, DeviceSetup, DpiAction, InputSink, parse_keys};
use crate::config::{Cache, CachedDevice, Config, kind_from_str, kind_to_str};
use crate::pointer::{PointerBackend, PointerSettings, valid_speed};
use crate::profiles::{DeviceProfile, PointerEntry, Profile, ProfileValue};
use crate::state::{
    ActiveProfile, ButtonsInfo, DeviceState, DisplayInfo, DpiInfo, SettingState, Snapshot,
    StagesInfo,
};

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
    /// The device just connected: apply the active profile once its controls
    /// have been read.
    apply_on_read: bool,
}

/// What OpenMode last sent to a device's write-only settings, by setting id.
type Sent = BTreeMap<String, ProfileValue>;

/// Reads DPI, every setting value and the buttons. A value that fails to read
/// stays `None`. Write-only settings aren't asked for: they take what `sent`
/// remembers.
fn read_controls(
    d: &mut dyn Device,
    sent: Option<&Sent>,
) -> (Option<DpiInfo>, Vec<SettingState>, Option<ButtonsInfo>) {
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
                    value: if desc.write_only {
                        sent.and_then(|m| m.get(desc.id.as_str()))
                            .map(|v| Value::from(*v))
                            .filter(|v| desc.validate(*v).is_ok())
                    } else {
                        s.get(desc.id).ok()
                    },
                })
                .collect()
        }
        None => Vec::new(),
    };
    let buttons = d.buttons().and_then(|b| {
        Some(ButtonsInfo {
            controls: b.controls().ok()?,
            actions: b.actions().ok()?,
        })
    });
    (dpi, settings, buttons)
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
    /// The profile picked by hand (tray, window), if any.
    base: Option<Profile>,
    /// The profile an app rule switched to; wins over `base` while set.
    rule: Option<Profile>,
    /// What the rule profile replaced, by device: put back when the rule ends
    /// (where `base` doesn't say otherwise).
    restore: BTreeMap<String, DeviceProfile>,
    /// Devices whose controls were just read after connecting.
    to_apply: Vec<DeviceKey>,
    /// Diverted buttons and DPI stages running, by device.
    runs: BTreeMap<DeviceKey, ActionRun>,
    /// Where keys for diverted buttons go (`SendInput` in production).
    input: Box<dyn InputSink>,
    /// Devices whose buttons we changed (given back on exit).
    button_users: std::collections::BTreeSet<DeviceKey>,
    /// Lists monitors (Windows in production, a mock in tests); `None`: no monitors.
    displays: Option<Box<dyn om_display::DisplayBackend>>,
    /// The active monitors, by key. Not HID: no endpoint, no polling.
    monitors: BTreeMap<DeviceKey, DeviceState>,
    /// Reads and sets Windows' pointer speed and precision; `None`: left alone.
    pointer: Option<Box<dyn PointerBackend>>,
    /// Windows' pointer settings as last read.
    pointer_now: Option<PointerSettings>,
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
            base: None,
            rule: None,
            restore: BTreeMap::new(),
            to_apply: Vec::new(),
            runs: BTreeMap::new(),
            input: Box::new(crate::bindings::NoInput),
            button_users: std::collections::BTreeSet::new(),
            displays: None,
            monitors: BTreeMap::new(),
            pointer: None,
            pointer_now: None,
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
        let trace = om_devices::trace_engine();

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
            let saved_setup = self
                .cache
                .setups
                .get(info.key.as_str())
                .cloned()
                .unwrap_or_default();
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
                        stages: None,
                        buttons: None,
                        setup: saved_setup,
                        display: None,
                    },
                    next_poll: now,
                    asleep_polls: 0,
                    controls_stale: true,
                    apply_on_read: true,
                });
            if connection == Connection::Connected && t.state.connection != Connection::Connected {
                t.apply_on_read = true;
            }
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
                (new.dpi, new.settings, new.buttons) =
                    read_controls(d, self.cache.sent.get(info.key.as_str()));
                t.controls_stale = false;
                if std::mem::take(&mut t.apply_on_read) {
                    self.to_apply.push(info.key.clone());
                }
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
                        if t.state.connection != Connection::Connected {
                            // Answered after sleeping: re-read controls, re-apply the profile.
                            t.controls_stale = true;
                            t.apply_on_read = true;
                        }
                        new.battery = Some(r);
                        new.error = None;
                        t.asleep_polls = 0;
                        t.next_poll = now + interval;
                        if t.controls_stale {
                            (new.dpi, new.settings, new.buttons) =
                                read_controls(d, self.cache.sent.get(key.as_str()));
                            t.controls_stale = false;
                            if std::mem::take(&mut t.apply_on_read) {
                                self.to_apply.push(key.clone());
                            }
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
                        let woke = t.state.connection != Connection::Connected;
                        let new = DeviceState {
                            battery: Some(reading),
                            error: None,
                            connection: Connection::Connected,
                            ..t.state.clone()
                        };
                        t.asleep_polls = 0;
                        t.next_poll = now + interval;
                        if woke {
                            // A report from a device we thought was off: read
                            // its controls now and re-apply the profile.
                            t.controls_stale = true;
                            t.apply_on_read = true;
                            t.next_poll = now;
                        }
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
                            if t.state.connection != Connection::Connected {
                                // Host settings are lost when a mouse is switched off.
                                t.apply_on_read = true;
                            }
                        }
                        if t.state.connection != state {
                            t.state.connection = state;
                            self.dirty = true;
                        }
                    }
                }
                DeviceEvent::DevicesChanged => self.sync_devices(endpoint, now),
                DeviceEvent::Buttons { key, held } => self.on_buttons(&key, &held),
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
        self.rescan_displays();
        self.read_pointer();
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
            // Nothing to read back: remember what was sent instead.
            self.remember_sent(key, id, value);
            return Ok(value);
        }
        let back = s.get(id)?;
        self.reload_controls(key);
        if id == om_core::ids::HOST_MODE {
            // Buttons need host mode: start them now, or give them back.
            let _ = self.configure_buttons(key);
        }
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
        // Picking a stage value by hand moves the stage marker too.
        if let Some(s) = self.runs.get_mut(key)
            && let Some(i) = s.stages.iter().position(|&v| v == back.x)
        {
            s.index = i;
            self.sync_stages(key);
        }
        Ok(back)
    }

    /// The profile in force: an app rule's, else the one picked by hand.
    fn active(&self) -> Option<&Profile> {
        self.rule.as_ref().or(self.base.as_ref())
    }

    /// Sets the hand-picked profile (`by_rule == false`) or the app-rule
    /// profile (`by_rule == true`; `None` ends the rule), and applies the
    /// result to every connected device. Returns one message per write that
    /// failed; devices that are away get it when they connect.
    ///
    /// No profile at all leaves the devices as they are: buttons and stages
    /// are the device's own settings (set on its page), like its DPI.
    pub fn apply_profile(&mut self, profile: Option<Profile>, by_rule: bool) -> Vec<String> {
        let target = if by_rule {
            match profile {
                Some(p) => {
                    // Remember what the rule replaces (the first rule's view of
                    // things, if rules follow each other).
                    for (key, t) in &self.devices {
                        let Some(dp) = profile_entry(&p, key, &t.state.name) else {
                            continue;
                        };
                        let before = current_values(&t.state, dp);
                        let r = self.restore.entry(key.as_str().to_owned()).or_default();
                        if r.dpi.is_none() {
                            r.dpi = before.dpi;
                        }
                        for (id, v) in before.settings {
                            r.settings.entry(id).or_insert(v);
                        }
                        if dp.bindings().is_some() && r.buttons.is_none() {
                            r.buttons = Some(t.state.setup.buttons.clone());
                        }
                        if !dp.dpi_stages.is_empty() && r.dpi_stages.is_empty() {
                            r.dpi_stages.clone_from(&t.state.setup.dpi_stages);
                        }
                    }
                    self.rule = Some(p);
                    self.rule.clone()
                }
                None => {
                    self.rule.take();
                    // Back to the hand-picked profile, and put back whatever
                    // the rule changed that it doesn't cover.
                    let mut back = Profile {
                        devices: std::mem::take(&mut self.restore),
                        ..Profile::default()
                    };
                    if let Some(b) = &self.base {
                        for (key, t) in &self.devices {
                            let Some(dp) = profile_entry(b, key, &t.state.name) else {
                                continue;
                            };
                            let r = back.devices.entry(key.as_str().to_owned()).or_default();
                            if dp.dpi.is_some() {
                                r.dpi = dp.dpi;
                            }
                            r.settings.extend(dp.settings.clone());
                            if !dp.dpi_stages.is_empty() {
                                r.dpi_stages.clone_from(&dp.dpi_stages);
                            }
                            if let Some(b) = dp.bindings() {
                                r.buttons = Some(b);
                            }
                        }
                    }
                    Some(back)
                }
            }
        } else {
            self.base = profile;
            self.active().cloned()
        };
        self.dirty = true;
        let mut errors = Vec::new();
        if let Some(target) = target {
            let keys: Vec<DeviceKey> = self.devices.keys().cloned().collect();
            for k in &keys {
                errors.extend(self.apply_to(k, &target));
            }
        }
        // Monitors last: from the active profile (rule, then hand-picked);
        // with no profile at all, back to Windows' layout. The same for
        // Windows' pointer settings.
        errors.extend(self.apply_desktops());
        errors.extend(self.apply_pointer());
        errors
    }

    /// Applies the active profile to devices that just connected, and their
    /// own button setup (from cache.toml) either way.
    pub fn apply_pending(&mut self) {
        if self.to_apply.is_empty() {
            return;
        }
        let keys = std::mem::take(&mut self.to_apply);
        // First what OpenMode last sent (the EQ), then the profile on top.
        for k in &keys {
            self.resend(k);
        }
        let p = self.active().cloned();
        for k in keys {
            // Failures show up as the device's state; nothing to report to.
            match &p {
                Some(p) => {
                    let _ = self.apply_to(&k, p);
                }
                None => {
                    let _ = self.configure_buttons(&k);
                }
            }
        }
    }

    /// Writes what `p` sets for `key` and the device doesn't have yet; takes
    /// its buttons and stages as the device's setup.
    fn apply_to(&mut self, key: &DeviceKey, p: &Profile) -> Vec<String> {
        let Some(t) = self.devices.get(key) else {
            return Vec::new();
        };
        if t.state.connection != Connection::Connected {
            return Vec::new();
        }
        let dp = profile_entry(p, key, &t.state.name).cloned();
        let writes = dp.as_ref().map(|dp| plan(&t.state, dp)).unwrap_or_default();
        let mut errors = Vec::new();
        for w in writes {
            let r = match w {
                Write::Setting(id, v) => self.set(key, id, v).map(|_| ()),
                Write::Dpi(x) => self.set_dpi(key, DpiStage { x, y: x }).map(|_| ()),
            };
            if let Err(e) = r {
                errors.push(format!("{}: {e}", t_name(&self.devices, key)));
            }
        }
        if let Some(dp) = &dp
            && let Some(t) = self.devices.get(key)
        {
            let mut setup = t.state.setup.clone();
            if let Some(b) = dp.bindings() {
                setup.buttons = b;
            }
            if !dp.dpi_stages.is_empty() {
                setup.dpi_stages.clone_from(&dp.dpi_stages);
            }
            self.store_setup(key, setup);
        }
        // After host mode is on: remaps and diverted buttons need it.
        if let Err(e) = self.configure_buttons(key) {
            errors.push(format!("{} buttons: {e}", t_name(&self.devices, key)));
        }
        errors
    }

    /// The device is in host mode, or has no host/onboard switch at all.
    fn host_mode_on(&self, key: &DeviceKey) -> bool {
        self.devices.get(key).is_some_and(|t| {
            t.state
                .settings
                .iter()
                .find(|s| s.desc.id == om_core::ids::HOST_MODE)
                .is_none_or(|s| s.value == Some(Value::Bool(true)))
        })
    }

    /// Keeps `key`'s setup in its published state and in cache.toml.
    fn store_setup(&mut self, key: &DeviceKey, setup: DeviceSetup) {
        let Some(t) = self.devices.get_mut(key) else {
            return;
        };
        if t.state.setup == setup {
            return;
        }
        t.state.setup = setup.clone();
        self.dirty = true;
        if setup.is_empty() {
            self.cache.setups.remove(key.as_str());
        } else {
            self.cache.setups.insert(key.to_string(), setup);
        }
        if let Some(p) = &self.cache_path {
            let _ = self.cache.save(p);
        }
    }

    /// Sets what one button does, from the device page. Needs host mode on a
    /// mouse that has the switch. Takes effect at once and is kept in
    /// cache.toml; a profile keeps it with Save current settings.
    pub fn set_button(&mut self, key: &DeviceKey, id: u16, binding: Binding) -> Result<()> {
        let binding = match binding {
            Binding::Keys(k) => {
                Binding::Keys(crate::bindings::canonical_keys(&k).map_err(Error::InvalidValue)?)
            }
            Binding::Dpi(DpiAction::Shift(v)) => {
                let v = self
                    .devices
                    .get(key)
                    .and_then(|t| t.state.dpi.as_ref())
                    .map_or(v, |i| i.caps.nearest(v));
                Binding::Dpi(DpiAction::Shift(v))
            }
            b => b,
        };
        let t = self.devices.get(key).ok_or(Error::Disconnected)?;
        let controls = t.state.buttons.as_ref().ok_or(Error::Unsupported)?;
        if !controls.controls.iter().any(|c| c.id == id) {
            return Err(Error::InvalidValue(format!("no button {id} on this mouse")));
        }
        if !self.host_mode_on(key) {
            return Err(Error::InvalidValue(
                "switch the mouse to host mode first: in onboard mode it uses the buttons stored in its own memory".into(),
            ));
        }
        let old = t.state.setup.clone();
        let mut new = old.clone();
        new.set(id, binding);
        self.change_setup(key, old, new)
    }

    /// Every button back to its default.
    pub fn reset_buttons(&mut self, key: &DeviceKey) -> Result<()> {
        let old = self
            .devices
            .get(key)
            .ok_or(Error::Disconnected)?
            .state
            .setup
            .clone();
        let new = DeviceSetup {
            buttons: Default::default(),
            ..old.clone()
        };
        self.change_setup(key, old, new)
    }

    /// Sets the DPI stages (each snapped to a value the sensor takes).
    pub fn set_stages(&mut self, key: &DeviceKey, list: Vec<u32>) -> Result<()> {
        let t = self.devices.get(key).ok_or(Error::Disconnected)?;
        let info = t.state.dpi.as_ref().ok_or(Error::Unsupported)?;
        if list.len() > MAX_STAGES {
            return Err(Error::InvalidValue(format!(
                "at most {MAX_STAGES} DPI stages"
            )));
        }
        let list: Vec<u32> = list.into_iter().map(|v| info.caps.nearest(v)).collect();
        let old = t.state.setup.clone();
        let new = DeviceSetup {
            dpi_stages: list,
            ..old.clone()
        };
        self.change_setup(key, old, new)
    }

    /// Stores `new` and makes the mouse follow it; on failure puts `old` back.
    fn change_setup(&mut self, key: &DeviceKey, old: DeviceSetup, new: DeviceSetup) -> Result<()> {
        self.store_setup(key, new);
        if let Err(e) = self.configure_buttons(key) {
            self.store_setup(key, old);
            let _ = self.configure_buttons(key);
            return Err(e);
        }
        Ok(())
    }

    /// Makes `key`'s buttons do what its setup says: remaps and "off" in the
    /// mouse, everything else diverted to the app (one 0x8110 mapping for
    /// all of it). Starts, changes or stops the action run to match. Nothing
    /// set (or onboard mode) -> every button back to normal, which also
    /// repairs what a crash left behind.
    fn configure_buttons(&mut self, key: &DeviceKey) -> Result<()> {
        let host = self.host_mode_on(key);
        let Some(t) = self.devices.get(key) else {
            return Ok(());
        };
        if t.state.connection != Connection::Connected {
            return Ok(());
        }
        let setup = t.state.setup.clone();
        let want = if host {
            device_actions(&setup)
        } else {
            Vec::new()
        };
        if want.is_empty() {
            self.stop_run(key);
            self.release_buttons(key);
            self.sync_stages(key);
            return Ok(());
        }
        let applied = {
            let d = self.device_mut(key)?;
            let b = d.buttons().ok_or(Error::Unsupported)?;
            b.apply(&want)
        };
        self.button_users.insert(key.clone());
        self.mark_buttons(key, true);
        self.reload_buttons(key);
        if let Err(e) = applied {
            // Don't leave half of it in place.
            self.stop_run(key);
            self.release_buttons(key);
            self.sync_stages(key);
            return Err(e);
        }
        let bindings: Vec<(u16, Binding)> = setup
            .bindings()
            .into_iter()
            .filter(|(_, b)| b.by_app())
            .collect();
        // Continue from the current DPI if it is one of the stages.
        let current = self
            .devices
            .get(key)
            .and_then(|t| t.state.dpi.as_ref())
            .map(|i| i.current.x);
        let index = current
            .and_then(|c| setup.dpi_stages.iter().position(|&s| s == c))
            .unwrap_or(0);
        self.stop_run(key);
        self.runs.insert(
            key.clone(),
            ActionRun {
                bindings,
                stages: setup.dpi_stages.clone(),
                index,
                held: Vec::new(),
                shift_back: None,
            },
        );
        self.sync_stages(key);
        Ok(())
    }

    /// Ends `key`'s action run, letting go of any key still held.
    fn stop_run(&mut self, key: &DeviceKey) {
        if let Some(mut run) = self.runs.remove(key) {
            for e in run.events(&[], None) {
                if let Effect::Keys(vks, false) = e {
                    self.input.keys(&vks, false);
                }
            }
        }
    }

    /// Every button back to its own function (writes only what differs) and
    /// the spy off if we started it. Also repairs what a crash left behind.
    /// Best effort: a device that is away gets repaired when it connects.
    ///
    /// Only buttons OpenMode changed (this run, or a run that crashed, see
    /// `Cache::buttons_changed`) are reset, so another app's remaps are left
    /// alone. The one exception, kept from M8: a 0x8110 button left *off*
    /// (by a killed `om spy`) gets its click back.
    fn release_buttons(&mut self, key: &DeviceKey) {
        let ours =
            self.button_users.remove(key) | self.cache.buttons_changed.contains(key.as_str());
        let Ok(d) = self.device_mut(key) else { return };
        let given_back = if ours {
            d.buttons().is_some_and(|b| b.apply(&[]).is_ok())
        } else {
            if let Some(spy) = d.button_spy()
                && let (Ok(count), Ok(m)) = (spy.button_count(), spy.button_mapping())
                && m.contains(&0)
            {
                let _ = spy.set_button_mapping(&om_core::normal_mapping(count));
            }
            false
        };
        if given_back {
            self.mark_buttons(key, false);
        }
        if ours || given_back {
            self.reload_buttons(key);
        }
    }

    /// Records in the cache file that `key`'s buttons are (not) changed by us.
    fn mark_buttons(&mut self, key: &DeviceKey, changed: bool) {
        let set = &mut self.cache.buttons_changed;
        let differs = if changed {
            set.insert(key.to_string())
        } else {
            set.remove(key.as_str())
        };
        if differs && let Some(p) = &self.cache_path {
            let _ = self.cache.save(p);
        }
    }

    /// Re-reads one device's buttons into the state store.
    fn reload_buttons(&mut self, key: &DeviceKey) {
        let Ok(d) = self.device_mut(key) else { return };
        let buttons = d.buttons().and_then(|b| {
            Some(ButtonsInfo {
                controls: b.controls().ok()?,
                actions: b.actions().ok()?,
            })
        });
        if let Some(t) = self.devices.get_mut(key)
            && t.state.buttons != buttons
        {
            t.state.buttons = buttons;
            self.dirty = true;
        }
    }

    /// Button presses and releases of diverted buttons: keys go down and up
    /// with the button; DPI actions change the DPI.
    fn on_buttons(&mut self, key: &DeviceKey, held: &[u16]) {
        let info = self.devices.get(key).and_then(|t| t.state.dpi.clone());
        let current = info.as_ref().map(|i| i.current.x);
        let Some(run) = self.runs.get_mut(key) else {
            return;
        };
        for e in run.events(held, current) {
            match e {
                Effect::Keys(vks, down) => self.input.keys(&vks, down),
                Effect::Dpi(v) => {
                    let v = info.as_ref().map_or(v, |i| i.caps.nearest(v));
                    let _ = self.set_dpi(key, DpiStage { x: v, y: v });
                }
                Effect::DpiStep(up) => {
                    if let (Some(c), Some(i)) = (current, &info) {
                        let raw = if up { c + c / 4 } else { c - c / 5 };
                        let v = i.caps.nearest(raw);
                        let _ = self.set_dpi(key, DpiStage { x: v, y: v });
                    }
                }
            }
        }
        self.sync_stages(key);
    }

    /// Copies the running stages into the device's published state.
    fn sync_stages(&mut self, key: &DeviceKey) {
        let info = self.runs.get(key).and_then(|r| {
            let button = r.stage_button()?;
            (!r.stages.is_empty()).then(|| StagesInfo {
                list: r.stages.clone(),
                index: r.index,
                button,
            })
        });
        if let Some(t) = self.devices.get_mut(key)
            && t.state.stages != info
        {
            t.state.stages = info;
            self.dirty = true;
        }
    }

    /// Records a write-only value: in the device's state now, and in the
    /// cache for the next run and the next time the device connects.
    fn remember_sent(&mut self, key: &DeviceKey, id: SettingId, value: Value) {
        let m = self.cache.sent.entry(key.as_str().to_owned()).or_default();
        if m.insert(id.as_str().to_owned(), value.into()) != Some(value.into())
            && let Some(p) = &self.cache_path
        {
            let _ = self.cache.save(p);
        }
        if let Some(t) = self.devices.get_mut(key)
            && let Some(s) = t.state.settings.iter_mut().find(|s| s.desc.id == id)
            && s.value != Some(value)
        {
            s.value = Some(value);
            self.dirty = true;
        }
    }

    /// Sends a device's remembered write-only values again (it just
    /// connected, and may have lost them). Failures are dropped: the page
    /// still shows the remembered values, and the next connect tries again.
    fn resend(&mut self, key: &DeviceKey) {
        let Some(sent) = self.cache.sent.get(key.as_str()).cloned() else {
            return;
        };
        let Ok(d) = self.device_mut(key) else { return };
        let Some(s) = d.settings() else { return };
        let descs = s.describe().to_vec();
        for desc in descs.iter().filter(|d| d.write_only) {
            if let Some(v) = sent.get(desc.id.as_str()).map(|v| Value::from(*v))
                && desc.validate(v).is_ok()
            {
                let _ = s.set(desc.id, v);
            }
        }
    }

    /// Re-reads one device's DPI and settings into the state store.
    fn reload_controls(&mut self, key: &DeviceKey) {
        let sent = self.cache.sent.get(key.as_str()).cloned();
        let Ok(d) = self.device_mut(key) else { return };
        // Buttons are re-read only after button writes (reload_buttons): this
        // runs after every DPI step, which should stay quick.
        let (dpi, settings, _) = read_controls(d, sent.as_ref());
        if let Some(t) = self.devices.get_mut(key)
            && (t.state.dpi != dpi || t.state.settings != settings)
        {
            t.state.dpi = dpi;
            t.state.settings = settings;
            self.dirty = true;
        }
    }

    fn device_mut(&mut self, key: &DeviceKey) -> Result<&mut dyn om_core::Device> {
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

    /// Gives the engine a way to list and set monitors. Without one there are
    /// none. If OpenMode left a desktop changed (a crash), Windows' saved
    /// layout comes back first.
    pub fn set_displays(&mut self, backend: Box<dyn om_display::DisplayBackend>) {
        self.displays = Some(backend);
        if !self.cache.desktops.is_empty() {
            let _ = self.restore_desktops();
        }
    }

    /// Reads the active monitors again: at start, when Windows reports a
    /// display change or a monitor arriving or leaving, and on refresh. A
    /// monitor that just arrived gets the active profile's desktop.
    pub fn rescan_displays(&mut self) {
        let before: Vec<DeviceKey> = self.monitors.keys().cloned().collect();
        self.read_displays();
        if self.monitors.keys().any(|k| !before.contains(k)) {
            let _ = self.apply_desktops();
        }
    }

    /// The desktop the active profile wants for each connected monitor
    /// (by key): an app rule's entry, else the hand-picked profile's.
    fn wanted_desktops(&self) -> BTreeMap<DeviceKey, Desktop> {
        let mut out = BTreeMap::new();
        for (key, m) in &self.monitors {
            let entry = |p: &Option<Profile>| {
                p.as_ref()
                    .and_then(|p| profile_entry(p, key, &m.name))
                    .and_then(|dp| dp.desktop)
            };
            if let Some(d) = entry(&self.rule).or_else(|| entry(&self.base)) {
                out.insert(key.clone(), Desktop::from(d));
            }
        }
        out
    }

    /// Brings every monitor to the desktop the active profile wants, in one
    /// call, and the ones it doesn't mention back to Windows' layout. Only
    /// what differs is written. Returns one message per problem.
    fn apply_desktops(&mut self) -> Vec<String> {
        if self.displays.is_none() {
            return Vec::new();
        }
        let wanted = self.wanted_desktops();
        let mut errors = Vec::new();
        // A monitor we changed that the profile no longer covers: back to
        // Windows' layout. That resets every monitor, so all wanted ones are
        // set again below.
        if self
            .cache
            .desktops
            .keys()
            .any(|k| !wanted.keys().any(|w| w.as_str() == k))
            && let Err(e) = self.restore_desktops()
        {
            errors.push(format!("display layout: {e}"));
        }
        let mut changes = Vec::new();
        for (key, d) in &wanted {
            let Some(info) = self.monitors.get(key).and_then(|m| m.display.as_ref()) else {
                continue;
            };
            let name = &self.monitors[key].name;
            if !d.listed_in(&info.modes) {
                errors.push(format!(
                    "{name}: {} × {} isn't offered by this monitor",
                    d.width, d.height
                ));
                continue;
            }
            if d.scaling == om_core::Scaling::Integer {
                errors.push(format!("{name}: integer scaling isn't supported yet"));
                continue;
            }
            let ours = self
                .cache
                .desktops
                .get(key.as_str())
                .map(|e| Desktop::from(*e));
            let same_size = info.current.width == d.width && info.current.height == d.height;
            if ours == Some(*d) && same_size {
                continue;
            }
            changes.push((key.clone(), info.output.clone(), *d));
        }
        if changes.is_empty() {
            return errors;
        }
        let list: Vec<(String, Desktop)> =
            changes.iter().map(|(_, g, d)| (g.clone(), *d)).collect();
        let result = self.displays.as_mut().map(|b| b.set_desktops(&list));
        match result {
            Some(Ok(())) => {
                for (key, _, d) in &changes {
                    self.cache.desktops.insert(key.to_string(), (*d).into());
                }
                self.save_cache();
            }
            Some(Err(e)) => errors.push(format!("display layout: {e}")),
            None => {}
        }
        self.read_displays();
        errors
    }

    /// Every monitor back to Windows' saved layout, and forgets what we set.
    fn restore_desktops(&mut self) -> Result<()> {
        let Some(b) = self.displays.as_mut() else {
            return Ok(());
        };
        b.restore_layout()?;
        self.cache.desktops.clear();
        self.save_cache();
        self.read_displays();
        Ok(())
    }

    /// Gives the engine a way to read and set Windows' pointer settings.
    /// Without one they are left alone. If OpenMode left them changed (a
    /// crash), Windows' own values come back first.
    pub fn set_pointer(&mut self, backend: Box<dyn PointerBackend>) {
        self.pointer = Some(backend);
        if let (Some(before), Some(b)) = (self.cache.pointer_before, self.pointer.as_mut())
            && b.set(before).is_ok()
        {
            self.cache.pointer_before = None;
            self.save_cache();
        }
        self.read_pointer();
    }

    /// The pointer settings the active profile wants: an app rule's values,
    /// then the hand-picked profile's for what the rule leaves out.
    fn wanted_pointer(&self) -> PointerEntry {
        let of = |p: &Option<Profile>| p.as_ref().map(|p| p.pointer).unwrap_or_default();
        of(&self.rule).over(of(&self.base))
    }

    /// Brings Windows' pointer speed and precision to what the active
    /// profile wants. What it leaves out is Windows' own value (from before
    /// OpenMode changed anything); with nothing wanted, Windows' own values
    /// come back. Only a difference is written. Windows has one value for
    /// every mouse, so the last profile applied decides it for all of them.
    fn apply_pointer(&mut self) -> Vec<String> {
        let wanted = self.wanted_pointer();
        let before = self.cache.pointer_before;
        let Some(b) = self.pointer.as_mut() else {
            return Vec::new();
        };
        let now = match b.get() {
            Ok(n) => n,
            Err(e) => return vec![format!("Windows pointer settings: {e}")],
        };
        let mut errors = Vec::new();
        let speed = wanted.speed.filter(|&s| {
            let ok = valid_speed(s);
            if !ok {
                errors.push(format!("Windows pointer speed: {s} isn't 1–20"));
            }
            ok
        });
        let wanted = PointerEntry { speed, ..wanted };
        let own = before.unwrap_or(now);
        let target = PointerSettings {
            speed: wanted.speed.unwrap_or(own.speed),
            enhance_precision: wanted.enhance_precision.unwrap_or(own.enhance_precision),
        };
        let result = if target == now { Ok(()) } else { b.set(target) };
        match result {
            Ok(()) => {
                let keep = (!wanted.is_empty()).then_some(own);
                if self.cache.pointer_before != keep {
                    self.cache.pointer_before = keep;
                    self.save_cache();
                }
            }
            Err(e) => errors.push(format!("Windows pointer settings: {e}")),
        }
        self.read_pointer();
        errors
    }

    /// Reads Windows' pointer settings. A failed read keeps what we had.
    fn read_pointer(&mut self) {
        let Some(b) = self.pointer.as_mut() else {
            return;
        };
        if let Ok(now) = b.get()
            && self.pointer_now != Some(now)
        {
            self.pointer_now = Some(now);
            self.dirty = true;
        }
    }

    fn save_cache(&self) {
        if let Some(p) = &self.cache_path {
            let _ = self.cache.save(p);
        }
    }

    /// Reads the active monitors. A failed read keeps what we had.
    fn read_displays(&mut self) {
        let Some(b) = self.displays.as_mut() else {
            return;
        };
        let list = match b.monitors() {
            Ok(l) => l,
            Err(e) => {
                if om_devices::trace_engine() {
                    eprintln!("engine: reading the monitors failed: {e}");
                }
                return;
            }
        };
        let mut next = BTreeMap::new();
        for m in list {
            let ramp_offset = b
                .gamma_ramp(&m.gdi_name)
                .ok()
                .map(|r| om_protocols::color::distance_from_identity(&r));
            let key = m.key();
            // What we set, while the desktop still has that size.
            let desktop = self
                .cache
                .desktops
                .get(key.as_str())
                .map(|e| Desktop::from(*e))
                .filter(|d| d.width == m.current.width && d.height == m.current.height);
            let display = DisplayInfo {
                current: m.current,
                modes: m.modes.clone(),
                gpu: m.gpu.clone(),
                output: m.gdi_name.clone(),
                ramp_offset,
                desktop,
            };
            let dev = om_display::Monitor::new(m);
            let info = dev.info();
            next.insert(
                info.key.clone(),
                DeviceState {
                    key: info.key.clone(),
                    name: info.name.clone(),
                    vendor: info.vendor,
                    kind: info.kind,
                    support: info.support,
                    connection: Connection::Connected,
                    battery: None,
                    error: None,
                    has_battery: false,
                    dpi: None,
                    settings: Vec::new(),
                    stages: None,
                    buttons: None,
                    setup: DeviceSetup::default(),
                    display: Some(display),
                },
            );
        }
        if next != self.monitors {
            if om_devices::trace_engine() {
                eprintln!("engine: {} monitor(s)", next.len());
            }
            self.monitors = next;
            self.dirty = true;
        }
    }

    /// The current state (does not bump the generation).
    pub fn snapshot(&self) -> Snapshot {
        let mut devices: Vec<DeviceState> = self
            .devices
            .values()
            .map(|t| t.state.clone())
            .chain(self.monitors.values().cloned())
            .collect();
        devices.sort_by(|a, b| a.key.cmp(&b.key));
        Snapshot {
            generation: self.generation,
            devices,
            profile: self.active().map(|p| ActiveProfile {
                id: p.id.clone(),
                name: p.name.clone(),
                by_rule: self.rule.is_some(),
            }),
            base_profile: self.base.as_ref().map(|p| p.id.clone()),
            pointer: self.pointer_now,
        }
    }

    /// Where keys for diverted buttons go (the worker sets `SendInput`).
    pub fn set_input(&mut self, input: Box<dyn InputSink>) {
        self.input = input;
    }

    /// Stops every reader (shutdown).
    pub fn stop_all(&mut self) {
        // Let go of held keys and give the buttons back before going away:
        // diverted buttons do nothing without the app. The setup stays in
        // cache.toml and comes back on the next start.
        let running: Vec<DeviceKey> = self.runs.keys().cloned().collect();
        for k in running {
            self.stop_run(&k);
        }
        let used: Vec<DeviceKey> = self.button_users.iter().cloned().collect();
        for k in used {
            self.release_buttons(&k);
        }
        for e in &self.entries {
            self.readers.stop(e.id);
        }
        // Nothing left behind: monitors back to Windows' own layout, and
        // the pointer settings to Windows' own values.
        if !self.cache.desktops.is_empty() {
            let _ = self.restore_desktops();
        }
        if let (Some(before), Some(b)) = (self.cache.pointer_before, self.pointer.as_mut())
            && b.set(before).is_ok()
        {
            self.cache.pointer_before = None;
            self.save_cache();
        }
    }
}

/// The most DPI stages a mouse page offers.
pub const MAX_STAGES: usize = 5;

/// Diverted buttons and DPI stages running on one device.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ActionRun {
    /// Buttons OpenMode acts on (keys, media, DPI), by `ButtonControl::id`.
    bindings: Vec<(u16, Binding)>,
    stages: Vec<u32>,
    /// The stage in use.
    index: usize,
    /// Buttons held at the last report.
    held: Vec<u16>,
    /// The DPI to go back to when a DPI-shift button is let go.
    shift_back: Option<u32>,
}

/// What a button report makes the engine do.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Effect {
    /// Press (`true`) or release these virtual keys.
    Keys(Vec<u16>, bool),
    Dpi(u32),
    /// About 25% up or down (DPI up/down without stages).
    DpiStep(bool),
}

impl ActionRun {
    fn stage_button(&self) -> Option<u16> {
        self.bindings
            .iter()
            .find(|(_, b)| *b == Binding::Dpi(DpiAction::Stages))
            .map(|(id, _)| *id)
    }

    /// A button report (every diverted button held now): what to do for
    /// each button that went down or up. `current` is the DPI now.
    fn events(&mut self, held: &[u16], current: Option<u32>) -> Vec<Effect> {
        let mut out = Vec::new();
        let n = self.stages.len();
        for (id, b) in &self.bindings {
            let (was, now) = (self.held.contains(id), held.contains(id));
            if was == now {
                continue;
            }
            match b {
                Binding::Keys(spec) => {
                    if let Ok(vks) = parse_keys(spec) {
                        out.push(Effect::Keys(vks, now));
                    }
                }
                Binding::Media(m) => out.push(Effect::Keys(vec![m.vk()], now)),
                Binding::Dpi(DpiAction::Stages) if now && n > 0 => {
                    self.index = (self.index + 1) % n;
                    out.push(Effect::Dpi(self.stages[self.index]));
                }
                Binding::Dpi(DpiAction::Up) if now => {
                    if n > 0 {
                        self.index = (self.index + 1).min(n - 1);
                        out.push(Effect::Dpi(self.stages[self.index]));
                    } else {
                        out.push(Effect::DpiStep(true));
                    }
                }
                Binding::Dpi(DpiAction::Down) if now => {
                    if n > 0 {
                        self.index = self.index.saturating_sub(1).min(n - 1);
                        out.push(Effect::Dpi(self.stages[self.index]));
                    } else {
                        out.push(Effect::DpiStep(false));
                    }
                }
                Binding::Dpi(DpiAction::Shift(v)) => {
                    if now {
                        self.shift_back = current;
                        out.push(Effect::Dpi(*v));
                    } else if let Some(back) = self.shift_back.take() {
                        out.push(Effect::Dpi(back));
                    }
                }
                _ => {}
            }
        }
        held.clone_into(&mut self.held);
        out
    }
}

/// What the mouse itself must do for `setup`, defaults left out.
fn device_actions(setup: &DeviceSetup) -> Vec<(u16, ButtonAction)> {
    setup
        .bindings()
        .into_iter()
        .map(|(id, b)| (id, b.device_action(id)))
        .filter(|(_, a)| *a != ButtonAction::Default)
        .collect()
}

/// One write a profile needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Write {
    Setting(SettingId, Value),
    Dpi(u32),
}

/// The writes that bring `state` to what `dp` says: only values that differ,
/// only settings the device has, host mode first (DPI and polling rate need
/// it), DPI last. Values the device would reject are left out.
fn plan(state: &DeviceState, dp: &DeviceProfile) -> Vec<Write> {
    let mut writes = Vec::new();
    let mut settings: Vec<_> = dp.settings.iter().collect();
    settings.sort_by_key(|(id, _)| id.as_str() != "host_mode");
    for (id, v) in settings {
        let Some(s) = state.settings.iter().find(|s| s.desc.id.as_str() == id) else {
            continue;
        };
        let v = Value::from(*v);
        if s.value == Some(v) || s.desc.validate(v).is_err() {
            continue;
        }
        writes.push(Write::Setting(s.desc.id, v));
    }
    if let (Some(x), Some(info)) = (dp.dpi, &state.dpi)
        && (info.current.x != x || info.current.y != x)
        && info.caps.nearest(x) == x
    {
        writes.push(Write::Dpi(x));
    }
    writes
}

/// The profile's entry for a device: by key, or else by name when exactly one
/// entry has that name. The same mouse has another key on its charging cable
/// (046d:c09b/…) than through its receiver (046d:c54d/…).
fn profile_entry<'a>(p: &'a Profile, key: &DeviceKey, name: &str) -> Option<&'a DeviceProfile> {
    if let Some(dp) = p.devices.get(key.as_str()) {
        return Some(dp);
    }
    let mut by_name = p
        .devices
        .values()
        .filter(|d| d.name.as_deref() == Some(name));
    match (by_name.next(), by_name.next()) {
        (Some(dp), None) => Some(dp),
        _ => None,
    }
}

/// What the device has now for every value `dp` sets (for restoring later).
fn current_values(state: &DeviceState, dp: &DeviceProfile) -> DeviceProfile {
    let mut out = DeviceProfile::default();
    if dp.dpi.is_some() {
        out.dpi = state
            .dpi
            .as_ref()
            .filter(|i| i.current.x == i.current.y)
            .map(|i| i.current.x);
    }
    for id in dp.settings.keys() {
        if let Some(v) = state
            .settings
            .iter()
            .find(|s| s.desc.id.as_str() == id)
            .and_then(|s| s.value)
        {
            out.settings.insert(id.clone(), v.into());
        }
    }
    out
}

fn t_name(devices: &BTreeMap<DeviceKey, Tracked>, key: &DeviceKey) -> String {
    devices
        .get(key)
        .map_or_else(|| key.to_string(), |t| t.state.name.clone())
}

#[cfg(test)]
mod tests;
