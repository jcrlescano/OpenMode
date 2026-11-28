//! The control window's view: sidebar + device page, built from the design
//! system (docs/design/system) with the generated theme colours.

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;

use futures::StreamExt;
use futures::channel::mpsc::UnboundedReceiver;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, IntoElement, ParentElement, Render, SharedString,
    Styled, Window, WindowAppearance, div, prelude::*, px,
};
use op_engine::ipc::{DeviceDto, DpiDto, KindDto, Reply, Request, SettingDto, ValueDto};
use op_engine::{Config, ThemePref};

use super::{Job, Msg};
use crate::theme::{Rgba, Theme};
use crate::win;

const SANS: &str = "Segoe UI Variable Text";
const DISPLAY: &str = "Segoe UI Variable Display";
const MONO: &str = "Cascadia Mono";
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
    Settings,
}

/// Handler for a segmented control: gets the index of the chosen option.
type OnPick = Rc<dyn Fn(&mut Root, usize, &mut Context<Root>)>;

/// A confirmation waiting for the user (untested device, host mode).
struct Pending {
    device: String,
    tag: String,
    req: Request,
    title: String,
    body: String,
    action: String,
}

pub struct Root {
    t: &'static Theme,
    low: u8,
    critical: u8,
    devices: Vec<DeviceDto>,
    selected: Option<String>,
    loaded: bool,
    lost: Option<String>,
    /// Tags of writes in flight (`device|setting`), shown as disabled.
    busy: HashSet<String>,
    error: Option<String>,
    /// Untested devices the user agreed to change this session.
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
        let config_path = op_engine::default_config_path();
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
        let mut root = Self {
            t: Theme::for_dark(config.theme.dark(system_dark)),
            low: config.low_battery_percent,
            critical: config.critical_battery_percent,
            devices: Vec::new(),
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
        };
        root.retheme(cx);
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
            Msg::Snapshot(devices) => {
                self.devices = devices;
                self.loaded = true;
                self.lost = None;
                let still_there = self
                    .selected
                    .as_ref()
                    .is_some_and(|k| self.devices.iter().any(|d| &d.key == k));
                if !still_there {
                    self.selected = self.devices.first().map(|d| d.key.clone());
                }
                // Debug builds only: `OP_WINDOW_PREVIEW=confirm` shows the
                // confirmation banner at once, to check layouts without a write.
                if cfg!(debug_assertions)
                    && self.pending.is_none()
                    && std::env::var("OP_WINDOW_PREVIEW").is_ok_and(|v| v == "confirm")
                    && let Some(d) = self.device()
                {
                    self.pending = Some(Pending {
                        device: d.key.clone(),
                        tag: "preview".into(),
                        req: Request::Refresh,
                        title: "Change an untested device?".into(),
                        body: format!(
                            "{} hasn't been verified with open-peripherals yet. Each change is read back from the device afterwards, so the page always shows what the device really has.",
                            d.name
                        ),
                        action: "Apply".into(),
                    });
                }
            }
            Msg::Lost(m) => self.lost = Some(m),
            Msg::Done { tag, reply } => {
                self.busy.remove(&tag);
                self.error = match reply {
                    Reply::Error { message } => Some(message),
                    _ => None,
                };
            }
        }
    }

    fn device(&self) -> Option<&DeviceDto> {
        let k = self.selected.as_ref()?;
        self.devices.iter().find(|d| &d.key == k)
    }

    fn send(&mut self, tag: String, req: Request) {
        self.busy.insert(tag.clone());
        self.error = None;
        if self.jobs.send((tag.clone(), req)).is_err() {
            self.busy.remove(&tag);
            self.error = Some("open-peripherals isn't running.".into());
        }
    }

    /// Sends a write, asking first for untested devices (once per session).
    fn write(&mut self, dev: &DeviceDto, tag: String, req: Request) {
        if dev.support == "untested" && !self.confirmed.contains(&dev.key) {
            self.pending = Some(Pending {
                device: dev.key.clone(),
                tag,
                req,
                title: "Change an untested device?".into(),
                body: format!(
                    "{} hasn't been verified with open-peripherals yet. Each change is read back from the device afterwards, so the page always shows what the device really has.",
                    dev.name
                ),
                action: "Apply".into(),
            });
            return;
        }
        self.send(tag, req);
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
        let mut b = div()
            .id(id.into())
            .px(px(14.))
            .py(px(6.))
            .rounded(px(8.))
            .font_weight(FontWeight::MEDIUM)
            .child(s(label));
        b = if primary {
            b.bg(c(t.accent)).text_color(c(t.on_accent))
        } else {
            b.bg(c(t.surface_1))
                .border_1()
                .border_color(c(t.line_strong))
        };
        if enabled {
            b.cursor_pointer()
                .hover(|st| st.opacity(0.9))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    on(this, cx);
                    cx.notify();
                }))
                .into_any_element()
        } else {
            b.opacity(0.5).into_any_element()
        }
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

    /// An on/off switch.
    fn switch(
        &self,
        id: impl Into<SharedString>,
        on: bool,
        enabled: bool,
        cx: &mut Context<Self>,
        handler: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let t = self.t;
        let knob = div().size(px(16.)).rounded(px(999.)).bg(c(if on {
            t.on_accent
        } else {
            t.line_strong
        }));
        let sw = div()
            .id(id.into())
            .flex()
            .items_center()
            .w(px(40.))
            .h(px(22.))
            .px(px(3.))
            .rounded(px(999.))
            .when(on, |x| x.justify_end().bg(c(t.accent)))
            .when(!on, |x| {
                x.justify_start()
                    .bg(c(t.surface_2))
                    .border_1()
                    .border_color(c(t.line_strong))
            })
            .child(knob);
        if enabled {
            sw.cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    handler(this, cx);
                    cx.notify();
                }))
                .into_any_element()
        } else {
            sw.opacity(0.5).into_any_element()
        }
    }

    /// A segmented control; `on` gets the index of the option picked.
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
            .p(px(2.))
            .gap(px(2.))
            .rounded(px(8.))
            .bg(c(t.surface_2));
        for (i, (label, selected)) in options.iter().enumerate() {
            let selected = *selected;
            let mut b = div()
                .id(s(format!("seg-{id}-{i}")))
                .px(px(10.))
                .py(px(4.))
                .rounded(px(6.))
                .text_size(px(13.))
                .when(selected, |x| {
                    x.bg(c(t.surface_1))
                        .text_color(c(t.accent))
                        .font_weight(FontWeight::MEDIUM)
                })
                .child(s(label.clone()));
            if enabled && !selected {
                let on = Rc::clone(&on);
                b = b
                    .cursor_pointer()
                    .hover(|x| x.bg(c(t.surface_3)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        on(this, i, cx);
                        cx.notify();
                    }));
            } else if !enabled {
                b = b.opacity(0.6);
            }
            seg = seg.child(b);
        }
        seg.into_any_element()
    }

    /// `−  value  +`; `on` gets -1 or +1. `can` enables (minus, plus).
    fn stepper(
        &self,
        id: &str,
        value: String,
        can: (bool, bool),
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, i32, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let on = Rc::new(on);
        let mut row = div().flex().items_center().gap(px(8.));
        for (label, delta, enabled) in [("−", -1, can.0), ("+", 1, can.1)] {
            let on = Rc::clone(&on);
            row = row.child(self.button(
                s(format!("step-{id}-{delta}")),
                label,
                false,
                enabled,
                cx,
                move |this, cx| on(this, delta, cx),
            ));
        }
        row.child(div().font_family(MONO).child(s(value)))
            .into_any_element()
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
        div()
            .flex()
            .justify_between()
            .items_center()
            .gap(px(16.))
            .py(px(6.))
            .child(text)
            .child(div().flex_none().child(control))
            .into_any_element()
    }

    fn panel(&self, title: &str) -> gpui::Div {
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
            .child(
                div()
                    .font_family(DISPLAY)
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(s(title)),
            )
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
                    .font_family(MONO)
                    .text_size(px(40.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c(value_color))
                    .child(s(label)),
            )
            .into_any_element()
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t;
        let mut rows = Vec::new();
        for (i, d) in self.devices.iter().enumerate() {
            let selected = self.page == Page::Device && self.selected.as_ref() == Some(&d.key);
            let (_, _, label, color) = self.gauge_state(d);
            let sub = match d.connection.as_str() {
                "connected" => d.vendor.clone(),
                other => other.to_owned(),
            };
            let key = d.key.clone();
            rows.push(
                div()
                    .id(("device", i))
                    .flex()
                    .justify_between()
                    .items_center()
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(selected, |r| r.bg(c(t.accent_soft)))
                    .when(!selected, |r| r.hover(|st| st.bg(c(t.surface_3))))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.selected = Some(key.clone());
                        this.page = Page::Device;
                        this.pending = None;
                        this.error = None;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(s(d.name.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(c(t.ink_muted))
                                    .child(s(sub)),
                            ),
                    )
                    .child(
                        div()
                            .font_family(MONO)
                            .text_size(px(13.))
                            .text_color(c(color))
                            .child(s(label)),
                    )
                    .into_any_element(),
            );
        }
        div()
            .w(px(272.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(12.))
            .bg(c(t.surface_2))
            .child(
                div()
                    .px(px(12.))
                    .pt(px(8.))
                    .pb(px(4.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(t.ink_muted))
                    .child("DEVICES"),
            )
            .children(rows)
            .child(div().flex_1())
            .child({
                let on = self.page == Page::Settings;
                div()
                    .id("nav-settings")
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(8.))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .when(on, |r| r.bg(c(t.accent_soft)))
                    .when(!on, |r| r.hover(|st| st.bg(c(t.surface_3))))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.page = Page::Settings;
                        this.pending = None;
                        this.error = None;
                        this.autostart = win::autostart_enabled();
                        cx.notify();
                    }))
                    .child("Settings")
            })
            .child(
                self.button("refresh", "Refresh", false, true, cx, |this, _| {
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
        let mut buttons = Vec::new();
        let step_to = |delta: i64| -> u32 {
            let target =
                (i64::from(dpi.x) + delta).clamp(i64::from(dpi.min), i64::from(dpi.max)) as u32;
            dpi.nearest(target)
        };
        for (label, target) in [("−", step_to(-50)), ("+", step_to(50))] {
            let (key, tag2) = (d.key.clone(), tag.clone());
            let dev = d.clone();
            buttons.push(self.button(
                s(format!("dpi{label}")),
                label,
                false,
                enabled && target != dpi.x,
                cx,
                move |this, _| {
                    this.write(
                        &dev,
                        tag2.clone(),
                        Request::SetDpi {
                            device: key.clone(),
                            x: target,
                            y: target,
                        },
                    )
                },
            ));
        }
        for p in DPI_PRESETS
            .into_iter()
            .filter(|&p| p >= dpi.min && p <= dpi.max)
        {
            let (key, tag2) = (d.key.clone(), tag.clone());
            let dev = d.clone();
            let current = p == dpi.x;
            buttons.push(self.button(
                s(format!("preset{p}")),
                p.to_string(),
                current,
                enabled && !current,
                cx,
                move |this, _| {
                    this.write(
                        &dev,
                        tag2.clone(),
                        Request::SetDpi {
                            device: key.clone(),
                            x: p,
                            y: p,
                        },
                    )
                },
            ));
        }
        let value = if dpi.x == dpi.y {
            dpi.x.to_string()
        } else {
            format!("{} × {}", dpi.x, dpi.y)
        };
        self.panel("Sensitivity (DPI)")
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(div().font_family(MONO).text_size(px(40.)).font_weight(FontWeight::MEDIUM).child(s(value)))
                    .child(div().pb(px(6.)).text_color(c(t.ink_muted)).child("DPI")),
            )
            .child(div().flex().flex_wrap().gap(px(8.)).children(buttons))
            .child(
                div().text_size(px(12.)).text_color(c(t.ink_muted)).child(s(format!(
                    "{}–{} DPI, in the steps this sensor supports. Each change is read back from the mouse.",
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
        let enabled = !locked && !self.busy.contains(&tag) && d.connection == "connected";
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
            KindDto::Choice { choices } => {
                let options: Vec<(String, bool)> = choices
                    .iter()
                    .map(|(k, label)| (label.clone(), st.value == Some(ValueDto::Int(*k))))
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
                let (min, max, step) = (*min, *max, *step);
                self.stepper(
                    &st.id,
                    format!("{v} {unit}"),
                    (enabled && v > min, enabled && v < max),
                    cx,
                    move |this, dir, _| set(this, ValueDto::Int((v + dir * step).clamp(min, max))),
                )
            }
        };
        self.row(&st.label, None, control)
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
        let mut pills = vec![self.pill(conn_text, conn_fg, conn_bg)];
        if d.support == "untested" {
            pills.push(self.pill("Untested", t.warn, t.warn_soft));
        }
        page = page.child(
            div()
                .flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .font_family(DISPLAY)
                                .text_size(px(22.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(s(d.name.clone())),
                        )
                        .child(div().flex().gap(px(8.)).children(pills)),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(c(t.ink_muted))
                        .child(s(d.vendor.clone())),
                ),
        );

        // Banners: confirmation, error, onboard mode, asleep.
        if let Some(p) = self.pending.as_ref().filter(|p| p.device == d.key) {
            let apply = self.button("confirm", p.action.clone(), true, true, cx, |this, _| {
                if let Some(p) = this.pending.take() {
                    this.confirmed.insert(p.device.clone());
                    this.send(p.tag, p.req);
                }
            });
            let cancel = self.button("cancel", "Cancel", false, true, cx, |this, _| {
                this.pending = None
            });
            page = page.child(self.banner(
                t.warn,
                t.warn_soft,
                &p.title,
                &p.body,
                vec![cancel, apply],
            ));
        }
        if let Some(e) = &self.error {
            page = page.child(self.banner(
                t.danger,
                t.danger_soft,
                "The change didn't go through",
                e,
                vec![],
            ));
        }
        if d.connection == "asleep" {
            page = page.child(self.banner(
                t.ink_muted,
                t.surface_2,
                "Asleep",
                "Wake the device (move it, or switch it on) to change its settings.",
                vec![],
            ));
        }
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

        // Battery.
        if d.has_battery || d.battery.is_some() {
            let detail = match (&d.battery, d.connection.as_str()) {
                (Some(b), "connected") => {
                    let charge = match b.charge.as_str() {
                        "charging" | "charging_slow" => "Charging",
                        "full" => "Full",
                        "discharging" => "On battery",
                        _ => "Unknown",
                    };
                    let mv = b
                        .millivolts
                        .map(|m| format!(" · {m} mV"))
                        .unwrap_or_default();
                    format!("{charge}{mv} · {}", b.source)
                }
                (Some(b), _) => format!("Last reading {}%", b.percent),
                (None, _) => "No reading yet".into(),
            };
            page = page.child(
                self.panel("Battery").child(self.gauge(d)).child(
                    div()
                        .text_size(px(12.))
                        .text_color(c(t.ink_muted))
                        .child(s(detail)),
                ),
            );
        }

        // DPI.
        if let Some(dpi) = &d.dpi {
            page = page.child(self.dpi_panel(d, dpi, onboard, cx));
        }

        // Generic settings, grouped like the design (Performance, Audio, Power, …).
        for (group, title) in [
            ("performance", "Performance"),
            ("audio", "Audio"),
            ("power", "Power"),
            ("lighting", "Lighting"),
            ("other", "Other"),
        ] {
            let rows: Vec<AnyElement> = d
                .settings
                .iter()
                .filter(|x| x.group == group)
                .map(|x| self.setting_row(d, x, onboard && x.id == "report_rate", cx))
                .collect();
            if !rows.is_empty() {
                page = page.child(self.panel(title).gap(px(4.)).children(rows));
            }
        }
        page.into_any_element()
    }

    fn settings_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t;
        let cfg = &self.config;
        let mut page = div().flex().flex_col().gap(px(24.)).child(
            div()
                .font_family(DISPLAY)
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

        // Appearance.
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
        page = page.child(self.panel("Appearance").gap(px(4.)).child(self.row(
            "Theme",
            Some("The control window and the tray flyout. System follows Windows."),
            theme,
        )));

        // Battery alerts. Low stays above critical, both in steps of 5%.
        let (low, critical) = (cfg.low_battery_percent, cfg.critical_battery_percent);
        let low_row = self.stepper(
            "low",
            format!("{low}%"),
            (low > critical + 5, low < 50),
            cx,
            |this, dir, _| {
                this.update_config(|c| {
                    c.low_battery_percent = step_percent(c.low_battery_percent, dir)
                        .clamp(c.critical_battery_percent + 5, 50);
                })
            },
        );
        let critical_row = self.stepper(
            "critical",
            format!("{critical}%"),
            (critical > 5, critical + 5 < low),
            cx,
            |this, dir, _| {
                this.update_config(|c| {
                    c.critical_battery_percent = step_percent(c.critical_battery_percent, dir)
                        .clamp(5, c.low_battery_percent.saturating_sub(5).max(5));
                })
            },
        );
        page = page.child(
            self.panel("Battery alerts")
                .gap(px(4.))
                .child(self.row(
                    "Low battery",
                    Some("Amber on the tray icon and the taskbar, and a notification."),
                    low_row,
                ))
                .child(self.row(
                    "Critical battery",
                    Some("Red, and a second notification."),
                    critical_row,
                )),
        );

        // Taskbar and startup.
        let taskbar = self.switch("taskbar", cfg.show_taskbar, true, cx, |this, _| {
            this.update_config(|c| c.show_taskbar = !c.show_taskbar);
        });
        let autostart = self.switch("autostart", self.autostart, true, cx, |this, _| {
            let on = !this.autostart;
            if win::set_autostart(on) {
                this.autostart = on;
                this.error = None;
            } else {
                this.error = Some("Couldn't change the startup setting.".into());
            }
        });
        page = page.child(
            self.panel("Taskbar and startup")
                .gap(px(4.))
                .child(self.row(
                    "Battery on the taskbar",
                    Some("Every connected device's battery, next to the system tray. Hidden while a game runs full screen."),
                    taskbar,
                ))
                .child(self.row(
                    "Start with Windows",
                    Some("Starts in the tray when you sign in."),
                    autostart,
                )),
        );

        // About.
        let path = self
            .config_path
            .as_ref()
            .map_or_else(|| "not available".to_owned(), |p| p.display().to_string());
        page = page.child(
            self.panel("About")
                .gap(px(4.))
                .child(div().child(s(format!("open-peripherals {}", env!("CARGO_PKG_VERSION")))))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(c(t.ink_muted))
                        .child(s(format!("Settings file: {path}"))),
                ),
        );
        page.into_any_element()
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
                    .font_family(DISPLAY)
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.t;
        let main: AnyElement = if self.page == Page::Settings {
            self.settings_page(cx)
        } else if let Some(lost) = self.lost.clone() {
            self.message(
                "Can't reach open-peripherals",
                &format!("{lost} Start open-peripherals.exe and open this window again."),
                cx,
                false,
            )
        } else if !self.loaded {
            self.message("Connecting…", "Reading your devices.", cx, false)
        } else if let Some(d) = self.device().cloned() {
            self.device_page(&d, cx)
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
            .font_family(SANS)
            .text_size(px(14.))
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
        tag: tag.to_owned(),
        req: Request::Set {
            device: device.to_owned(),
            setting: "host_mode".into(),
            value: ValueDto::Bool(true),
        },
        title: "Switch to host mode?".into(),
        body: "The mouse stops applying the DPI and polling rate stored in its memory and uses what you set here instead. Nothing in its memory changes; it goes back to its stored settings when it's switched off and on, or when you turn host mode off.".into(),
        action: "Switch".into(),
    }
}

/// One 5% step up (`dir` > 0) or down, on the 5% grid.
fn step_percent(v: u8, dir: i32) -> u8 {
    let snapped = v / 5 * 5;
    if dir > 0 {
        snapped.saturating_add(5)
    } else if snapped == v {
        snapped.saturating_sub(5)
    } else {
        snapped
    }
}

#[cfg(test)]
mod tests {
    use super::step_percent;

    #[test]
    fn percent_steps() {
        assert_eq!(step_percent(30, 1), 35);
        assert_eq!(step_percent(30, -1), 25);
        assert_eq!(step_percent(32, -1), 30);
        assert_eq!(step_percent(32, 1), 35);
        assert_eq!(step_percent(0, -1), 0);
    }
}
