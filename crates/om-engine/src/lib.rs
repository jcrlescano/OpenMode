//! The engine: one worker thread that owns every endpoint and serialises all
//! device I/O (DECISIONS #2). Commands, hotplug, input reports and the poll
//! timer are multiplexed with `crossbeam_channel::select!`; nothing polls
//! while idle except one battery read per device per interval.
//!
//! ```no_run
//! let engine = om_engine::Engine::start(om_engine::Config::default(), None);
//! let snapshots = engine.subscribe();
//! while let Ok(s) = snapshots.recv() {
//!     println!("generation {}: {} devices", s.generation, s.devices.len());
//! }
//! ```

pub mod bindings;
pub mod config;
mod core;
#[cfg(windows)]
mod hotplug;
pub mod ipc;
pub mod pointer;
pub mod profiles;
mod state;
mod worker;

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use om_core::{DeviceKey, DpiStage, Error, Result, SettingId, Value};

pub use config::{AppRule, Cache, Config, ThemePref};
pub use core::{Backend, Core, MAX_STAGES, Readers};
pub use profiles::Profile;
pub use state::{
    ActiveProfile, DeviceState, DisplayInfo, DpiInfo, SettingState, Snapshot, StagesInfo,
};

/// Requests to the worker. Every request that needs an answer carries a reply channel.
#[derive(Debug)]
pub enum Command {
    /// Read every device again now.
    Refresh {
        reply: Sender<()>,
    },
    Get {
        dev: DeviceKey,
        id: SettingId,
        reply: Sender<Result<Value>>,
    },
    /// Write, then read back; the reply is the value the device reports.
    Set {
        dev: DeviceKey,
        id: SettingId,
        value: Value,
        reply: Sender<Result<Value>>,
    },
    /// Set the current DPI; the reply is what the device reports.
    SetDpi {
        dev: DeviceKey,
        stage: DpiStage,
        reply: Sender<Result<DpiStage>>,
    },
    /// Use a profile: picked by hand (`by_rule == false`), or by an app rule
    /// (`by_rule == true`, `None` ends the rule). The reply lists writes that
    /// failed; devices that are away get it when they connect.
    ApplyProfile {
        profile: Option<profiles::Profile>,
        by_rule: bool,
        reply: Sender<Vec<String>>,
    },
    /// Set what one button does (device page); kept until changed.
    SetButton {
        dev: DeviceKey,
        button: u16,
        binding: bindings::Binding,
        reply: Sender<Result<()>>,
    },
    /// Every button of a device back to its default.
    ResetButtons {
        dev: DeviceKey,
        reply: Sender<Result<()>>,
    },
    /// Set a device's DPI stages.
    SetStages {
        dev: DeviceKey,
        stages: Vec<u32>,
        reply: Sender<Result<()>>,
    },
    /// Receive the current snapshot now and every new one after.
    Subscribe {
        tx: Sender<Arc<Snapshot>>,
    },
    Shutdown,
}

/// Handle to the running engine. Dropping it stops the worker.
#[derive(Debug)]
pub struct Engine {
    tx: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    /// Starts the worker thread. `cache_path` is where device names are
    /// remembered (usually [`default_cache_path`]); `None` keeps them in memory.
    pub fn start(config: Config, cache_path: Option<PathBuf>) -> Self {
        let (tx, rx) = unbounded();
        let thread = std::thread::Builder::new()
            .name("engine".into())
            .spawn(move || worker::run(config, cache_path, rx))
            .ok();
        Self { tx, thread }
    }

    /// Snapshots: the current one at once, then one per change.
    pub fn subscribe(&self) -> Receiver<Arc<Snapshot>> {
        let (tx, rx) = unbounded();
        let _ = self.tx.send(Command::Subscribe { tx });
        rx
    }

    pub fn refresh(&self) -> Result<()> {
        let (reply, rx) = bounded(1);
        self.send(Command::Refresh { reply })?;
        rx.recv().map_err(|_| Error::Disconnected)
    }

    pub fn get(&self, dev: DeviceKey, id: SettingId) -> Result<Value> {
        let (reply, rx) = bounded(1);
        self.send(Command::Get { dev, id, reply })?;
        rx.recv().map_err(|_| Error::Disconnected)?
    }

    pub fn set(&self, dev: DeviceKey, id: SettingId, value: Value) -> Result<Value> {
        let (reply, rx) = bounded(1);
        self.send(Command::Set {
            dev,
            id,
            value,
            reply,
        })?;
        rx.recv().map_err(|_| Error::Disconnected)?
    }

    pub fn set_dpi(&self, dev: DeviceKey, stage: DpiStage) -> Result<DpiStage> {
        let (reply, rx) = bounded(1);
        self.send(Command::SetDpi { dev, stage, reply })?;
        rx.recv().map_err(|_| Error::Disconnected)?
    }

    /// See [`Command::ApplyProfile`].
    pub fn apply_profile(
        &self,
        profile: Option<profiles::Profile>,
        by_rule: bool,
    ) -> Result<Vec<String>> {
        let (reply, rx) = bounded(1);
        self.send(Command::ApplyProfile {
            profile,
            by_rule,
            reply,
        })?;
        rx.recv().map_err(|_| Error::Disconnected)
    }

    /// See [`Command::SetButton`].
    pub fn set_button(
        &self,
        dev: DeviceKey,
        button: u16,
        binding: bindings::Binding,
    ) -> Result<()> {
        let (reply, rx) = bounded(1);
        self.send(Command::SetButton {
            dev,
            button,
            binding,
            reply,
        })?;
        rx.recv().map_err(|_| Error::Disconnected)?
    }

    pub fn reset_buttons(&self, dev: DeviceKey) -> Result<()> {
        let (reply, rx) = bounded(1);
        self.send(Command::ResetButtons { dev, reply })?;
        rx.recv().map_err(|_| Error::Disconnected)?
    }

    pub fn set_stages(&self, dev: DeviceKey, stages: Vec<u32>) -> Result<()> {
        let (reply, rx) = bounded(1);
        self.send(Command::SetStages { dev, stages, reply })?;
        rx.recv().map_err(|_| Error::Disconnected)?
    }

    fn send(&self, cmd: Command) -> Result<()> {
        self.tx.send(cmd).map_err(|_| Error::Disconnected)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// `%APPDATA%\OpenMode\config.toml`
pub fn default_config_path() -> Option<PathBuf> {
    config::data_dir().map(|d| d.join("config.toml"))
}

/// `%APPDATA%\OpenMode\cache.toml`
pub fn default_cache_path() -> Option<PathBuf> {
    config::data_dir().map(|d| d.join("cache.toml"))
}
