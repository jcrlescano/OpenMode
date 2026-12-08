//! The UI thread: a hidden top-level window that owns the tray icon, the
//! right-click menu, balloon notifications and the flyout window.
//!
//! Engine snapshots arrive on a bridge thread, which stores the latest one and
//! posts `WM_APP_SNAPSHOT`; nothing on this thread polls.
//!
//! Re-entrancy rule: never hold the `APP` borrow across calls that pump
//! messages (`TrackPopupMenu`, `DestroyWindow`, `SetForegroundWindow` on our
//! own windows). Those run outside `with_app`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use om_engine::{Engine, Snapshot};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{ANTIALIASED_QUALITY, GdiFlush};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CLEARTYPE_QUALITY, CreateBitmap,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DeleteDC,
    DeleteObject, DrawTextW, EndPaint, GetMonitorInfoW, GetTextExtentPoint32W, GetTextFaceW, HDC,
    HFONT, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, PAINTSTRUCT,
    SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_F5};
use windows_sys::Win32::UI::Shell::{
    NIF_GUID, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_ERROR, NIIF_WARNING, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect,
    Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CS_DROPSHADOW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetMessageW, HICON, HWND_TOPMOST, ICONINFO, IDC_ARROW, LoadCursorW, MF_CHECKED, MF_SEPARATOR,
    MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SM_CXSMICON, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WA_INACTIVE, WM_ACTIVATE,
    WM_APP, WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_PAINT,
    WM_RBUTTONUP, WM_SETTINGCHANGE, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows_sys::core::GUID;

use crate::flyout::{self, Align, Font, Layout};
use crate::indicator::Indicator;
use crate::model::{Alerts, Gauge, Thresholds, Toast, tooltip, tray_gauge};
use crate::theme::Theme;
use crate::{icon, win};
use om_engine::Config;
use std::path::PathBuf;
use windows_sys::Win32::UI::Shell::{ABN_FULLSCREENAPP, ABN_POSCHANGED};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DeregisterShellHookWindow, HSHELL_WINDOWCREATED, HSHELL_WINDOWDESTROYED,
    RegisterShellHookWindow, WM_DISPLAYCHANGE, WM_DPICHANGED,
};

const WM_TRAY: u32 = WM_APP + 1;
/// The bridge thread stored a new snapshot.
pub const WM_APP_SNAPSHOT: u32 = WM_APP + 2;
/// Another instance asked us to show the flyout.
pub const WM_APP_SHOW: u32 = WM_APP + 3;
pub const TRAY_CLASS: &str = "openmode_tray";
const FLYOUT_CLASS: &str = "openmode_flyout";
const ICON_ID: u32 = 1;

/// App-bar notifications (full-screen apps, taskbar moved) for the indicator.
const WM_APPBAR: u32 = WM_APP + 4;
/// The control window saved config.toml; reload it (sent by `win::notify_tray_config`).
pub const WM_APP_CONFIG: u32 = WM_APP + 5;
/// An app with a rule exited (wParam: its pid). Posted by `rules`.
const WM_APP_RULE_EXIT: u32 = WM_APP + 6;
/// The taskbar's app buttons moved (posted by `taskbar_apps`).
const WM_APP_TASKBAR_APPS: u32 = WM_APP + 7;

const CMD_OPEN: usize = 1;
const CMD_REFRESH: usize = 2;
const CMD_AUTOSTART: usize = 3;
const CMD_EXIT: usize = 4;
const CMD_TASKBAR: usize = 5;
const CMD_PROFILE_NONE: usize = 99;
/// Profile menu items: `CMD_PROFILE_FIRST + index` (up to 64).
const CMD_PROFILE_FIRST: usize = 100;

/// The tray window, for the panic hook (to remove the icon) and for the bridge thread.
pub static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);

struct App {
    hwnd: HWND,
    engine: Arc<Engine>,
    latest: Arc<Mutex<Option<Arc<Snapshot>>>>,
    snap: Arc<Snapshot>,
    thresholds: Thresholds,
    alerts: Alerts,
    icons: HashMap<(i32, Gauge, bool), HICON>,
    checked: String,
    taskbar_created: u32,
    shell_hook: u32,
    flyout: HWND,
    flyout_layout: Option<Layout>,
    flyout_closed_at: Option<Instant>,
    indicator: Option<Indicator>,
    config: Config,
    config_path: Option<PathBuf>,
    rules: crate::rules::Rules,
}

/// Re-places and redraws the taskbar indicator (or hides it). Called on
/// snapshots, foreground changes, and taskbar/display/theme changes.
pub(crate) fn refresh_indicator(force: bool) {
    if force {
        // The taskbar itself may have changed: re-measure its app buttons.
        crate::taskbar_apps::request();
    }
    with_app(|a| {
        let App {
            indicator,
            snap,
            thresholds,
            config,
            ..
        } = a;
        if let Some(i) = indicator {
            i.update(snap, *thresholds, config.show_taskbar, force);
        }
    });
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app state, unless it is already borrowed (re-entrant message).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| {
        cell.try_borrow_mut()
            .ok()
            .and_then(|mut g| g.as_mut().map(f))
    })
}

/// Fixed identity of our tray icon. A new instance deletes the icon a killed one
/// left behind before adding its own. Windows ties the GUID to the exe path, so
/// a copy run from another folder falls back to the plain icon id.
const ICON_GUID: GUID = GUID::from_u128(0x6c1f2d9e_8b3a_4f57_9a0e_3d2b7c41e5a1);
static USE_GUID: AtomicBool = AtomicBool::new(true);

fn nid(hwnd: HWND) -> NOTIFYICONDATAW {
    // SAFETY: plain data; zero is a valid starting value.
    let mut n: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    n.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    n.hWnd = hwnd;
    n.uID = ICON_ID;
    if USE_GUID.load(Ordering::SeqCst) {
        n.uFlags = NIF_GUID;
        n.guidItem = ICON_GUID;
    }
    n
}

/// Removes the tray icon of `hwnd` (also called from the panic hook).
pub fn remove_icon(hwnd: HWND) {
    let n = nid(hwnd);
    // SAFETY: valid NOTIFYICONDATAW for our own icon.
    unsafe { Shell_NotifyIconW(NIM_DELETE, &n) };
}

// ---------------------------------------------------------------- icons

fn create_hicon(size: i32, bgra: &[u8]) -> HICON {
    let mut bmi: BITMAPINFO = unsafe_zeroed();
    bmi.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: size,
        biHeight: -size, // top-down
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..unsafe_zeroed()
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: a valid 32-bit top-down DIB header; `bits` receives the pixel
    // buffer, which we fill with exactly size*size*4 bytes.
    unsafe {
        let color = CreateDIBSection(
            std::ptr::null_mut(),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if color.is_null() || bits.is_null() {
            return std::ptr::null_mut();
        }
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits.cast::<u8>(), bgra.len());
        let mask = CreateBitmap(size, size, 1, 1, std::ptr::null());
        let ii = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let h = CreateIconIndirect(&ii);
        DeleteObject(color);
        DeleteObject(mask);
        h
    }
}

#[allow(clippy::undocumented_unsafe_blocks)]
fn unsafe_zeroed<T>() -> T {
    // Only used for plain Win32 structs, for which all-zero is valid.
    unsafe { std::mem::zeroed() }
}

impl App {
    fn icon_for(&mut self, g: Gauge) -> HICON {
        // SAFETY: plain calls.
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) }.max(16);
        let dark = win::taskbar_is_dark();
        if let Some(&h) = self.icons.get(&(size, g, dark)) {
            return h;
        }
        if self.icons.len() > 32 {
            for (_, h) in self.icons.drain() {
                // SAFETY: icons we created; the shell copies the icon on NIM_MODIFY.
                unsafe { DestroyIcon(h) };
            }
        }
        let pm = icon::render(size as u32, g, Theme::for_dark(dark));
        let h = create_hicon(size, &icon::to_bgra(&pm));
        self.icons.insert((size, g, dark), h);
        h
    }

    fn update_tray(&mut self, add: bool) {
        let g = tray_gauge(&self.snap, self.thresholds);
        let mut n = nid(self.hwnd);
        n.uFlags |= NIF_ICON | NIF_TIP | NIF_MESSAGE;
        n.uCallbackMessage = WM_TRAY;
        n.hIcon = self.icon_for(g);
        let tip = if self.snap.generation == 0 {
            "OpenMode: starting".to_owned()
        } else {
            tooltip(&self.snap, self.thresholds)
        };
        win::copy_wide(&mut n.szTip, &tip);
        if !add {
            // SAFETY: valid NOTIFYICONDATAW for our icon.
            unsafe { Shell_NotifyIconW(NIM_MODIFY, &n) };
            return;
        }
        // Remove a dead icon left by a killed instance (same GUID), then add ours.
        // SAFETY: valid NOTIFYICONDATAW structures for our icon.
        let added = unsafe {
            Shell_NotifyIconW(NIM_DELETE, &n);
            Shell_NotifyIconW(NIM_ADD, &n) != 0
        };
        if !added && USE_GUID.swap(false, Ordering::SeqCst) {
            // The GUID is registered to another exe path: use the plain icon id.
            self.update_tray(true);
        }
    }

    fn toast(&self, t: &Toast) {
        let mut n = nid(self.hwnd);
        n.uFlags |= NIF_INFO;
        win::copy_wide(&mut n.szInfoTitle, &t.title);
        win::copy_wide(&mut n.szInfo, &t.body);
        n.dwInfoFlags = if t.critical { NIIF_ERROR } else { NIIF_WARNING };
        // SAFETY: valid NOTIFYICONDATAW for our icon.
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &n) };
    }

    fn on_snapshot(&mut self) {
        let Some(s) = self.latest.lock().ok().and_then(|mut l| l.take()) else {
            return;
        };
        // The tray, flyout and taskbar indicator are for batteries: devices
        // without one (a wired keyboard) only show in the control window.
        self.snap = Arc::new(crate::model::battery_devices(&s));
        self.persist_profile();
        self.checked = win::local_hm();
        self.update_tray(false);
        let toasts = self.alerts.update(&self.snap, self.thresholds);
        // One balloon at a time: the most urgent wins.
        if let Some(t) = toasts.iter().find(|t| t.critical).or(toasts.first()) {
            self.toast(t);
        }
        if !self.flyout.is_null() {
            self.relayout_flyout();
        }
        if let Some(i) = &mut self.indicator {
            i.update(&self.snap, self.thresholds, self.config.show_taskbar, false);
        }
    }

    /// Picks up config.toml after the control window changed it.
    fn reload_config(&mut self) {
        let Some(p) = &self.config_path else { return };
        let Ok(c) = Config::load(p) else { return };
        self.thresholds = Thresholds {
            low: c.low_battery_percent,
            critical: c.critical_battery_percent,
        };
        self.config = c;
        let App {
            rules,
            config,
            engine,
            ..
        } = self;
        rules.reconcile(&config.rules, engine);
        self.update_tray(true);
        if !self.flyout.is_null() {
            self.relayout_flyout();
        }
    }

    /// Uses `profile` as the hand-picked one (tray menu), without blocking.
    fn apply_manual_async(&self, profile: Option<om_engine::Profile>) {
        let engine = Arc::clone(&self.engine);
        std::thread::spawn(move || {
            let _ = engine.apply_profile(profile, false);
        });
    }

    /// Keeps `config.profile` in step with the engine's hand-picked profile
    /// (the window and the tray menu both pick through the engine).
    fn persist_profile(&mut self) {
        if self.snap.base_profile == self.config.profile {
            return;
        }
        let Some(p) = self.config_path.clone() else {
            return;
        };
        let mut c = Config::load(&p).unwrap_or_else(|_| self.config.clone());
        c.profile = self.snap.base_profile.clone();
        if c.save(&p).is_ok() {
            self.config = c;
        }
    }

    fn refresh_async(&self) {
        let engine = Arc::clone(&self.engine);
        std::thread::spawn(move || {
            let _ = engine.refresh();
        });
    }

    // ------------------------------------------------------------ flyout

    fn flyout_layout(&self, hwnd: HWND) -> Layout {
        // SAFETY: valid window.
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let sc = dpi as f32 / 96.0;
        let theme = Theme::for_dark(self.config.theme.dark(win::apps_are_dark()));
        let gdi = RefCell::new(Gdi::new());
        let measure = |f: &Font, s: &str, sc: f32| gdi.borrow_mut().measure(f, s, sc);
        flyout::layout(
            &self.snap,
            theme,
            self.thresholds,
            sc,
            &self.checked,
            &measure,
        )
    }

    /// Recomputes the layout and resizes/repositions the open flyout.
    fn relayout_flyout(&mut self) {
        let hwnd = self.flyout;
        let l = self.flyout_layout(hwnd);
        let (x, y) = flyout_position(self.hwnd, l.w as i32, l.h as i32);
        // SAFETY: valid window; no activation change, so no re-entrant activation messages.
        unsafe {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                x,
                y,
                l.w as i32,
                l.h as i32,
                SWP_NOACTIVATE,
            );
            InvalidateRect(hwnd, std::ptr::null(), 0);
        }
        self.flyout_layout = Some(l);
    }
}

/// Bottom-right (or top-right) corner of the work area next to the tray icon.
fn flyout_position(tray: HWND, w: i32, h: i32) -> (i32, i32) {
    let mut anchor: RECT = unsafe_zeroed();
    let id = NOTIFYICONIDENTIFIER {
        cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: tray,
        uID: ICON_ID,
        guidItem: if USE_GUID.load(Ordering::SeqCst) {
            ICON_GUID
        } else {
            unsafe_zeroed()
        },
    };
    // SAFETY: valid identifier and out rect.
    let ok = unsafe { Shell_NotifyIconGetRect(&id, &mut anchor) } == 0;
    let pt = if ok {
        POINT {
            x: (anchor.left + anchor.right) / 2,
            y: (anchor.top + anchor.bottom) / 2,
        }
    } else {
        let mut p = POINT { x: 0, y: 0 };
        // SAFETY: valid out pointer.
        unsafe { GetCursorPos(&mut p) };
        p
    };
    let mut mi: MONITORINFO = unsafe_zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    // SAFETY: valid point and out struct with its size set.
    unsafe { GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut mi) };
    let work = mi.rcWork;
    let gap = 12;
    let x = (pt.x + w / 2).min(work.right - gap) - w;
    let x = x.max(work.left + gap);
    let below_center = pt.y > (work.top + work.bottom) / 2;
    let y = if below_center {
        work.bottom - h - gap
    } else {
        work.top + gap
    };
    (x, y)
}

/// GDI fonts and a measuring DC for one layout/paint pass.
pub(crate) struct Gdi {
    pub(crate) dc: HDC,
    fonts: Vec<((&'static str, i32, u16), HFONT)>,
    /// ClearType for opaque surfaces; grayscale for alpha masks.
    quality: u32,
}

impl Gdi {
    pub(crate) fn new() -> Self {
        Self::with_quality(CLEARTYPE_QUALITY as u32)
    }

    /// Grayscale antialiasing, for text that becomes an alpha mask.
    pub(crate) fn for_mask() -> Self {
        Self::with_quality(ANTIALIASED_QUALITY as u32)
    }

    fn with_quality(quality: u32) -> Self {
        // SAFETY: a memory DC compatible with the screen.
        let dc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
        Self {
            dc,
            fonts: Vec::new(),
            quality,
        }
    }

    pub(crate) fn font(&mut self, f: &Font, sc: f32) -> HFONT {
        let px = (f.px * sc).round() as i32;
        if let Some((_, h)) = self
            .fonts
            .iter()
            .find(|(k, _)| *k == (f.face, px, f.weight))
        {
            return *h;
        }
        // Windows 10 has no "Segoe UI Variable"; fall back to the classic faces.
        let candidates: &[&str] = match f.face {
            "Cascadia Mono" => &["Cascadia Mono", "Consolas"],
            "Segoe UI Variable Display" => {
                &["Segoe UI Variable Display", "Segoe UI Semibold", "Segoe UI"]
            }
            _ => &["Segoe UI Variable Text", "Segoe UI"],
        };
        let mut chosen = std::ptr::null_mut();
        for face in candidates {
            let wface = win::wide(face);
            // SAFETY: valid NUL-terminated face name.
            let h = unsafe {
                CreateFontW(
                    -px,
                    0,
                    0,
                    0,
                    i32::from(f.weight),
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    0,
                    0,
                    self.quality,
                    0,
                    wface.as_ptr(),
                )
            };
            let mut got = [0u16; 64];
            // SAFETY: valid DC and font; `got` is writable for its length.
            let matches = unsafe {
                let old = SelectObject(self.dc, h);
                let n = GetTextFaceW(self.dc, got.len() as i32, got.as_mut_ptr());
                SelectObject(self.dc, old);
                String::from_utf16_lossy(&got[..n.max(1) as usize - 1]).eq_ignore_ascii_case(face)
            };
            if matches || face == candidates.last().unwrap() {
                chosen = h;
                break;
            }
            // SAFETY: font we created and no longer use.
            unsafe { DeleteObject(h) };
        }
        self.fonts.push(((f.face, px, f.weight), chosen));
        chosen
    }

    pub(crate) fn measure(&mut self, f: &Font, s: &str, sc: f32) -> f32 {
        let font = self.font(f, sc);
        let w: Vec<u16> = s.encode_utf16().collect();
        let mut size = SIZE { cx: 0, cy: 0 };
        // SAFETY: valid DC, font and string slice with its length.
        unsafe {
            let old = SelectObject(self.dc, font);
            GetTextExtentPoint32W(self.dc, w.as_ptr(), w.len() as i32, &mut size);
            SelectObject(self.dc, old);
        }
        size.cx as f32
    }
}

impl Drop for Gdi {
    fn drop(&mut self) {
        // SAFETY: objects we created, each released once.
        unsafe {
            for (_, h) in self.fonts.drain(..) {
                DeleteObject(h);
            }
            DeleteDC(self.dc);
        }
    }
}

/// Paints a layout: tiny-skia shapes into a DIB, GDI text on top, one blit.
fn paint_layout(hdc: HDC, l: &Layout) {
    compose_layout(l, |mem, _, w, h| {
        // SAFETY: both DCs are valid for the duration of the callback.
        unsafe { BitBlt(hdc, 0, 0, w, h, mem, 0, 0, SRCCOPY) };
    });
}

/// Composes a layout into an off-screen DIB and hands `finish` the memory DC
/// and the finished BGRA pixels (used for painting and for `--ui-snapshot`).
pub(crate) fn compose_layout(l: &Layout, finish: impl FnOnce(HDC, &[u8], i32, i32)) {
    let pm = flyout::render(l);
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    let mut bmi: BITMAPINFO = unsafe_zeroed();
    bmi.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: -h,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..unsafe_zeroed()
    };
    let mut gdi = Gdi::new();
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: standard double-buffered GDI paint; every object created here is
    // selected out and deleted before returning, and `bits` is w*h*4 bytes.
    unsafe {
        let dib = CreateDIBSection(
            gdi.dc,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if dib.is_null() || bits.is_null() {
            return;
        }
        let dst = std::slice::from_raw_parts_mut(bits.cast::<u8>(), (w * h * 4) as usize);
        for (d, s) in dst.chunks_exact_mut(4).zip(pm.data().chunks_exact(4)) {
            d.copy_from_slice(&[s[2], s[1], s[0], 255]);
        }
        let old_bmp = SelectObject(gdi.dc, dib);
        SetBkMode(gdi.dc, TRANSPARENT as i32);
        for t in &l.texts {
            if t.text.is_empty() {
                continue;
            }
            let sc = l.w / 360.0;
            let font = gdi.font(&t.font, sc);
            let old_font = SelectObject(gdi.dc, font);
            SetTextColor(gdi.dc, t.color.colorref());
            let mut r = RECT {
                left: t.x.round() as i32,
                top: t.y.round() as i32,
                right: (t.x + t.w).round() as i32,
                bottom: (t.y + t.h).round() as i32,
            };
            let align = match t.align {
                Align::Left => DT_LEFT,
                Align::Right => DT_RIGHT,
                Align::Center => DT_CENTER,
            };
            let ws: Vec<u16> = t.text.encode_utf16().collect();
            DrawTextW(
                gdi.dc,
                ws.as_ptr(),
                ws.len() as i32,
                &mut r,
                align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
            SelectObject(gdi.dc, old_font);
        }
        GdiFlush();
        let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), (w * h * 4) as usize);
        finish(gdi.dc, pixels, w, h);
        SelectObject(gdi.dc, old_bmp);
        DeleteObject(dib);
    }
}

/// Starts the control window process (`--window`). If one is already open, the
/// new process just brings it to the front and exits.
pub(crate) fn open_window() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--window").spawn();
    }
}

pub(crate) fn show_flyout() {
    // Clicking the icon while the flyout is open first deactivates (closes) it;
    // don't reopen it on the same click.
    let reopen_guard = with_app(|a| {
        a.flyout_closed_at
            .is_some_and(|t| t.elapsed() < Duration::from_millis(300))
    });
    if reopen_guard == Some(true) {
        return;
    }
    let existing = with_app(|a| a.flyout).unwrap_or(std::ptr::null_mut());
    if !existing.is_null() {
        // SAFETY: our window.
        unsafe { SetForegroundWindow(existing) };
        return;
    }
    let class = win::wide(FLYOUT_CLASS);
    let title = win::wide("OpenMode flyout");
    // SAFETY: class registered in `run`; created hidden and sized below.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return;
    }
    let pref = with_app(|a| a.config.theme).unwrap_or_default();
    let dark = pref.dark(win::apps_are_dark());
    let t = Theme::for_dark(dark);
    // SAFETY: valid window and attribute values of the documented sizes.
    unsafe {
        let round = DWMWCP_ROUND;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&round as *const i32).cast(),
            4,
        );
        let dark_flag: i32 = dark.into();
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark_flag as *const i32).cast(),
            4,
        );
        let border = t.line.colorref();
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            (&border as *const u32).cast(),
            4,
        );
    }
    let placed = with_app(|a| {
        a.flyout = hwnd;
        let l = a.flyout_layout(hwnd);
        let (x, y) = flyout_position(a.hwnd, l.w as i32, l.h as i32);
        let size = (l.w as i32, l.h as i32);
        a.flyout_layout = Some(l);
        (x, y, size)
    });
    if let Some((x, y, (w, h))) = placed {
        // SAFETY: our window; activation happens outside the app borrow.
        unsafe {
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_SHOWWINDOW);
            SetForegroundWindow(hwnd);
        }
    }
}

fn close_flyout(hwnd: HWND) {
    with_app(|a| {
        if a.flyout == hwnd {
            a.flyout = std::ptr::null_mut();
            a.flyout_layout = None;
            a.flyout_closed_at = Some(Instant::now());
        }
    });
    // SAFETY: our window; destroyed outside the app borrow.
    unsafe { DestroyWindow(hwnd) };
}

unsafe extern "system" fn flyout_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = unsafe_zeroed();
            // SAFETY: standard paint bracket for our window.
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            with_app(|a| {
                if let Some(l) = &a.flyout_layout {
                    paint_layout(hdc, l);
                }
            });
            // SAFETY: matches BeginPaint.
            unsafe { EndPaint(hwnd, &ps) };
            0
        }
        WM_ACTIVATE => {
            if (wparam & 0xFFFF) as u32 == WA_INACTIVE {
                // Defer: closing inside activation handling re-enters.
                // SAFETY: our window.
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
            }
            0
        }
        WM_CLOSE => {
            close_flyout(hwnd);
            0
        }
        WM_KEYDOWN => {
            match wparam as u16 {
                VK_ESCAPE => close_flyout(hwnd),
                VK_F5 => {
                    with_app(|a| a.refresh_async());
                }
                _ => {}
            }
            0
        }
        WM_LBUTTONUP => {
            let x = f32::from((lparam & 0xFFFF) as i16);
            let y = f32::from(((lparam >> 16) & 0xFFFF) as i16);
            let open = with_app(|a| a.flyout_layout.as_ref().is_some_and(|l| l.hit_open(x, y)))
                .unwrap_or(false);
            if open {
                // Outside the app borrow: closing the flyout re-enters.
                open_window();
                close_flyout(hwnd);
                return 0;
            }
            with_app(|a| {
                if a.flyout_layout
                    .as_ref()
                    .is_some_and(|l| l.hit_refresh(x, y))
                {
                    a.refresh_async();
                }
            });
            0
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// ---------------------------------------------------------------- menu

pub(crate) fn show_menu(hwnd: HWND) {
    let autostart = win::autostart_enabled();
    let on_taskbar = with_app(|a| a.config.show_taskbar).unwrap_or(true);
    let active = with_app(|a| a.snap.profile.clone()).flatten();
    let profiles = om_engine::profiles::default_dir()
        .map(|d| om_engine::profiles::list(&d).0)
        .unwrap_or_default();
    // SAFETY: standard popup-menu sequence on our own window; no app borrow is
    // held while TrackPopupMenu pumps messages.
    let cmd = unsafe {
        let menu = CreatePopupMenu();
        let open = win::wide("Open OpenMode");
        let refresh = win::wide("Refresh now");
        let auto = win::wide("Start with Windows");
        let taskbar = win::wide("Show battery on the taskbar");
        let exit = win::wide("Exit");
        AppendMenuW(menu, MF_STRING, CMD_OPEN, open.as_ptr());
        AppendMenuW(menu, MF_STRING, CMD_REFRESH, refresh.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        // Profile ▸ None / each saved profile; the one in force is checked.
        let sub = CreatePopupMenu();
        let none = win::wide("None");
        AppendMenuW(
            sub,
            MF_STRING | if active.is_none() { MF_CHECKED } else { 0 },
            CMD_PROFILE_NONE,
            none.as_ptr(),
        );
        let labels: Vec<Vec<u16>> = profiles
            .iter()
            .map(|p| {
                let rule = active.as_ref().is_some_and(|a| a.id == p.id && a.by_rule);
                win::wide(&if rule {
                    format!("{} (app rule)", p.name)
                } else {
                    p.name.clone()
                })
            })
            .collect();
        for (i, (p, label)) in profiles.iter().zip(&labels).enumerate().take(64) {
            let on = active.as_ref().is_some_and(|a| a.id == p.id);
            AppendMenuW(
                sub,
                MF_STRING | if on { MF_CHECKED } else { 0 },
                CMD_PROFILE_FIRST + i,
                label.as_ptr(),
            );
        }
        let profile_label = win::wide("Profile");
        AppendMenuW(
            menu,
            windows_sys::Win32::UI::WindowsAndMessaging::MF_POPUP,
            sub as usize,
            profile_label.as_ptr(),
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(
            menu,
            MF_STRING | if on_taskbar { MF_CHECKED } else { 0 },
            CMD_TASKBAR,
            taskbar.as_ptr(),
        );
        AppendMenuW(
            menu,
            MF_STRING | if autostart { MF_CHECKED } else { 0 },
            CMD_AUTOSTART,
            auto.as_ptr(),
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING, CMD_EXIT, exit.as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        cmd as usize
    };
    match cmd {
        CMD_OPEN => open_window(),
        CMD_REFRESH => {
            with_app(|a| a.refresh_async());
        }
        CMD_AUTOSTART => {
            win::set_autostart(!autostart);
        }
        CMD_TASKBAR => {
            with_app(|a| {
                a.config.show_taskbar = !on_taskbar;
                if let Some(p) = &a.config_path {
                    let _ = a.config.save(p);
                }
            });
            refresh_indicator(true);
        }
        CMD_EXIT => {
            // SAFETY: our window; WM_DESTROY removes the icon and quits.
            unsafe { DestroyWindow(hwnd) };
        }
        CMD_PROFILE_NONE => {
            with_app(|a| a.apply_manual_async(None));
        }
        c if (CMD_PROFILE_FIRST..CMD_PROFILE_FIRST + 64).contains(&c) => {
            if let Some(p) = profiles.into_iter().nth(c - CMD_PROFILE_FIRST) {
                with_app(|a| a.apply_manual_async(Some(p)));
            }
        }
        _ => {}
    }
}

/// A window came to the front: app rules, then the indicator's z-order.
pub(crate) fn foreground_changed(hwnd: HWND) {
    with_app(|a| {
        let App {
            rules,
            config,
            engine,
            ..
        } = a;
        rules.on_foreground(hwnd, &config.rules, engine);
    });
    // A new or newly active app can add or reflow taskbar buttons.
    crate::taskbar_apps::request();
    refresh_indicator(false);
}

unsafe extern "system" fn tray_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAY => {
            match lparam as u32 {
                WM_LBUTTONUP => show_flyout(),
                WM_LBUTTONDBLCLK => open_window(),
                WM_RBUTTONUP => show_menu(hwnd),
                _ => {}
            }
            0
        }
        WM_APP_SNAPSHOT => {
            with_app(App::on_snapshot);
            0
        }
        WM_APP_SHOW => {
            show_flyout();
            0
        }
        WM_APP_RULE_EXIT => {
            with_app(|a| {
                let App { rules, engine, .. } = a;
                rules.on_exit(wparam as u32, engine);
            });
            0
        }
        WM_APP_CONFIG => {
            with_app(App::reload_config);
            refresh_indicator(true);
            0
        }
        WM_SETTINGCHANGE => {
            // Light/dark switch: redraw the icon (taskbar theme) and the flyout.
            let is_theme = lparam != 0 && {
                let p = lparam as *const u16;
                let mut n = 0;
                // SAFETY: for WM_SETTINGCHANGE, a non-null lParam is a NUL-terminated
                // string; we stop at its NUL (or after 64 characters).
                while n < 64 && unsafe { *p.add(n) } != 0 {
                    n += 1;
                }
                // SAFETY: `n` characters were just read from `p`.
                String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) })
                    == "ImmersiveColorSet"
            };
            if is_theme {
                with_app(|a| {
                    a.update_tray(false);
                    if !a.flyout.is_null() {
                        a.relayout_flyout();
                    }
                });
            }
            // Theme, taskbar size or alignment may have changed.
            refresh_indicator(true);
            0
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            refresh_indicator(true);
            0
        }
        WM_APPBAR => {
            // ABN_FULLSCREENAPP is only a hint (it also fires for other
            // top-most windows); the indicator checks the real state itself.
            if matches!(wparam as u32, ABN_FULLSCREENAPP | ABN_POSCHANGED) {
                refresh_indicator(true);
            }
            0
        }
        WM_DESTROY => {
            // Unregister the app bar and hook while the window still exists.
            let indicator = with_app(|a| a.indicator.take()).flatten();
            drop(indicator);
            // SAFETY: our window, registered in `run`.
            unsafe { DeregisterShellHookWindow(hwnd) };
            remove_icon(hwnd);
            // SAFETY: called on this thread.
            unsafe { PostQuitMessage(0) };
            0
        }
        WM_APP_TASKBAR_APPS => {
            refresh_indicator(false);
            0
        }
        m if with_app(|a| a.shell_hook == m).unwrap_or(false) => {
            if matches!(wparam as u32, HSHELL_WINDOWCREATED | HSHELL_WINDOWDESTROYED) {
                crate::taskbar_apps::request();
            }
            0
        }
        m if with_app(|a| a.taskbar_created == m).unwrap_or(false) => {
            // Explorer restarted: our icon is gone, add it again.
            with_app(|a| a.update_tray(true));
            refresh_indicator(true);
            0
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn register_class(
    name: &str,
    proc_: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    style: u32,
) {
    let class = win::wide(name);
    // SAFETY: `class` outlives registration (classes copy the name); plain struct.
    unsafe {
        let wc = WNDCLASSW {
            style,
            lpfnWndProc: Some(proc_),
            hInstance: GetModuleHandleW(std::ptr::null()),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..unsafe_zeroed()
        };
        RegisterClassW(&wc);
    }
}

/// Creates the windows, starts the bridge from `engine`, and runs the message loop.
pub fn run(engine: Engine, config: Config, config_path: Option<PathBuf>) {
    let thresholds = Thresholds {
        low: config.low_battery_percent,
        critical: config.critical_battery_percent,
    };
    register_class(TRAY_CLASS, tray_proc, 0);
    register_class(FLYOUT_CLASS, flyout_proc, CS_DROPSHADOW);
    let class = win::wide(TRAY_CLASS);
    let title = win::wide("OpenMode tray");
    // A hidden top-level window (not message-only): it must receive broadcast
    // messages like TaskbarCreated and WM_SETTINGCHANGE.
    // SAFETY: class registered above.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return;
    }
    TRAY_HWND.store(hwnd as isize, Ordering::SeqCst);
    let tc = win::wide("TaskbarCreated");
    // SAFETY: valid string.
    let taskbar_created = unsafe { RegisterWindowMessageW(tc.as_ptr()) };
    // Windows opening/closing add/remove taskbar buttons: re-measure them.
    let sh = win::wide("SHELLHOOK");
    // SAFETY: valid string; our window (deregistered in WM_DESTROY).
    let shell_hook = unsafe {
        RegisterShellHookWindow(hwnd);
        RegisterWindowMessageW(sh.as_ptr())
    };
    crate::taskbar_apps::start(hwnd, WM_APP_TASKBAR_APPS);

    let engine = Arc::new(engine);
    // The control window (a separate process, DECISIONS #8) and tools talk to
    // the engine through these pipes.
    om_engine::ipc::pipe::serve(Arc::clone(&engine));
    // The profile picked last time; devices get it now or when they connect.
    if let Some(p) = config.profile.as_ref().and_then(|id| {
        om_engine::profiles::default_dir().and_then(|d| om_engine::profiles::load(&d, id).ok())
    }) {
        let _ = engine.apply_profile(Some(p), false);
    }
    let latest: Arc<Mutex<Option<Arc<Snapshot>>>> = Arc::new(Mutex::new(None));
    let snapshots = engine.subscribe();
    APP.with(|cell| {
        *cell.borrow_mut() = Some(App {
            hwnd,
            engine: Arc::clone(&engine),
            latest: Arc::clone(&latest),
            snap: Arc::new(Snapshot::default()),
            thresholds,
            alerts: Alerts::default(),
            icons: HashMap::new(),
            checked: win::local_hm(),
            taskbar_created,
            shell_hook,
            flyout: std::ptr::null_mut(),
            flyout_layout: None,
            flyout_closed_at: None,
            indicator: None,
            config,
            config_path,
            rules: crate::rules::Rules::new(hwnd, WM_APP_RULE_EXIT),
        });
    });
    with_app(|a| a.update_tray(true));
    let indicator = Indicator::new(hwnd, WM_APPBAR);
    with_app(|a| a.indicator = Some(indicator));
    refresh_indicator(true);

    // Bridge: engine snapshots -> this thread, without polling.
    let hwnd_bits = hwnd as isize;
    std::thread::Builder::new()
        .name("snapshot-bridge".into())
        .spawn(move || {
            while let Ok(s) = snapshots.recv() {
                if let Ok(mut l) = latest.lock() {
                    *l = Some(s);
                }
                // SAFETY: PostMessageW is thread-safe; a dead window just fails.
                if unsafe { PostMessageW(hwnd_bits as HWND, WM_APP_SNAPSHOT, 0, 0) } == 0 {
                    break;
                }
            }
        })
        .ok();

    // SAFETY: standard message loop on this thread.
    unsafe {
        let mut msg: MSG = unsafe_zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    TRAY_HWND.store(0, Ordering::SeqCst);

    // Tear down: icons, then the engine (joins its worker).
    let app = APP.with(|cell| cell.borrow_mut().take());
    if let Some(mut a) = app {
        for (_, h) in a.icons.drain() {
            // SAFETY: icons we created.
            unsafe { DestroyIcon(h) };
        }
        drop(a);
    }
    drop(engine);
}
