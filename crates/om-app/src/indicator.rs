//! The taskbar indicator window (DECISIONS #10): a layered, top-most,
//! never-activating popup placed over the taskbar just left of the tray.
//!
//! - Placement: `Shell_TrayWnd` → `TrayNotifyWnd` (the tray area); hidden if
//!   that is missing, if the app buttons would be covered, for left/right or
//!   auto-hiding taskbars, and while a full-screen app runs.
//! - Drawing: tiny-skia glyphs + GDI text rendered white-on-black as an alpha
//!   mask, composed into premultiplied BGRA for `UpdateLayeredWindow`.
//! - Staying on top: re-asserted on foreground changes (`SetWinEventHook`),
//!   which is event-driven; there is no timer.

use std::cell::RefCell;

use om_engine::Snapshot;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateDIBSection, DIB_RGB_COLORS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    DeleteObject, DrawTextW, GdiFlush, GetDC, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST,
    MONITORINFO, MonitorFromWindow, ReleaseDC, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Shell::{
    ABE_BOTTOM, ABE_TOP, ABM_GETSTATE, ABM_GETTASKBARPOS, ABM_NEW, ABM_REMOVE, ABS_AUTOHIDE,
    APPBARDATA, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHAppBarMessage,
    SHQueryUserNotificationState,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, EVENT_SYSTEM_FOREGROUND, FindWindowExW, FindWindowW,
    GetClassNameW, GetForegroundWindow, GetWindowRect, HWND_TOPMOST, IDC_HAND, LoadCursorW,
    MA_NOACTIVATE, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_RBUTTONUP, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::app::Gdi;
use crate::flyout::Font;
use crate::model::Thresholds;
use crate::taskbar::{self, Layout};
use crate::theme::Theme;
use crate::win;

const CLASS: &str = "openmode_taskbar";

/// Why the indicator is hidden (for logs and tests of the decision).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hidden {
    TurnedOff,
    NoDevices,
    FullScreen,
    AutoHide,
    SideTaskbar,
    NoTray,
    NoRoom,
}

/// What was last drawn, to skip redundant redraws.
#[derive(Debug, Clone, PartialEq)]
struct Drawn {
    x: i32,
    y: i32,
    generation: u64,
    dark: bool,
    dpi: u32,
    w: i32,
}

pub struct Indicator {
    hwnd: HWND,
    owner: HWND,
    hook: HWINEVENTHOOK,
    drawn: Option<Drawn>,
    pub hidden: Option<Hidden>,
}

thread_local! {
    /// The tray window, for the indicator's click handling.
    static OWNER: RefCell<HWND> = const { RefCell::new(std::ptr::null_mut()) };
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // Clicks must never take focus away from the game or app in front.
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_LBUTTONUP => {
            crate::app::show_flyout();
            0
        }
        WM_RBUTTONUP => {
            let owner = OWNER.with(|o| *o.borrow());
            crate::app::show_menu(owner);
            0
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn on_foreground(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // Another window came to the front (possibly the taskbar itself, or a
    // full-screen game): re-check visibility and z-order.
    crate::app::foreground_changed(_hwnd);
}

fn find_child(parent: HWND, class: &str) -> HWND {
    let c = win::wide(class);
    // SAFETY: valid class name; null window title.
    unsafe { FindWindowExW(parent, std::ptr::null_mut(), c.as_ptr(), std::ptr::null()) }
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

fn appbar(owner: HWND) -> APPBARDATA {
    // SAFETY: plain data; zero is valid.
    let mut a: APPBARDATA = unsafe { std::mem::zeroed() };
    a.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
    a.hWnd = owner;
    a
}

/// A full-screen app (game, video, presentation) is in front: either Windows
/// says so, or the foreground window covers its whole monitor (borderless
/// full-screen games). The desktop and the taskbar do not count.
fn fullscreen_now() -> bool {
    let mut state = 0;
    // SAFETY: valid out pointer.
    let ok = unsafe { SHQueryUserNotificationState(&mut state) } == 0;
    if ok
        && matches!(
            state,
            QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE
        )
    {
        return true;
    }
    // SAFETY: plain calls with valid out pointers and buffer lengths.
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return false;
        }
        let mut class = [0u16; 32];
        let n = GetClassNameW(fg, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        let class = String::from_utf16_lossy(&class[..n]);
        if matches!(
            class.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return false;
        }
        let Some(r) = rect(fg) else { return false };
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
            return false;
        }
        let m = mi.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

impl Indicator {
    /// Creates the (hidden) window, the foreground hook and the app bar used
    /// for full-screen notifications (sent to `owner` as `appbar_msg`).
    pub fn new(owner: HWND, appbar_msg: u32) -> Self {
        OWNER.with(|o| *o.borrow_mut() = owner);
        let class = win::wide(CLASS);
        let title = win::wide("OpenMode battery");
        // SAFETY: standard class registration and window creation; strings
        // outlive the calls.
        let hwnd = unsafe {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc_),
                hInstance: GetModuleHandleW(std::ptr::null()),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_HAND),
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&wc);
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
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
        // SAFETY: the callback is a plain function; out-of-context hooks run
        // on this thread's message loop.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                std::ptr::null_mut(),
                Some(on_foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        let mut a = appbar(owner);
        a.uCallbackMessage = appbar_msg;
        // SAFETY: valid APPBARDATA; we never call ABM_SETPOS, so no space is reserved.
        unsafe { SHAppBarMessage(ABM_NEW, &mut a) };
        Self {
            hwnd,
            owner,
            hook,
            drawn: None,
            hidden: Some(Hidden::NoDevices),
        }
    }

    fn hide(&mut self, why: Hidden) {
        if self.hidden != Some(why) && om_devices::trace_engine() {
            eprintln!("indicator: hidden ({why:?})");
        }
        if self.hidden != Some(why) && self.hidden.is_none() {
            // SAFETY: our window.
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
        self.hidden = Some(why);
        self.drawn = None;
    }

    /// Places and draws the indicator for `snap`, or hides it. `force`
    /// redraws even if nothing seems to have changed (theme switch).
    pub fn update(&mut self, snap: &Snapshot, thresholds: Thresholds, enabled: bool, force: bool) {
        if self.hwnd.is_null() {
            return;
        }
        if !enabled {
            return self.hide(Hidden::TurnedOff);
        }
        if snap.devices.is_empty() {
            return self.hide(Hidden::NoDevices);
        }
        if fullscreen_now() {
            return self.hide(Hidden::FullScreen);
        }
        let mut a = appbar(self.owner);
        // SAFETY: valid APPBARDATA.
        let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut a) } as u32;
        if state & ABS_AUTOHIDE != 0 {
            return self.hide(Hidden::AutoHide);
        }
        // SAFETY: valid APPBARDATA (out: rc, uEdge).
        unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut a) };
        if a.uEdge != ABE_BOTTOM && a.uEdge != ABE_TOP {
            return self.hide(Hidden::SideTaskbar);
        }

        let tray_class = win::wide("Shell_TrayWnd");
        // SAFETY: valid class name.
        let taskbar = unsafe { FindWindowW(tray_class.as_ptr(), std::ptr::null()) };
        let (Some(bar), Some(notify)) = (rect(taskbar), rect(find_child(taskbar, "TrayNotifyWnd")))
        else {
            return self.hide(Hidden::NoTray);
        };
        // Where the app buttons end. Windows 10: ReBarWindow32 → MSTaskSwWClass.
        // Windows 11 keeps that window but its size is stale (the real buttons
        // are XAML and can reach much further right), so UI Automation's
        // measurement wins when it is further right.
        let legacy = rect(find_child(
            find_child(taskbar, "ReBarWindow32"),
            "MSTaskSwWClass",
        ))
        .map(|b| b.right);
        let buttons_right = legacy.max(crate::taskbar_apps::right_edge());

        // SAFETY: valid window.
        let dpi = unsafe { GetDpiForWindow(taskbar) }.max(96);
        let scale = dpi as f32 / 96.0;
        let dark = win::taskbar_is_dark();
        let theme = Theme::for_dark(dark);
        let height = (bar.bottom - bar.top) as f32;
        let gdi = RefCell::new(Gdi::for_mask());
        let measure = |f: &Font, s: &str, sc: f32| gdi.borrow_mut().measure(f, s, sc);
        let Some(l) = taskbar::layout(snap, theme, thresholds, scale, height, &measure) else {
            return self.hide(Hidden::NoDevices);
        };
        let w = l.w as i32;
        let x = notify.left - w;
        let y = bar.top;
        if buttons_right.is_some_and(|r| r > x - (4.0 * scale) as i32) || x < bar.left {
            return self.hide(Hidden::NoRoom);
        }

        let now = Drawn {
            x,
            y,
            generation: snap.generation,
            dark,
            dpi,
            w,
        };
        if !force && self.drawn.as_ref() == Some(&now) {
            // Same picture in the same place: only make sure we stay on top.
            // SAFETY: our window; no activation.
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
            return;
        }
        let mut gdi = gdi.into_inner();
        if om_devices::trace_engine() {
            eprintln!(
                "indicator: drawing {} devices at {x},{y} size {w}x{}",
                snap.devices.len(),
                l.h
            );
        }
        if self.draw(&l, &mut gdi, x, y) {
            let was_hidden = self.hidden.is_some();
            self.hidden = None;
            self.drawn = Some(now);
            // SAFETY: our window; shown without activation, kept top-most.
            unsafe {
                if was_hidden {
                    ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                }
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    /// Renders `l` and pushes it to the layered window at (x, y).
    fn draw(&self, l: &Layout, gdi: &mut Gdi, x: i32, y: i32) -> bool {
        let shapes = taskbar::render_shapes(l);
        let (w, h) = (shapes.width() as i32, shapes.height() as i32);
        // SAFETY: plain data; zero is valid.
        let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            // SAFETY: plain data; zero is valid.
            ..unsafe { std::mem::zeroed() }
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        // SAFETY: a w×h 32-bit DIB selected into the mask DC; the text is drawn
        // white on black, read back, replaced by the composed pixels, and the
        // DIB is pushed with UpdateLayeredWindow. Everything created here is
        // released before returning.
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
                return false;
            }
            let len = (w * h * 4) as usize;
            let px = std::slice::from_raw_parts_mut(bits.cast::<u8>(), len);
            px.fill(0);
            let old = SelectObject(gdi.dc, dib);
            SetBkMode(gdi.dc, TRANSPARENT as i32);
            SetTextColor(gdi.dc, 0x00FF_FFFF);
            for it in &l.items {
                let font = gdi.font(&taskbar::TEXT, l.scale);
                let of = SelectObject(gdi.dc, font);
                let ws: Vec<u16> = it.text.encode_utf16().collect();
                let mut r = RECT {
                    left: it.text_x as i32,
                    top: 0,
                    right: (it.text_x + it.text_w) as i32 + 2,
                    bottom: h,
                };
                DrawTextW(
                    gdi.dc,
                    ws.as_ptr(),
                    ws.len() as i32,
                    &mut r,
                    DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
                SelectObject(gdi.dc, of);
            }
            GdiFlush();
            let composed = taskbar::compose(l, &shapes, px);
            px.copy_from_slice(&composed);

            let screen = GetDC(std::ptr::null_mut());
            let pos = POINT { x, y };
            let size = SIZE { cx: w, cy: h };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let ok = UpdateLayeredWindow(
                self.hwnd, screen, &pos, &size, gdi.dc, &src, 0, &blend, ULW_ALPHA,
            ) != 0;
            if !ok && om_devices::trace_engine() {
                eprintln!(
                    "indicator: UpdateLayeredWindow failed ({})",
                    windows_sys::Win32::Foundation::GetLastError()
                );
            }
            ReleaseDC(std::ptr::null_mut(), screen);
            SelectObject(gdi.dc, old);
            DeleteObject(dib);
            ok
        }
    }
}

impl Drop for Indicator {
    fn drop(&mut self) {
        let mut a = appbar(self.owner);
        // SAFETY: our app bar registration, hook and window, each released once.
        unsafe {
            SHAppBarMessage(ABM_REMOVE, &mut a);
            if !self.hook.is_null() {
                UnhookWinEvent(self.hook);
            }
            windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(self.hwnd);
        }
    }
}
