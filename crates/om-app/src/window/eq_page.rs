//! The headset equalizer page (docs/design/screens: Headset: equalizer).
//!
//! The bands are ordinary write-only settings in the `equalizer` group, one
//! per band, in tenths of a dB. The headset can't report them, so the engine
//! shows what OpenMode last sent and sends it again each time the headset
//! connects. Presets live here, in the app: picking one sends the bands that
//! differ.

use std::rc::Rc;

use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, ParentElement, Styled, div, prelude::*, px,
};
use om_engine::ipc::{DeviceDto, Request, SettingDto, ValueDto};

use super::{Page, Root, SliderSpec, VERTICAL_SLIDER_H, c, fonts, s};

/// The setting group the bands are in.
pub(super) const GROUP: &str = "equalizer";

/// What the confirmation calls the feature while it's untested.
const WHAT: &str = "The equalizer";

/// OpenMode's presets: name, what it does, gains in tenths of a dB from the
/// lowest band up (32 Hz … 16 kHz). Starting points, not HyperX's.
const PRESETS: &[(&str, &str, [i32; 10])] = &[
    ("Flat", "No change", [0; 10]),
    (
        "Bass boost",
        "More low end",
        [60, 50, 40, 20, 0, 0, 0, 0, 0, 0],
    ),
    (
        "Voices",
        "Clearer speech and footsteps",
        [-20, -10, 0, 10, 30, 40, 30, 10, 0, -10],
    ),
    (
        "Bright",
        "More detail up top",
        [0, 0, 0, 0, 0, 10, 20, 40, 50, 50],
    ),
];

/// The device's equalizer bands, lowest first.
pub(super) fn bands(d: &DeviceDto) -> Vec<&SettingDto> {
    d.settings.iter().filter(|x| x.group == GROUP).collect()
}

/// A band's gain in tenths of a dB, if OpenMode has sent one.
fn gain(st: &SettingDto) -> Option<i32> {
    match st.value {
        Some(ValueDto::Int(v)) => Some(v),
        _ => None,
    }
}

/// Every band's gain; a band never sent counts as flat.
fn gains(d: &DeviceDto) -> Vec<i32> {
    bands(d).iter().map(|b| gain(b).unwrap_or(0)).collect()
}

/// Tenths of a dB as people read them: "+4.5", "0.0", "−3.5".
pub(super) fn db_text(tenths: i32) -> String {
    let sign = match tenths.signum() {
        1 => "+",
        -1 => "\u{2212}",
        _ => "",
    };
    let a = tenths.unsigned_abs();
    format!("{sign}{}.{}", a / 10, a % 10)
}

/// The preset the gains match, if any.
fn preset_of(g: &[i32]) -> Option<&'static str> {
    PRESETS
        .iter()
        .find(|(_, _, p)| p.len() == g.len() && p.iter().zip(g).all(|(a, b)| a == b))
        .map(|(name, _, _)| *name)
}

/// A band's short name under its slider: "32", "1k".
fn short_freq(label: &str) -> String {
    let l = label.strip_prefix("EQ ").unwrap_or(label);
    if let Some(k) = l.strip_suffix(" kHz") {
        format!("{k}k")
    } else {
        l.strip_suffix(" Hz").unwrap_or(l).to_owned()
    }
}

/// The line under "Equalizer" on the device page.
pub(super) fn summary(d: &DeviceDto) -> String {
    if bands(d).iter().all(|b| b.value.is_none()) {
        "Not set by OpenMode yet".into()
    } else {
        format!(
            "{} · sent by OpenMode",
            preset_of(&gains(d)).unwrap_or("Custom")
        )
    }
}

impl Root {
    /// The Equalizer row in the device page's Audio panel.
    pub(super) fn eq_row(&self, d: &DeviceDto, cx: &mut Context<Self>) -> AnyElement {
        let edit = self.button("eq-open", "Edit", false, true, cx, |this, _| {
            this.page = Page::Equalizer;
        });
        self.row("Equalizer", Some(&summary(d)), edit)
    }

    /// Sends the bands in `want` (band index, gain) that differ from what
    /// OpenMode last sent.
    fn send_bands(&mut self, d: &DeviceDto, want: &[(usize, i32)]) {
        let list = bands(d);
        let reqs: Vec<(String, Request)> = want
            .iter()
            .filter_map(|&(i, v)| {
                let b = list.get(i)?;
                (gain(b) != Some(v)).then(|| {
                    (
                        format!("{}|{}", d.key, b.id),
                        Request::Set {
                            device: d.key.clone(),
                            setting: b.id.clone(),
                            value: ValueDto::Int(v),
                        },
                    )
                })
            })
            .collect();
        if reqs.is_empty() {
            return;
        }
        let untested = list.iter().any(|b| b.untested).then_some(WHAT);
        self.write_all(d, untested, reqs);
    }

    pub(super) fn eq_page(&self, d: &DeviceDto, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t;
        let list = bands(d);
        let connected = d.connection == "connected";
        let busy = list
            .iter()
            .any(|b| self.busy.contains(&format!("{}|{}", d.key, b.id)));
        let untested = list.iter().any(|b| b.untested);
        let confirmed = self.confirmed.contains(&format!("{}|untested", d.key));
        let g = gains(d);
        let preset = preset_of(&g);
        let mut page = div().flex().flex_col().gap(px(24.));

        // Header: "Cloud III S Wireless › Equalizer", pills, Reset to flat.
        let back = div()
            .id("eq-back")
            .font_family(fonts::display())
            .text_size(px(22.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c(t.ink_muted))
            .cursor_pointer()
            .hover(|st| st.text_color(c(t.ink)))
            .child(s(d.name.trim_start_matches("HyperX ").to_owned()));
        let back = self.focusable("eq-back", back, cx).on_click(cx.listener(
            |this, _: &ClickEvent, _, cx| {
                this.page = Page::Device;
                cx.notify();
            },
        ));
        let (conn_fg, conn_bg, conn_text) = match d.connection.as_str() {
            "connected" => (t.accent, t.accent_soft, "Connected"),
            "asleep" => (t.ink_muted, t.surface_2, "Asleep"),
            _ => (t.ink_muted, t.surface_2, "Disconnected"),
        };
        let mut pills = vec![self.pill(conn_text, conn_fg, conn_bg)];
        if untested || d.support == "untested" {
            pills.push(self.pill("Untested", t.warn, t.warn_soft));
        }
        let range = list.first().map_or_else(String::new, |_| {
            format!("{} bands · \u{2212}12 to +12 dB", list.len())
        });
        let key = d.key.clone();
        let dev = d.clone();
        let reset = self.button(
            "eq-flat",
            "Reset to flat",
            false,
            connected && !busy && preset != Some("Flat"),
            cx,
            move |this, _| {
                let flat: Vec<_> = (0..bands(&dev).len()).map(|i| (i, 0)).collect();
                this.send_bands(&dev, &flat);
            },
        );
        page = page.child(
            div()
                .flex()
                .items_center()
                .gap(px(16.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .flex_1()
                        .min_w(px(0.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(back)
                                .child(
                                    div()
                                        .font_family(fonts::display())
                                        .text_size(px(22.))
                                        .text_color(c(t.ink_muted))
                                        .child("›"),
                                )
                                .child(
                                    div()
                                        .font_family(fonts::display())
                                        .text_size(px(22.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Equalizer"),
                                ),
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
                                        .child(s(range)),
                                ),
                        ),
                )
                .child(div().flex_none().child(reset)),
        );

        // Banners: the device's own, then "untested" until the user agrees.
        let notices = self.notices(d, cx);
        let asking = self.pending.as_ref().is_some_and(|p| p.device == key);
        page = page.children(notices);
        if untested && !confirmed && !asking {
            page = page.child(self.banner(
                t.warn,
                t.warn_soft,
                "The equalizer isn't confirmed on this headset yet.",
                "OpenMode asks once before the first change. Keep the volume low while you try it.",
                vec![],
            ));
        }

        let bands_panel = self.eq_bands_panel(d, &list, connected, busy, cx);
        let presets_panel = self.eq_presets_panel(d, preset, connected && !busy, cx);
        page = if self.wide {
            page.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(24.))
                    .child(div().flex_1().min_w(px(0.)).child(bands_panel))
                    .child(div().flex_none().w(px(232.)).child(presets_panel)),
            )
        } else {
            page.child(bands_panel).child(presets_panel)
        };
        page.into_any_element()
    }

    /// The ten upright sliders, with the dB scale on the left.
    fn eq_bands_panel(
        &self,
        d: &DeviceDto,
        list: &[&SettingDto],
        connected: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.t;
        let h = VERTICAL_SLIDER_H;
        // Where a gain sits on the track, from the top (the thumb's centre).
        let y = |tenths: i32| (120 - tenths) as f32 / 240. * h;
        let scale_w = px(36.);

        let mut values = div().flex().flex_1().min_w(px(0.));
        let mut sliders = div().flex().flex_1().min_w(px(0.)).h(px(h));
        let mut freqs = div().flex().flex_1().min_w(px(0.));
        for (i, b) in list.iter().enumerate() {
            let tag = format!("{}|{}", d.key, b.id);
            let v = gain(b).unwrap_or(0);
            let shown = match &self.drag {
                Some(dr) if dr.spec.id == tag => i32::try_from(dr.value).unwrap_or(v),
                _ => v,
            };
            values = values.child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .justify_center()
                    .font_family(fonts::mono())
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c(if shown == 0 { t.ink_muted } else { t.ink }))
                    .child(s(db_text(shown))),
            );
            let dev = d.clone();
            let spec = SliderSpec {
                id: tag.clone(),
                min: -120,
                max: 120,
                key_step: 5,
                log: false,
                vertical: true,
                plane: false,
                snap: Rc::new(|x| (x as f64 / 5.).round() as i64 * 5),
                format: Rc::new(|x| db_text(i32::try_from(x).unwrap_or(0))),
                commit: Rc::new(move |this, x| {
                    this.send_bands(&dev, &[(i, i32::try_from(x).unwrap_or(0))]);
                }),
            };
            let enabled = connected && !self.busy.contains(&tag);
            sliders = sliders.child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .justify_center()
                    .child(self.slider(spec, i64::from(v), enabled, cx)),
            );
            freqs = freqs.child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .justify_center()
                    .font_family(fonts::mono())
                    .text_size(px(12.))
                    .text_color(c(t.ink_muted))
                    .child(s(short_freq(&b.label))),
            );
        }

        // Grid lines behind the sliders: dashed-looking ±6 and ±12, solid 0 dB.
        let mut area = div().relative().flex_1().min_w(px(0.)).h(px(h));
        for g in [120, 60, 0, -60, -120] {
            area = area.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(y(g)))
                    .h(px(1.))
                    .bg(c(if g == 0 { t.line_strong } else { t.line })),
            );
        }
        area = area.child(div().absolute().inset_0().flex().child(sliders));
        let mut scale = div().relative().flex_none().w(scale_w).h(px(h));
        for g in [120, 60, 0, -60, -120] {
            let text = match g {
                0 => "0".to_owned(),
                g if g > 0 => format!("+{}", g / 10),
                g => format!("\u{2212}{}", -g / 10),
            };
            scale = scale.child(
                div()
                    .absolute()
                    .right(px(8.))
                    .top(px(y(g) - 8.))
                    .font_family(fonts::mono())
                    .text_size(px(12.))
                    .text_color(c(t.ink_muted))
                    .child(s(text)),
            );
        }

        let sent_any = list.iter().any(|b| b.value.is_some());
        let status = if busy {
            "Sending…".to_owned()
        } else if sent_any {
            "Shows what OpenMode last sent.".to_owned()
        } else {
            "OpenMode hasn't sent an EQ to this headset yet, so the bands show flat.".to_owned()
        };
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
                    .child(s(preset_of(&gains(d)).unwrap_or("Custom"))),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(c(t.ink_muted))
                    .child("Drag a band, or use the arrow keys"),
            );
        let spacer = || div().flex_none().w(scale_w);
        self.panel_titled(head)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().flex().child(spacer()).child(values))
                    .child(div().flex().child(scale).child(area))
                    .child(div().flex().child(spacer()).child(freqs)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .pt(px(12.))
                    .border_t_1()
                    .border_color(c(t.line))
                    .child(div().text_size(px(12.)).child(s(status)))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(c(t.ink_muted))
                            .child("The headset can't report its EQ, so OpenMode remembers what it sent and sends it again each time the headset connects."),
                    ),
            )
            .into_any_element()
    }

    /// The preset list: picking one sends the bands that differ.
    fn eq_presets_panel(
        &self,
        d: &DeviceDto,
        current: Option<&str>,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.t;
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(8.))
            .rounded(px(12.))
            .bg(c(t.surface_1))
            .border_1()
            .border_color(c(t.line))
            .child(
                div()
                    .px(px(12.))
                    .pt(px(8.))
                    .pb(px(4.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(t.ink_muted))
                    .child("PRESETS"),
            );
        for (n, (name, desc, gains)) in PRESETS.iter().enumerate() {
            let selected = current == Some(*name);
            let id = format!("eq-preset-{n}");
            let row = div()
                .id(s(id.clone()))
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(px(12.))
                .py(px(8.))
                .min_h(px(44.))
                .rounded(px(8.))
                .when(selected, |r| r.bg(c(t.accent_soft)))
                .child(div().font_weight(FontWeight::MEDIUM).child(s(*name)))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(c(t.ink_muted))
                        .child(s(*desc)),
                );
            let row = if enabled && !selected {
                let dev = d.clone();
                let want: Vec<(usize, i32)> = gains.iter().copied().enumerate().collect();
                self.focusable(&id, row, cx)
                    .cursor_pointer()
                    .hover(|st| st.bg(c(t.surface_3)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.send_bands(&dev, &want);
                        cx.notify();
                    }))
            } else if !enabled {
                row.opacity(0.5)
            } else {
                row
            };
            panel = panel.child(row);
        }
        if current.is_none() {
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .px(px(12.))
                    .py(px(8.))
                    .min_h(px(44.))
                    .rounded(px(8.))
                    .bg(c(t.accent_soft))
                    .child(div().font_weight(FontWeight::MEDIUM).child("Custom"))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(c(t.ink_muted))
                            .child("Not one of the presets"),
                    ),
            );
        }
        panel
            .child(
                div()
                    .mt(px(6.))
                    .px(px(12.))
                    .pt(px(10.))
                    .pb(px(4.))
                    .border_t_1()
                    .border_color(c(t.line))
                    .text_size(px(12.))
                    .text_color(c(t.ink_muted))
                    .child("Presets live in OpenMode. A profile keeps the EQ with the headset's other settings."),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_text_reads_like_the_design() {
        assert_eq!(db_text(60), "+6.0");
        assert_eq!(db_text(-35), "\u{2212}3.5");
        assert_eq!(db_text(0), "0.0");
        assert_eq!(db_text(-5), "\u{2212}0.5");
        assert_eq!(db_text(120), "+12.0");
    }

    #[test]
    fn short_freqs() {
        assert_eq!(short_freq("EQ 32 Hz"), "32");
        assert_eq!(short_freq("EQ 1 kHz"), "1k");
        assert_eq!(short_freq("16 kHz"), "16k");
    }

    #[test]
    fn presets_are_valid_and_found() {
        for (_, _, g) in PRESETS {
            assert!(g.iter().all(|v| (-120..=120).contains(v) && v % 5 == 0));
        }
        assert_eq!(preset_of(&[0; 10]), Some("Flat"));
        assert_eq!(
            preset_of(&[60, 50, 40, 20, 0, 0, 0, 0, 0, 0]),
            Some("Bass boost")
        );
        assert_eq!(preset_of(&[5, 0, 0, 0, 0, 0, 0, 0, 0, 0]), None);
    }
}
