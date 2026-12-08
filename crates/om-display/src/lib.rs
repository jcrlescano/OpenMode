//! Monitors (MONITORS-PLAN.md). Not HID: a [`DisplayBackend`] lists the
//! monitors Windows has active, and each becomes a [`Monitor`] `Device` with
//! the [`DisplayMode`] capability.
//!
//! Reads identity, the mode list, the current mode and the gamma ramp. The
//! one write is the desktop size and GPU scaling of each monitor
//! ([`DisplayBackend::set_desktops`], DISPLAY-MODES-PLAN.md): always
//! temporary, undone by [`DisplayBackend::restore_layout`].

use om_core::{
    Desktop, Device, DeviceInfo, DeviceKey, DeviceKind, DisplayMode, Error, Mode, Result, Support,
};
use om_protocols::color::Ramp;
use om_protocols::edid::Edid;

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::WinDisplays;
#[cfg(windows)]
pub mod nvapi;

/// One active monitor, as the backend found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
    /// Windows' model id from the display path, e.g. `GSM5C8C`.
    pub pnp_id: String,
    /// The monitor's device instance, e.g. `5&1a2b3c&0&UID4353`.
    pub instance: String,
    /// Windows' friendly name for the monitor (from the EDID), may be empty.
    pub friendly_name: String,
    /// The GDI source, e.g. `\\.\DISPLAY1`.
    pub gdi_name: String,
    /// The GPU driving it, e.g. `NVIDIA GeForce RTX 4070 Ti`.
    pub gpu: String,
    /// The mode in use, with its exact refresh rate.
    pub current: Mode,
    /// Every mode the driver lists (whole hertz), largest first.
    pub modes: Vec<Mode>,
    /// The raw EDID base block, if the registry has it.
    pub edid: Option<Vec<u8>>,
    /// HDR (Windows "advanced colour") is on; `None` if Windows didn't say.
    /// Colour enhancement is SDR only (MONITORS-PLAN §2).
    pub hdr: Option<bool>,
}

impl MonitorInfo {
    /// The parsed EDID, if present and valid.
    pub fn parsed_edid(&self) -> Option<Edid> {
        self.edid.as_deref().and_then(|b| Edid::parse(b).ok())
    }

    /// `display:<model>/<serial or connector>`: stable across reboots and
    /// replugs into the same port, and different for two identical monitors.
    pub fn key(&self) -> DeviceKey {
        let edid = self.parsed_edid();
        let disc = edid
            .as_ref()
            .and_then(|e| {
                e.serial_text
                    .clone()
                    .or(e.serial.map(|s| format!("{s:08X}")))
            })
            .or_else(|| self.connector().map(str::to_owned))
            .unwrap_or_else(|| self.instance.clone());
        DeviceKey::new(format!("display:{}/{disc}", self.pnp_id))
    }

    /// The connector part of the instance (`UID4353`), if there is one.
    pub fn connector(&self) -> Option<&str> {
        self.instance
            .rsplit('&')
            .next()
            .filter(|s| s.starts_with("UID"))
    }

    /// The EDID name, else Windows' friendly name, else the model id.
    pub fn name(&self) -> String {
        self.parsed_edid()
            .and_then(|e| e.name)
            .or_else(|| (!self.friendly_name.is_empty()).then(|| self.friendly_name.clone()))
            .unwrap_or_else(|| self.pnp_id.clone())
    }
}

/// The OS side of monitors. The engine owns one; tests use [`MockDisplays`].
pub trait DisplayBackend {
    /// The active monitors, in Windows' path order.
    fn monitors(&mut self) -> Result<Vec<MonitorInfo>>;

    /// The current gamma ramp of the monitor on GDI source `gdi_name`.
    fn gamma_ramp(&mut self, gdi_name: &str) -> Result<Ramp>;

    /// Sets the desktop size and scaling of each listed monitor (by GDI
    /// name) in one call, keeping its signal. Validated first; temporary:
    /// never saved as Windows' own layout.
    fn set_desktops(&mut self, changes: &[(String, Desktop)]) -> Result<()> {
        let _ = changes;
        Err(Error::Unsupported)
    }

    /// Every monitor back to Windows' saved layout (what a reboot gives).
    fn restore_layout(&mut self) -> Result<()> {
        Err(Error::Unsupported)
    }
}

/// One monitor as a `Device`. It holds what the backend read; a rescan
/// replaces it.
#[derive(Debug, Clone)]
pub struct Monitor {
    info: DeviceInfo,
    pub monitor: MonitorInfo,
}

impl Monitor {
    pub fn new(monitor: MonitorInfo) -> Self {
        let (vid, pid) = monitor
            .parsed_edid()
            .map(|e| (maker_code(&e.maker), e.product))
            .unwrap_or_default();
        Self {
            info: DeviceInfo {
                key: monitor.key(),
                name: monitor.name(),
                vendor: "Display",
                kind: DeviceKind::Monitor,
                vid,
                pid,
                // Desktop size and scaling: checked on the LG (spike S9).
                support: Support::Verified,
            },
            monitor,
        }
    }
}

/// The EDID maker id packed back into 16 bits (the `vid` of a monitor).
fn maker_code(maker: &str) -> u16 {
    maker.bytes().take(3).fold(0u16, |a, c| {
        (a << 5) | u16::from(c.saturating_sub(b'@') & 0x1F)
    })
}

impl Device for Monitor {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn display_mode(&mut self) -> Option<&mut dyn DisplayMode> {
        Some(self)
    }
}

impl DisplayMode for Monitor {
    fn modes(&mut self) -> Result<Vec<Mode>> {
        Ok(self.monitor.modes.clone())
    }

    fn current(&mut self) -> Result<Mode> {
        Ok(self.monitor.current)
    }
}

/// Every active monitor as a `Device`.
pub fn monitors(backend: &mut dyn DisplayBackend) -> Result<Vec<Monitor>> {
    Ok(backend.monitors()?.into_iter().map(Monitor::new).collect())
}

/// A scripted backend for tests.
#[derive(Debug, Clone, Default)]
pub struct MockDisplays {
    pub monitors: Vec<MonitorInfo>,
    /// Ramps by GDI name; missing means the read fails.
    pub ramps: Vec<(String, Ramp)>,
    /// Each `set_desktops` call, in order.
    pub sets: Vec<Vec<(String, Desktop)>>,
    /// How many times `restore_layout` was called.
    pub restores: usize,
    /// Windows' saved layout: what `restore_layout` brings back (by GDI
    /// name). Filled from `monitors` on the first write.
    pub saved: Vec<(String, Mode)>,
}

impl MockDisplays {
    fn remember_saved(&mut self) {
        if self.saved.is_empty() {
            self.saved = self
                .monitors
                .iter()
                .map(|m| (m.gdi_name.clone(), m.current))
                .collect();
        }
    }
}

impl DisplayBackend for MockDisplays {
    fn monitors(&mut self) -> Result<Vec<MonitorInfo>> {
        Ok(self.monitors.clone())
    }

    fn gamma_ramp(&mut self, gdi_name: &str) -> Result<Ramp> {
        self.ramps
            .iter()
            .find(|(n, _)| n == gdi_name)
            .map(|(_, r)| *r)
            .ok_or(Error::Disconnected)
    }

    fn set_desktops(&mut self, changes: &[(String, Desktop)]) -> Result<()> {
        self.remember_saved();
        for (gdi, d) in changes {
            let m = self
                .monitors
                .iter()
                .find(|m| &m.gdi_name == gdi)
                .ok_or(Error::Disconnected)?;
            if d.scaling == om_core::Scaling::Integer {
                return Err(Error::Unsupported);
            }
            if !d.listed_in(&m.modes) {
                return Err(Error::InvalidValue(format!("{gdi}: {d} isn't listed")));
            }
        }
        for (gdi, d) in changes {
            if let Some(m) = self.monitors.iter_mut().find(|m| &m.gdi_name == gdi) {
                m.current.width = d.width;
                m.current.height = d.height;
            }
        }
        self.sets.push(changes.to_vec());
        Ok(())
    }

    fn restore_layout(&mut self) -> Result<()> {
        self.remember_saved();
        for (gdi, mode) in &self.saved {
            if let Some(m) = self.monitors.iter_mut().find(|m| &m.gdi_name == gdi) {
                m.current = *mode;
            }
        }
        self.restores += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
