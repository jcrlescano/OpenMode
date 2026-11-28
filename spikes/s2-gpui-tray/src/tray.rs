//! Win32 tray icon on its own thread with its own message loop. It talks to
//! GPUI only through an unbounded channel, so neither side blocks the other.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::thread::JoinHandle;

use futures::channel::mpsc::UnboundedSender;
use std::sync::Mutex;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, HWND_MESSAGE, IDI_APPLICATION, LoadIconW,
    MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP, WM_CLOSE, WM_DESTROY,
    WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW,
};

use crate::TrayEvent;

const WM_TRAY: u32 = WM_APP + 1;
const CMD_OPEN: usize = 1;
const CMD_EXIT: usize = 2;

static HWND_BITS: AtomicIsize = AtomicIsize::new(0);
static SENDER: Mutex<Option<UnboundedSender<TrayEvent>>> = Mutex::new(None);

pub struct Tray {
    thread: Option<JoinHandle<()>>,
}

impl Tray {
    /// Removes the icon and joins the tray thread.
    pub fn shutdown(mut self) {
        let h = HWND_BITS.load(Ordering::SeqCst) as HWND;
        if !h.is_null() {
            // SAFETY: PostMessageW is thread-safe; the window lives until WM_DESTROY.
            unsafe { PostMessageW(h, WM_CLOSE, 0, 0) };
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub fn spawn(tx: UnboundedSender<TrayEvent>) -> Tray {
    set_sender(tx);
    let thread = std::thread::Builder::new()
        .name("tray".into())
        .spawn(run)
        .expect("tray thread");
    Tray {
        thread: Some(thread),
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Sends an event as if the tray had been clicked (used by `--auto`).
pub fn inject(ev: TrayEvent) {
    send(ev);
}

fn send(ev: TrayEvent) {
    if let Some(tx) = SENDER.lock().ok().and_then(|g| g.clone()) {
        let _ = tx.unbounded_send(ev);
    }
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    // SAFETY: NOTIFYICONDATAW is plain data; zero is a valid starting value.
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid
}

fn show_menu(hwnd: HWND) {
    // SAFETY: standard popup-menu sequence on the window's own thread.
    unsafe {
        let menu = CreatePopupMenu();
        let open = wide("Open");
        let exit = wide("Exit");
        AppendMenuW(menu, MF_STRING, CMD_OPEN, open.as_ptr());
        AppendMenuW(menu, MF_STRING, CMD_EXIT, exit.as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        DestroyMenu(menu);
        match cmd as usize {
            CMD_OPEN => send(TrayEvent::Open),
            CMD_EXIT => send(TrayEvent::Exit),
            _ => {}
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            match lparam as u32 {
                WM_LBUTTONUP => send(TrayEvent::Open),
                WM_RBUTTONUP => show_menu(hwnd),
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            let nid = icon_data(hwnd);
            // SAFETY: removes the icon we added; hwnd is our window.
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &nid);
                DestroyWindow(hwnd);
            }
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

fn run() {
    let class = wide("op_s2_tray");
    // SAFETY: plain Win32 window + tray setup on this thread; pointers outlive the calls.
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
            eprintln!("tray: CreateWindowExW failed");
            return;
        }
        HWND_BITS.store(hwnd as isize, Ordering::SeqCst);

        let mut nid = icon_data(hwnd);
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        let tip = wide("open-peripherals S2 (click: open, right-click: menu)");
        let n = tip.len().min(nid.szTip.len() - 1);
        nid.szTip[..n].copy_from_slice(&tip[..n]);
        if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
            eprintln!("tray: Shell_NotifyIconW(NIM_ADD) failed");
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    HWND_BITS.store(0, Ordering::SeqCst);
}

/// Points tray clicks at a new receiver (one channel per GPUI session).
pub fn set_sender(tx: UnboundedSender<TrayEvent>) {
    if let Ok(mut g) = SENDER.lock() {
        *g = Some(tx);
    }
}
