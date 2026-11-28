//! Measures the real mouse report rate with the Raw Input API, the way
//! polling-rate testers do: a blocking message loop (no sleeping, which
//! would let Windows merge WM_INPUT messages), one timestamp per report from
//! the chosen mouse, and the busiest window while the mouse was moving.

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::{
    GetRawInputData, GetRawInputDeviceInfoW, HRAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RID_HEADER, RIDEV_INPUTSINK, RIDEV_REMOVE, RIDI_DEVICENAME, RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE,
    KillTimer, MSG, PostQuitMessage, RegisterClassW, SetTimer, WM_INPUT, WM_TIMER, WNDCLASSW,
};

struct State {
    stamps: Vec<Instant>,
    /// Lower-case substring of the device path to count (e.g. "vid_046d&pid_c54d").
    want: String,
    /// Device handles already checked: (handle, matches).
    seen: Vec<(HANDLE, bool)>,
}

static mut STATE: Option<State> = None;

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
            let st = unsafe { (*std::ptr::addr_of_mut!(STATE)).as_mut() };
            if let Some(st) = st {
                // SAFETY: plain data out-struct; zero is valid.
                let mut hdr: RAWINPUTHEADER = unsafe { std::mem::zeroed() };
                let mut size = std::mem::size_of::<RAWINPUTHEADER>() as u32;
                // SAFETY: lParam is the HRAWINPUT of this WM_INPUT; header-only read.
                let got = unsafe {
                    GetRawInputData(l as HRAWINPUT, RID_HEADER, (&mut hdr as *mut RAWINPUTHEADER).cast(), &mut size, size)
                };
                if got as i32 > 0 && device_matches(st, hdr.hDevice) {
                    st.stamps.push(Instant::now());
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
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}

/// Result of one measurement.
pub struct Measured {
    /// Reports in the busiest 200 ms window, as reports per second.
    pub peak_hz: u32,
    pub total: usize,
}

/// Counts reports from the device whose path contains `device` for `secs`.
pub fn measure(device: &str, secs: f32) -> Measured {
    let class: Vec<u16> = "op_s3_ratemeter2\0".encode_utf16().collect();
    // SAFETY: plain Win32 setup and a blocking message loop on this thread;
    // pointers outlive the calls; STATE is only touched on this thread.
    unsafe {
        STATE = Some(State { stamps: Vec::with_capacity(20_000), want: device.to_lowercase(), seen: Vec::new() });
        let hinst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(0, class.as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), hinst, std::ptr::null());
        let rid = RAWINPUTDEVICE { usUsagePage: 0x01, usUsage: 0x02, dwFlags: RIDEV_INPUTSINK, hwndTarget: hwnd };
        RegisterRawInputDevices(&rid, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
        SetTimer(hwnd, 1, (secs * 1000.0) as u32, None);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
        let rid = RAWINPUTDEVICE { usUsagePage: 0x01, usUsage: 0x02, dwFlags: RIDEV_REMOVE, hwndTarget: std::ptr::null_mut() };
        RegisterRawInputDevices(&rid, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
        DestroyWindow(hwnd);
        let st = (*std::ptr::addr_of_mut!(STATE)).take().expect("state");
        // Busiest 200 ms window (two pointers over the sorted stamps).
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
