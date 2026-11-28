//! Measures the real mouse report rate with the Raw Input API, the way
//! polling-rate testers do.
//!
//! Windows 11 caps raw input for *background* windows at roughly 125 Hz, so
//! the measurement runs in a visible window and only counts while that window
//! is in the foreground. It uses a blocking message loop (sleeping would let
//! Windows merge WM_INPUT messages), timestamps every report from the chosen
//! mouse, and reports the busiest 200 ms window.

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::{
    GetRawInputData, GetRawInputDeviceInfoW, HRAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RID_HEADER, RIDEV_INPUTSINK, RIDEV_REMOVE, RIDI_DEVICENAME, RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetForegroundWindow, GetMessageW, KillTimer, MSG, PostQuitMessage, RegisterClassW,
    SW_SHOW, SetForegroundWindow, SetTimer, SetWindowTextW, ShowWindow, WM_INPUT, WM_TIMER,
    WNDCLASSW, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW,
};

struct State {
    hwnd: HWND,
    stamps: Vec<Instant>,
    want: String,
    seen: Vec<(HANDLE, bool)>,
    started: Option<Instant>,
    secs: f32,
}

static mut STATE: Option<State> = None;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn device_matches(st: &mut State, dev: HANDLE) -> bool {
    if let Some(&(_, m)) = st.seen.iter().find(|(h, _)| *h == dev) {
        return m;
    }
    let mut name = [0u16; 512];
    let mut len = name.len() as u32;
    // SAFETY: valid device handle from the header and a writable buffer of `len` chars.
    let n = unsafe { GetRawInputDeviceInfoW(dev, RIDI_DEVICENAME, name.as_mut_ptr().cast(), &mut len) };
    let path = if (n as i32) > 0 { String::from_utf16_lossy(&name[..n as usize]).to_lowercase() } else { String::new() };
    let m = path.contains(&st.want);
    st.seen.push((dev, m));
    m
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_INPUT => {
            // SAFETY: single-threaded spike; only this thread touches STATE.
            if let Some(st) = unsafe { (*std::ptr::addr_of_mut!(STATE)).as_mut() } {
                // SAFETY: plain data out-struct; zero is valid.
                let mut hdr: RAWINPUTHEADER = unsafe { std::mem::zeroed() };
                let mut size = std::mem::size_of::<RAWINPUTHEADER>() as u32;
                // SAFETY: lParam is this WM_INPUT's HRAWINPUT; header-only read.
                let got = unsafe {
                    GetRawInputData(l as HRAWINPUT, RID_HEADER, (&mut hdr as *mut RAWINPUTHEADER).cast(), &mut size, size)
                };
                // SAFETY: plain call.
                let foreground = unsafe { GetForegroundWindow() } == st.hwnd;
                if got as i32 > 0 && foreground && device_matches(st, hdr.hDevice) {
                    let now = Instant::now();
                    if st.started.is_none() {
                        st.started = Some(now);
                        let t = wide("Measuring... keep moving the mouse in circles");
                        // SAFETY: our window, valid string; the timer ends the loop.
                        unsafe {
                            SetWindowTextW(h, t.as_ptr());
                            SetTimer(h, 1, (st.secs * 1000.0) as u32, None);
                        }
                    }
                    st.stamps.push(now);
                }
            }
            // SAFETY: default handling frees the raw input data.
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        WM_TIMER => {
            // SAFETY: our timer on this thread.
            unsafe {
                KillTimer(h, 1);
                PostQuitMessage(0);
            }
            0
        }
        // SAFETY: default handling (also lets the user close the window).
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}

/// Result of one measurement.
pub struct Measured {
    /// Reports in the busiest 200 ms window, as reports per second.
    pub peak_hz: u32,
    pub total: usize,
}

/// Opens a window; once it has focus, counts reports from the device whose
/// path contains `device` for `secs` seconds from the first movement.
pub fn measure(device: &str, secs: f32) -> Measured {
    let class = wide("op_s3_ratemeter3");
    let title = wide("Rate check - click here, then move the mouse in fast circles");
    // SAFETY: plain Win32 setup and a blocking message loop on this thread;
    // pointers outlive the calls; STATE is only touched on this thread.
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            720,
            480,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        STATE = Some(State { hwnd, stamps: Vec::with_capacity(40_000), want: device.to_lowercase(), seen: Vec::new(), started: None, secs });
        let rid = RAWINPUTDEVICE { usUsagePage: 0x01, usUsage: 0x02, dwFlags: RIDEV_INPUTSINK, hwndTarget: hwnd };
        RegisterRawInputDevices(&rid, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
        let rid = RAWINPUTDEVICE { usUsagePage: 0x01, usUsage: 0x02, dwFlags: RIDEV_REMOVE, hwndTarget: std::ptr::null_mut() };
        RegisterRawInputDevices(&rid, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
        DestroyWindow(hwnd);
        let st = (*std::ptr::addr_of_mut!(STATE)).take().expect("state");
        let win = Duration::from_millis(200);
        let (mut best, mut j) = (0usize, 0usize);
        for i in 0..st.stamps.len() {
            while st.stamps[i] - st.stamps[j] > win {
                j += 1;
            }
            best = best.max(i - j + 1);
        }
        Measured { peak_hz: (best * 5) as u32, total: st.stamps.len() }
    }
}
