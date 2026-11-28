//! Measures the real mouse report rate with the Raw Input API: every mouse
//! report Windows receives becomes one WM_INPUT. While the mouse moves
//! continuously, reports per second = the polling rate.

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::{RAWINPUTDEVICE, RIDEV_INPUTSINK, RegisterRawInputDevices};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, HWND_MESSAGE, MSG, PM_REMOVE,
    PeekMessageW, RegisterClassW, WM_INPUT, WNDCLASSW,
};

static mut COUNT: u64 = 0;

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_INPUT {
        // SAFETY: single-threaded spike; only this thread touches COUNT.
        unsafe { COUNT += 1 };
    }
    // SAFETY: default handling (also frees the raw input buffer).
    unsafe { DefWindowProcW(h, m, w, l) }
}

/// Counts mouse reports for `secs` seconds and returns the busiest 100 ms
/// window × 10, i.e. the rate while the mouse was really moving.
pub fn measure(secs: f32) -> u32 {
    let class: Vec<u16> = "op_s3_ratemeter\0".encode_utf16().collect();
    // SAFETY: plain Win32 setup on this thread; pointers outlive the calls.
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        let rid = RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x02,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        };
        RegisterRawInputDevices(&rid, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32);

        COUNT = 0;
        let start = Instant::now();
        let mut buckets = Vec::new();
        let mut bucket_start = start;
        let mut last = 0u64;
        let mut msg: MSG = std::mem::zeroed();
        while start.elapsed() < Duration::from_secs_f32(secs) {
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
            if bucket_start.elapsed() >= Duration::from_millis(100) {
                buckets.push(COUNT - last);
                last = COUNT;
                bucket_start = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let rid = RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x02,
            dwFlags: windows_sys::Win32::UI::Input::RIDEV_REMOVE,
            hwndTarget: std::ptr::null_mut(),
        };
        RegisterRawInputDevices(&rid, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
        DestroyWindow(hwnd);
        buckets.iter().copied().max().unwrap_or(0) as u32 * 10
    }
}
