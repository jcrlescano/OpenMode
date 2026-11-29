//! Small Win32 helpers: strings, registry, theme, autostart, single instance, crash log.

use std::path::PathBuf;

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, HANDLE};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
    RegSetKeyValueW,
};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::CreateMutexW;

/// NUL-terminated UTF-16.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Copies `s` into a fixed UTF-16 buffer (NUL-terminated, truncated to fit).
pub fn copy_wide(dst: &mut [u16], s: &str) {
    let src: Vec<u16> = s.encode_utf16().collect();
    let n = src.len().min(dst.len().saturating_sub(1));
    dst[..n].copy_from_slice(&src[..n]);
    dst[n] = 0;
}

fn reg_dword(subkey: &str, value: &str) -> Option<u32> {
    let (k, v) = (wide(subkey), wide(value));
    let mut data: u32 = 0;
    let mut size = 4u32;
    // SAFETY: valid NUL-terminated strings and a 4-byte out buffer with its size.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            k.as_ptr(),
            v.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut data as *mut u32).cast(),
            &mut size,
        )
    };
    (rc == ERROR_SUCCESS).then_some(data)
}

fn reg_string(subkey: &str, value: &str) -> Option<String> {
    let (k, v) = (wide(subkey), wide(value));
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: valid strings; `buf` is writable for `size` bytes.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            k.as_ptr(),
            v.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

/// The taskbar (and so the tray icon background) is dark.
pub fn taskbar_is_dark() -> bool {
    reg_dword(PERSONALIZE, "SystemUsesLightTheme").is_none_or(|v| v == 0)
}

/// Apps use the dark theme (the flyout follows this).
pub fn apps_are_dark() -> bool {
    reg_dword(PERSONALIZE, "AppsUseLightTheme").is_some_and(|v| v == 0)
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "OpenMode";

fn autostart_command() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!("\"{}\" --autostart", exe.display()))
}

/// The Run value's name before the rename to OpenMode.
const LEGACY_RUN_VALUE: &str = "open-peripherals";

/// If the old app started with Windows, start this one instead (the old
/// value pointed at open-peripherals.exe, which no longer exists).
pub fn migrate_autostart() {
    if reg_string(RUN_KEY, LEGACY_RUN_VALUE).is_none() {
        return;
    }
    let (k, v) = (wide(RUN_KEY), wide(LEGACY_RUN_VALUE));
    // SAFETY: valid strings.
    unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr()) };
    set_autostart(true);
}

/// Starts with Windows (the Run value points at this exe).
pub fn autostart_enabled() -> bool {
    match (reg_string(RUN_KEY, RUN_VALUE), autostart_command()) {
        (Some(v), Some(cmd)) => v.eq_ignore_ascii_case(&cmd),
        _ => false,
    }
}

pub fn set_autostart(on: bool) -> bool {
    let (k, v) = (wide(RUN_KEY), wide(RUN_VALUE));
    if on {
        let Some(cmd) = autostart_command() else {
            return false;
        };
        let data = wide(&cmd);
        // SAFETY: valid strings; `data` is a NUL-terminated REG_SZ of the given byte size.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                k.as_ptr(),
                v.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            ) == ERROR_SUCCESS
        }
    } else {
        // SAFETY: valid strings.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr()) == ERROR_SUCCESS }
    }
}

/// Holds the single-instance mutex for the life of the process.
#[derive(Debug)]
pub struct InstanceGuard(#[allow(dead_code)] HANDLE);

/// `Some` if we are the first instance; `None` if another one is running.
pub fn single_instance() -> Option<InstanceGuard> {
    named_instance(r"Local\OpenMode.tray")
}

/// Brings the top-level window titled `title` to the front (another instance).
pub fn focus_window_titled(title: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SW_RESTORE, SetForegroundWindow, ShowWindow,
    };
    let t = wide(title);
    // SAFETY: valid title; a null class matches any class.
    unsafe {
        let h = FindWindowW(std::ptr::null(), t.as_ptr());
        if !h.is_null() {
            ShowWindow(h, SW_RESTORE);
            SetForegroundWindow(h);
        }
    }
}

/// Dark or light title bar for `hwnd` (raw HWND bits; 0 does nothing).
pub fn set_dark_title_bar(hwnd: isize, dark: bool) {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    if hwnd == 0 {
        return;
    }
    let value: i32 = dark.into();
    // SAFETY: a BOOL-sized attribute value; a stale handle just fails.
    unsafe {
        DwmSetWindowAttribute(
            hwnd as windows_sys::Win32::Foundation::HWND,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&value as *const i32).cast(),
            4,
        );
    }
}

/// Tells the running tray app that config.toml changed (from the control window).
pub fn notify_tray_config() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};
    let class = wide(crate::app::TRAY_CLASS);
    // SAFETY: valid class name; a null title matches any title. Posting to a
    // window of another process is fine for WM_APP messages with no pointers.
    unsafe {
        let h = FindWindowW(class.as_ptr(), std::ptr::null());
        if !h.is_null() {
            PostMessageW(h, crate::app::WM_APP_CONFIG, 0, 0);
        }
    }
}

/// `Some` if no other process holds the named mutex `name`.
pub fn named_instance(name: &str) -> Option<InstanceGuard> {
    let name = wide(name);
    // SAFETY: valid name; null attributes are allowed.
    let h = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    // SAFETY: plain call, right after CreateMutexW.
    let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if h.is_null() || exists {
        None
    } else {
        Some(InstanceGuard(h))
    }
}

/// `HH:MM` local time.
pub fn local_hm() -> String {
    // SAFETY: plain data out-parameter.
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!("{:02}:{:02}", t.wHour, t.wMinute)
}

/// Full local timestamp for logs.
fn local_stamp() -> String {
    // SAFETY: plain data out-parameter.
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// `%APPDATA%\OpenMode\crash.log`
pub fn crash_log_path() -> Option<PathBuf> {
    om_engine::config::data_dir().map(|d| d.join("crash.log"))
}

/// Appends a crash report. Never panics.
pub fn write_crash(text: &str) {
    use std::io::Write as _;
    let Some(path) = crash_log_path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(
            f,
            "==== {} OpenMode {}\n{text}\n",
            local_stamp(),
            env!("CARGO_PKG_VERSION")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_strings() {
        assert_eq!(wide("ab"), vec![97, 98, 0]);
        let mut buf = [1u16; 4];
        copy_wide(&mut buf, "abcdef");
        assert_eq!(buf, [97, 98, 99, 0]);
    }

    #[test]
    fn time_format() {
        let hm = local_hm();
        assert_eq!(hm.len(), 5);
        assert_eq!(&hm[2..3], ":");
    }
}
