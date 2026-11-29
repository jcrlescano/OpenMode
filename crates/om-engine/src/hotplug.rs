//! HID arrival/removal via `RegisterDeviceNotification` (proved in spike S4).
//! A message-only window on its own thread; no polling.

use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::thread::JoinHandle;

use crossbeam_channel::Sender;
use windows_sys::Win32::Devices::HumanInterfaceDevice::GUID_DEVINTERFACE_HID;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DBT_DEVICEARRIVAL, DBT_DEVICEREMOVECOMPLETE, DBT_DEVTYP_DEVICEINTERFACE,
    DEV_BROADCAST_DEVICEINTERFACE_W, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DestroyWindow,
    DispatchMessageW, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW, HWND_MESSAGE, MSG,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterDeviceNotificationW, SetWindowLongPtrW,
    TranslateMessage, UnregisterDeviceNotification, WM_CLOSE, WM_DESTROY, WM_DEVICECHANGE,
    WNDCLASSW,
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

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_DEVICECHANGE => {
            let event = wparam as u32;
            if event == DBT_DEVICEARRIVAL || event == DBT_DEVICEREMOVECOMPLETE {
                // SAFETY: GWLP_USERDATA holds the `Sender` pointer set in `run`,
                // valid for the window's lifetime.
                let tx = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Sender<Msg>;
                if !tx.is_null() {
                    // SAFETY: see above; we only borrow it.
                    let _ = unsafe { &*tx }.send(Msg::Hotplug);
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

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if !notify.is_null() {
            UnregisterDeviceNotification(notify);
        }
    }
    hwnd_out.store(0, Ordering::SeqCst);
    drop(tx);
}
