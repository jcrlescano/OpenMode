//! The control window (milestone 7): `OpenMode.exe --window`.
//!
//! A separate, short-lived process (DECISIONS #8). It talks to the tray
//! process through the IPC pipes (`om_engine::ipc`) and exits when the window
//! closes, so none of GPUI's memory stays around while you play.
//!
//! - A reader thread follows the events pipe (snapshots).
//! - A command thread owns the commands pipe (request → reply).
//! - Both feed the GPUI view through one channel; the UI never blocks on I/O.

mod fonts;
mod icons;
mod view;

use std::sync::mpsc;

use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{
    App, AppContext, Application, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions,
    px, size,
};
use om_engine::ipc::pipe::{Commands, Events};
use om_engine::ipc::{DeviceDto, Event, ProfileDto, Reply, Request};

use crate::win;

/// Title of the control window; a second launch looks for it to focus it.
pub const TITLE: &str = "OpenMode";

/// What the background threads tell the view.
#[derive(Debug)]
pub enum Msg {
    Snapshot {
        devices: Vec<DeviceDto>,
        /// Active monitors (Profiles page).
        monitors: Vec<DeviceDto>,
        /// The profile in force, if any.
        profile: Option<ProfileDto>,
        /// Id of the hand-picked profile.
        base: Option<String>,
        /// Windows' pointer speed and precision now.
        pointer: Option<om_engine::pointer::PointerSettings>,
    },
    /// The tray app is gone (or was never there).
    Lost(String),
    /// A command finished; `tag` identifies what was being changed.
    Done { tag: String, reply: Reply },
}

/// A command for the command thread, tagged for the reply.
pub type Job = (String, Request);

fn spawn_reader(tx: UnboundedSender<Msg>) {
    std::thread::Builder::new()
        .name("window-events".into())
        .spawn(move || {
            let mut ev = match Events::connect() {
                Ok(e) => e,
                Err(e) => {
                    let _ = tx.unbounded_send(Msg::Lost(format!("OpenMode isn't running ({e}).")));
                    return;
                }
            };
            loop {
                match ev.read_event() {
                    Ok(Some(Event::Snapshot {
                        devices,
                        profile,
                        base_profile,
                        pointer,
                        ..
                    })) => {
                        // Monitors have no device page; they show on the
                        // Profiles page only.
                        let (monitors, devices): (Vec<_>, Vec<_>) =
                            devices.into_iter().partition(|d| d.kind == "monitor");
                        let msg = Msg::Snapshot {
                            devices,
                            monitors,
                            profile,
                            base: base_profile,
                            pointer,
                        };
                        if tx.unbounded_send(msg).is_err() {
                            return;
                        }
                    }
                    Ok(Some(Event::Hello { .. })) => {}
                    Ok(None) | Err(_) => {
                        let _ = tx.unbounded_send(Msg::Lost("OpenMode stopped.".into()));
                        return;
                    }
                }
            }
        })
        .ok();
}

fn spawn_commander(tx: UnboundedSender<Msg>) -> mpsc::Sender<Job> {
    let (jobs, rx) = mpsc::channel::<Job>();
    std::thread::Builder::new()
        .name("window-commands".into())
        .spawn(move || {
            let mut cmds = Commands::connect().ok();
            for (tag, req) in rx {
                if cmds.is_none() {
                    cmds = Commands::connect().ok();
                }
                let reply = match cmds.as_mut().map(|c| c.request(&req)) {
                    Some(Ok(r)) => r,
                    Some(Err(e)) => {
                        cmds = None;
                        Reply::Error {
                            message: e.to_string(),
                        }
                    }
                    None => Reply::Error {
                        message: "OpenMode isn't running.".into(),
                    },
                };
                if tx.unbounded_send(Msg::Done { tag, reply }).is_err() {
                    return;
                }
            }
        })
        .ok();
    jobs
}

/// Runs the window process. Returns when the window is closed.
pub fn run() {
    // One window at a time: a second launch focuses the first one.
    let Some(_guard) = win::named_instance(r"Local\OpenMode.window") else {
        win::focus_window_titled(TITLE);
        return;
    };

    let (tx, rx) = unbounded::<Msg>();
    spawn_reader(tx.clone());
    let jobs = spawn_commander(tx);

    Application::new()
        .with_assets(icons::Assets)
        .run(move |cx: &mut App| {
            cx.bind_keys([
                KeyBinding::new("tab", view::FocusNext, None),
                KeyBinding::new("shift-tab", view::FocusPrev, None),
                KeyBinding::new("escape", view::Cancel, None),
            ]);
            fonts::register(cx);
            let bounds = Bounds::centered(None, size(px(960.), px(640.)), cx);
            let opened = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(720.), px(480.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some(TITLE.into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| view::Root::new(rx, jobs, window, cx)),
            );
            if opened.is_ok() {
                cx.activate(true);
            }
        });
}
