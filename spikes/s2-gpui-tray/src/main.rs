//! Spike S2: GPUI window on demand plus a Win32 tray icon on its own thread.
//! Left-click the tray icon (or "Open" in its right-click menu) opens a
//! window; closing the window destroys it. Memory (working set and private
//! bytes) is printed every 10 s and on every state change.
//!
//! Finding: on Windows, gpui 0.2.2 posts WM_QUIT when the last window closes
//! (`close_one_window` in platform/windows/platform.rs), so the app cannot
//! stay alive with zero windows. Two modes test the ways around it:
//!
//! - default (`persistent`): GPUI starts at launch with no window. Closing
//!   the window ends the GPUI run loop (and here, the process).
//! - `--relaunch`: GPUI is not started until the first Open. Each Open runs a
//!   fresh `Application` that lives only while its window is open; between
//!   sessions only the tray thread is alive.
//!
//! `--auto` runs the measurement on its own and exits:
//!   persistent: idle 15 s -> open 15 s -> close.
//!   relaunch:   idle 15 s -> session 1 (open 15 s, close) -> 10 s / 30 s after
//!               -> session 2 (open 10 s, close) -> 10 s after -> exit.
//!
//! Usage: s2-gpui-tray [--relaunch] [--auto]

mod mem;
mod tray;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc::{self, UnboundedReceiver};
use gpui::{
    AnyWindowHandle, App, Application, AsyncApp, Bounds, Context, SharedString, Window,
    WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    Open,
    Exit,
}

type Events = UnboundedReceiver<TrayEvent>;

struct Panel {
    opened_at: Instant,
}

impl Render for Panel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let m = mem::sample();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .size_full()
            .bg(rgb(0xF5F6F8))
            .text_color(rgb(0x1B1F24))
            .child(div().text_xl().child("open-peripherals · S2"))
            .child(SharedString::from(format!(
                "working set {:.1} MB, private {:.1} MB",
                m.working_set_mb, m.private_mb
            )))
            .child(SharedString::from(format!(
                "window open for {:.0} s (close it to test teardown)",
                self.opened_at.elapsed().as_secs_f64()
            )))
    }
}

fn open_window(cx: &mut App) -> Option<AnyWindowHandle> {
    if let Some(existing) = cx.windows().first().copied() {
        let _ = existing.update(cx, |_, window, _| window.activate_window());
        return Some(existing);
    }
    let bounds = Bounds::centered(None, size(px(420.), px(220.)), cx);
    let handle = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|_| Panel {
                    opened_at: Instant::now(),
                })
            },
        )
        .ok()?;
    cx.activate(true);
    mem::log("window opened");
    Some(handle.into())
}

fn close_windows(cx: &mut App) {
    for w in cx.windows() {
        let _ = w.update(cx, |_, window, _| window.remove_window());
    }
}

/// Wires tray events and the periodic memory log into a running GPUI app.
/// Returns once the app is set up; `exit` is set if the tray asked to quit.
fn wire(cx: &mut App, mut events: Events, exit: Rc<RefCell<bool>>) {
    cx.on_window_closed(|_cx| mem::log("window closed"))
        .detach();

    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            let ev = events.next().await;
            match ev {
                Some(TrayEvent::Open) => {
                    let _ = cx.update(open_window);
                }
                Some(TrayEvent::Exit) | None => {
                    *exit.borrow_mut() = true;
                    let _ = cx.update(|cx| cx.quit());
                    break;
                }
            }
        }
    })
    .detach();

    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor()
                .timer(Duration::from_secs(10))
                .await;
            let n = cx.update(|cx| cx.windows().len()).unwrap_or(0);
            mem::log(if n == 0 {
                "tick (no window)"
            } else {
                "tick (window open)"
            });
        }
    })
    .detach();
}

/// Opens a window, waits `open_for`, closes it (which ends the GPUI run).
fn auto_session(cx: &mut App, open_for: Duration, label: &'static str) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        let _ = cx.update(open_window);
        cx.background_executor().timer(open_for).await;
        mem::log(label);
        let _ = cx.update(close_windows);
    })
    .detach();
}

fn main() {
    let auto = std::env::args().any(|a| a == "--auto");
    let relaunch = std::env::args().any(|a| a == "--relaunch");
    mem::log("process start");

    let (tx, rx) = mpsc::unbounded::<TrayEvent>();
    let tray = tray::spawn(tx);
    mem::log("tray thread running");

    if relaunch {
        run_relaunch(auto);
    } else {
        run_persistent(rx, auto);
    }

    tray.shutdown();
    mem::log("exited");
    if auto {
        mem::print_summary();
    }
}

fn run_persistent(events: Events, auto: bool) {
    let exit = Rc::new(RefCell::new(false));
    Application::new().run(move |cx: &mut App| {
        mem::log("gpui running, no window");
        wire(cx, events, exit);
        if auto {
            cx.spawn(async move |cx: &mut AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_secs(15))
                    .await;
                mem::log("AUTO idle 15 s, no window");
                let _ = cx.update(|cx| {
                    auto_session(cx, Duration::from_secs(15), "AUTO window open 15 s")
                });
            })
            .detach();
        }
    });
    mem::log("gpui run loop returned");
}

fn run_relaunch(auto: bool) {
    // In auto mode a helper thread plays the first tray click.
    if auto {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(15));
            mem::log("AUTO idle 15 s, no gpui");
            tray::inject(TrayEvent::Open);
        });
    }

    let mut session = 0u32;
    let mut skip_wait = false;
    loop {
        if !skip_wait {
            // No GPUI here: block until the tray asks for the window.
            let (tx, mut rx) = mpsc::unbounded::<TrayEvent>();
            tray::set_sender(tx);
            match futures::executor::block_on(rx.next()) {
                Some(TrayEvent::Open) => {}
                Some(TrayEvent::Exit) | None => return,
            }
        }
        skip_wait = false;
        session += 1;
        mem::log(if session == 1 {
            "session 1 starting"
        } else {
            "session 2 starting"
        });

        // A fresh channel per session: gpui does not drop its tasks on quit,
        // so a receiver handed to one session cannot be reused by the next.
        let (tx, rx) = mpsc::unbounded::<TrayEvent>();
        tray::set_sender(tx);
        let events: Events = rx;
        let exit = Rc::new(RefCell::new(false));
        let ex = Rc::clone(&exit);
        Application::new().run(move |cx: &mut App| {
            wire(cx, events, ex);
            if auto {
                let (d, label) = if session == 1 {
                    (Duration::from_secs(15), "AUTO session 1 open 15 s")
                } else {
                    (Duration::from_secs(10), "AUTO session 2 open 10 s")
                };
                auto_session(cx, d, label);
            } else {
                open_window(cx);
            }
        });
        mem::log("gpui session ended");
        if *exit.borrow() {
            return;
        }

        if auto {
            std::thread::sleep(Duration::from_secs(10));
            mem::log("AUTO 10 s after session");
            if session == 1 {
                std::thread::sleep(Duration::from_secs(20));
                mem::log("AUTO 30 s after session 1");
                skip_wait = true;
            } else {
                return;
            }
        }
    }
}
