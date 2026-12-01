//! The colour picker for colour settings (`KindDto::Color`): the named
//! swatches, and a colour box with the exact `#RRGGBB`. Clicking the box
//! opens a colour field to click or drag on (hue left to right, saturation
//! from vivid at the top to white at the bottom); clicking it again closes
//! it. Brightness is the device's own setting, so colours are picked at full
//! value. One write per click or release.

use std::rc::Rc;

use gpui::{
    AnyElement, ClickEvent, Context, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent,
    ParentElement, Styled, canvas, div, hsla, linear_color_stop, linear_gradient, prelude::*, px,
    relative,
};
use om_core::Rgb;
use om_engine::ipc::{DeviceDto, ValueDto};

use super::{Drag, Root, SliderSpec, c, fonts, s};

/// Sends a colour (`ValueDto::Int(0xRRGGBB)`).
pub(super) type SetColor = Rc<dyn Fn(&mut Root, ValueDto)>;

/// The field's size.
const FIELD_W: f32 = 300.;
const FIELD_H: f32 = 140.;

/// The hue spectrum in six two-stop gradients (GPUI gradients have two stops).
const SPECTRUM: [u32; 7] = [
    0xFF_00_00, 0xFF_FF_00, 0x00_FF_00, 0x00_FF_FF, 0x00_00_FF, 0xFF_00_FF, 0xFF_00_00,
];

fn gpui_color(v: i32) -> gpui::Rgba {
    gpui::rgb(u32::try_from(v & 0xFF_FFFF).unwrap_or(0))
}

/// A colour as the field's value (`hue * 1000 + saturation`).
fn encode(value: i32) -> i64 {
    let (h, s, _) = Rgb::from_int(value).to_hsv();
    i64::from(h) * 1000 + i64::from(s)
}

/// The field's value back to `(hue°, saturation %)`.
fn decode(v: i64) -> (i32, u8) {
    let v = v.clamp(0, 359_100);
    (
        (v / 1000) as i32,
        u8::try_from((v % 1000).min(100)).unwrap_or(100),
    )
}

/// The colour at a field value (full brightness).
fn color_at(v: i64) -> i32 {
    let (h, s) = decode(v);
    Rgb::from_hsv(h, s, 100).to_int()
}

/// The colour the device reports for the setting behind `tag` (`device|setting`).pub(super) fn reported(devices: &[DeviceDto], tag: &str) -> Option<i32> {    let (key, id) = tag.rsplit_once('|')?;    let d = devices.iter().find(|d| d.key == key)?;    match d.settings.iter().find(|x| x.id == id)?.value {        Some(ValueDto::Int(v)) => Some(v),        _ => None,    }}
/// The colour the device reports for the setting behind `tag` (`device|setting`).
pub(super) fn reported(devices: &[DeviceDto], tag: &str) -> Option<i32> {
    let (key, id) = tag.rsplit_once('|')?;
    let d = devices.iter().find(|d| d.key == key)?;
    match d.settings.iter().find(|x| x.id == id)?.value {
        Some(ValueDto::Int(v)) => Some(v),
        _ => None,
    }
}

impl Root {
    /// The picker for one colour setting. `tag` is the setting's busy tag;
    /// `value` is `None` when nothing should show as picked.
    pub(super) fn color_picker(
        &self,
        tag: &str,
        presets: &[(i32, String)],
        value: Option<i32>,
        enabled: bool,
        set: SetColor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.t;
        // A colour just picked shows until the device confirms it (no flash
        // of the old colour while the write is in flight).
        let pending = self
            .color_pending
            .as_ref()
            .filter(|(p, _)| p == tag)
            .map(|(_, v)| *v);
        let value = pending.or(value);
        // Remembers what was picked, then writes it.
        let set: SetColor = {
            let tag = tag.to_owned();
            Rc::new(move |this: &mut Root, v: ValueDto| {
                if let ValueDto::Int(i) = v {
                    this.color_pending = Some((tag.clone(), i));
                }
                set(this, v);
            })
        };
        // `enabled` is false while a write is in flight too; only an idle
        // colour (`value` is `None`) looks greyed out.
        let idle = value.is_none();
        let current = value.unwrap_or(0xFF_FF_FF);
        let start = encode(current);
        let field_id = format!("{tag}|field");
        // While the field is dragged, the marker and preview follow it (nothing is sent yet).
        let dragged = match &self.drag {
            Some(d) if d.spec.id == field_id => Some(d.value),
            _ => None,
        };
        let shown = dragged.unwrap_or(start);
        let preview = dragged.map_or(current, color_at);

        let swatches = presets.iter().enumerate().map(|(i, (k, name))| {
            let selected = value == Some(*k);
            let key = format!("{tag}|swatch-{i}");
            let mut sw = div()
                .id(s(key.clone()))
                .size(px(24.))
                .rounded(px(6.))
                .bg(gpui_color(*k))
                .border_2()
                .border_color(c(if selected { t.accent } else { t.line }));
            if enabled && !selected {
                let (set, k) = (Rc::clone(&set), *k);
                sw = self
                    .focusable(&key, sw, cx)
                    .cursor_pointer()
                    .hover(|x| x.border_color(c(t.line_strong)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        set(this, ValueDto::Int(k));
                        cx.notify();
                    }));
            }
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.))
                .child(sw)
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(c(if selected { t.ink } else { t.ink_muted }))
                        .child(s(name.clone())),
                )
        });

        let spec = {
            let set = Rc::clone(&set);
            SliderSpec {
                id: field_id.clone(),
                min: 0,
                max: 359_100,
                // Arrow keys move the hue by 5°.
                key_step: 5000,
                log: false,
                vertical: false,
                plane: true,
                snap: Rc::new(|x| x),
                format: Rc::new(|x| format!("#{:06X}", color_at(x))),
                commit: Rc::new(move |this, v| set(this, ValueDto::Int(color_at(v)))),
            }
        };
        let (mh, ms) = decode(shown);
        let tracks = Rc::clone(&self.tracks);
        let bounds_id = field_id.clone();
        let mut field = div()
            .id(s(field_id.clone()))
            .relative()
            .w(px(FIELD_W))
            .h(px(FIELD_H))
            .rounded(px(8.))
            .overflow_hidden()
            .border_1()
            .border_color(c(t.line_strong))
            .child(
                canvas(
                    move |bounds, _, _| {
                        tracks.borrow_mut().insert(bounds_id, bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(SPECTRUM.windows(2).enumerate().map(|(i, pair)| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(i as f32 / 6.0))
                    .w(relative(1.0 / 6.0 + 0.002))
                    .bg(linear_gradient(
                        90.,
                        linear_color_stop(gpui::rgb(pair[0]), 0.),
                        linear_color_stop(gpui::rgb(pair[1]), 1.),
                    ))
            }))
            // Vivid at the top, white at the bottom.
            .child(div().absolute().size_full().bg(linear_gradient(
                180.,
                linear_color_stop(hsla(0., 0., 1., 0.), 0.),
                linear_color_stop(hsla(0., 0., 1., 1.), 1.),
            )))
            .when(value.is_some() || dragged.is_some(), |f| {
                f.child(
                    div()
                        .absolute()
                        .left(relative(mh as f32 / 359.0))
                        .top(relative(1.0 - f32::from(ms) / 100.0))
                        .ml(px(-8.))
                        .mt(px(-8.))
                        .size(px(16.))
                        .rounded(px(999.))
                        .bg(gpui_color(preview))
                        .border_2()
                        .border_color(gpui::white())
                        .shadow_sm(),
                )
            });
        if enabled {
            let (spec_k, spec_u, spec_d) = (spec.clone(), field_id.clone(), spec.clone());
            field = self
                .focusable(&field_id, field, cx)
                .cursor_crosshair()
                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                    let dir = match ev.keystroke.key.as_str() {
                        "left" => -1,
                        "right" => 1,
                        _ => return,
                    };
                    let now = this.drag.as_ref().map_or(start, |d| d.value);
                    let next = (now + dir * spec_k.key_step).clamp(spec_k.min, spec_k.max);
                    match &mut this.drag {
                        Some(d) => d.value = next,
                        None => {
                            this.drag = Some(Drag {
                                spec: spec_k.clone(),
                                value: next,
                                start,
                            });
                        }
                    }
                    cx.stop_propagation();
                    cx.notify();
                }))
                .on_key_up(cx.listener(move |this, ev: &KeyUpEvent, _, cx| {
                    let arrow = matches!(ev.keystroke.key.as_str(), "left" | "right");
                    if arrow && this.drag.as_ref().is_some_and(|d| d.spec.id == spec_u) {
                        this.release();
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        let mut d = Drag {
                            spec: spec_d.clone(),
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
        }

        // The colour box opens and closes the field.
        let open = !idle && self.color_open.as_deref() == Some(tag);
        let box_key = format!("{tag}|box");
        let mut color_box = div()
            .id(s(box_key.clone()))
            .size(px(28.))
            .rounded(px(6.))
            .bg(gpui_color(preview))
            .border_2()
            .border_color(c(if open { t.accent } else { t.line_strong }));
        if !idle {
            let tag = tag.to_owned();
            color_box = self
                .focusable(&box_key, color_box, cx)
                .cursor_pointer()
                .hover(|x| x.border_color(c(t.accent)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.color_open = if this.color_open.as_deref() == Some(tag.as_str()) {
                        None
                    } else {
                        Some(tag.clone())
                    };
                    cx.notify();
                }));
        }
        let preview_row = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(color_box)
            .child(
                div()
                    .font_family(fonts::mono())
                    .text_size(px(13.))
                    .text_color(c(t.ink))
                    .child(s(format!("#{:06X}", preview & 0xFF_FFFF))),
            )
            .when(!idle, |r| {
                r.child(
                    div()
                        .text_size(px(12.))
                        .text_color(c(t.ink_muted))
                        .child(if open {
                            "Click the box to close"
                        } else {
                            "Click the box for any colour"
                        }),
                )
            });

        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(idle, |d| d.opacity(0.5))
            .child(div().flex().flex_wrap().gap(px(8.)).children(swatches))
            .child(preview_row)
            .when(open, |d| d.child(field))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_values_round_trip_through_colours() {
        assert_eq!(encode(0xFF_00_00), 100);
        assert_eq!(encode(0x00_FF_00), 120_100);
        assert_eq!(encode(0xFF_FF_FF), 0, "white: no hue, no saturation");
        assert_eq!(decode(120_100), (120, 100));
        assert_eq!(decode(999_999), (359, 100), "clamped");
        assert_eq!(color_at(240_100), 0x00_00_FF);
        assert_eq!(color_at(0), 0xFF_FF_FF, "the bottom edge is white");
        assert_eq!(gpui_color(0x12_34_56), gpui::rgb(0x12_34_56));
    }
}
