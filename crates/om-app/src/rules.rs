//! App rules (M8): "when this app is in front, use that profile; go back when
//! it closes" (ARCHITECTURE "Profiles and app switching").
//!
//! - Driven by the indicator's `EVENT_SYSTEM_FOREGROUND` hook, so nothing runs
//!   while you stay in one window, and nothing at all without rules.
//! - Leaving the app for another window keeps its profile; the app *exiting*
//!   switches back. A thread-pool wait on the process handle posts
//!   `WM_APP_RULE_EXIT` to the tray window when it ends.
//! - Profiles are applied on a short-lived thread, so the tray never blocks
//!   on device I/O.

use std::sync::Arc;

use om_engine::{AppRule, Engine};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, RegisterWaitForSingleObject, UnregisterWait, WT_EXECUTEONLYONCE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, PostMessageW};

/// The rule that matches `exe` (a full path or a file name), if any.
pub fn matching<'a>(rules: &'a [AppRule], exe: &str) -> Option<&'a AppRule> {
    rules.iter().find(|r| r.matches(exe))
}

/// The app whose rule is in force.
#[derive(Debug)]
struct Tracked {
    pid: u32,
    profile: String,
    process: HANDLE,
    wait: HANDLE,
}

impl Drop for Tracked {
    fn drop(&mut self) {
        // SAFETY: handles we opened/registered; UnregisterWait on a wait that
        // already fired is fine for WT_EXECUTEONLYONCE.
        unsafe {
            if !self.wait.is_null() {
                UnregisterWait(self.wait);
            }
            CloseHandle(self.process);
        }
    }
}

#[derive(Debug, Default)]
pub struct Rules {
    tracked: Option<Tracked>,
}

/// Where the exit wait posts to, and with which message (set once at start).
static NOTIFY: std::sync::OnceLock<(isize, u32)> = std::sync::OnceLock::new();

unsafe extern "system" fn on_exit(context: *mut core::ffi::c_void, _timed_out: bool) {
    if let Some(&(hwnd, msg)) = NOTIFY.get() {
        // SAFETY: PostMessageW is thread-safe; the pid travels in wParam.
        unsafe { PostMessageW(hwnd as HWND, msg, context as usize, 0) };
    }
}

impl Rules {
    /// `hwnd`/`msg`: where to post when a tracked app exits.
    pub fn new(hwnd: HWND, msg: u32) -> Self {
        let _ = NOTIFY.set((hwnd as isize, msg));
        Self::default()
    }

    /// A window came to the front. Switches to its app's rule profile, if a
    /// rule matches and it isn't in force already.
    pub fn on_foreground(&mut self, hwnd: HWND, rules: &[AppRule], engine: &Arc<Engine>) {
        if hwnd.is_null() || !rules.iter().any(|r| r.enabled) {
            return;
        }
        let mut pid = 0u32;
        // SAFETY: valid out-pointer; a stale hwnd gives pid 0.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == 0 || self.tracked.as_ref().is_some_and(|t| t.pid == pid) {
            return;
        }
        let Some((process, exe)) = open_process(pid) else {
            return;
        };
        let Some(rule) = matching(rules, &exe) else {
            // SAFETY: we opened it.
            unsafe { CloseHandle(process) };
            return;
        };
        let profile = rule.profile.clone();
        let display = rule.display;
        let mut wait: HANDLE = std::ptr::null_mut();
        // SAFETY: valid process handle (SYNCHRONIZE); the callback only posts
        // a message; the pid is passed by value in the context pointer.
        unsafe {
            RegisterWaitForSingleObject(
                &mut wait,
                process,
                Some(on_exit),
                pid as usize as *const core::ffi::c_void,
                u32::MAX,
                WT_EXECUTEONLYONCE,
            )
        };
        let same = self.tracked.as_ref().is_some_and(|t| t.profile == profile);
        self.tracked = Some(Tracked {
            pid,
            profile: profile.clone(),
            process,
            wait,
        });
        if !same {
            apply_rule(engine, Some(profile), display);
        }
    }

    /// The tracked app exited: back to the hand-picked profile.
    pub fn on_exit(&mut self, pid: u32, engine: &Arc<Engine>) {
        if self.tracked.as_ref().is_some_and(|t| t.pid == pid) {
            self.tracked = None;
            apply_rule(engine, None, false);
        }
    }

    /// Rules changed: drop a rule that no longer applies.
    pub fn reconcile(&mut self, rules: &[AppRule], engine: &Arc<Engine>) {
        let still = self
            .tracked
            .as_ref()
            .is_none_or(|t| rules.iter().any(|r| r.enabled && r.profile == t.profile));
        if !still {
            self.tracked = None;
            apply_rule(engine, None, false);
        }
    }
}

/// Opens `pid` for waiting and returns it with its executable path.
fn open_process(pid: u32) -> Option<(HANDLE, String)> {
    // SAFETY: plain call; failure gives null (elevated or protected process).
    let h = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        )
    };
    if h.is_null() {
        return None;
    }
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` holds `len` UTF-16 units.
    let ok =
        unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) };
    if ok == 0 {
        // SAFETY: we opened it.
        unsafe { CloseHandle(h) };
        return None;
    }
    Some((h, String::from_utf16_lossy(&buf[..len as usize])))
}

/// The executable path of process `pid`, if we may ask.
pub fn process_exe(pid: u32) -> Option<String> {
    let (h, exe) = open_process(pid)?;
    // SAFETY: opened by open_process.
    unsafe { CloseHandle(h) };
    Some(exe)
}

/// File names of the apps that have a visible window now (for "Add rule"),
/// sorted, without this app.
pub fn running_apps() -> Vec<String> {
    use windows_sys::Win32::Foundation::{LPARAM, TRUE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, IsWindowVisible,
    };
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: lparam is the Vec<u32> passed below, alive for the call.
        let pids = unsafe { &mut *(lparam as *mut Vec<u32>) };
        // SAFETY: plain queries on a window handle from EnumWindows.
        unsafe {
            if IsWindowVisible(hwnd) != 0 && GetWindowTextLengthW(hwnd) > 0 {
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, &mut pid);
                pids.push(pid);
            }
        }
        TRUE
    }
    let mut pids: Vec<u32> = Vec::new();
    // SAFETY: the callback only touches `pids` during this call.
    unsafe { EnumWindows(Some(each), &mut pids as *mut Vec<u32> as LPARAM) };
    pids.sort_unstable();
    pids.dedup();
    let me = std::process::id();
    let mut names: Vec<String> = pids
        .into_iter()
        .filter(|&p| p != me)
        .filter_map(process_exe)
        .filter_map(|p| p.rsplit('\\').next().map(str::to_owned))
        .filter(|n| !n.eq_ignore_ascii_case("OpenMode.exe"))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

/// Applies a rule's profile (`None`: the rule ended) without blocking the tray.
/// `display`: the rule also switches the monitors' desktop; without it the
/// profile's desktop entries are left out.
fn apply_rule(engine: &Arc<Engine>, profile_id: Option<String>, display: bool) {
    let engine = Arc::clone(engine);
    std::thread::spawn(move || {
        let profile = match profile_id {
            Some(id) => {
                let Some(p) = om_engine::profiles::default_dir()
                    .and_then(|dir| om_engine::profiles::load(&dir, &id).ok())
                else {
                    return;
                };
                let mut p = p;
                if !display {
                    for d in p.devices.values_mut() {
                        d.desktop = None;
                    }
                }
                Some(p)
            }
            None => None,
        };
        let _ = engine.apply_profile(profile, true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(exe: &str, profile: &str, enabled: bool) -> AppRule {
        AppRule {
            exe: exe.into(),
            profile: profile.into(),
            enabled,
            display: false,
        }
    }

    #[test]
    fn first_enabled_match_wins() {
        let rules = [
            rule("Code.exe", "work", false),
            rule("code.exe", "focus", true),
            rule("VALORANT-Win64-Shipping.exe", "valorant", true),
        ];
        assert_eq!(
            matching(
                &rules,
                r"C:\Users\me\AppData\Local\Programs\Microsoft VS Code\Code.exe"
            )
            .map(|r| r.profile.as_str()),
            Some("focus")
        );
        assert!(matching(&rules, r"C:\Windows\explorer.exe").is_none());
    }

    #[test]
    fn this_process_resolves_to_its_own_exe() {
        let (h, exe) = open_process(std::process::id()).unwrap();
        // SAFETY: opened above.
        unsafe { CloseHandle(h) };
        let me = std::env::current_exe().unwrap();
        assert!(
            exe.eq_ignore_ascii_case(&me.display().to_string()),
            "{exe} vs {}",
            me.display()
        );
    }
}
