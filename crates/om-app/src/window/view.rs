//! The control window's view: sidebar + device page, built from the design
//! system (docs/design/system) with the generated theme colours.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;

use futures::StreamExt;
use futures::channel::mpsc::UnboundedReceiver;
use gpui::{
    AnyElement, Bounds, ClickEvent, Context, FocusHandle, FontWeight, IntoElement, KeyDownEvent,
    KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    Point, Render, SharedString, Styled, Window, WindowAppearance, actions, canvas, div,
    prelude::*, px, relative, svg,
};
use om_engine::ipc::{DeviceDto, DpiDto, KindDto, Reply, Request, SettingDto, ValueDto};
use om_engine::pointer::PointerSettings;
use om_engine::{Config, ThemePref};

use super::{Job, Msg};
use super::{fonts, icons};
use crate::theme::{Rgba, Theme};
use crate::win;

#[path = "buttons_page.rs"]
mod buttons_page;
#[path = "color_picker.rs"]
mod color_picker;
#[path = "dropdown.rs"]
mod dropdown;
#[path = "eq_page.rs"]
mod eq_page;
#[path = "line_edit.rs"]
mod line_edit;
#[path = "monitor_page.rs"]
mod monitor_page;
#[path = "pointer_panel.rs"]
mod pointer_panel;
#[path = "profiles_page.rs"]
mod profiles_page;

actions!(op_window, [FocusNext, FocusPrev, Cancel]);

/// The design's focus ring: 2px `accent`, 2px outside the control, drawn as
/// an overlay so the layout doesn't move. (GPUI box shadows need a blur, so
/// they can't draw a crisp ring.)
fn ring(t: &Theme) -> gpui::Div {
    div()
        .absolute()
        .top(px(-4.))
        .left(px(-4.))
        .right(px(-4.))
        .bottom(px(-4.))
        .rounded(px(12.))
        .border_2()
        .border_color(c(t.accent))
}

/// DPI presets offered as one-click buttons (only those the sensor supports).
const DPI_PRESETS: [u32; 6] = [400, 800, 1200, 1600, 3200, 6400];

fn c(x: Rgba) -> gpui::Rgba {
    gpui::rgba(u32::from(x.r) << 24 | u32::from(x.g) << 16 | u32::from(x.b) << 8 | u32::from(x.a))
}

fn s(text: impl Into<String>) -> SharedString {
    SharedString::from(text.into())
}

/// What the main area shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Device,
    /// The selected headset's equalizer (eq_page.rs).
    Equalizer,
    Profiles,
    Settings,
}

/// Handler for a segmented control: gets the index of the chosen option.
type OnPick = Rc<dyn Fn(&mut Root, usize, &mut Context<Root>)>;

/// Sends a value (a slider release, a DPI preset).
type OnValue = Rc<dyn Fn(&mut Root, i64)>;

/// Track length of an upright slider (EQ bands).
const VERTICAL_SLIDER_H: f32 = 200.;

/// How a slider maps values to the track and back, and what it does on release.
#[derive(Clone)]
struct SliderSpec {
    id: String,
    min: i64,
    max: i64,
    /// One arrow-key press.
    key_step: i64,
    /// Log scale (DPI): equal track distance per doubling.
    log: bool,
    /// Drawn upright, the low end at the bottom (EQ bands).
    vertical: bool,
    /// A 2-D colour field instead of a track: x is the hue (0-359), y the
    /// saturation (100 % at the top); the value is `hue * 1000 + saturation`.
    plane: bool,
    /// Snaps a raw value to one the device accepts.
    snap: Rc<dyn Fn(i64) -> i64>,
    /// The value as shown next to the track ("1600 DPI").
    format: Rc<dyn Fn(i64) -> String>,
    /// Sends the write.
    commit: OnValue,
}

impl SliderSpec {
    fn frac(&self, v: i64) -> f32 {
        if self.max <= self.min {
            return 0.0;
        }
        let v = v.clamp(self.min, self.max);
        let f = if self.log && self.min > 0 {
            ((v as f64).ln() - (self.min as f64).ln())
                / ((self.max as f64).ln() - (self.min as f64).ln())
        } else {
            (v - self.min) as f64 / (self.max - self.min) as f64
        };
        f as f32
    }

    fn value_at(&self, frac: f32) -> i64 {
        let f = f64::from(frac.clamp(0.0, 1.0));
        let raw = if self.log && self.min > 0 {
            ((self.min as f64).ln() + f * ((self.max as f64).ln() - (self.min as f64).ln())).exp()
        } else {
            self.min as f64 + f * (self.max - self.min) as f64
        };
        (self.snap)(raw.round() as i64).clamp(self.min, self.max)
    }
}

/// A slider being dragged, and the value it shows meanwhile.
struct Drag {
    spec: SliderSpec,
    value: i64,
    start: i64,
}

/// A confirmation waiting for the user (an untested equalizer, host mode).
struct Pending {
    device: String,
    /// Goes into `Root::confirmed` once the user agrees ("" = ask every time).
    confirm: String,
    /// The writes to send then: `(busy tag, request)`.
    reqs: Vec<(String, Request)>,
    title: String,
    body: String,
    action: String,
}

pub struct Root {
    t: &'static Theme,
    low: u8,
    critical: u8,
    devices: Vec<DeviceDto>,
    /// Active monitors: on the Profiles page only.
    monitors: Vec<DeviceDto>,
    /// Windows' pointer speed and precision now (one for every mouse).
    pointer: Option<PointerSettings>,
    selected: Option<String>,
    loaded: bool,
    lost: Option<String>,
    /// Tags of writes in flight (`device|setting`), shown as disabled.
    busy: HashSet<String>,
    error: Option<String>,
    /// Confirmations the user agreed to this session (`Pending::confirm`).
    confirmed: HashSet<String>,
    pending: Option<Pending>,
    jobs: mpsc::Sender<Job>,
    page: Page,
    /// The app settings (config.toml), shared with the tray app.
    config: Config,
    config_path: Option<PathBuf>,
    /// Windows apps are dark ("Choose your app mode").
    system_dark: bool,
    autostart: bool,
    /// Raw HWND bits of this window, for the title bar colour.
    hwnd: isize,
    /// A slider being dragged; the write goes out when it is released.
    drag: Option<Drag>,
    /// The colour setting whose colour field is open (by its busy tag).
    color_open: Option<String>,
    /// A colour just picked and being written (tag, `0xRRGGBB`): shown until
    /// the device confirms it, so the picker doesn't flash the old colour.
    color_pending: Option<(String, i32)>,
    /// Where each slider track was laid out last frame, by id.
    tracks: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// The last input was the keyboard: show focus rings (hidden after a click).
    kb: bool,
    /// The window root, focused at start so Tab and Esc reach us.
    focus: FocusHandle,
    /// One focus handle per focusable control, by element id.
    handles: RefCell<HashMap<String, FocusHandle>>,
    /// The content area is wide enough for two columns (set each render).
    wide: bool,
    /// Key of the focused control (in `handles`), found at the start of each render.
    focused: Option<String>,
    /// Profiles page (M8): see profiles_page.rs.
    prof: profiles_page::State,
    /// The mouse's Buttons sub-page (M9): see buttons_page.rs.
    btn: buttons_page::State,
    /// The dropdown whose list is open, by id (dropdown.rs).
    menu_for: Option<String>,
}

impl Root {
    pub fn new(
        rx: UnboundedReceiver<Msg>,
        jobs: mpsc::Sender<Job>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn(async move |this, cx| {
            let mut rx = rx;
            while let Some(msg) = rx.next().await {
                if this
                    .update(cx, |root, cx| {
                        root.on_msg(msg);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        // Follow Windows light/dark while the window is open.
        cx.observe_window_appearance(window, |this, window, cx| {
            this.system_dark = is_dark(window.appearance());
            this.retheme(cx);
        })
        .detach();
        let config_path = om_engine::default_config_path();
        let config = config_path
            .as_ref()
            .and_then(|p| Config::load(p).ok())
            .unwrap_or_default();
        let system_dark = is_dark(window.appearance());
        // Debug builds only, for layout checks without changing config.toml:
        // OP_WINDOW_PREVIEW=settings opens on Settings; OP_WINDOW_THEME=light|dark.
        let preview = |name: &str| {
            cfg!(debug_assertions)
                .then(|| std::env::var(name).ok())
                .flatten()
        };
        let mut config = config;
        match preview("OP_WINDOW_THEME").as_deref() {
            Some("light") => config.theme = ThemePref::Light,
            Some("dark") => config.theme = ThemePref::Dark,
            _ => {}
        }
        let page = if preview("OP_WINDOW_PREVIEW").as_deref() == Some("settings") {
            Page::Settings
        } else {
            Page::Device
        };
        let focus = cx.focus_handle();
        window.focus(&focus);
        let mut root = Self {
            t: Theme::for_dark(config.theme.dark(system_dark)),
            low: config.low_battery_percent,
            critical: config.critical_battery_percent,
            devices: Vec::new(),
            monitors: Vec::new(),
            pointer: None,
            selected: None,
            loaded: false,
            lost: None,
            busy: HashSet::new(),
            error: None,
            confirmed: HashSet::new(),
            pending: None,
            jobs,
            page,
            config,
            config_path,
            system_dark,
            autostart: win::autostart_enabled(),
            hwnd: hwnd_of(window),
            drag: None,
            color_open: None,
            color_pending: None,
            tracks: Rc::default(),
            kb: false,
            focus,
            handles: RefCell::default(),
            wide: false,
            focused: None,
            prof: profiles_page::State::default(),
            btn: buttons_page::State::default(),
            menu_for: None,
        };
        root.retheme(cx);
        root.load_profiles();
        if preview("OP_WINDOW_PREVIEW").as_deref() == Some("profiles") {
            root.open_profiles();
        }
        root
    }

    fn dark(&self) -> bool {
        self.config.theme.dark(self.system_dark)
    }

    /// Applies the current theme to the page and the title bar.
    fn retheme(&mut self, cx: &mut Context<Self>) {
        self.t = Theme::for_dark(self.dark());
        // GPUI sets the title bar from the system theme after telling us it
        // changed; set ours once it is done.
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |root, _| {
                win::set_dark_title_bar(root.hwnd, root.dark())
            });
        })
        .detach();
        cx.notify();
    }

    /// Loads config.toml (the tray menu may have changed it), applies `f`,
    /// saves it, and tells the tray app.
    fn update_config(&mut self, f: impl FnOnce(&mut Config)) {
        let Some(path) = self.config_path.clone() else {
            self.error = Some("Can't find the settings folder (APPDATA isn't set).".into());
            return;
        };
        let mut cfg = Config::load(&path).unwrap_or_else(|_| self.config.clone());
        f(&mut cfg);
        if let Err(e) = cfg.save(&path) {
            self.error = Some(format!("Couldn't save the settings: {e}"));
            return;
        }
        self.error = None;
        self.low = cfg.low_battery_percent;
        self.critical = cfg.critical_battery_percent;
        self.config = cfg;
        win::notify_tray_config();
    }

    fn on_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Snapshot {
                devices,
                monitors,
                profile,
                base,
                pointer,
            } => {
                self.devices = devices;
                self.monitors = monitors;
                self.pointer = pointer;
                self.set_active_profile(profile);
                self.prof.base = base;
                self.loaded = true;
                // A picked colour is confirmed once the device reports it.
                if let Some((tag, v)) = &self.color_pending
                    && color_picker::reported(&self.devices, tag) == Some(*v)
                {
                    self.color_pending = None;
                }
                self.lost = None;
                let still_there = self.selected.as_ref().is_some_and(|k| {
                    self.devices
                        .iter()
                        .chain(&self.monitors)
                        .any(|d| &d.key == k)
                });
                if !still_there {
                    // Debug builds: OP_WINDOW_SELECT=<part of a name> picks the first page.
                    let wanted = cfg!(debug_assertions)
                        .then(|| std::env::var("OP_WINDOW_SELECT").ok())
                        .flatten()
                        .map(|w| w.to_lowercase());
                    self.selected = wanted
                        .and_then(|w| {
                            self.devices
                                .iter()
                                .find(|d| d.name.to_lowercase().contains(&w))
                        })
                        .or(self.devices.first())
                        .map(|d| d.key.clone());
                }
                // Debug builds only: `OP_WINDOW_PREVIEW=confirm` shows the
                // confirmation banner at once, to check layouts without a write.
                if cfg!(debug_assertions)
                    && self.pending.is_none()
                    && std::env::var("OP_WINDOW_PREVIEW").is_ok_and(|v| v == "confirm")
                    && let Some(d) = self.device()
                {
                    let mut p = host_mode_pending(&d.key, "preview");
                    p.reqs = vec![("preview".into(), Request::Refresh)];
                    self.pending = Some(p);
                }
            }
            Msg::Lost(m) => self.lost = Some(m),
            Msg::Done { tag, reply } => {
                self.busy.remove(&tag);
                self.error = match reply {
                    Reply::Error { message } => {
                        // The colour didn't take: show what the device has.
                        if self.color_pending.as_ref().is_some_and(|(p, _)| *p == tag) {
                            self.color_pending = None;
                        }
                        Some(message)
                    }
                    _ => None,
                };
            }
        }
    }

    fn device(&self) -> Option<&DeviceDto> {
        let k = self.selected.as_ref()?;
        self.devices
            .iter()
            .chain(&self.monitors)
            .find(|d| &d.key == k)
    }

    fn send(&mut self, tag: String, req: Request) {
        self.busy.insert(tag.clone());
        self.error = None;
        if self.jobs.send((tag.clone(), req)).is_err() {
            self.busy.remove(&tag);
            self.error = Some("OpenMode isn't running.".into());
        }
    }

    /// Sends a write.
    fn write(&mut self, dev: &DeviceDto, tag: String, req: Request) {
        self.write_all(dev, None, vec![(tag, req)]);
    }

    /// Sends writes. With `untested = Some(what)` (the equalizer on a headset
    /// it isn't confirmed on, which can't be read back) it asks first, once
    /// per session, because a wrong value could be loud. Untested devices
    /// aren't asked about: the README lists what is verified.
    fn write_all(&mut self, dev: &DeviceDto, untested: Option<&str>, reqs: Vec<(String, Request)>) {
        let feature = format!("{}|untested", dev.key);
        if let Some(what) = untested
            && !self.confirmed.contains(&feature)
        {
            self.pending = Some(Pending {
                device: dev.key.clone(),
                confirm: feature,
                reqs,
                title: format!("Try {} on this headset?", what.to_lowercase()),
                body: format!(
                    "{what} isn't confirmed on the {} yet, and the headset can't report it back. Keep the volume low the first time.",
                    dev.name
                ),
                action: "Try it".into(),
            });
            return;
        }
        for (tag, req) in reqs {
            self.send(tag, req);
        }
    }

    fn host_mode_off(dev: &DeviceDto) -> bool {
        dev.settings
            .iter()
            .any(|x| x.id == "host_mode" && x.value == Some(ValueDto::Bool(false)))
    }

    // ------------------------------------------------------------ pieces

    fn button(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<String>,
        primary: bool,
        enabled: bool,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let t = self.t;
        let id: SharedString = id.into();
        let mut b = div()
            .id(id.clone())
            .px(px(14.))
            .py(px(6.))
            .rounded(px(8.))
            .border_1()
            .font_weight(FontWeight::MEDIUM)
            .child(s(label));
        b = if primary {
            b.bg(c(t.accent))
                .border_color(c(t.accent))
                .text_color(c(t.on_accent))
        } else {
            b.bg(c(t.surface_1))
                .border_color(c(t.line_strong))
                .hover(|st| st.bg(c(t.surface_3)))
        };
        if enabled {
            self.focusable(&id, b, cx)
                .cursor_pointer()
                .when(primary, |b| b.hover(|st| st.opacity(0.9)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    on(this, cx);
                    cx.notify();
                }))
                .into_any_element()
        } else {
            b.opacity(0.5).into_any_element()
        }
    }

    /// A chip showing the current choice among buttons (a DPI preset): the
    /// selected look, not a disabled one.
    fn chip_selected(&self, label: impl Into<String>) -> AnyElement {
        let t = self.t;
        div()
            .px(px(14.))
            .py(px(6.))
            .rounded(px(8.))
            .border_1()
            .border_color(c(t.accent))
            .bg(c(t.accent_soft))
            .text_color(c(t.accent))
            .font_weight(FontWeight::MEDIUM)
            .child(s(label))
            .into_any_element()
    }

    fn pill(&self, text: &str, fg: Rgba, bg: Rgba) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .py(px(2.))
            .rounded(px(999.))
            .bg(c(bg))
            .text_color(c(fg))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .child(div().size(px(6.)).rounded(px(999.)).bg(c(fg)))
            .child(s(text))
            .into_any_element()
    }

    /// Makes `e` a tab stop with the focus ring (shown after keyboard use).
    /// GPUI applies focus styles only to elements with a tracked handle, so
    /// each control keeps one, by id.
    fn focusable(
        &self,
        key: &str,
        e: gpui::Stateful<gpui::Div>,
        cx: &gpui::App,
    ) -> gpui::Stateful<gpui::Div> {
        let handle = self
            .handles
            .borrow_mut()
            .entry(key.to_owned())
            .or_insert_with(|| cx.focus_handle().tab_index(0).tab_stop(true))
            .clone();
        let e = e.track_focus(&handle).relative();
        if self.kb && self.focused.as_deref() == Some(key) {
            e.child(ring(self.t))
        } else {
            e
        }
    }

    /// An on/off switch (36 x 20, like the design).
    fn switch(
        &self,
        id: impl Into<SharedString>,
        on: bool,
        enabled: bool,
        cx: &mut Context<Self>,
        handler: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let t = self.t;
        let id: SharedString = id.into();
        let knob =
            div()
                .size(px(13.))
                .rounded(px(999.))
                .bg(c(if on { t.on_accent } else { t.ink_muted }));
        let sw = div()
            .id(id.clone())
            .flex()
            .flex_none()
            .items_center()
            .w(px(36.))
            .h(px(20.))
            .px(px(2.))
            .rounded(px(999.))
            .border_1()
            .when(on, |x| {
                x.justify_end().bg(c(t.accent)).border_color(c(t.accent))
            })
            .when(!on, |x| {
                x.justify_start()
                    .bg(c(t.surface_2))
                    .border_color(c(t.line_strong))
            })
            .child(knob);
        if enabled {
            self.focusable(&id, sw, cx)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    handler(this, cx);
                    cx.notify();
                }))
                .into_any_element()
        } else {
            sw.opacity(0.5).into_any_element()
        }
    }

    /// A segmented control; `on` gets the index of the option picked. Numbers
    /// use the mono face, words the sans face (as in the design).
    fn segmented(
        &self,
        id: &str,
        options: &[(String, bool)],
        enabled: bool,
        cx: &mut Context<Self>,
        on: OnPick,
    ) -> AnyElement {
        let t = self.t;
        let mut seg = div()
            .flex()
            // Only long choices wrap: with flex-wrap the layout can size a short
            // control to its narrowest option and stack it (None / Back / Forward).
            .when(options.len() > 4, |d| d.flex_wrap())
            .p(px(2.))
            .gap(px(2.))
            .rounded(px(8.))
            .bg(c(t.surface_2));
        for (i, (label, selected)) in options.iter().enumerate() {
            let selected = *selected;
            let key = format!("seg-{id}-{i}");
            let numeric = label.starts_with(|ch: char| ch.is_ascii_digit());
            let mut b = div()
                .id(s(key.clone()))
                .px(px(10.))
                .py(px(4.))
                .rounded(px(6.))
                .border_1()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .when(numeric, |x| x.font_family(fonts::mono()))
                .text_color(c(if selected { t.ink } else { t.ink_muted }))
                .when(selected, |x| x.bg(c(t.surface_1)).border_color(c(t.line)))
                .when(!selected, |x| x.border_color(gpui::transparent_black()))
                .child(s(label.clone()));
            if enabled && !selected {
                let on = Rc::clone(&on);
                b = self
                    .focusable(&key, b, cx)
                    .cursor_pointer()
                    .hover(|x| x.bg(c(t.surface_3)).text_color(c(t.ink)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        on(this, i, cx);
                        cx.notify();
                    }));
            } else if !enabled {
                b = b.opacity(0.5);
            }
            seg = seg.child(b);
        }
        seg.into_any_element()
    }

    /// A horizontal slider; the write goes out when the mouse is released.
    fn slider(
        &self,
        spec: SliderSpec,
        value: i64,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.t;
        let shown = match &self.drag {
            Some(d) if d.spec.id == spec.id => d.value,
            _ => value,
        };
        let frac = spec.frac(shown);
        let tracks = Rc::clone(&self.tracks);
        let id = spec.id.clone();
        let (rail, thumb, track) = if spec.vertical {
            // Filled from zero when the range spans it (an EQ band's 0 dB),
            // else from the bottom.
            let zero = if spec.min < 0 && spec.max > 0 {
                spec.frac(0)
            } else {
                0.0
            };
            let (lo, hi) = (frac.min(zero), frac.max(zero));
            let rail = div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(8.))
                .w(px(4.))
                .rounded(px(999.))
                .bg(c(t.line_strong))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .w_full()
                        .top(relative(1.0 - hi))
                        .h(relative(hi - lo))
                        .rounded(px(999.))
                        .bg(c(t.accent)),
                );
            let thumb = div()
                .absolute()
                .left(px(2.))
                .top(relative(1.0 - frac))
                .mt(px(-8.))
                .size(px(16.))
                .rounded(px(999.))
                .bg(c(t.accent))
                .border_2()
                .border_color(c(t.surface_1));
            let track = div()
                .id(s(format!("slider-{}", spec.id)))
                .relative()
                .flex_none()
                .w(px(20.))
                .h(px(VERTICAL_SLIDER_H));
            (rail, thumb, track)
        } else {
            let rail = div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(8.))
                .h(px(4.))
                .rounded(px(999.))
                .bg(c(t.line_strong))
                .child(
                    div()
                        .h_full()
                        .w(relative(frac))
                        .rounded(px(999.))
                        .bg(c(t.accent)),
                );
            let thumb = div()
                .absolute()
                .top(px(2.))
                .left(relative(frac))
                .ml(px(-8.))
                .size(px(16.))
                .rounded(px(999.))
                .bg(c(t.accent))
                .border_2()
                .border_color(c(t.surface_1));
            let track = div()
                .id(s(format!("slider-{}", spec.id)))
                .relative()
                .flex_1()
                .min_w(px(120.))
                .h(px(20.));
            (rail, thumb, track)
        };
        let mut track = track
            .child(
                canvas(
                    move |bounds, _, _| {
                        tracks.borrow_mut().insert(id, bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(rail)
            .child(thumb);
        if enabled {
            // Arrow keys move the value; the write goes out when the key is released.
            let (spec_k, spec_u) = (spec.clone(), spec.id.clone());
            track = track
                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                    let dir = match ev.keystroke.key.as_str() {
                        "left" | "down" => -1,
                        "right" | "up" => 1,
                        _ => return,
                    };
                    let current = this.drag.as_ref().map_or(value, |d| d.value);
                    let next = (spec_k.snap)(current + dir * spec_k.key_step)
                        .clamp(spec_k.min, spec_k.max);
                    // Snapping may land back on the same value; go one step further.
                    let next = if next == current {
                        (spec_k.snap)(current + 2 * dir * spec_k.key_step)
                            .clamp(spec_k.min, spec_k.max)
                    } else {
                        next
                    };
                    match &mut this.drag {
                        Some(d) => d.value = next,
                        None => {
                            this.drag = Some(Drag {
                                spec: spec_k.clone(),
                                value: next,
                                start: value,
                            })
                        }
                    }
                    cx.stop_propagation();
                    cx.notify();
                }))
                .on_key_up(cx.listener(move |this, ev: &KeyUpEvent, _, cx| {
                    let arrow =
                        matches!(ev.keystroke.key.as_str(), "left" | "right" | "up" | "down");
                    if arrow && this.drag.as_ref().is_some_and(|d| d.spec.id == spec_u) {
                        this.release();
                        cx.notify();
                    }
                }));
            let spec2 = spec.clone();
            let key = format!("slider-{}", spec.id);
            track = self
                .focusable(&key, track, cx)
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        let start = value;
                        let mut d = Drag {
                            spec: spec2.clone(),
                            value: start,
                            start,
                        };
                        if let Some(v) = this.track_value(&d.spec, ev.position) {
                            d.value = v;
                        }
                        this.drag = Some(d);
                        cx.notify();
                    }),
                );
        } else {
            track = track.opacity(0.5);
        }
        if spec.vertical {
            // The caller shows the value (above the track, on the EQ page).
            return track.into_any_element();
        }
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .w_full()
            .child(track)
            .child(
                div()
                    .flex_none()
                    .min_w(px(72.))
                    .font_family(fonts::mono())
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_right()
                    .child(s((spec.format)(shown))),
            )
            .into_any_element()
    }

    /// The value under `pos` on the track of `spec`, if it was laid out.
    fn track_value(&self, spec: &SliderSpec, pos: Point<Pixels>) -> Option<i64> {
        let b = *self.tracks.borrow().get(&spec.id)?;
        if spec.plane {
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            let fx = (f32::from(pos.x - b.origin.x) / w).clamp(0.0, 1.0);
            let fy = (f32::from(pos.y - b.origin.y) / h).clamp(0.0, 1.0);
            let hue = (fx * 359.0).round() as i64;
            let sat = ((1.0 - fy) * 100.0).round() as i64;
            return Some(hue * 1000 + sat);
        }
        if spec.vertical {
            let h = f32::from(b.size.height);
            if h <= 0.0 {
                return None;
            }
            return Some(spec.value_at(1.0 - f32::from(pos.y - b.origin.y) / h));
        }
        let w = f32::from(b.size.width);
        if w <= 0.0 {
            return None;
        }
        Some(spec.value_at(f32::from(pos.x - b.origin.x) / w))
    }

    fn drag_to(&mut self, pos: Point<Pixels>) {
        let Some(d) = &self.drag else { return };
        if let Some(v) = self.track_value(&d.spec, pos)
            && let Some(d) = &mut self.drag
        {
            d.value = v;
        }
    }

    /// Ends a drag; writes if the value changed.
    fn release(&mut self) {
        if let Some(d) = self.drag.take()
            && d.value != d.start
        {
            (d.spec.commit)(self, d.value);
        }
    }

    /// DpiStages tiles (design: `om-dpi__stage`): a label and the DPI; the
    /// `marked` tile gets the accent border and `marked_label`. `on` gets the
    /// index of a clicked tile.
    fn stage_tiles(
        &self,
        id: &str,
        list: &[u32],
        marked: Option<usize>,
        marked_label: &str,
        enabled: bool,
        cx: &mut Context<Self>,
        on: OnPick,
    ) -> gpui::Div {
        let t = self.t;
        let mut row = div().flex().flex_wrap().gap(px(8.));
        for (i, v) in list.iter().enumerate() {
            let is = marked == Some(i);
            let key = format!("stage-{id}-{i}");
            let tile = div()
                .id(s(key.clone()))
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w(px(76.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(8.))
                .bg(c(t.surface_1))
                .border_1()
                .border_color(c(if is { t.accent } else { t.line }))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(if is { t.accent } else { t.ink_muted }))
                        .child(s(if is {
                            marked_label.to_owned()
                        } else {
                            format!("STAGE {}", i + 1)
                        })),
                )
                .child(
                    div()
                        .font_family(fonts::mono())
                        .text_size(px(15.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(s(v.to_string())),
                );
            row = row.child(if enabled {
                let on = Rc::clone(&on);
                self.focusable(&key, tile, cx)
                    .cursor_pointer()
                    .hover(|st| st.bg(c(t.surface_3)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        on(this, i, cx);
                        cx.notify();
                    }))
                    .into_any_element()
            } else {
                tile.opacity(0.5).into_any_element()
            });
        }
        row
    }

    /// A labelled row: label (and an optional hint under it) left, control right.
    fn row(&self, label: &str, hint: Option<&str>, control: AnyElement) -> AnyElement {
        let mut text = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .flex_1()
            .min_w(px(0.))
            .child(div().font_weight(FontWeight::MEDIUM).child(s(label)));
        if let Some(h) = hint {
            text = text.child(
                div()
                    .text_size(px(12.))
                    .text_color(c(self.t.ink_muted))
                    .child(s(h)),
            );
        }
        // Label left, control right; when the control doesn't fit beside a
        // readable label (a long segmented control in a narrow column), it
        // wraps onto its own line instead of squeezing the label.
        div()
            .flex()
            .flex_wrap()
            .justify_between()
            .items_center()
            .gap_x(px(24.))
            .gap_y(px(8.))
            .child(text.min_w(px(140.)))
            .child(div().flex_none().max_w_full().child(control))
            .into_any_element()
    }

    /// Setting rows with a `line` divider between them (SettingRow).
    fn rows(&self, items: Vec<AnyElement>) -> AnyElement {
        let line = c(self.t.line);
        div()
            .flex()
            .flex_col()
            .children(items.into_iter().enumerate().map(|(i, row)| {
                div()
                    .when(i > 0, |d| d.pt(px(12.)).border_t_1().border_color(line))
                    .pb(px(12.))
                    .child(row)
            }))
            .into_any_element()
    }

    /// Label/value pairs (the design's `kv` list): labels muted, values mono.
    fn kv(&self, pairs: &[(&str, String)]) -> AnyElement {
        let t = self.t;
        // Label column as wide as the longest label (about 7 px a character at
        // 13 px), so short labels stay tight and long ones don't break mid-word.
        let longest = pairs
            .iter()
            .map(|(k, _)| k.chars().count())
            .max()
            .unwrap_or(0);
        let label_w = (longest as f32 * 7.2 + 4.).clamp(64., 220.);
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .text_size(px(13.))
            .children(pairs.iter().map(|(k, v)| {
                div()
                    .flex()
                    .gap(px(16.))
                    .child(
                        div()
                            .w(px(label_w))
                            .flex_none()
                            .text_color(c(t.ink_muted))
                            .child(s(*k)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .font_family(fonts::mono())
                            .child(s(v.clone())),
                    )
            }))
            .into_any_element()
    }

    /// Panels in one column, or two (alternating, the first on the left) when
    /// the content is at least 880 px wide, as in the design.
    fn columns(&self, panels: Vec<AnyElement>) -> AnyElement {
        if !self.wide {
            return div()
                .flex()
                .flex_col()
                .gap(px(24.))
                .children(panels)
                .into_any_element();
        }
        let (mut left, mut right) = (Vec::new(), Vec::new());
        for (i, p) in panels.into_iter().enumerate() {
            if i % 2 == 0 {
                left.push(p)
            } else {
                right.push(p)
            }
        }
        let stack = |items: Vec<AnyElement>| {
            div()
                .flex()
                .flex_col()
                .gap(px(24.))
                .flex_1()
                .min_w(px(0.))
                .children(items)
        };
        div()
            .flex()
            .items_start()
            .gap(px(24.))
            .child(stack(left))
            .child(stack(right))
            .into_any_element()
    }

    fn panel(&self, title: &str) -> gpui::Div {
        self.panel_titled(
            div()
                .font_family(fonts::display())
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(s(title)),
        )
    }

    /// A panel titled with a small uppercase label (the Settings screen).
    fn panel_label(&self, title: &str) -> gpui::Div {
        self.panel_titled(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c(self.t.ink_muted))
                .child(s(title.to_uppercase())),
        )
    }

    fn panel_titled(&self, title: gpui::Div) -> gpui::Div {
        let t = self.t;
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .p(px(16.))
            .rounded(px(12.))
            .bg(c(t.surface_1))
            .border_1()
            .border_color(c(t.line))
            .child(title)
    }

    /// (percent, colour of the lit cells, label, value colour)
    fn gauge_state(&self, d: &DeviceDto) -> (Option<u8>, Rgba, String, Rgba) {
        let t = self.t;
        let Some(b) = d.battery.as_ref().filter(|_| d.connection == "connected") else {
            return (None, t.ink_muted, "--".into(), t.ink_muted);
        };
        let label = format!("{}{}%", if b.approximate { "~" } else { "" }, b.percent);
        let charging = b.charge == "charging" || b.charge == "charging_slow";
        if charging {
            (Some(b.percent), t.accent, label, t.ink)
        } else if b.percent <= self.critical {
            (Some(b.percent), t.danger, label, t.danger)
        } else if b.percent <= self.low {
            (Some(b.percent), t.warn, label, t.warn)
        } else {
            (Some(b.percent), t.ink, label, t.ink)
        }
    }

    fn gauge(&self, d: &DeviceDto) -> AnyElement {
        let t = self.t;
        let (pct, on, label, value_color) = self.gauge_state(d);
        let lit = pct.map_or(0, |p| if p == 0 { 0 } else { p.min(100).div_ceil(10) });
        let cells = (0..10u8).map(|i| {
            div()
                .flex_1()
                .h_full()
                .rounded(px(1.))
                .bg(c(if i < lit { on } else { t.surface_2 }))
        });
        let mut outline = div()
            .flex()
            .gap(px(3.))
            .p(px(3.))
            .w(px(160.))
            .h(px(28.))
            .rounded(px(4.))
            .border_2()
            .border_color(c(t.line_strong))
            .children(cells);
        if pct.is_none() {
            outline = outline.border_dashed();
        }
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div().flex().items_center().child(outline).child(
                    div()
                        .w(px(4.))
                        .h(px(8.))
                        .ml(px(2.))
                        .rounded(px(1.))
                        .bg(c(t.line_strong)),
                ),
            )
            .child(
                div()
                    .font_family(fonts::mono())
                    .text_size(px(40.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c(value_color))
                    .child(s(label)),
            )
            .into_any_element()
    }

    /// A sidebar entry: highlighted when selected, a tab stop.
    fn nav_item(
        &self,
        key: &str,
        selected: bool,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let t = self.t;
        let row = div()
            .id(s(key.to_owned()))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(8.))
            .cursor_pointer()
            .when(selected, |r| r.bg(c(t.accent_soft)))
            .when(!selected, |r| r.hover(|st| st.bg(c(t.surface_3))))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                on(this);
                this.pending = None;
                this.error = None;
                cx.notify();
            }));
        self.focusable(key, row, cx)
    }

    fn section_label(&self, text: &str) -> AnyElement {
        div()
            .px(px(12.))
            .pt(px(8.))
            .pb(px(8.))
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c(self.t.ink_muted))
            .child(s(text))
            .into_any_element()
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t;
        let mut rows = Vec::new();
        for d in self.devices.iter().chain(&self.monitors) {
            let selected = matches!(self.page, Page::Device | Page::Equalizer)
                && self.selected.as_ref() == Some(&d.key);
            let (_, _, pct, color) = self.gauge_state(d);
            let meta = match (&d.display, d.connection.as_str()) {
                // A monitor: its desktop size now.
                (Some(m), _) => {
                    let (w, h) = m
                        .desktop
                        .map_or((m.current.width, m.current.height), |e| (e.width, e.height));
                    format!("{w}×{h}")
                }
                (None, "connected") => d
                    .battery
                    .as_ref()
                    .filter(|b| b.charge == "charging" || b.charge == "charging_slow")
                    .map_or_else(|| d.vendor.clone(), |_| "Charging".to_owned()),
                (None, "asleep") => "Asleep".to_owned(),
                _ => "Disconnected".to_owned(),
            };
            let name_color = if d.connection == "connected" {
                t.ink
            } else {
                t.ink_muted
            };
            let key = d.key.clone();
            // The kind's glyph in a 32px tile, as in the design's DeviceListItem.
            let glyph_color = if selected { t.accent } else { t.ink_muted };
            let glyph = div()
                .flex_none()
                .size(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.))
                .bg(c(t.surface_1))
                .border_1()
                .border_color(c(if selected { t.accent } else { t.line }))
                .child(
                    svg()
                        .path(icons::device_glyph(d.kind_enum()))
                        .size(px(18.))
                        .text_color(c(glyph_color)),
                );
            rows.push(
                self.nav_item(&format!("dev-{}", d.key), selected, cx, move |this| {
                    this.selected = Some(key.clone());
                    this.page = Page::Device;
                    this.btn.open = false;
                })
                .flex()
                .items_center()
                .gap(px(12.))
                .child(glyph)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .flex_1()
                        .min_w(px(0.))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(c(name_color))
                                .truncate()
                                .child(s(d.name.clone())),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(c(t.ink_muted))
                                // A wired keyboard has no battery: just its vendor.
                                .when(d.has_battery || d.battery.is_some(), |row| {
                                    row.child(
                                        div()
                                            .font_family(fonts::mono())
                                            .text_color(c(color))
                                            .child(s(pct)),
                                    )
                                    .child("·")
                                })
                                .child(s(meta)),
                        ),
                )
                .into_any_element(),
            );
        }
        let profiles = self
            .nav_item("nav-profiles", self.page == Page::Profiles, cx, |this| {
                this.open_profiles()
            })
            .font_weight(FontWeight::MEDIUM)
            .child("Profiles");
        let settings = self
            .nav_item("nav-settings", self.page == Page::Settings, cx, |this| {
                this.page = Page::Settings;
                this.autostart = win::autostart_enabled();
            })
            .font_weight(FontWeight::MEDIUM)
            .child("Settings");
        div()
            .w(px(264.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(12.))
            .py(px(16.))
            .bg(c(t.surface_2))
            .border_r_1()
            .border_color(c(t.line))
            .child(self.section_label("PROFILE"))
            .child(self.profile_switcher(cx))
            .child(div().h(px(8.)))
            .child(self.section_label("DEVICES"))
            .children(rows)
            .child(div().flex_1())
            .child(self.section_label("APP"))
            .child(profiles)
            .child(settings)
            .child(div().h(px(8.)))
            .child(
                self.button("refresh", "Refresh now", false, true, cx, |this, _| {
                    this.send("refresh".into(), Request::Refresh);
                }),
            )
            .into_any_element()
    }

    fn banner(
        &self,
        fg: Rgba,
        bg: Rgba,
        title: &str,
        body: &str,
        actions: Vec<AnyElement>,
    ) -> AnyElement {
        div()
            .flex()
            .justify_between()
            .items_center()
            .gap(px(16.))
            .p(px(16.))
            .rounded(px(12.))
            .bg(c(bg))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .flex_1()
                    // Flex items don't shrink below their content by default;
                    // without this the body never wraps and the page widens.
                    .min_w(px(0.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(fg))
                            .child(s(title)),
                    )
                    .child(div().text_color(c(self.t.ink)).child(s(body))),
            )
            .child(div().flex().flex_none().gap(px(8.)).children(actions))
            .into_any_element()
    }

    fn dpi_panel(
        &self,
        d: &DeviceDto,
        dpi: &DpiDto,
        onboard: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.t;
        let tag = format!("{}|dpi", d.key);
        let enabled = !onboard && !self.busy.contains(&tag) && d.connection == "connected";
        // Every DPI write goes through here.
        let set: OnValue = {
            let (dev, key, tag) = (d.clone(), d.key.clone(), tag.clone());
            Rc::new(move |this: &mut Root, v: i64| {
                let v = u32::try_from(v).unwrap_or(0);
                let req = Request::SetDpi {
                    device: key.clone(),
                    x: v,
                    y: v,
                };
                this.write(&dev, tag.clone(), req);
            })
        };
        let step_to = |delta: i64| -> u32 {
            let target =
                (i64::from(dpi.x) + delta).clamp(i64::from(dpi.min), i64::from(dpi.max)) as u32;
            dpi.nearest(target)
        };
        let nudge = |label: &'static str, target: u32, cx: &mut Context<Self>| {
            let set = Rc::clone(&set);
            self.button(
                s(format!("dpi{label}")),
                label,
                false,
                enabled && target != dpi.x,
                cx,
                move |this, _| set(this, i64::from(target)),
            )
        };
        let minus = nudge("−", step_to(-50), cx);
        let plus = nudge("+", step_to(50), cx);
        let caps = dpi.clone();
        let spec = SliderSpec {
            id: format!("{}|dpi", d.key),
            min: i64::from(dpi.min),
            max: i64::from(dpi.max),
            log: true,
            vertical: false,
            plane: false,
            key_step: 50,
            snap: Rc::new(move |v| {
                i64::from(caps.nearest(u32::try_from(v.max(0)).unwrap_or(u32::MAX)))
            }),
            format: Rc::new(|v| format!("{v} DPI")),
            commit: Rc::clone(&set),
        };
        let slider = self.slider(spec, i64::from(dpi.x), enabled, cx);

        let mut presets = Vec::new();
        for p in DPI_PRESETS
            .into_iter()
            .filter(|&p| p >= dpi.min && p <= dpi.max)
        {
            let set = Rc::clone(&set);
            presets.push(if p == dpi.x {
                self.chip_selected(p.to_string())
            } else {
                self.button(
                    s(format!("preset{p}")),
                    p.to_string(),
                    false,
                    enabled,
                    cx,
                    move |this, _| set(this, i64::from(p)),
                )
            });
        }
        let value = if dpi.x == dpi.y {
            dpi.x.to_string()
        } else {
            format!("{} × {}", dpi.x, dpi.y)
        };
        // DPI stages (mice that can step through them with a button).
        let stages = (d.buttons.is_some() || !d.setup.dpi_stages.is_empty())
            .then(|| self.stages_editor(d, dpi, enabled, Rc::clone(&set), cx));
        self.panel("Sensitivity (DPI)")
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(
                        div()
                            .font_family(fonts::mono())
                            .text_size(px(40.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(s(value)),
                    )
                    .child(div().pb(px(6.)).text_color(c(t.ink_muted)).child("DPI")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(minus)
                    .child(div().flex_1().min_w(px(0.)).child(slider))
                    .child(plus),
            )
            .children(stages)
            .child(div().flex().flex_wrap().gap(px(8.)).children(presets))
            .child(
                div().text_size(px(12.)).text_color(c(t.ink_muted)).child(s(format!(
                    "{}–{} DPI in the sensor's own steps · HID++ 0x2202 · Sent when you let go, then read back from the mouse.",
                    dpi.min, dpi.max
                ))),
            )
            .into_any_element()
    }

    fn setting_row(
        &self,
        d: &DeviceDto,
        st: &SettingDto,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tag = format!("{}|{}", d.key, st.id);
        // A setting that does nothing right now (a colour under the Spectrum
        // effect) is greyed out, with nothing picked and a hint saying why.
        let idle_hint = st
            .depends_on
            .as_ref()
            .filter(|dep| {
                let other = d.settings.iter().find(|x| x.id == dep.id);
                !dep.met_by(other.and_then(|x| x.value.as_ref()))
            })
            .map(|dep| dep.hint.as_str());
        let idle = idle_hint.is_some();
        let enabled = !idle && !locked && !self.busy.contains(&tag) && d.connection == "connected";
        let set = {
            let (dev, id, key, tag) = (d.clone(), st.id.clone(), d.key.clone(), tag.clone());
            Rc::new(move |this: &mut Self, value: ValueDto| {
                let req = Request::Set {
                    device: key.clone(),
                    setting: id.clone(),
                    value,
                };
                this.write(&dev, tag.clone(), req);
            })
        };
        let control: AnyElement = match &st.kind {
            KindDto::Toggle => {
                let on = st.value == Some(ValueDto::Bool(true));
                let (key, tag, host) = (d.key.clone(), tag.clone(), st.id == "host_mode");
                self.switch(
                    s(format!("sw-{}", st.id)),
                    on,
                    enabled,
                    cx,
                    move |this, _| {
                        if host && !on {
                            this.pending = Some(host_mode_pending(&key, &tag));
                        } else {
                            set(this, ValueDto::Bool(!on));
                        }
                    },
                )
            }
            KindDto::Color { presets } => {
                // An idle colour (the effect has none) shows no pick.
                let value = match st.value {
                    Some(ValueDto::Int(v)) if !idle => Some(v),
                    _ => None,
                };
                self.color_picker(
                    &tag,
                    presets,
                    value,
                    enabled,
                    Rc::clone(&set) as color_picker::SetColor,
                    cx,
                )
            }
            KindDto::Choice { choices } => {
                let options: Vec<(String, bool)> = choices
                    .iter()
                    .map(|(k, label)| (label.clone(), !idle && st.value == Some(ValueDto::Int(*k))))
                    .collect();
                let keys: Vec<i32> = choices.iter().map(|(k, _)| *k).collect();
                self.segmented(
                    &st.id,
                    &options,
                    enabled,
                    cx,
                    Rc::new(move |this, i, _| set(this, ValueDto::Int(keys[i]))),
                )
            }
            KindDto::Range {
                min,
                max,
                step,
                unit,
            } => {
                let v = match st.value {
                    Some(ValueDto::Int(v)) => v,
                    _ => *min,
                };
                let (min, max, step) = (i64::from(*min), i64::from(*max), i64::from(*step).max(1));
                let unit = unit.clone();
                let spec = SliderSpec {
                    id: tag.clone(),
                    min,
                    max,
                    log: false,
                    vertical: false,
                    plane: false,
                    key_step: step,
                    snap: Rc::new(move |x| {
                        min + ((x - min) as f64 / step as f64).round() as i64 * step
                    }),
                    format: Rc::new(move |x| format!("{x} {unit}")),
                    commit: Rc::new(move |this, x| {
                        set(this, ValueDto::Int(i32::try_from(x).unwrap_or(0)));
                    }),
                };
                div()
                    .w(px(280.))
                    .child(self.slider(spec, i64::from(v), enabled, cx))
                    .into_any_element()
            }
        };
        self.row(&st.label, idle_hint, control)
    }

    /// The banners every page of a device shows: a confirmation waiting for
    /// the user, the last failed write, and "Asleep".
    fn notices(&self, d: &DeviceDto, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = self.t;
        let mut out = Vec::new();
        if let Some(p) = self.pending.as_ref().filter(|p| p.device == d.key) {
            let apply = self.button("confirm", p.action.clone(), true, true, cx, |this, _| {
                if let Some(p) = this.pending.take() {
                    if !p.confirm.is_empty() {
                        this.confirmed.insert(p.confirm);
                    }
                    for (tag, req) in p.reqs {
                        this.send(tag, req);
                    }
                }
            });
            let cancel = self.button("cancel", "Cancel", false, true, cx, |this, _| {
                this.pending = None
            });
            out.push(self.banner(t.warn, t.warn_soft, &p.title, &p.body, vec![cancel, apply]));
        }
        if let Some(e) = &self.error {
            out.push(self.banner(
                t.danger,
                t.danger_soft,
                "The change didn't go through",
                e,
                vec![],
            ));
        }
        if d.connection == "asleep" {
            out.push(self.banner(
                t.ink_muted,
                t.surface_2,
                "Asleep",
                "Wake the device (move it, or switch it on) to change its settings.",
                vec![],
            ));
        }
        out
    }

    fn device_page(&self, d: &DeviceDto, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t;
        let onboard = Self::host_mode_off(d);
        let mut page = div().flex().flex_col().gap(px(24.));

        // Header: name, pills, vendor.
        let (conn_fg, conn_bg, conn_text) = match d.connection.as_str() {
            "connected" => (t.accent, t.accent_soft, "Connected"),
            "asleep" => (t.ink_muted, t.surface_2, "Asleep"),
            _ => (t.ink_muted, t.surface_2, "Disconnected"),
        };
        // No "Untested" tag: the README lists what is verified.
        let pills = vec![self.pill(conn_text, conn_fg, conn_bg)];
        // Caption next to the pills: vendor, and the mouse's mode if it has one.
        let mode = d
            .settings
            .iter()
            .find(|x| x.id == "host_mode")
            .and_then(|x| match x.value {
                Some(ValueDto::Bool(true)) => Some("Host mode"),
                Some(ValueDto::Bool(false)) => Some("Onboard mode"),
                _ => None,
            });
        let caption = match mode {
            Some(m) => format!("{} · {m}", d.vendor),
            None => d.vendor.clone(),
        };
        page = page.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .font_family(fonts::display())
                        .text_size(px(22.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(s(d.name.clone())),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .children(pills)
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(c(t.ink_muted))
                                .child(s(caption)),
                        ),
                ),
        );

        // Banners: confirmation, error, asleep, onboard mode.
        page = page.children(self.notices(d, cx));
        if onboard && (d.dpi.is_some() || d.settings.iter().any(|x| x.id == "report_rate")) {
            let key = d.key.clone();
            let tag = format!("{}|host_mode", d.key);
            let switch = self.button(
                "to-host",
                "Switch to host mode",
                true,
                d.connection == "connected",
                cx,
                move |this, _| {
                    this.pending = Some(host_mode_pending(&key, &tag));
                },
            );
            page = page.child(self.banner(
                t.warn,
                t.warn_soft,
                "Onboard mode",
                "The mouse uses the DPI and polling rate stored in its own memory, so they can't be changed from here. Switch to host mode to change them.",
                vec![switch],
            ));
        }

        // Battery first, then DPI, then the setting groups.
        let mut panels = Vec::new();
        if d.has_battery || d.battery.is_some() {
            let mut pairs: Vec<(&str, String)> = Vec::new();
            match (&d.battery, d.connection.as_str()) {
                (Some(b), "connected") => {
                    let status = match b.charge.as_str() {
                        "charging" => "Charging",
                        "charging_slow" => "Charging slowly",
                        "full" => "Full",
                        "discharging" => "Discharging",
                        _ => "Unknown",
                    };
                    pairs.push(("Status", status.into()));
                    if let Some(m) = b.millivolts {
                        pairs.push(("Voltage", format!("{m} mV")));
                    }
                    pairs.push(("Source", source_name(&b.source)));
                }
                (Some(b), _) => pairs.push(("Last", format!("{}%", b.percent))),
                (None, _) => pairs.push(("Status", "No reading yet".into())),
            }
            panels.push(
                self.panel("Battery")
                    .child(self.gauge(d))
                    .child(self.kv(&pairs))
                    .into_any_element(),
            );
        }
        if let Some(dpi) = &d.dpi {
            panels.push(self.dpi_panel(d, dpi, onboard, cx));
        }
        if d.buttons.as_ref().is_some_and(|b| !b.controls.is_empty()) {
            panels.push(self.buttons_panel(d, onboard, cx));
        }
        // Windows' own pointer settings: one for every mouse, so the same
        // panel on each mouse's page.
        if d.kind == "mouse" {
            panels.push(self.pointer_panel(cx));
        }

        // Generic settings, grouped like the design (Performance, Audio, Power, …).
        for (group, title) in [
            ("performance", "Performance"),
            ("audio", "Audio"),
            ("power", "Power"),
            ("lighting", "Lighting"),
            ("other", "Other"),
        ] {
            let mut rows: Vec<AnyElement> = d
                .settings
                .iter()
                .filter(|x| x.group == group)
                .map(|x| self.setting_row(d, x, onboard && x.id == "report_rate", cx))
                .collect();
            // The equalizer bands get their own page; Audio links to it.
            if group == "audio" && !eq_page::bands(d).is_empty() {
                rows.push(self.eq_row(d, cx));
            }
            if !rows.is_empty() {
                panels.push(self.panel(title).child(self.rows(rows)).into_any_element());
            }
        }
        page.child(self.columns(panels)).into_any_element()
    }

    fn settings_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t;
        let cfg = &self.config;
        let mut page = div().flex().flex_col().gap(px(24.)).child(
            div()
                .font_family(fonts::display())
                .text_size(px(22.))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Settings"),
        );
        if let Some(e) = &self.error {
            page = page.child(self.banner(
                t.danger,
                t.danger_soft,
                "The change didn't go through",
                e,
                vec![],
            ));
        }

        // General.
        let autostart = self.switch("autostart", self.autostart, true, cx, |this, _| {
            let on = !this.autostart;
            if win::set_autostart(on) {
                this.autostart = on;
                this.error = None;
            } else {
                this.error = Some("Couldn't change the startup setting.".into());
            }
        });
        let prefs = [ThemePref::System, ThemePref::Light, ThemePref::Dark];
        let options: Vec<(String, bool)> = ["System", "Light", "Dark"]
            .iter()
            .zip(prefs)
            .map(|(l, p)| ((*l).to_owned(), cfg.theme == p))
            .collect();
        let theme = self.segmented(
            "theme",
            &options,
            true,
            cx,
            Rc::new(move |this, i, cx| {
                this.update_config(|c| c.theme = prefs[i]);
                this.retheme(cx);
            }),
        );
        let taskbar = self.switch("taskbar", cfg.show_taskbar, true, cx, |this, _| {
            this.update_config(|c| c.show_taskbar = !c.show_taskbar);
        });
        let general = self.panel_label("General").child(self.rows(vec![
            self.row(
                "Start with Windows",
                Some("Opens in the tray when you sign in."),
                autostart,
            ),
            self.row(
                "Theme",
                Some("This window and the tray flyout. System follows Windows."),
                theme,
            ),
            self.row(
                "Battery on the taskbar",
                Some("Every connected device's battery, next to the tray. Hidden while a game runs full screen."),
                taskbar,
            ),
        ]));

        // Battery thresholds: sliders in 5% steps; low stays above critical.
        let (low, critical) = (cfg.low_battery_percent, cfg.critical_battery_percent);
        let percent = |id: &str, min: i64, max: i64, commit: OnValue| SliderSpec {
            id: id.to_owned(),
            min,
            max,
            log: false,
            vertical: false,
            plane: false,
            key_step: 5,
            snap: Rc::new(|v| (v + 2) / 5 * 5),
            format: Rc::new(|v| format!("{v}%")),
            commit,
        };
        let low_spec = percent(
            "low",
            10,
            50,
            Rc::new(|this, v| {
                let v = u8::try_from(v).unwrap_or(30);
                this.update_config(|c| {
                    c.low_battery_percent = v;
                    c.critical_battery_percent = c.critical_battery_percent.min(v - 5);
                });
            }),
        );
        let critical_spec = percent(
            "critical",
            5,
            30,
            Rc::new(|this, v| {
                let v = u8::try_from(v).unwrap_or(15);
                this.update_config(|c| {
                    c.critical_battery_percent = v;
                    c.low_battery_percent = c.low_battery_percent.max(v + 5);
                });
            }),
        );
        let slider = |spec, v: u8, cx: &mut Context<Self>| {
            div()
                .w(px(220.))
                .child(self.slider(spec, i64::from(v), true, cx))
                .into_any_element()
        };
        let battery = self.panel_label("Battery").child(self.rows(vec![
            self.row(
                "Low battery at",
                Some("Amber on the tray icon and the taskbar, and a notification."),
                slider(low_spec, low, cx),
            ),
            self.row(
                "Critical at",
                Some("Red, and a second notification."),
                slider(critical_spec, critical, cx),
            ),
        ]));

        // About.
        let path = self
            .config_path
            .as_ref()
            .map_or_else(|| "not available".to_owned(), |p| p.display().to_string());
        let about = self.panel_label("About").child(self.kv(&[
            ("Version", env!("CARGO_PKG_VERSION").to_owned()),
            ("Devices", self.devices.len().to_string()),
            ("Settings", path),
        ]));

        page.child(self.columns(vec![
            general.into_any_element(),
            battery.into_any_element(),
            about.into_any_element(),
        ]))
        .into_any_element()
    }

    fn message(
        &self,
        title: &str,
        body: &str,
        cx: &mut Context<Self>,
        refresh: bool,
    ) -> AnyElement {
        let t = self.t;
        let mut m = div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .pt(px(96.))
            .child(
                div()
                    .font_family(fonts::display())
                    .text_size(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(s(title)),
            )
            .child(div().text_color(c(t.ink_muted)).child(s(body)));
        if refresh {
            m = m.child(
                self.button("empty-refresh", "Refresh", true, true, cx, |this, _| {
                    this.send("refresh".into(), Request::Refresh);
                }),
            );
        }
        m.into_any_element()
    }
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Content width = window - sidebar (264) - padding (2 x 24).
        self.wide = f32::from(window.viewport_size().width) - 264. - 48. >= 880.;
        self.focused = self
            .handles
            .borrow()
            .iter()
            .find(|(_, h)| h.is_focused(window))
            .map(|(k, _)| k.clone());
        let t = self.t;
        if self.prof.focus_edit {
            self.prof.focus_edit = false;
            if let Some(h) = self.handles.borrow().get("edit-field") {
                window.focus(h);
            }
        }
        let main: AnyElement = if self.page == Page::Settings {
            self.settings_page(cx)
        } else if self.page == Page::Profiles {
            self.profiles_page(cx)
        } else if let Some(lost) = self.lost.clone() {
            self.message(
                "Can't reach OpenMode",
                &format!("{lost} Start OpenMode.exe and open this window again."),
                cx,
                false,
            )
        } else if !self.loaded {
            self.message("Connecting…", "Reading your devices.", cx, false)
        } else if let Some(d) = self.device().cloned() {
            if d.display.is_some() {
                self.monitor_page(&d, cx)
            } else if self.btn.open {
                self.buttons_page(&d, cx)
            } else if self.page == Page::Equalizer && !eq_page::bands(&d).is_empty() {
                self.eq_page(&d, cx)
            } else {
                self.device_page(&d, cx)
            }
        } else {
            self.message(
                "No devices found",
                "Plug in a receiver or a headset dongle, or wake your device.",
                cx,
                true,
            )
        };
        div()
            .size_full()
            .flex()
            .bg(c(t.surface_0))
            .text_color(c(t.ink))
            .font_family(fonts::sans())
            .text_size(px(14.))
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &FocusNext, window, cx| {
                this.kb = true;
                window.focus_next();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusPrev, window, cx| {
                this.kb = true;
                window.focus_prev();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| {
                // Esc: stop recording a key, drop a drag without writing, or close
                // the confirmation.
                if this.btn.recording {
                    this.btn.recording = false;
                } else if this.drag.take().is_none()
                    && !this.close_dropdown()
                    && !this.close_profile_menu()
                    && !this.cancel_profile_edit()
                {
                    this.pending = None;
                }
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                // Recording a shortcut for a mouse button (Buttons page).
                if this.record_key(ev) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    if this.kb {
                        this.kb = false;
                        cx.notify();
                    }
                    // A click outside a dropdown closes its list.
                    if this.close_dropdown() {
                        cx.notify();
                    }
                    // A click outside the profile switcher closes its list.
                    if this.close_profile_menu() {
                        cx.notify();
                    }
                    // A click outside the name field saves the name being typed.
                    if this.prof_renaming() {
                        this.commit_rename();
                        cx.notify();
                    }
                }),
            )
            // Slider drags: follow the mouse anywhere in the window, write on release.
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.drag.is_none() {
                    return;
                }
                if ev.pressed_button == Some(MouseButton::Left) {
                    this.drag_to(ev.position);
                } else {
                    // Released outside the window.
                    this.release();
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                    if this.drag.is_some() {
                        this.drag_to(ev.position);
                        this.release();
                        cx.notify();
                    }
                }),
            )
            .child(self.sidebar(cx))
            .child(
                div()
                    .id("main")
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .overflow_y_scroll()
                    .p(px(24.))
                    .child(main),
            )
    }
}

fn is_dark(a: WindowAppearance) -> bool {
    matches!(a, WindowAppearance::Dark | WindowAppearance::VibrantDark)
}

/// The window's HWND bits (0 if unavailable).
fn hwnd_of(window: &Window) -> isize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(w)) => w.hwnd.get(),
        _ => 0,
    }
}

/// The confirmation shown before switching a mouse to host mode.
fn host_mode_pending(device: &str, tag: &str) -> Pending {
    Pending {
        device: device.to_owned(),
        // Asked every time: it changes how the mouse behaves.
        confirm: String::new(),
        reqs: vec![(
            tag.to_owned(),
            Request::Set {
                device: device.to_owned(),
                setting: "host_mode".into(),
                value: ValueDto::Bool(true),
            },
        )],
        title: "Switch to host mode?".into(),
        body: "The mouse stops applying the DPI and polling rate stored in its memory and uses what you set here instead. Nothing in its memory changes; it goes back to its stored settings when it's switched off and on, or when you turn host mode off.".into(),
        action: "Switch".into(),
    }
}

/// The engine's source id as people write it ("hidpp 0x1004" -> "HID++ 0x1004").
fn source_name(src: &str) -> String {
    if let Some(rest) = src.strip_prefix("hidpp") {
        let rest = rest.trim();
        let hex = rest
            .strip_prefix("0x")
            .map_or_else(|| rest.to_owned(), |h| format!("0x{}", h.to_uppercase()));
        format!("HID++ {hex}").trim_end().to_owned()
    } else if src == "hyperx" {
        "HyperX".to_owned()
    } else {
        src.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::SliderSpec;
    use std::rc::Rc;

    fn spec(min: i64, max: i64, log: bool, step: i64) -> SliderSpec {
        SliderSpec {
            id: "x".into(),
            min,
            max,
            log,
            vertical: false,
            plane: false,
            key_step: step,
            snap: Rc::new(move |v| (v + step / 2) / step * step),
            format: Rc::new(|v| v.to_string()),
            commit: Rc::new(|_, _| {}),
        }
    }

    #[test]
    fn slider_log_scale_for_dpi() {
        // SUPERLIGHT 2 sensor range, 50-DPI steps.
        let s = spec(100, 32000, true, 50);
        assert_eq!(s.frac(100), 0.0);
        assert!((s.frac(32000) - 1.0).abs() < 1e-6);
        // 1600 DPI sits about half-way, not at 5% as on a linear track.
        assert!((0.45..0.5).contains(&s.frac(1600)));
        // Round trip within one step, snapped and clamped.
        for v in [100, 400, 800, 1600, 3200, 25600, 32000] {
            assert!((s.value_at(s.frac(v)) - v).abs() <= 50, "{v}");
        }
        assert_eq!(s.value_at(-1.0), 100);
        assert_eq!(s.value_at(2.0), 32000);
    }

    #[test]
    fn slider_linear() {
        let s = spec(0, 100, false, 10);
        assert!((s.frac(50) - 0.5).abs() < 1e-6);
        assert_eq!(s.value_at(0.53), 50);
        assert_eq!(s.value_at(0.56), 60);
        assert_eq!(spec(5, 5, false, 1).frac(5), 0.0);
    }

    #[test]
    fn source_names() {
        assert_eq!(super::source_name("hidpp 0x1004"), "HID++ 0x1004");
        assert_eq!(super::source_name("hidpp 0x1f20"), "HID++ 0x1F20");
        assert_eq!(super::source_name("hyperx"), "HyperX");
        assert_eq!(super::source_name("other"), "other");
    }
}
