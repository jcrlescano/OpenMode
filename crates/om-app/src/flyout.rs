//! The tray flyout (docs/design/screens/TrayFlyout): layout as data, shapes
//! drawn with tiny-skia, text drawn by GDI on top (Segoe UI Variable /
//! Cascadia Mono, the design system's fallback fonts).
//!
//! Layout is pure: snapshot + theme + scale + a text-measuring function in,
//! shapes and text runs out. That keeps it testable without a window.

use om_core::{ChargeState, Connection};
use om_engine::{DeviceState, Snapshot};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, StrokeDash, Transform};

use crate::model::{Gauge, GaugeState, Thresholds, gauge};
use crate::theme::{Rgba, Theme};

/// A GDI font request.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Font {
    pub face: &'static str,
    /// Design pixels (scaled at draw time).
    pub px: f32,
    pub weight: u16,
}

pub const HEADING: Font = Font {
    face: "Segoe UI Variable Display",
    px: 15.0,
    weight: 600,
};
pub const BODY_STRONG: Font = Font {
    face: "Segoe UI Variable Text",
    px: 14.0,
    weight: 500,
};
pub const CAPTION: Font = Font {
    face: "Segoe UI Variable Text",
    px: 12.0,
    weight: 400,
};
pub const PILL: Font = Font {
    face: "Segoe UI Variable Text",
    px: 12.0,
    weight: 500,
};
pub const DATA_L: Font = Font {
    face: "Cascadia Mono",
    px: 22.0,
    weight: 500,
};
pub const BUTTON: Font = Font {
    face: "Segoe UI Variable Text",
    px: 14.0,
    weight: 500,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
    Center,
}

/// One text run, in physical pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub text: String,
    pub font: Font,
    pub color: Rgba,
    pub align: Align,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    RRect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        fill: Option<Rgba>,
        stroke: Option<(Rgba, f32)>,
        dashed: bool,
    },
    Dot {
        cx: f32,
        cy: f32,
        r: f32,
        color: Rgba,
        hollow: bool,
    },
    /// The refresh glyph (an open arc with an arrow head).
    RefreshGlyph {
        x: f32,
        y: f32,
        size: f32,
        color: Rgba,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub w: f32,
    pub h: f32,
    pub background: Rgba,
    pub shapes: Vec<Shape>,
    pub texts: Vec<Text>,
    /// Click target of the refresh button.
    pub refresh: (f32, f32, f32, f32),
    /// Click target of "Open OpenMode".
    pub open: (f32, f32, f32, f32),
}

impl Layout {
    pub fn hit_open(&self, x: f32, y: f32) -> bool {
        let (rx, ry, rw, rh) = self.open;
        x >= rx && x < rx + rw && y >= ry && y < ry + rh
    }

    pub fn hit_refresh(&self, x: f32, y: f32) -> bool {
        let (rx, ry, rw, rh) = self.refresh;
        x >= rx && x < rx + rw && y >= ry && y < ry + rh
    }
}

/// Measures text width in physical pixels for a font at `scale`.
pub type Measure<'a> = dyn Fn(&Font, &str, f32) -> f32 + 'a;

const WIDTH: f32 = 360.0;
const PAD: f32 = 16.0;
const PANEL_H: f32 = 126.0;
const PANEL_GAP: f32 = 8.0;
const HEADER_H: f32 = 44.0;
const FOOTER_H: f32 = 56.0;

struct Pill {
    text: &'static str,
    fg: Rgba,
    bg: Rgba,
    hollow: bool,
}

fn pill_for(d: &DeviceState, g: &Gauge, t: &Theme) -> Pill {
    match (d.connection, g.state) {
        (Connection::Asleep, _) => Pill {
            text: "Asleep",
            fg: t.ink_muted,
            bg: t.surface_2,
            hollow: true,
        },
        (Connection::Disconnected, _) => Pill {
            text: "Disconnected",
            fg: t.ink_muted,
            bg: t.surface_2,
            hollow: true,
        },
        (_, GaugeState::Charging) => Pill {
            text: "Charging",
            fg: t.accent,
            bg: t.accent_soft,
            hollow: false,
        },
        (_, GaugeState::Critical) => Pill {
            text: "Critical",
            fg: t.danger,
            bg: t.danger_soft,
            hollow: false,
        },
        (_, GaugeState::Low) => Pill {
            text: "Low",
            fg: t.warn,
            bg: t.warn_soft,
            hollow: false,
        },
        _ => Pill {
            text: "Connected",
            fg: t.accent,
            bg: t.accent_soft,
            hollow: false,
        },
    }
}

/// The caption under the gauge: where the value comes from, or why there is none.
fn detail_for(d: &DeviceState) -> (String, bool) {
    if let Some(e) = &d.error {
        return (format!("Error: {e}"), true);
    }
    match (d.connection, d.battery) {
        (Connection::Connected, Some(r)) => {
            let source = match r.source {
                s if s.starts_with("hidpp ") => format!("HID++ {}", &s[6..]),
                s => s.to_owned(),
            };
            let full = if r.charge == ChargeState::Full {
                "Full · "
            } else {
                ""
            };
            match r.millivolts {
                Some(mv) => (format!("{full}{mv} mV"), false),
                None => (format!("{full}{source}"), false),
            }
        }
        (Connection::Asleep, Some(r)) => (format!("Last reading {}%", r.percent), false),
        (Connection::Asleep, None) => ("Wake the device to read it".into(), false),
        (_, None) if !d.has_battery => ("No battery information yet".into(), false),
        _ => (String::new(), false),
    }
}

pub fn layout(
    s: &Snapshot,
    t: &Theme,
    thresholds: Thresholds,
    sc: f32,
    checked: &str,
    measure: &Measure<'_>,
) -> Layout {
    let n = s.devices.len();
    let body_h = if n == 0 {
        60.0
    } else {
        n as f32 * PANEL_H + (n as f32 - 1.0) * PANEL_GAP
    };
    let h_design = HEADER_H + body_h + PAD + FOOTER_H;
    let (w, h) = ((WIDTH * sc).round(), (h_design * sc).round());
    let p = |v: f32| v * sc;
    let mut shapes = Vec::new();
    let mut texts = Vec::new();
    let mut text =
        |x: f32, y: f32, w: f32, h: f32, s: &str, font: Font, color: Rgba, align: Align| {
            texts.push(Text {
                x: p(x),
                y: p(y),
                w: p(w),
                h: p(h),
                text: s.to_owned(),
                font,
                color,
                align,
            });
        };

    // Header.
    text(
        PAD,
        16.0,
        200.0,
        20.0,
        "Devices",
        HEADING,
        t.ink,
        Align::Left,
    );
    let rb = (WIDTH - PAD - 28.0, 8.0, 28.0, 28.0);
    shapes.push(Shape::RefreshGlyph {
        x: p(rb.0 + 6.0),
        y: p(rb.1 + 6.0),
        size: p(16.0),
        color: t.ink_muted,
    });

    // Device panels.
    let mut y = HEADER_H;
    if n == 0 {
        text(
            PAD,
            y + 8.0,
            WIDTH - 2.0 * PAD,
            40.0,
            "No devices found. Plug in a receiver or dongle.",
            CAPTION,
            t.ink_muted,
            Align::Left,
        );
    }
    for d in &s.devices {
        let g = gauge(d, thresholds);
        let (x0, pw) = (PAD, WIDTH - 2.0 * PAD);
        shapes.push(Shape::RRect {
            x: p(x0),
            y: p(y),
            w: p(pw),
            h: p(PANEL_H),
            radius: p(12.0),
            fill: Some(t.surface_1),
            stroke: Some((t.line, p(1.0).max(1.0))),
            dashed: false,
        });
        let ix = x0 + 16.0;
        let iw = pw - 32.0;
        // Row 1: name, vendor.
        text(
            ix,
            y + 16.0,
            iw - 90.0,
            20.0,
            &d.name,
            BODY_STRONG,
            t.ink,
            Align::Left,
        );
        text(
            ix + iw - 90.0,
            y + 16.0,
            90.0,
            20.0,
            d.vendor,
            CAPTION,
            t.ink_muted,
            Align::Right,
        );
        // Row 2: gauge and value.
        let gy = y + 16.0 + 20.0 + 12.0;
        gauge_shapes(&mut shapes, &g, t, p(ix), p(gy), sc);
        let value_color = match g.state {
            GaugeState::Low => t.warn,
            GaugeState::Critical => t.danger,
            GaugeState::Unknown => t.ink_muted,
            _ => t.ink,
        };
        text(
            ix + 160.0 + 12.0,
            gy,
            120.0,
            28.0,
            &g.label(),
            DATA_L,
            value_color,
            Align::Left,
        );
        // Row 3: detail caption and pill.
        let ry = gy + 28.0 + 12.0;
        let pill = pill_for(d, &g, t);
        let pill_text_w = measure(&PILL, pill.text, sc) / sc;
        let pill_w = 8.0 + 6.0 + 6.0 + pill_text_w + 10.0;
        let px0 = ix + iw - pill_w;
        shapes.push(Shape::RRect {
            x: p(px0),
            y: p(ry),
            w: p(pill_w),
            h: p(22.0),
            radius: p(11.0),
            fill: Some(pill.bg),
            stroke: None,
            dashed: false,
        });
        shapes.push(Shape::Dot {
            cx: p(px0 + 8.0 + 3.0),
            cy: p(ry + 11.0),
            r: p(3.0),
            color: pill.fg,
            hollow: pill.hollow,
        });
        text(
            px0 + 8.0 + 6.0 + 6.0,
            ry,
            pill_text_w + 2.0,
            22.0,
            pill.text,
            PILL,
            pill.fg,
            Align::Left,
        );
        let (detail, is_err) = detail_for(d);
        text(
            ix,
            ry,
            iw - pill_w - 8.0,
            22.0,
            &detail,
            CAPTION,
            if is_err { t.danger } else { t.ink_muted },
            Align::Left,
        );
        y += PANEL_H + PANEL_GAP;
    }

    // Footer.
    let fy = h_design - FOOTER_H;
    shapes.push(Shape::RRect {
        x: 0.0,
        y: p(fy),
        w,
        h: h - p(fy),
        radius: 0.0,
        fill: Some(t.surface_1),
        stroke: None,
        dashed: false,
    });
    shapes.push(Shape::RRect {
        x: 0.0,
        y: p(fy),
        w,
        h: p(1.0).max(1.0),
        radius: 0.0,
        fill: Some(t.line),
        stroke: None,
        dashed: false,
    });
    text(
        PAD,
        fy + 12.0,
        120.0,
        32.0,
        &format!("Checked {checked}"),
        CAPTION,
        t.ink_muted,
        Align::Left,
    );
    // Opens the control window (a separate process, DECISIONS #8).
    let label = "Open OpenMode";
    let bw = measure(&BUTTON, label, sc) / sc + 28.0;
    let bx = WIDTH - PAD - bw;
    shapes.push(Shape::RRect {
        x: p(bx),
        y: p(fy + 12.0),
        w: p(bw),
        h: p(32.0),
        radius: p(8.0),
        fill: Some(t.accent),
        stroke: None,
        dashed: false,
    });
    text(
        bx,
        fy + 12.0,
        bw,
        32.0,
        label,
        BUTTON,
        t.on_accent,
        Align::Center,
    );

    Layout {
        w,
        h,
        background: t.surface_0,
        shapes,
        texts,
        refresh: (p(rb.0), p(rb.1), p(rb.2), p(rb.3)),
        open: (p(bx), p(fy + 12.0), p(bw), p(32.0)),
    }
}

/// The large BatteryGauge: 160×28, 10 cells, nub on the right.
fn gauge_shapes(out: &mut Vec<Shape>, g: &Gauge, t: &Theme, x: f32, y: f32, sc: f32) {
    let p = |v: f32| v * sc;
    let unknown = g.state == GaugeState::Unknown;
    out.push(Shape::RRect {
        x,
        y,
        w: p(160.0),
        h: p(28.0),
        radius: p(4.0),
        fill: None,
        stroke: Some((t.line_strong, p(2.0))),
        dashed: unknown,
    });
    out.push(Shape::RRect {
        x: x + p(161.0),
        y: y + p(10.0),
        w: p(4.0),
        h: p(8.0),
        radius: p(1.5),
        fill: Some(t.line_strong),
        stroke: None,
        dashed: false,
    });
    let on = match g.state {
        GaugeState::Low => t.warn,
        GaugeState::Critical => t.danger,
        GaugeState::Charging => t.accent,
        _ => t.ink,
    };
    let lit = g.segments();
    let inner_x = x + p(5.0);
    let inner_w = p(160.0 - 10.0);
    let gap = p(3.0);
    let cell_w = (inner_w - 9.0 * gap) / 10.0;
    for i in 0..10u8 {
        let cx = inner_x + f32::from(i) * (cell_w + gap);
        out.push(Shape::RRect {
            x: cx,
            y: y + p(5.0),
            w: cell_w,
            h: p(18.0),
            radius: p(1.0),
            fill: Some(if i < lit { on } else { t.surface_2 }),
            stroke: None,
            dashed: false,
        });
    }
}

fn paint(c: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c.skia());
    p.anti_alias = true;
    p
}

fn rrect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    if r <= 0.0 {
        return Rect::from_xywh(x, y, w, h).map(PathBuilder::from_rect);
    }
    let k = 0.552_284_8 * r; // cubic approximation of a quarter circle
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

/// Draws the layout's shapes (text is drawn separately by GDI).
pub fn render(l: &Layout) -> Pixmap {
    let mut pm = Pixmap::new(l.w.max(1.0) as u32, l.h.max(1.0) as u32).expect("flyout size");
    pm.fill(l.background.skia());
    let id = Transform::identity();
    for s in &l.shapes {
        match s {
            Shape::RRect {
                x,
                y,
                w,
                h,
                radius,
                fill,
                stroke,
                dashed,
            } => {
                if let Some(c) = fill
                    && let Some(path) = rrect_path(*x, *y, *w, *h, *radius)
                {
                    pm.fill_path(&path, &paint(*c), FillRule::Winding, id, None);
                }
                if let Some((c, sw)) = stroke {
                    // Stroke inside the box so hairlines stay crisp.
                    let half = sw / 2.0;
                    if let Some(path) =
                        rrect_path(x + half, y + half, w - sw, h - sw, (radius - half).max(0.0))
                    {
                        let mut st = Stroke {
                            width: *sw,
                            ..Stroke::default()
                        };
                        if *dashed {
                            st.dash = StrokeDash::new(vec![sw * 2.0, sw * 1.5], 0.0);
                        }
                        pm.stroke_path(&path, &paint(*c), &st, id, None);
                    }
                }
            }
            Shape::Dot {
                cx,
                cy,
                r,
                color,
                hollow,
            } => {
                if let Some(path) = PathBuilder::from_circle(*cx, *cy, *r) {
                    if *hollow {
                        let st = Stroke {
                            width: (r / 2.0).max(1.0),
                            ..Stroke::default()
                        };
                        pm.stroke_path(&path, &paint(*color), &st, id, None);
                    } else {
                        pm.fill_path(&path, &paint(*color), FillRule::Winding, id, None);
                    }
                }
            }
            Shape::RefreshGlyph { x, y, size, color } => {
                // The design's 24-unit icon: `M20 11 a8 8 0 1 0 -2.3 5.7` (an
                // arc from the right edge, counter-clockwise the long way round
                // to the lower right, leaving the gap at the lower right) plus
                // the arrow head `M20 4 v7 h-7` at the top right.
                let u = size / 24.0;
                let (cx, cy, r) = (x + 12.0 * u, y + 12.0 * u, 8.0 * u);
                let mut pb = PathBuilder::new();
                let steps = 32;
                let (start, end) = (-7.1_f32, -320.5_f32); // (20,11) -> (17.7,16.7)
                for i in 0..=steps {
                    let a = (start + (end - start) * i as f32 / steps as f32).to_radians();
                    let (px, py) = (cx + r * a.cos(), cy + r * a.sin());
                    if i == 0 {
                        pb.move_to(px, py)
                    } else {
                        pb.line_to(px, py)
                    }
                }
                pb.move_to(x + 20.0 * u, y + 4.0 * u);
                pb.line_to(x + 20.0 * u, y + 11.0 * u);
                pb.line_to(x + 13.0 * u, y + 11.0 * u);
                if let Some(path) = pb.finish() {
                    let st = Stroke {
                        width: 2.0 * u,
                        line_cap: tiny_skia::LineCap::Round,
                        line_join: tiny_skia::LineJoin::Round,
                        ..Stroke::default()
                    };
                    pm.stroke_path(&path, &paint(*color), &st, id, None);
                }
            }
        }
    }
    pm
}

#[cfg(test)]
mod tests {
    use super::*;
    use om_core::{DeviceKey, DeviceKind, Reading, Support};

    const T: Thresholds = Thresholds {
        low: 30,
        critical: 15,
    };

    fn fake_measure(f: &Font, s: &str, sc: f32) -> f32 {
        s.chars().count() as f32 * f.px * 0.55 * sc
    }

    fn dev(name: &str, pct: Option<u8>, charge: ChargeState, conn: Connection) -> DeviceState {
        DeviceState {
            key: DeviceKey::new(name),
            name: name.into(),
            vendor: "Logitech",
            kind: DeviceKind::Mouse,
            support: Support::Untested,
            connection: conn,
            battery: pct.map(|p| Reading::new(p, charge, "hidpp 0x1004")),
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

    fn texts(l: &Layout) -> Vec<&str> {
        l.texts.iter().map(|t| t.text.as_str()).collect()
    }

    #[test]
    fn sizes_follow_device_count_and_scale() {
        let one = layout(
            &snap(vec![dev(
                "PRO X 2",
                Some(47),
                ChargeState::Discharging,
                Connection::Connected,
            )]),
            &Theme::LIGHT,
            T,
            1.0,
            "09:41",
            &fake_measure,
        );
        assert_eq!((one.w, one.h), (360.0, 44.0 + 126.0 + 16.0 + 56.0));
        let two = layout(
            &snap(vec![
                dev(
                    "a",
                    Some(1),
                    ChargeState::Discharging,
                    Connection::Connected,
                ),
                dev("b", None, ChargeState::Unknown, Connection::Asleep),
            ]),
            &Theme::LIGHT,
            T,
            1.5,
            "09:41",
            &fake_measure,
        );
        assert_eq!(two.w, 540.0);
        assert_eq!(
            two.h,
            ((44.0 + 2.0 * 126.0 + 8.0 + 16.0 + 56.0) * 1.5_f32).round()
        );
        let empty = layout(&snap(vec![]), &Theme::DARK, T, 1.0, "09:41", &fake_measure);
        assert!(
            texts(&empty)
                .iter()
                .any(|t| t.starts_with("No devices found"))
        );
    }

    #[test]
    fn panel_contents() {
        let mut headset = dev(
            "HyperX Cloud III S Wireless",
            Some(58),
            ChargeState::Charging,
            Connection::Connected,
        );
        headset.vendor = "HyperX";
        headset.battery = Some(Reading {
            millivolts: Some(3761),
            ..Reading::new(58, ChargeState::Charging, "hyperx")
        });
        let s = snap(vec![
            dev(
                "PRO X 2",
                Some(47),
                ChargeState::Discharging,
                Connection::Connected,
            ),
            headset,
            dev(
                "G502",
                Some(12),
                ChargeState::Discharging,
                Connection::Asleep,
            ),
        ]);
        let l = layout(&s, &Theme::LIGHT, T, 1.0, "09:41", &fake_measure);
        let t = texts(&l);
        for want in [
            "Devices",
            "PRO X 2",
            "47%",
            "HID++ 0x1004",
            "Connected",
            "58%",
            "3761 mV",
            "Charging",
            "--",
            "Last reading 12%",
            "Asleep",
            "Checked 09:41",
            "Open OpenMode",
        ] {
            assert!(t.contains(&want), "missing {want:?} in {t:?}");
        }
    }

    #[test]
    fn low_battery_colours_and_refresh_hit() {
        let s = snap(vec![dev(
            "m",
            Some(10),
            ChargeState::Discharging,
            Connection::Connected,
        )]);
        let l = layout(&s, &Theme::DARK, T, 1.0, "09:41", &fake_measure);
        let value = l.texts.iter().find(|t| t.text == "10%").unwrap();
        assert_eq!(value.color, Theme::DARK.danger);
        assert!(
            l.texts
                .iter()
                .any(|t| t.text == "Critical" && t.color == Theme::DARK.danger)
        );
        assert!(l.hit_refresh(360.0 - 16.0 - 14.0, 20.0));
        assert!(!l.hit_refresh(20.0, 20.0));
    }

    #[test]
    fn errors_show_in_danger() {
        let mut d = dev(
            "m",
            Some(50),
            ChargeState::Discharging,
            Connection::Connected,
        );
        d.error = Some("timed out".into());
        let l = layout(
            &snap(vec![d]),
            &Theme::LIGHT,
            T,
            1.0,
            "09:41",
            &fake_measure,
        );
        assert!(
            l.texts
                .iter()
                .any(|t| t.text == "Error: timed out" && t.color == Theme::LIGHT.danger)
        );
    }

    #[test]
    fn renders_background_and_cells() {
        let s = snap(vec![dev(
            "m",
            Some(50),
            ChargeState::Discharging,
            Connection::Connected,
        )]);
        let l = layout(&s, &Theme::LIGHT, T, 1.0, "09:41", &fake_measure);
        let pm = render(&l);
        assert_eq!((pm.width(), pm.height()), (360, l.h as u32));
        let c = pm.pixel(2, 2).unwrap().demultiply();
        let bg = Theme::LIGHT.surface_0;
        assert_eq!((c.red(), c.green(), c.blue()), (bg.r, bg.g, bg.b));
        // First cell (lit, ink) of the gauge at (32+5, 44+48+5).
        let c = pm.pixel(32 + 7, 44 + 48 + 12).unwrap().demultiply();
        let ink = Theme::LIGHT.ink;
        assert_eq!((c.red(), c.green(), c.blue()), (ink.r, ink.g, ink.b));
    }
}
