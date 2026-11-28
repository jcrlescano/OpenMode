//! Spike S4: does RegisterDeviceNotification (GUID_DEVINTERFACE_HID) fire on
//! unplug/replug of the Logitech receiver and the HyperX dongle?
//!
//! A message-only window registers for HID interface arrival/removal and
//! prints each event with a timestamp and the VID/PID parsed from the path.
//! Ctrl+C to stop. Uses no polling: the thread sleeps in GetMessageW.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Instant;

use windows_sys::Win32::Devices::HumanInterfaceDevice::GUID_DEVINTERFACE_HID;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DBT_DEVICEARRIVAL, DBT_DEVICEREMOVECOMPLETE, DBT_DEVTYP_DEVICEINTERFACE,
    DEV_BROADCAST_DEVICEINTERFACE_W, DEV_BROADCAST_HDR, DEVICE_NOTIFY_WINDOW_HANDLE,
    DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterDeviceNotificationW, TranslateMessage,
    UnregisterDeviceNotification, WM_CLOSE, WM_DESTROY, WM_DEVICECHANGE, WNDCLASSW,
};

static START: OnceLock<Instant> = OnceLock::new();
static HWND_BITS: AtomicIsize = AtomicIsize::new(0);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Pulls `VID_xxxx&PID_xxxx` out of a device interface path.
fn vid_pid(path: &str) -> String {
    let up = path.to_ascii_uppercase();
    let grab = |key: &str| {
        up.find(key)
            .map(|i| up[i + key.len()..].chars().take(4).collect::<String>())
    };
    match (grab("VID_"), grab("PID_")) {
        (Some(v), Some(p)) => format!("{v}:{p}"),
        _ => "????:????".into(),
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_DEVICECHANGE => {
            let event = wparam as u32;
            if (event == DBT_DEVICEARRIVAL || event == DBT_DEVICEREMOVECOMPLETE) && lparam != 0 {
                // SAFETY: for these events lparam points to a DEV_BROADCAST_HDR.
                let hdr = unsafe { &*(lparam as *const DEV_BROADCAST_HDR) };
                if hdr.dbch_devicetype == DBT_DEVTYP_DEVICEINTERFACE {
                    let di = lparam as *const DEV_BROADCAST_DEVICEINTERFACE_W;
                    // SAFETY: dbcc_name is a NUL-terminated UTF-16 string inside the struct,
                    // valid for the duration of this message.
                    let name = unsafe {
                        let p = std::ptr::addr_of!((*di).dbcc_name) as *const u16;
                        let mut len = 0;
                        while *p.add(len) != 0 {
                            len += 1;
                        }
                        String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
                    };
                    let t = START
                        .get()
                        .map(|s| s.elapsed().as_secs_f64())
                        .unwrap_or(0.0);
                    let what = if event == DBT_DEVICEARRIVAL {
                        "ARRIVAL"
                    } else {
                        "REMOVAL"
                    };
                    println!("{t:>9.3}s  {what:<7}  {}  {name}", vid_pid(&name));
                }
            }
            1
        }
        WM_CLOSE => {
            // SAFETY: hwnd is our window.
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            // SAFETY: called on the window's thread.
            unsafe { PostQuitMessage(0) };
            0
        }
        // SAFETY: default handling for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn post_close() {
    let h = HWND_BITS.load(Ordering::SeqCst) as HWND;
    if !h.is_null() {
        // SAFETY: PostMessageW is thread-safe; the window lives until WM_DESTROY.
        unsafe { PostMessageW(h, WM_CLOSE, 0, 0) };
    }
}

fn main() {
    START.get_or_init(Instant::now);
    let class = wide("op_s4_hotplug");

    // SAFETY: plain Win32 window setup on this thread; all pointers outlive the calls.
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: class.as_ptr(),
            // SAFETY: WNDCLASSW is plain data; zero is valid for the remaining fields.
            ..std::mem::zeroed()
        };
        assert!(RegisterClassW(&wc) != 0, "RegisterClassW failed");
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
        assert!(!hwnd.is_null(), "CreateWindowExW failed");
        HWND_BITS.store(hwnd as isize, Ordering::SeqCst);

        let mut filter: DEV_BROADCAST_DEVICEINTERFACE_W = std::mem::zeroed();
        filter.dbcc_size = std::mem::size_of::<DEV_BROADCAST_DEVICEINTERFACE_W>() as u32;
        filter.dbcc_devicetype = DBT_DEVTYP_DEVICEINTERFACE;
        filter.dbcc_classguid = GUID_DEVINTERFACE_HID;
        let notify = RegisterDeviceNotificationW(
            hwnd,
            &filter as *const _ as *const core::ffi::c_void,
            DEVICE_NOTIFY_WINDOW_HANDLE,
        );
        assert!(!notify.is_null(), "RegisterDeviceNotificationW failed");

        ctrlc::set_handler(post_close).expect("ctrl+c handler");

        println!("listening for HID arrival/removal (GUID_DEVINTERFACE_HID). Unplug and replug");
        println!("the Logitech receiver and the HyperX dongle; Ctrl+C to stop.\n");

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        UnregisterDeviceNotification(notify);
    }
    println!("stopped");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vid_pid() {
        assert_eq!(
            vid_pid(
                r"\\?\HID#VID_046D&PID_C54D&MI_02&Col02#7&10d022e2&0&0001#{4d1e55b2-f16f-11cf-88cb-001111000030}"
            ),
            "046D:C54D"
        );
        assert_eq!(vid_pid("nothing"), "????:????");
    }
}
