//! Where the taskbar's app buttons end, so the indicator never covers them.
//!
//! On Windows 11 the app buttons are XAML; the legacy `MSTaskSwWClass` window
//! keeps a stale size and does not grow with the buttons, so with a small
//! resolution or many open apps they reach under the indicator. UI Automation
//! sees the real buttons.
//!
//! The query is cross-process (into Explorer), so it runs on its own MTA
//! thread and never blocks the tray thread. Requests are coalesced; each one
//! is re-checked shortly after, because new buttons animate in. When the
//! answer changes, `msg` is posted to the tray window.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{RecvTimeoutError, Sender, unbounded};
use windows::Win32::Foundation::HWND as WHWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCacheRequest, IUIAutomationCondition,
    TreeScope_Descendants, UIA_BoundingRectanglePropertyId, UIA_ClassNamePropertyId,
};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetWindowRect, PostMessageW,
};

use crate::win;

const UNKNOWN: i32 = i32::MIN;
/// Right edge (screen x) of the rightmost taskbar control left of the tray.
static RIGHT: AtomicI32 = AtomicI32::new(UNKNOWN);
static REQUESTS: OnceLock<Sender<()>> = OnceLock::new();

/// Re-checks after a request: buttons appear and slide with an animation.
const RECHECKS: [Duration; 3] = [
    Duration::ZERO,
    Duration::from_millis(300),
    Duration::from_millis(1200),
];

/// The right edge of the app buttons in screen pixels, if known.
pub fn right_edge() -> Option<i32> {
    let r = RIGHT.load(Ordering::Relaxed);
    (r != UNKNOWN).then_some(r)
}

/// Asks for a fresh measurement (cheap; never blocks).
pub fn request() {
    if let Some(tx) = REQUESTS.get() {
        let _ = tx.send(());
    }
}

/// Starts the worker; `msg` is posted to `notify` when the edge changes.
pub fn start(notify: HWND, msg: u32) {
    let (tx, rx) = unbounded::<()>();
    if REQUESTS.set(tx).is_err() {
        return;
    }
    let notify = notify as isize;
    std::thread::Builder::new()
        .name("taskbar-apps".into())
        .spawn(move || {
            let Some(q) = Query::new() else { return };
            let mut due: Vec<Instant> = Vec::new();
            request();
            loop {
                let got = match due.first() {
                    Some(&t) => rx.recv_deadline(t),
                    None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                match got {
                    Ok(()) => {
                        while rx.try_recv().is_ok() {}
                        let now = Instant::now();
                        due = RECHECKS.iter().map(|d| now + *d).collect();
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                let now = Instant::now();
                if due.first().is_none_or(|t| *t > now) {
                    continue;
                }
                due.retain(|t| *t > now);
                let r = q.measure().unwrap_or(UNKNOWN);
                if RIGHT.swap(r, Ordering::Relaxed) != r {
                    if om_devices::trace_engine() {
                        eprintln!("taskbar-apps: buttons end at {r}");
                    }
                    // SAFETY: PostMessageW is thread-safe; a dead window just fails.
                    unsafe { PostMessageW(notify as HWND, msg, 0, 0) };
                }
            }
        })
        .ok();
}

fn rect(h: HWND) -> Option<RECT> {
    if h.is_null() {
        return None;
    }
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: valid window and out rect.
    (unsafe { GetWindowRect(h, &mut r) } != 0 && r.right > r.left).then_some(r)
}

struct Query {
    uia: IUIAutomation,
    all: IUIAutomationCondition,
    cache: IUIAutomationCacheRequest,
}

impl Query {
    fn new() -> Option<Self> {
        // SAFETY: COM is initialised for this thread only (MTA), before any
        // COM call; the objects live and die on this thread.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
            let uia: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
            let all = uia.CreateTrueCondition().ok()?;
            let cache = uia.CreateCacheRequest().ok()?;
            cache.AddProperty(UIA_ClassNamePropertyId).ok()?;
            cache.AddProperty(UIA_BoundingRectanglePropertyId).ok()?;
            Some(Self { uia, all, cache })
        }
    }

    /// The right edge of the rightmost taskbar control (app buttons, Start,
    /// search, widgets...) that sits left of the tray, in one cross-process call.
    fn measure(&self) -> Option<i32> {
        let class = win::wide("Shell_TrayWnd");
        let notify_class = win::wide("TrayNotifyWnd");
        // SAFETY: valid class names; null titles.
        let (taskbar, notify) = unsafe {
            let t = FindWindowW(class.as_ptr(), std::ptr::null());
            let n = FindWindowExW(
                t,
                std::ptr::null_mut(),
                notify_class.as_ptr(),
                std::ptr::null(),
            );
            (t, n)
        };
        let bar = rect(taskbar)?;
        let tray_left = rect(notify)?.left;
        let half = (bar.right - bar.left) / 2;
        // SAFETY: COM objects created on this thread; the element array is
        // indexed within its length.
        unsafe {
            let root = self.uia.ElementFromHandle(WHWND(taskbar)).ok()?;
            let found = root
                .FindAllBuildCache(TreeScope_Descendants, &self.all, &self.cache)
                .ok()?;
            let mut right = None;
            for i in 0..found.Length().ok()? {
                let Ok(e) = found.GetElement(i) else { continue };
                let Ok(r) = e.CachedBoundingRectangle() else {
                    continue;
                };
                let class = e
                    .CachedClassName()
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                let w = r.right - r.left;
                // Skip the tray itself, empty or hidden parts, and the
                // containers that span the whole taskbar.
                if w <= 0 || w >= half || r.left >= tray_left || class.starts_with("SystemTray.") {
                    continue;
                }
                right = right.max(Some(r.right.min(tray_left)));
            }
            right
        }
    }
}
