//! HID and monitor arrival/removal via `RegisterDeviceNotification` (proved
//! in spike S4), and display-mode changes (`WM_DISPLAYCHANGE`).
//! A hidden window on its own thread; no polling. It is top-level (never
//! shown, not in Alt+Tab) because broadcasts like `WM_DISPLAYCHANGE` skip
//! message-only windows.

use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::thread::JoinHandle;

use crossbeam_channel::Sender;
use windows_sys::Win32::Devices::Display::GUID_DEVINTERFACE_MONITOR;
use windows_sys::Win32::Devices::HumanInterfaceDevice::GUID_DEVINTERFACE_HID;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DBT_DEVICEARRIVAL, DBT_DEVICEREMOVECOMPLETE, DBT_DEVTYP_DEVICEINTERFACE,
    DEV_BROADCAST_DEVICEINTERFACE_W, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DestroyWindow,
    DispatchMessageW, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW, MSG, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterDeviceNotificationW, SetWindowLongPtrW,
    TranslateMessage, UnregisterDeviceNotification, WM_CLOSE, WM_DESTROY, WM_DEVICECHANGE,
    WM_DISPLAYCHANGE, WNDCLASSW, WS_EX_TOOLWINDOW,
};

use crate::worker::Msg;

pub(crate) struct Hotplug {
    hwnd: Arc<AtomicIsize>,
    thread: Option<JoinHandle<()>>,
}

impl Hotplug {
    pub(crate) fn spawn(tx: Sender<Msg>) -> Self {
        let hwnd = Arc::new(AtomicIsize::new(0));
        let h = Arc::clone(&hwnd);
        let thread = std::thread::Builder::new()
            .name("hotplug".into())
            .spawn(move || run(tx, &h))
            .ok();
        Self { hwnd, thread }
    }
}

impl Drop for Hotplug {
    fn drop(&mut self) {
        let h = self.hwnd.load(Ordering::SeqCst) as HWND;
        if !h.is_null() {
            // SAFETY: PostMessageW is thread-safe; the window lives until WM_DESTROY.
            unsafe { PostMessageW(h, WM_CLOSE, 0, 0) };
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }
}

fn guid_eq(a: &windows_sys::core::GUID, b: &windows_sys::core::GUID) -> bool {
    (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
}

/// Sends `msg` to the worker through the window's `Sender`.
fn send(hwnd: HWND, msg: Msg) {
    // SAFETY: GWLP_USERDATA holds the `Sender` pointer set in `run`, valid
    // for the window's lifetime; this runs on the window's thread.
    let tx = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Sender<Msg>;
    if !tx.is_null() {
        // SAFETY: see above; we only borrow it.
        let _ = unsafe { &*tx }.send(msg);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_DEVICECHANGE => {
            let event = wparam as u32;
            if event == DBT_DEVICEARRIVAL || event == DBT_DEVICEREMOVECOMPLETE {
                let p = lparam as *const DEV_BROADCAST_DEVICEINTERFACE_W;
                // SAFETY: for these two events Windows passes a broadcast
                // header; it is a device-interface one when the type says so.
                let monitor = !p.is_null()
                    && unsafe {
                        (*p).dbcc_devicetype == DBT_DEVTYP_DEVICEINTERFACE
                            && guid_eq(&(*p).dbcc_classguid, &GUID_DEVINTERFACE_MONITOR)
                    };
                send(hwnd, if monitor { Msg::Displays } else { Msg::Hotplug });
            }
            1
        }
        WM_DISPLAYCHANGE => {
            send(hwnd, Msg::Displays);
            // SAFETY: default handling too (other code may rely on it).
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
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

fn run(tx: Sender<Msg>, hwnd_out: &AtomicIsize) {
    let class: Vec<u16> = "op_engine_hotplug\0".encode_utf16().collect();
    let tx = Box::new(tx);
    // SAFETY: standard Win32 window setup on this thread; every pointer passed
    // outlives the call, and `tx` outlives the window (dropped after the loop).
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        // Top-level so it gets WM_DISPLAYCHANGE; no WS_VISIBLE and never
        // shown, so it takes no focus; a tool window stays out of Alt+Tab.
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*tx as *const Sender<Msg> as isize);
        hwnd_out.store(hwnd as isize, Ordering::SeqCst);

        let mut filter: DEV_BROADCAST_DEVICEINTERFACE_W = std::mem::zeroed();
        filter.dbcc_size = std::mem::size_of::<DEV_BROADCAST_DEVICEINTERFACE_W>() as u32;
        filter.dbcc_devicetype = DBT_DEVTYP_DEVICEINTERFACE;
        filter.dbcc_classguid = GUID_DEVINTERFACE_HID;
        let notify = RegisterDeviceNotificationW(
            hwnd,
            &filter as *const _ as *const core::ffi::c_void,
            DEVICE_NOTIFY_WINDOW_HANDLE,
        );
        filter.dbcc_classguid = GUID_DEVINTERFACE_MONITOR;
        let notify_monitors = RegisterDeviceNotificationW(
            hwnd,
            &filter as *const _ as *const core::ffi::c_void,
            DEVICE_NOTIFY_WINDOW_HANDLE,
        );

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        for n in [notify, notify_monitors] {
            if !n.is_null() {
                UnregisterDeviceNotification(n);
            }
        }
    }
    hwnd_out.store(0, Ordering::SeqCst);
    drop(tx);
}
