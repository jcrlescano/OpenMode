//! The taskbar indicator (DECISIONS #10): every device's battery as a small
//! glyph plus percentage, drawn on the taskbar left of the system tray.
//!
//! Layout and shape drawing are pure; the window (layered, per-pixel alpha,
//! GDI text turned into an alpha mask) lives in `app.rs`.

use om_core::{Connection, DeviceKind};
use om_engine::Snapshot;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::flyout::Font;
use crate::model::{GaugeState, Thresholds, gauge};
use crate::theme::{Rgba, Theme};

/// The percentage text: the taskbar clock's size, semibold.
pub const TEXT: Font = Font {
    face: "Segoe UI Variable Text",
    px: 13.0,
    weight: 600,
};

const PAD: f32 = 8.0;
const GLYPH: f32 = 16.0;
const GAP: f32 = 4.0;
const ITEM_GAP: f32 = 14.0;
const BOLT_W: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Mouse,
    Headset,
    Keyboard,
    Other,
}

impl Glyph {
    pub fn for_kind(k: DeviceKind) -> Self {
        match k {
            DeviceKind::Mouse => Glyph::Mouse,
            DeviceKind::Headset => Glyph::Headset,
            DeviceKind::Keyboard => Glyph::Keyboard,
            _ => Glyph::Other,
        }
    }
}

/// One device on the taskbar, in physical pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub glyph: Glyph,
    pub glyph_x: f32,
    pub glyph_color: Rgba,
    /// A charging bolt before the text.
    pub bolt_x: Option<f32>,
    pub text: String,
    pub text_x: f32,
    pub text_w: f32,
    pub color: Rgba,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub w: f32,
    pub h: f32,
    pub scale: f32,
    pub items: Vec<Item>,
    pub accent: Rgba,
}

/// Measures `text` in physical pixels at `scale`.
pub type Measure<'a> = dyn Fn(&Font, &str, f32) -> f32 + 'a;

/// Lays out every device. `None` when there is nothing to show.
pub fn layout(
    s: &Snapshot,
    t: &Theme,
    thresholds: Thresholds,
    scale: f32,
    height: f32,
    measure: &Measure<'_>,
) -> Option<Layout> {
    if s.devices.is_empty() {
        return None;
    }
    let p = |v: f32| (v * scale).round();
    let mut x = p(PAD);
    let mut items = Vec::new();
    for (i, d) in s.devices.iter().enumerate() {
        if i > 0 {
            x += p(ITEM_GAP);
        }
        let g = gauge(d, thresholds);
        let asleep = d.connection != Connection::Connected;
        let (text, color) = match (g.percent, asleep, d.battery) {
            (Some(_), _, _) => (
                g.label(),
                match g.state {
                    GaugeState::Low => t.warn,
                    GaugeState::Critical => t.danger,
                    _ => t.ink,
                },
            ),
            // Asleep: last reading, muted. The mouse sleeps after a few
            // seconds still, so it stays on the taskbar instead of jumping.
            (None, true, Some(r)) => (format!("{}%", r.percent), t.ink_muted),
            _ => ("--".into(), t.ink_muted),
        };
        let glyph_x = x;
        x += p(GLYPH) + p(GAP);
        let bolt_x = (g.state == GaugeState::Charging).then(|| {
            let bx = x;
            x += p(BOLT_W) + p(2.0);
            bx
        });
        let text_w = measure(&TEXT, &text, scale).ceil();
        items.push(Item {
            glyph: Glyph::for_kind(d.kind),
            glyph_x,
            glyph_color: if asleep { t.ink_muted } else { t.ink },
            bolt_x,
            text,
            text_x: x,
            text_w,
            color,
        });
        x += text_w;
    }
    x += p(PAD);
    Some(Layout {
        w: x,
        h: height.round(),
        scale,
        items,
        accent: t.accent,
    })
}

fn paint(c: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c.skia());
    p.anti_alias = true;
    p
}

/// Draws the glyphs and bolts on a transparent pixmap (text comes from GDI).
pub fn render_shapes(l: &Layout) -> Pixmap {
    let mut pm = Pixmap::new(l.w.max(1.0) as u32, l.h.max(1.0) as u32).expect("indicator size");
    let u = l.scale;
    let cy = l.h / 2.0;
    let id = Transform::identity();
    let stroke = |w: f32| Stroke {
        width: w * u,
        line_cap: tiny_skia::LineCap::Round,
        line_join: tiny_skia::LineJoin::Round,
        ..Stroke::default()
    };
    for it in &l.items {
        // 16-unit glyph box, vertically centred.
        let (ox, oy) = (it.glyph_x, (cy - 8.0 * u).round());
        let at = |x: f32, y: f32| (ox + x * u, oy + y * u);
        let mut pb = PathBuilder::new();
        match it.glyph {
            Glyph::Mouse => {
                // Body with a rounded top and bottom, and the button split.
                let (x0, y0) = at(3.5, 1.0);
                let (w, h) = (9.0 * u, 14.0 * u);
                if let Some(r) = rounded(x0, y0, w, h, 4.5 * u) {
                    pm.stroke_path(&r, &paint(it.glyph_color), &stroke(1.5), id, None);
                }
                let (a, b) = (at(8.0, 1.5), at(8.0, 6.0));
                pb.move_to(a.0, a.1);
                pb.line_to(b.0, b.1);
            }
            Glyph::Headset => {
                // Headband arc and two ear cups.
                let steps = 16;
                for i in 0..=steps {
                    let ang = (180.0 + 180.0 * i as f32 / steps as f32).to_radians();
                    let (x, y) = at(8.0 + 6.0 * ang.cos(), 9.0 + 7.0 * ang.sin());
                    if i == 0 {
                        pb.move_to(x, y)
                    } else {
                        pb.line_to(x, y)
                    }
                }
                for cx in [1.0f32, 12.0] {
                    let (x0, y0) = at(cx, 9.0);
                    if let Some(r) = rounded(x0, y0, 3.0 * u, 6.0 * u, 1.2 * u) {
                        pm.fill_path(&r, &paint(it.glyph_color), FillRule::Winding, id, None);
                    }
                }
            }
            Glyph::Keyboard => {
                let (x0, y0) = at(1.0, 4.0);
                if let Some(r) = rounded(x0, y0, 14.0 * u, 8.0 * u, 1.5 * u) {
                    pm.stroke_path(&r, &paint(it.glyph_color), &stroke(1.3), id, None);
                }
                let (a, b) = (at(4.5, 9.0), at(11.5, 9.0));
                pb.move_to(a.0, a.1);
                pb.line_to(b.0, b.1);
            }
            Glyph::Other => {
                let (x, y) = at(8.0, 8.0);
                if let Some(c) = PathBuilder::from_circle(x, y, 5.5 * u) {
                    pm.stroke_path(&c, &paint(it.glyph_color), &stroke(1.5), id, None);
                }
            }
        }
        if let Some(path) = pb.finish() {
            pm.stroke_path(&path, &paint(it.glyph_color), &stroke(1.5), id, None);
        }
        // Charging bolt in the accent colour.
        if let Some(bx) = it.bolt_x {
            let (w, h) = (BOLT_W * u, 12.0 * u);
            let (x, y) = (bx, cy - h / 2.0);
            let mut pb = PathBuilder::new();
            pb.move_to(x + w * 0.65, y);
            pb.line_to(x, y + h * 0.58);
            pb.line_to(x + w * 0.45, y + h * 0.58);
            pb.line_to(x + w * 0.35, y + h);
            pb.line_to(x + w, y + h * 0.42);
            pb.line_to(x + w * 0.55, y + h * 0.42);
            pb.close();
            if let Some(path) = pb.finish() {
                pm.fill_path(&path, &paint(l.accent), FillRule::Winding, id, None);
            }
        }
    }
    pm
}

fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// Combines the shapes with a white-on-black GDI text mask into premultiplied
/// BGRA for `UpdateLayeredWindow`. `mask` is BGRA from GDI (text in white).
/// Every pixel gets at least alpha 1 so the whole window takes clicks.
pub fn compose(l: &Layout, shapes: &Pixmap, mask: &[u8]) -> Vec<u8> {
    let w = shapes.width() as usize;
    let mut out = vec![0u8; shapes.data().len()];
    for (i, (px, o)) in shapes
        .pixels()
        .iter()
        .zip(out.chunks_exact_mut(4))
        .enumerate()
    {
        // Start from the shapes (already premultiplied).
        let (mut r, mut g, mut b, mut a) = (
            f32::from(px.red()),
            f32::from(px.green()),
            f32::from(px.blue()),
            f32::from(px.alpha()),
        );
        // Text coverage from the mask (grayscale antialiasing: R = G = B).
        let cov = f32::from(mask.get(i * 4 + 2).copied().unwrap_or(0)) / 255.0;
        if cov > 0.0 {
            let x = (i % w) as f32;
            let color = l
                .items
                .iter()
                .find(|it| x >= it.text_x - 1.0 && x < it.text_x + it.text_w + 2.0)
                .map_or(
                    Rgba {
                        r: 255,
                        g: 255,
                        b: 255,
                        a: 255,
                    },
                    |it| it.color,
                );
            // Source-over: text on top of whatever shape is there.
            r = f32::from(color.r) * cov + r * (1.0 - cov);
            g = f32::from(color.g) * cov + g * (1.0 - cov);
            b = f32::from(color.b) * cov + b * (1.0 - cov);
            a = 255.0 * cov + a * (1.0 - cov);
        }
        let a = a.max(1.0);
        o.copy_from_slice(&[
            b.round() as u8,
            g.round() as u8,
            r.round() as u8,
            a.round() as u8,
        ]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use om_core::{ChargeState, DeviceKey, Reading, Support};
    use om_engine::DeviceState;

    const T: Thresholds = Thresholds {
        low: 30,
        critical: 15,
    };

    fn m(f: &Font, s: &str, sc: f32) -> f32 {
        s.chars().count() as f32 * f.px * 0.6 * sc
    }

    fn dev(
        kind: DeviceKind,
        pct: Option<u8>,
        charge: ChargeState,
        conn: Connection,
    ) -> DeviceState {
        DeviceState {
            key: DeviceKey::new(format!("{kind:?}")),
            name: "x".into(),
            vendor: "x",
            kind,
            support: Support::Untested,
            connection: conn,
            battery: pct.map(|p| Reading::new(p, charge, "t")),
            error: None,
            has_battery: true,
            dpi: None,
            settings: Vec::new(),
            stages: None,
            buttons: None,
            setup: Default::default(),
            display: None,
        }
    }

    fn snap(devices: Vec<DeviceState>) -> Snapshot {
        Snapshot {
            generation: 1,
            devices,
            ..Snapshot::default()
        }
    }

    #[test]
    fn one_item_per_device_with_state_colours() {
        let t = &Theme::DARK;
        let s = snap(vec![
            dev(
                DeviceKind::Headset,
                Some(30),
                ChargeState::Discharging,
                Connection::Connected,
            ),
            dev(
                DeviceKind::Mouse,
                Some(47),
                ChargeState::Discharging,
                Connection::Connected,
            ),
            dev(
                DeviceKind::Keyboard,
                Some(9),
                ChargeState::Discharging,
                Connection::Connected,
            ),
        ]);
        let l = layout(&s, t, T, 1.0, 48.0, &m).unwrap();
        let texts: Vec<_> = l.items.iter().map(|i| (i.text.as_str(), i.color)).collect();
        assert_eq!(
            texts,
            vec![("30%", t.warn), ("47%", t.ink), ("9%", t.danger)]
        );
        assert_eq!(l.items[0].glyph, Glyph::Headset);
        assert_eq!(l.items[1].glyph, Glyph::Mouse);
        assert_eq!(l.h, 48.0);
        // Items are left to right without overlap.
        assert!(l.items[1].glyph_x > l.items[0].text_x + l.items[0].text_w);
        assert!(l.w > l.items[2].text_x + l.items[2].text_w);
    }

    #[test]
    fn asleep_charging_and_empty() {
        let t = &Theme::LIGHT;
        let s = snap(vec![
            dev(
                DeviceKind::Mouse,
                Some(47),
                ChargeState::Discharging,
                Connection::Asleep,
            ),
            dev(
                DeviceKind::Headset,
                Some(58),
                ChargeState::Charging,
                Connection::Connected,
            ),
            dev(
                DeviceKind::Other,
                None,
                ChargeState::Unknown,
                Connection::Asleep,
            ),
        ]);
        let l = layout(&s, t, T, 1.5, 72.0, &m).unwrap();
        assert_eq!(
            (l.items[0].text.as_str(), l.items[0].color),
            ("47%", t.ink_muted)
        );
        assert_eq!(l.items[0].glyph_color, t.ink_muted);
        assert!(l.items[0].bolt_x.is_none());
        assert!(l.items[1].bolt_x.is_some());
        assert_eq!(
            (l.items[2].text.as_str(), l.items[2].color),
            ("--", t.ink_muted)
        );
        assert!(layout(&snap(vec![]), t, T, 1.0, 48.0, &m).is_none());
    }

    #[test]
    fn compose_colours_text_and_keeps_clicks() {
        let t = &Theme::DARK;
        let s = snap(vec![dev(
            DeviceKind::Mouse,
            Some(47),
            ChargeState::Discharging,
            Connection::Connected,
        )]);
        let l = layout(&s, t, T, 1.0, 48.0, &m).unwrap();
        let shapes = render_shapes(&l);
        let (w, h) = (shapes.width() as usize, shapes.height() as usize);
        // A fake mask: one fully covered pixel inside the text.
        let mut mask = vec![0u8; w * h * 4];
        let tx = l.items[0].text_x as usize + 2;
        let i = (24 * w + tx) * 4;
        mask[i..i + 4].copy_from_slice(&[255, 255, 255, 0]);
        let out = compose(&l, &shapes, &mask);
        assert_eq!(&out[i..i + 4], &[t.ink.b, t.ink.g, t.ink.r, 255]);
        // Empty pixels are almost transparent but still hit-testable.
        assert_eq!(out[3], 1);
        // The glyph is drawn somewhere in its box.
        let gx = l.items[0].glyph_x as usize;
        let lit = (0..h).any(|y| (gx..gx + 16).any(|x| out[(y * w + x) * 4 + 3] > 128));
        assert!(lit);
    }
}
