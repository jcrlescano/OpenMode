//! The worker thread and the threads that feed it.
//!
//! - One worker owns the [`Core`] (and so every device) and serialises all I/O.
//! - One small reader thread per HID collection holds its own handle and
//!   forwards every input report. Windows gives each open handle its own copy
//!   of input reports, so the worker's handles are not disturbed.
//! - The hotplug thread (Windows) turns `WM_DEVICECHANGE` into a rescan.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, select};
use om_core::Result;
use om_hid::{HidBackend, HidInfo, Transport};

use crate::Command;
use crate::config::Config;
use crate::core::{Backend, Core, IDLE, Readers};
use crate::state::Snapshot;

/// Messages from the helper threads to the worker.
#[derive(Debug)]
pub(crate) enum Msg {
    Input {
        endpoint: usize,
        report: Vec<u8>,
    },
    /// A reader's interface went away (unplugged).
    ReaderGone,
    /// Some HID interface arrived or left.
    Hotplug,
    /// A monitor arrived or left, or the display mode changed.
    Displays,
}

/// Quiet time after a hotplug burst before re-enumerating.
const RESCAN_DEBOUNCE: Duration = Duration::from_millis(300);
/// How often a reader wakes up to check its stop flag.
const READER_WAKE: Duration = Duration::from_secs(2);
/// When a supported interface fails to open (often: not ready right after
/// plug-in), rescan again after this long, up to `OPEN_RETRIES` times.
const OPEN_RETRY: Duration = Duration::from_secs(1);
const OPEN_RETRIES: u32 = 10;

pub(crate) struct HidapiBackend(HidBackend);

impl Backend for HidapiBackend {
    fn enumerate(&mut self) -> Result<Vec<HidInfo>> {
        self.0.enumerate()
    }
    fn open(&mut self, info: &HidInfo) -> Result<Box<dyn Transport>> {
        Ok(Box::new(self.0.open(info)?))
    }
}

pub(crate) struct ThreadReaders {
    tx: Sender<Msg>,
    stops: HashMap<usize, Arc<AtomicBool>>,
}

impl Readers for ThreadReaders {
    fn start(&mut self, endpoint: usize, interfaces: &[HidInfo]) {
        let stop = Arc::new(AtomicBool::new(false));
        for info in interfaces {
            let (tx, stop, info) = (self.tx.clone(), Arc::clone(&stop), info.clone());
            let _ = std::thread::Builder::new()
                .name(format!("reader-{endpoint}"))
                .spawn(move || read_loop(&info, endpoint, &tx, &stop));
        }
        self.stops.insert(endpoint, stop);
    }

    fn stop(&mut self, endpoint: usize) {
        if let Some(s) = self.stops.remove(&endpoint) {
            s.store(true, Ordering::SeqCst);
        }
    }
}

fn read_loop(info: &HidInfo, endpoint: usize, tx: &Sender<Msg>, stop: &AtomicBool) {
    let Ok(hid) = HidBackend::new() else { return };
    let Ok(mut t) = hid.open(info) else {
        let _ = tx.send(Msg::ReaderGone);
        return;
    };
    let trace = om_devices::trace_engine();
    let trace_reports = om_devices::trace_enabled();
    if trace {
        eprintln!(
            "reader {endpoint}: listening on {:04X}:{:04X}",
            info.usage_page, info.usage
        );
    }
    let mut buf = [0u8; 256];
    while !stop.load(Ordering::SeqCst) {
        match t.read_timeout(&mut buf, READER_WAKE) {
            Ok(0) => {}
            Ok(n) => {
                if trace_reports {
                    eprintln!("reader {endpoint} <- {}", om_hid::hex(&buf[..n]));
                }
                if tx
                    .send(Msg::Input {
                        endpoint,
                        report: buf[..n].to_vec(),
                    })
                    .is_err()
                {
                    return; // worker gone
                }
            }
            Err(e) => {
                if trace {
                    eprintln!(
                        "reader {endpoint}: {:04X}:{:04X} closed ({e})",
                        info.usage_page, info.usage
                    );
                }
                if !stop.load(Ordering::SeqCst) {
                    let _ = tx.send(Msg::ReaderGone);
                }
                return;
            }
        }
    }
}

pub(crate) fn run(config: Config, cache_path: Option<std::path::PathBuf>, cmds: Receiver<Command>) {
    let (tx, msgs) = crossbeam_channel::unbounded::<Msg>();
    #[cfg(windows)]
    let _hotplug = crate::hotplug::Hotplug::spawn(tx.clone());

    let backend = match HidBackend::new() {
        Ok(b) => HidapiBackend(b),
        Err(_) => return,
    };
    let readers = ThreadReaders {
        tx,
        stops: HashMap::new(),
    };
    let mut core = Core::new(Box::new(backend), Box::new(readers), config, cache_path);
    core.set_input(crate::bindings::platform_input());
    #[cfg(windows)]
    core.set_displays(Box::new(om_display::WinDisplays::new()));
    core.rescan_displays();
    #[cfg(windows)]
    core.set_pointer(Box::new(crate::pointer::WinPointer::new()));
    let _ = core.rescan(Instant::now());
    let mut retries = 0u32;
    let mut rescan_at: Option<Instant> = core.wants_retry().then(|| Instant::now() + OPEN_RETRY);
    let mut displays_at: Option<Instant> = None;

    let mut subs: Vec<Sender<Arc<Snapshot>>> = Vec::new();
    let mut last: Arc<Snapshot> = Arc::new(Snapshot::default());
    loop {
        let now = Instant::now();
        core.poll_due(now);
        core.apply_pending();
        if let Some(s) = core.take_snapshot() {
            last = Arc::clone(&s);
            subs.retain(|tx| tx.send(Arc::clone(&s)).is_ok());
        }

        let now = Instant::now();
        let mut deadline = core.next_deadline(now).min(now + IDLE);
        if let Some(r) = displays_at {
            deadline = deadline.min(r);
        }
        if let Some(r) = rescan_at {
            deadline = deadline.min(r);
        }
        let timeout = deadline.saturating_duration_since(now);

        select! {
            recv(cmds) -> cmd => match cmd {
                Ok(Command::Shutdown) | Err(_) => break,
                Ok(Command::Subscribe { tx }) => {
                    if tx.send(Arc::clone(&last)).is_ok() {
                        subs.push(tx);
                    }
                }
                Ok(Command::Refresh { reply }) => {
                    core.refresh(Instant::now());
                    let _ = reply.send(());
                }
                Ok(Command::Get { dev, id, reply }) => {
                    let _ = reply.send(core.get(&dev, id));
                }
                Ok(Command::SetDpi { dev, stage, reply }) => {
                    let _ = reply.send(core.set_dpi(&dev, stage));
                }
                Ok(Command::ApplyProfile { profile, by_rule, reply }) => {
                    let _ = reply.send(core.apply_profile(profile, by_rule));
                }
                Ok(Command::Set { dev, id, value, reply }) => {
                    let _ = reply.send(core.set(&dev, id, value));
                }
                Ok(Command::SetButton { dev, button, binding, reply }) => {
                    let _ = reply.send(core.set_button(&dev, button, binding));
                }
                Ok(Command::ResetButtons { dev, reply }) => {
                    let _ = reply.send(core.reset_buttons(&dev));
                }
                Ok(Command::SetStages { dev, stages, reply }) => {
                    let _ = reply.send(core.set_stages(&dev, stages));
                }
            },
            recv(msgs) -> msg => match msg {
                Ok(Msg::Input { endpoint, report }) => core.input(endpoint, &report, Instant::now()),
                Ok(m @ (Msg::Hotplug | Msg::ReaderGone)) => {
                    if om_devices::trace_engine() {
                        eprintln!("engine: {m:?}, rescanning in 300 ms");
                    }
                    rescan_at = Some(Instant::now() + RESCAN_DEBOUNCE);
                    retries = 0;
                }
                Ok(Msg::Displays) => {
                    // Windows sends several in a burst (one per monitor and mode change).
                    displays_at = Some(Instant::now() + RESCAN_DEBOUNCE);
                }
                Err(_) => break,
            },
            default(timeout) => {}
        }

        if displays_at.is_some_and(|r| r <= Instant::now()) {
            displays_at = None;
            core.rescan_displays();
        }
        if rescan_at.is_some_and(|r| r <= Instant::now()) {
            rescan_at = None;
            let _ = core.rescan(Instant::now());
            if core.wants_retry() && retries < OPEN_RETRIES {
                retries += 1;
                if om_devices::trace_engine() {
                    eprintln!(
                        "engine: an interface was not ready, retry {retries}/{OPEN_RETRIES} in 1 s"
                    );
                }
                rescan_at = Some(Instant::now() + OPEN_RETRY);
            }
        }
    }
    core.stop_all();
}
