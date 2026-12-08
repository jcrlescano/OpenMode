//! OpenMode desktop app: tray icon + native flyout, engine on its own thread.
//! The GPUI control window is a separate process (DECISIONS #8, milestone 7).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod flyout;
mod icon;
mod indicator;
mod model;
mod rules;
#[cfg(feature = "ui-snapshot")]
mod snapshot;
mod taskbar;
mod taskbar_apps;
mod theme;
mod win;
mod window;

use om_engine::{Config, Engine, default_cache_path, default_config_path};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};

fn main() {
    // The control window runs as its own short-lived process (DECISIONS #8).
    if std::env::args().any(|a| a == "--window") {
        window::run();
        return;
    }

    #[cfg(feature = "ui-snapshot")]
    if let Some(i) = std::env::args().position(|a| a == "--ui-snapshot") {
        let dir = std::env::args()
            .nth(i + 1)
            .unwrap_or_else(|| "ui-snapshot".into());
        if let Err(e) = snapshot::run(std::path::Path::new(&dir)) {
            eprintln!("ui-snapshot failed: {e}");
        }
        return;
    }

    // A second launch (Start menu, autostart twice) just opens the first one's flyout.
    let Some(_instance) = win::single_instance() else {
        let class = win::wide(app::TRAY_CLASS);
        // SAFETY: valid class name; posting to another process's window is allowed.
        unsafe {
            let h = FindWindowW(class.as_ptr(), std::ptr::null());
            if !h.is_null() {
                PostMessageW(h, app::WM_APP_SHOW, 0, 0);
            }
        }
        return;
    };

    // Renamed from open-peripherals: bring the old data folder and the
    // "Start with Windows" entry over, once.
    om_engine::config::migrate_legacy_data_dir();
    win::migrate_autostart();

    // Crash safety: log the panic and take the tray icon down with us.
    std::panic::set_hook(Box::new(|info| {
        let bt = std::backtrace::Backtrace::force_capture();
        win::write_crash(&format!("{info}\n{bt}"));
        let h = app::TRAY_HWND.load(std::sync::atomic::Ordering::SeqCst);
        if h != 0 {
            app::remove_icon(h as _);
        }
    }));

    // SAFETY: plain call before any window exists.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    // `--crash-test`: panic on a helper thread after 3 s, to check the crash
    // log and that the tray icon goes away (release builds abort on panic).
    if std::env::args().any(|a| a == "--crash-test") {
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(3));
            panic!("--crash-test: deliberate panic");
        });
    }

    let config = default_config_path()
        .and_then(|p| Config::load(&p).ok())
        .unwrap_or_default();
    let engine = Engine::start(config.clone(), default_cache_path());
    app::run(engine, config, default_config_path());
}
