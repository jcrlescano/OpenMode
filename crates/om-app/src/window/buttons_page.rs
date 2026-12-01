//! The mouse's Buttons sub-page (M9): what each button does, and a picker
//! for one button: another mouse button, a key or shortcut, a media key, a
//! DPI action, or off (docs/design/screens/Buttons.dc.html).
//!
//! Every change goes to the engine at once (`Request::SetButton`) and is
//! kept there; a profile saves it with Save current settings.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, FontWeight, KeyDownEvent, ParentElement, Styled, div, prelude::*, px,
};
use om_engine::bindings::{Binding, DpiAction, Media, canonical_keys};
use om_engine::ipc::{ButtonDto, DeviceDto, Request};

use om_engine::ipc::DpiDto;

use super::{OnValue, Root, SliderSpec, c, fonts, host_mode_pending, s};

/// The kinds of action, as the picker's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Tab {
    #[default]
    Mouse,
    Keys,
    Media,
    Dpi,
    Off,
}

impl Tab {
    fn of(b: &Binding) -> Self {
        match b {
            Binding::Default | Binding::Button(_) => Self::Mouse,
            Binding::Keys(_) => Self::Keys,
            Binding::Media(_) => Self::Media,
            Binding::Dpi(_) => Self::Dpi,
            Binding::Off => Self::Off,
        }
    }
}

/// The sub-page's own state, kept in [`Root`].
#[derive(Debug, Default)]
pub(super) struct State {
    /// The Buttons sub-page of the selected device is open.
    pub open: bool,
    /// The button being changed (`ButtonControl::id`).
    sel: Option<u16>,
    tab: Tab,
    /// The next key press is recorded as the shortcut.
    pub recording: bool,
    /// The DPI stage being edited on the device page.
    stage_sel: Option<usize>,
}

/// Common shortcuts offered as one click.
const COMMON_KEYS: [&str; 6] = ["Ctrl+C", "Ctrl+V", "Ctrl+Z", "Alt+Tab", "Win+D", "F13"];

/// "Ctrl+C" -> "Ctrl + C".
fn spaced(keys: &str) -> String {
    keys.replace('+', " + ")
}

/// What a binding does, in a few words.
pub(super) fn binding_label(b: &Binding, ctl: Option<&ButtonDto>) -> String {
    let target_name = |t: u16| {
        ctl.and_then(|c| c.targets.iter().find(|(id, _)| *id == t))
            .map_or_else(|| format!("Button {t}"), |(_, n)| n.clone())
    };
    match b {
        Binding::Default => ctl.map_or_else(|| "Default".into(), |c| target_name(c.id)),
        Binding::Button(t) => target_name(*t),
        Binding::Off => "Off".into(),
        Binding::Keys(k) => spaced(k),
        Binding::Media(m) => m.label().into(),
        Binding::Dpi(DpiAction::Stages) => "DPI stages".into(),
        Binding::Dpi(DpiAction::Up) => "DPI up".into(),
        Binding::Dpi(DpiAction::Down) => "DPI down".into(),
        Binding::Dpi(DpiAction::Shift(v)) => format!("DPI shift ({v})"),
    }
}

fn kind_label(b: &Binding) -> &'static str {
    match b {
        Binding::Default => "Default",
        Binding::Button(_) => "Mouse",
        Binding::Keys(_) => "Key",
        Binding::Media(_) => "Media",
        Binding::Dpi(_) => "DPI",
        Binding::Off => "Off",
    }
}

/// The key name a GPUI keystroke key is spelled as in a binding.
fn key_name(key: &str) -> Option<String> {
    let k = match key {
        "escape" => "Esc",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "backspace" => "Backspace",
        other => other,
    };
    canonical_keys(k).ok()
}

impl Root {
    /// Opens the Buttons sub-page of the selected device.
    pub(super) fn open_buttons(&mut self) {
        self.btn.open = true;
        self.btn.recording = false;
        self.error = None;
    }

    fn set_binding(&mut self, d: &DeviceDto, button: u16, binding: Binding) {
        self.btn.recording = false;
        let tag = format!("{}|buttons", d.key);
        let req = Request::SetButton {
            device: d.key.clone(),
            button,
            binding,
        };
        self.write(d, tag, req);
    }

    /// While recording: the pressed key and its modifiers become the
    /// shortcut. Esc stops recording (the Cancel action).
    pub(super) fn record_key(&mut self, ev: &KeyDownEvent) -> bool {
        if !self.btn.recording {
            return false;
        }
        let (Some(d), Some(id)) = (self.device().cloned(), self.btn.sel) else {
            return false;
        };
        let k = &ev.keystroke;
        if k.key == "escape" {
            return false;
        }
        let Some(main) = key_name(&k.key) else {
            self.error = Some(format!("`{}` can't be sent as a key.", k.key));
            self.btn.recording = false;
            return true;
        };
        let mut parts: Vec<&str> = Vec::new();
        if k.modifiers.control {
            parts.push("Ctrl");
        }
        if k.modifiers.shift {
            parts.push("Shift");
        }
        if k.modifiers.alt {
            parts.push("Alt");
        }
        if k.modifiers.platform {
            parts.push("Win");
        }
        parts.push(&main);
        let spec = parts.join("+");
        self.set_binding(&d, id, Binding::Keys(spec));
        true
    }

    /// The Buttons panel on the device page: what each button does now.
    pub(super) fn buttons_panel(
        &self,
        d: &DeviceDto,
        onboard: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.t;
        let Some(b) = &d.buttons else {
            return div().into_any_element();
        };
        let pairs: Vec<(String, String)> = b
            .controls
            .iter()
            .map(|ctl| {
                (
                    ctl.name.clone(),
                    binding_label(&d.setup.binding(ctl.id), Some(ctl)),
                )
            })
            .collect();
        let refs: Vec<(&str, String)> =
            pairs.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        let edit = self.button(
            "btn-edit",
            "Edit buttons",
            false,
            d.connection == "connected",
            cx,
            |this, _| this.open_buttons(),
        );
        let note = if onboard {
            "In onboard mode the mouse uses the buttons stored in its own memory. Switch to host mode to use these."
        } else {
            "Changes take effect at once. Save current settings on a profile to keep them."
        };
        self.panel_titled(
            div()
                .flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .font_family(fonts::display())
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Buttons"),
                )
                .child(edit),
        )
        .child(self.kv(&refs))
        .child(
            div()
                .text_size(px(12.))
                .text_color(c(t.ink_muted))
                .child(note),
        )
        .into_any_element()
    }

    /// The Buttons sub-page.
    pub(super) fn buttons_page(&self, d: &DeviceDto, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t;
        let Some(b) = d.buttons.clone() else {
            return self.device_page(d, cx);
        };
        let onboard = Self::host_mode_off(d);
        let busy = self.busy.contains(&format!("{}|buttons", d.key));
        let live = d.connection == "connected" && !onboard && !busy;
        let sel_id = self
            .btn
            .sel
            .filter(|id| b.controls.iter().any(|c| c.id == *id))
            .or_else(|| b.controls.first().map(|c| c.id));
        let Some(ctl) = sel_id
            .and_then(|id| b.controls.iter().find(|c| c.id == id))
            .cloned()
        else {
            return self.device_page(d, cx);
        };
        let current = d.setup.binding(ctl.id);
        let tab = if self.btn.sel == Some(ctl.id) {
            self.btn.tab
        } else {
            Tab::of(&current)
        };

        // Header: PRO X 2 › Buttons.
        let back = div()
            .id("btn-back")
            .cursor_pointer()
            .text_color(c(t.ink_muted))
            .hover(|st| st.text_color(c(t.ink)))
            .child(s(d.name.clone()))
            .on_click(cx.listener(|this, _: &gpui::ClickEvent, _, cx| {
                this.btn.open = false;
                this.btn.recording = false;
                cx.notify();
            }));
        let dev = d.clone();
        let reset_all = self.button(
            "btn-reset-all",
            "Reset all buttons",
            false,
            live && !d.setup.buttons.is_empty(),
            cx,
            move |this, _| {
                let tag = format!("{}|buttons", dev.key);
                this.write(
                    &dev,
                    tag,
                    Request::ResetButtons {
                        device: dev.key.clone(),
                    },
                );
            },
        );
        let head = div()
            .flex()
            .items_center()
            .gap(px(16.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .font_family(fonts::display())
                    .text_size(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.focusable("btn-back", back, cx))
                    .child(div().text_color(c(t.ink_muted)).child("›"))
                    .child("Buttons"),
            )
            .child(reset_all);

        let mut page = div().flex().flex_col().gap(px(24.)).child(head);
        if let Some(e) = &self.error {
            page = page.child(self.banner(
                t.danger,
                t.danger_soft,
                "The change didn't go through",
                e,
                vec![],
            ));
        }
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
            page = page.child(self.banner(
                t.warn,
                t.warn_soft,
                &p.title,
                &p.body,
                vec![cancel, apply],
            ));
        }
        if onboard {
            let (key, tag) = (d.key.clone(), format!("{}|host_mode", d.key));
            let switch = self.button(
                "btn-to-host",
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
                "The mouse uses the buttons stored in its own memory. Switch to host mode to change them here.",
                vec![switch],
            ));
        }

        // Left: every button and what it does.
        let mut list = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(8.))
            .w(px(280.))
            .flex_none()
            .rounded(px(12.))
            .bg(c(t.surface_1))
            .border_1()
            .border_color(c(t.line));
        for item in &b.controls {
            let bd = d.setup.binding(item.id);
            let selected = item.id == ctl.id;
            let is_default = matches!(bd, Binding::Default);
            let key = format!("btn-row-{}", item.id);
            let (id, tab_of) = (item.id, Tab::of(&bd));
            let row = div()
                .id(s(key.clone()))
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(8.))
                .cursor_pointer()
                .when(selected, |r| r.bg(c(t.accent_soft)))
                .when(!selected, |r| r.hover(|st| st.bg(c(t.surface_3))))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child(s(item.name.clone())),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(c(t.ink_muted))
                                .child(kind_label(&bd)),
                        ),
                )
                .child(
                    div()
                        .font_family(fonts::mono())
                        .text_size(px(13.))
                        .text_color(c(if is_default { t.ink_muted } else { t.accent }))
                        .child(s(binding_label(&bd, Some(item)))),
                )
                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                    this.btn.sel = Some(id);
                    this.btn.tab = tab_of;
                    this.btn.recording = false;
                    cx.notify();
                }));
            list = list.child(self.focusable(&key, row, cx));
        }

        page.child(
            div()
                .flex()
                .flex_wrap()
                .items_start()
                .gap(px(24.))
                .child(list)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(320.))
                        .child(self.picker(d, &ctl, &current, tab, live, cx)),
                ),
        )
        .into_any_element()
    }

    /// DPI stages on the device page: tiles (click one to use and edit it),
    /// Add stage, and a slider + Remove for the one being edited.
    pub(super) fn stages_editor(
        &self,
        d: &DeviceDto,
        dpi: &DpiDto,
        enabled: bool,
        set_dpi: OnValue,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.t;
        let list = d.setup.dpi_stages.clone();
        let active = d.stages.as_ref().map(|s| s.index);
        let sel = self.btn.stage_sel.filter(|&i| i < list.len());
        let send = {
            let dev = d.clone();
            Rc::new(move |this: &mut Root, stages: Vec<u32>| {
                let tag = format!("{}|stages", dev.key);
                this.write(
                    &dev,
                    tag,
                    Request::SetStages {
                        device: dev.key.clone(),
                        stages,
                    },
                );
            })
        };
        let marked = sel.or(active);
        let label = if sel.is_some() { "EDITING" } else { "ACTIVE" };
        let l2 = list.clone();
        let pick = Rc::clone(&set_dpi);
        let tiles = self.stage_tiles(
            &format!("dev-{}", d.key),
            &list,
            marked,
            label,
            enabled,
            cx,
            Rc::new(move |this, i, _| {
                this.btn.stage_sel = Some(i);
                pick(this, i64::from(l2[i]));
            }),
        );
        let can_add = list.len() < om_engine::MAX_STAGES;
        let next = {
            let last = list.last().copied().unwrap_or(dpi.x);
            dpi.nearest(if list.is_empty() {
                last
            } else {
                (last * 2).min(dpi.max)
            })
        };
        let (l3, add_send) = (list.clone(), Rc::clone(&send));
        let add = self.button(
            s(format!("stage-add-{}", d.key)),
            "Add stage",
            false,
            enabled && can_add,
            cx,
            move |this, _| {
                let mut l = l3.clone();
                l.push(next);
                this.btn.stage_sel = Some(l.len() - 1);
                add_send(this, l);
            },
        );
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().font_weight(FontWeight::MEDIUM).child("DPI stages"))
            .child(tiles.child(add));
        if let Some(i) = sel {
            let (l4, slide_send, caps) = (list.clone(), Rc::clone(&send), dpi.clone());
            let set2 = Rc::clone(&set_dpi);
            let spec = SliderSpec {
                id: format!("stage-{}-{i}", d.key),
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
                commit: Rc::new(move |this, v| {
                    let v = u32::try_from(v).unwrap_or(0);
                    let mut l = l4.clone();
                    if let Some(x) = l.get_mut(i) {
                        *x = v;
                    }
                    slide_send(this, l);
                    set2(this, i64::from(v));
                }),
            };
            let (l5, rm_send) = (list.clone(), Rc::clone(&send));
            let remove = self.button(
                s(format!("stage-rm-{}", d.key)),
                "Remove stage",
                false,
                enabled,
                cx,
                move |this, _| {
                    let mut l = l5.clone();
                    if i < l.len() {
                        l.remove(i);
                    }
                    this.btn.stage_sel = None;
                    rm_send(this, l);
                },
            );
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(div().flex_1().min_w(px(0.)).child(self.slider(
                        spec,
                        i64::from(list[i]),
                        enabled,
                        cx,
                    )))
                    .child(remove),
            );
        }
        let stage_button = d.setup.stage_button().and_then(|id| {
            d.buttons
                .as_ref()
                .and_then(|b| b.controls.iter().find(|c| c.id == id))
                .map(|c| c.name.clone())
        });
        let hint = match (list.is_empty(), stage_button) {
            (true, _) => "Add stages to step through with a button.".to_owned(),
            (false, Some(name)) => format!("{name} steps through these stages (set in Buttons)."),
            (false, None) => "Pick a button for DPI stages in Buttons.".to_owned(),
        };
        col.child(
            div()
                .text_size(px(12.))
                .text_color(c(t.ink_muted))
                .child(s(hint)),
        )
        .into_any_element()
    }

    /// The right-hand panel: what the selected button does.
    fn picker(
        &self,
        d: &DeviceDto,
        ctl: &ButtonDto,
        current: &Binding,
        tab: Tab,
        live: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.t;
        let is_left = ctl.name == om_core::LEFT_CLICK;
        let (dev, id) = (d.clone(), ctl.id);
        let to_default = self.button(
            "btn-default",
            "Back to default",
            false,
            live && !matches!(current, Binding::Default),
            cx,
            move |this, _| {
                this.btn.tab = Tab::Mouse;
                this.set_binding(&dev, id, Binding::Default);
            },
        );
        let head = div()
            .flex()
            .justify_between()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .font_family(fonts::display())
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(s(format!("{} does", ctl.name))),
            )
            .child(to_default);

        // Tabs. Keys, media and DPI need the button diverted to the app; off
        // isn't offered for the left click.
        let mut tabs: Vec<(Tab, &str)> = vec![(Tab::Mouse, "Mouse")];
        if ctl.can_divert {
            tabs.extend([
                (Tab::Keys, "Keys"),
                (Tab::Media, "Media"),
                (Tab::Dpi, "DPI"),
            ]);
        }
        if ctl.can_off && !is_left {
            tabs.push((Tab::Off, "Off"));
        }
        let options: Vec<(String, bool)> = tabs
            .iter()
            .map(|(k, l)| ((*l).to_owned(), *k == tab))
            .collect();
        let (dev, tabs2) = (d.clone(), tabs.clone());
        let seg = self.segmented(
            &format!("btn-tabs-{id}"),
            &options,
            live,
            cx,
            Rc::new(move |this, i, _| {
                let k = tabs2[i].0;
                this.btn.sel = Some(id);
                this.btn.tab = k;
                this.btn.recording = false;
                if k == Tab::Off {
                    this.set_binding(&dev, id, Binding::Off);
                }
            }),
        );

        let mut panel = self.panel_titled(head).child(div().flex().child(seg));
        let chip = |this: &Self,
                    key: String,
                    label: String,
                    selected: bool,
                    binding: Binding,
                    cx: &mut Context<Self>| {
            if selected {
                return this.chip_selected(label);
            }
            let dev = d.clone();
            this.button(key, label, false, live, cx, move |this, _| {
                this.btn.sel = Some(id);
                this.btn.tab = Tab::of(&binding);
                this.set_binding(&dev, id, binding.clone());
            })
        };
        let section = |title: &str| div().font_weight(FontWeight::MEDIUM).child(s(title));
        let caption = |text: String| {
            div()
                .text_size(px(12.))
                .text_color(c(t.ink_muted))
                .child(s(text))
        };
        let by_app;

        match tab {
            Tab::Mouse => {
                by_app = false;
                let sends = match current {
                    Binding::Default => Some(ctl.id),
                    Binding::Button(t) => Some(*t),
                    _ => None,
                };
                let chips: Vec<AnyElement> = ctl
                    .targets
                    .iter()
                    .map(|(tid, name)| {
                        let b = if *tid == ctl.id {
                            Binding::Default
                        } else {
                            Binding::Button(*tid)
                        };
                        chip(
                            self,
                            format!("btn-m-{id}-{tid}"),
                            name.clone(),
                            sends == Some(*tid),
                            b,
                            cx,
                        )
                    })
                    .collect();
                panel = panel.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(section("Acts as another mouse button"))
                        .child(div().flex().flex_wrap().gap(px(8.)).children(chips)),
                );
            }
            Tab::Keys => {
                by_app = true;
                let keys = match current {
                    Binding::Keys(k) => k.split('+').map(str::to_owned).collect(),
                    _ => Vec::new(),
                };
                let caps: Vec<AnyElement> = keys
                    .iter()
                    .map(|k| {
                        div()
                            .px(px(8.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(c(t.line_strong))
                            .bg(c(t.surface_2))
                            .font_family(fonts::mono())
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(s(k.clone()))
                            .into_any_element()
                    })
                    .collect();
                let hint = if self.btn.recording {
                    "Press the keys now… (Esc to stop)"
                } else if keys.is_empty() {
                    "No key set"
                } else {
                    ""
                };
                let field = div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(12.))
                    .py(px(8.))
                    .min_h(px(44.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(c(if self.btn.recording {
                        t.accent
                    } else {
                        t.line_strong
                    }))
                    .bg(c(t.surface_1))
                    .children(caps)
                    .child(
                        div()
                            .ml_auto()
                            .text_size(px(12.))
                            .text_color(c(t.ink_muted))
                            .child(hint),
                    );
                let record = self.button(
                    "btn-record",
                    if self.btn.recording { "Done" } else { "Record" },
                    true,
                    live,
                    cx,
                    move |this, _| {
                        this.btn.sel = Some(id);
                        this.btn.tab = Tab::Keys;
                        this.btn.recording = !this.btn.recording;
                    },
                );
                let chips: Vec<AnyElement> = COMMON_KEYS
                    .iter()
                    .map(|k| {
                        let selected = matches!(current, Binding::Keys(c) if c == k);
                        chip(
                            self,
                            format!("btn-k-{id}-{k}"),
                            spaced(k),
                            selected,
                            Binding::Keys((*k).to_owned()),
                            cx,
                        )
                    })
                    .collect();
                panel = panel.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(section("Key or shortcut"))
                        .child(div().flex().items_center().gap(px(12.)).child(field).child(record))
                        .child(section("Common"))
                        .child(div().flex().flex_wrap().gap(px(8.)).children(chips))
                        .child(caption(
                            "Any key works, F13–F24 too: games can bind those without clashing with the keyboard. The keys are pressed while the button is held and let go with it.".into(),
                        )),
                );
            }
            Tab::Media => {
                by_app = true;
                let chips: Vec<AnyElement> = Media::ALL
                    .iter()
                    .map(|m| {
                        let selected = *current == Binding::Media(*m);
                        chip(
                            self,
                            format!("btn-media-{id}-{}", m.label()),
                            m.label().into(),
                            selected,
                            Binding::Media(*m),
                            cx,
                        )
                    })
                    .collect();
                panel = panel.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(section("Media and volume"))
                        .child(div().flex().flex_wrap().gap(px(8.)).children(chips)),
                );
            }
            Tab::Dpi => {
                by_app = true;
                let shift_value = match current {
                    Binding::Dpi(DpiAction::Shift(v)) => Some(*v),
                    _ => None,
                };
                let default_shift = d.dpi.as_ref().map_or(400, |i| i.nearest(400));
                let choices: [(&str, Binding); 4] = [
                    ("DPI stages", Binding::Dpi(DpiAction::Stages)),
                    ("DPI up", Binding::Dpi(DpiAction::Up)),
                    ("DPI down", Binding::Dpi(DpiAction::Down)),
                    (
                        "DPI shift",
                        Binding::Dpi(DpiAction::Shift(shift_value.unwrap_or(default_shift))),
                    ),
                ];
                let chips: Vec<AnyElement> = choices
                    .iter()
                    .map(|(label, b)| {
                        let selected = match (b, current) {
                            (
                                Binding::Dpi(DpiAction::Shift(_)),
                                Binding::Dpi(DpiAction::Shift(_)),
                            ) => true,
                            (b, cur) => b == cur,
                        };
                        chip(
                            self,
                            format!("btn-dpi-{id}-{label}"),
                            (*label).into(),
                            selected,
                            b.clone(),
                            cx,
                        )
                    })
                    .collect();
                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(section("Sensitivity"))
                    .child(div().flex().flex_wrap().gap(px(8.)).children(chips));
                if let (Some(v), Some(caps)) = (shift_value, d.dpi.clone()) {
                    let dev = d.clone();
                    let caps2 = caps.clone();
                    let spec = SliderSpec {
                        id: format!("btn-shift-{id}"),
                        min: i64::from(caps.min),
                        max: i64::from(caps.max),
                        log: true,
                        vertical: false,
                        plane: false,
                        key_step: 50,
                        snap: Rc::new(move |x| {
                            i64::from(caps2.nearest(u32::try_from(x.max(0)).unwrap_or(u32::MAX)))
                        }),
                        format: Rc::new(|x| format!("{x} DPI")),
                        commit: Rc::new(move |this, x| {
                            let x = u32::try_from(x).unwrap_or(0);
                            this.set_binding(&dev, id, Binding::Dpi(DpiAction::Shift(x)));
                        }),
                    };
                    col = col.child(
                        self.row(
                            "While held",
                            Some("Back to the DPI you were on when you let go."),
                            div()
                                .w(px(240.))
                                .child(self.slider(spec, i64::from(v), live, cx))
                                .into_any_element(),
                        ),
                    );
                }
                if matches!(
                    current,
                    Binding::Dpi(DpiAction::Stages | DpiAction::Up | DpiAction::Down)
                ) {
                    let text = if d.setup.dpi_stages.is_empty() {
                        if *current == Binding::Dpi(DpiAction::Stages) {
                            format!("Add DPI stages on the {} page first.", d.name)
                        } else {
                            "Without DPI stages, each press changes the DPI by about 25%.".into()
                        }
                    } else {
                        let list: Vec<String> =
                            d.setup.dpi_stages.iter().map(u32::to_string).collect();
                        format!(
                            "Steps through the DPI stages on the {} page ({}).",
                            d.name,
                            list.join(" · ")
                        )
                    };
                    col = col.child(caption(text));
                }
                panel = panel.child(col);
            }
            Tab::Off => {
                by_app = false;
                panel = panel.child(div().child(
                    "The button does nothing. Handy for a button you keep pressing by accident.",
                ));
            }
        }
        if is_left {
            panel = panel.child(self.banner(
                t.warn,
                t.warn_soft,
                "Left click",
                "One button always keeps the left click, so the mouse can't be locked out.",
                vec![],
            ));
        }
        let where_note = if by_app {
            "Sent by OpenMode while it runs, about 1–5 ms after the press. A few anti-cheat systems ignore keys sent by apps; bind a mouse button there instead."
        } else {
            "Done by the mouse itself: no delay, and it works in every game."
        };
        panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .pt(px(12.))
                    .border_t_1()
                    .border_color(c(t.line))
                    .child(caption(where_note.into()))
                    .child(caption("Changes take effect at once. To keep them, use Save current settings on a profile.".into())),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_key_names() {
        let ctl = ButtonDto {
            id: 4,
            name: "Back".into(),
            targets: vec![(4, "Back".into()), (5, "Forward".into())],
            can_off: true,
            can_divert: true,
            action: "default".into(),
            target: None,
        };
        assert_eq!(binding_label(&Binding::Default, Some(&ctl)), "Back");
        assert_eq!(binding_label(&Binding::Button(5), Some(&ctl)), "Forward");
        assert_eq!(
            binding_label(&Binding::Keys("Ctrl+C".into()), None),
            "Ctrl + C"
        );
        assert_eq!(
            binding_label(&Binding::Dpi(DpiAction::Shift(400)), None),
            "DPI shift (400)"
        );
        assert_eq!(key_name("c").as_deref(), Some("C"));
        assert_eq!(key_name("f13").as_deref(), Some("F13"));
        assert_eq!(key_name("escape").as_deref(), Some("Esc"));
        assert_eq!(key_name("pagedown").as_deref(), Some("PageDown"));
        assert_eq!(key_name("unknown-key"), None);
        assert_eq!(Tab::of(&Binding::Media(Media::Mute)), Tab::Media);
    }
}
