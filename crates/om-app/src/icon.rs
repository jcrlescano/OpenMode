//! The tray icon, drawn with tiny-skia: a battery outline with a fill bar, the
//! number at 24 px and up, a bolt while charging, a dashed outline when the
//! reading is unknown. Colours follow the *taskbar* theme.

use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, StrokeDash, Transform};

use crate::model::{Gauge, GaugeState};
use crate::theme::{Rgba, Theme};

/// 3×5 pixel digits, one row per `u8` (bit 2 = left column).
const DIGITS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111], // 0
    [0b010, 0b110, 0b010, 0b010, 0b111], // 1
    [0b111, 0b001, 0b111, 0b100, 0b111], // 2
    [0b111, 0b001, 0b111, 0b001, 0b111], // 3
    [0b101, 0b101, 0b111, 0b001, 0b001], // 4
    [0b111, 0b100, 0b111, 0b001, 0b111], // 5
    [0b111, 0b100, 0b111, 0b101, 0b111], // 6
    [0b111, 0b001, 0b010, 0b010, 0b010], // 7
    [0b111, 0b101, 0b111, 0b101, 0b111], // 8
    [0b111, 0b101, 0b111, 0b001, 0b111], // 9
];

fn paint(c: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c.skia());
    p.anti_alias = true;
    p
}

fn fill_rect(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, c: Rgba) {
    if let Some(r) = Rect::from_xywh(x, y, w, h) {
        let mut p = paint(c);
        p.anti_alias = false;
        pm.fill_rect(r, &p, Transform::identity(), None);
    }
}

/// Colour of the fill and number for a gauge state.
pub fn state_color(state: GaugeState, t: &Theme) -> Rgba {
    match state {
        GaugeState::Normal => t.ink,
        GaugeState::Low => t.warn,
        GaugeState::Critical => t.danger,
        GaugeState::Charging => t.accent,
        GaugeState::Unknown => t.ink_muted,
    }
}

/// Draws `text` (digits only) with the pixel font, scale `k`, top-left at (x, y).
fn draw_digits(pm: &mut Pixmap, text: &str, x: f32, y: f32, k: f32, c: Rgba) {
    let mut cx = x;
    for ch in text.chars() {
        if let Some(d) = ch.to_digit(10) {
            for (row, bits) in DIGITS[d as usize].iter().enumerate() {
                for col in 0..3 {
                    if bits & (0b100 >> col) != 0 {
                        fill_rect(pm, cx + col as f32 * k, y + row as f32 * k, k, k, c);
                    }
                }
            }
        }
        cx += 4.0 * k;
    }
}

fn digits_width(text: &str, k: f32) -> f32 {
    let n = text.chars().count() as f32;
    (n * 4.0 - 1.0) * k
}

/// Renders the tray icon at `size`×`size` physical pixels.
pub fn render(size: u32, g: Gauge, t: &Theme) -> Pixmap {
    let mut pm = Pixmap::new(size, size).expect("icon size > 0");
    let s = size as f32;
    let color = state_color(g.state, t);
    let stroke_w = (s / 16.0).floor().max(1.0);
    let nub_w = (s / 12.0).floor().max(1.0);

    // Number on top when there is room for it.
    let k = (s / 12.0).floor().max(1.0);
    let text = g.percent.map(|p| p.to_string());
    let (body_y, body_h) = match (&text, size >= 24) {
        (Some(txt), true) => {
            let w = digits_width(txt, k);
            draw_digits(&mut pm, txt, ((s - w) / 2.0).floor(), 0.0, k, color);
            let top = 5.0 * k + k;
            let h = (s - top).min((s * 0.45).round());
            (s - h, h)
        }
        _ => {
            let h = (s * 0.6).round();
            (((s - h) / 2.0).floor(), h)
        }
    };

    // Outline.
    let half = stroke_w / 2.0;
    let body_w = s - nub_w - stroke_w;
    let outline = Rect::from_xywh(half, body_y + half, body_w, body_h - stroke_w);
    if let Some(r) = outline {
        let path = PathBuilder::from_rect(r);
        let mut stroke = Stroke {
            width: stroke_w,
            ..Stroke::default()
        };
        if g.state == GaugeState::Unknown {
            stroke.dash = StrokeDash::new(vec![2.0 * stroke_w, stroke_w], 0.0);
        }
        let outline_color = if g.state == GaugeState::Unknown {
            t.ink_muted
        } else {
            t.ink
        };
        pm.stroke_path(
            &path,
            &paint(outline_color),
            &stroke,
            Transform::identity(),
            None,
        );
    }
    // Nub.
    let nub_h = (body_h / 2.0).round();
    fill_rect(
        &mut pm,
        s - nub_w,
        body_y + ((body_h - nub_h) / 2.0).round(),
        nub_w,
        nub_h,
        if g.state == GaugeState::Unknown {
            t.ink_muted
        } else {
            t.ink
        },
    );

    // Fill.
    if let Some(p) = g.percent.filter(|_| g.state != GaugeState::Unknown) {
        let inset = stroke_w + 1.0;
        let inner_w = body_w + half - inset - half.max(1.0) + 0.0;
        let w =
            ((inner_w * f32::from(p.min(100)) / 100.0).round()).max(if p > 0 { 1.0 } else { 0.0 });
        fill_rect(
            &mut pm,
            inset,
            body_y + inset,
            w,
            body_h - 2.0 * inset,
            color,
        );
    }

    // Charging bolt, centred on the body: taskbar ink with a transparent halo
    // cut around it, so it reads on the fill and on the empty part alike.
    if g.state == GaugeState::Charging {
        let cx = body_w / 2.0 + half;
        let cy = body_y + body_h / 2.0;
        let h = body_h * 1.1;
        let w = h * 0.62;
        let mut pb = PathBuilder::new();
        pb.move_to(cx + w * 0.18, cy - h / 2.0);
        pb.line_to(cx - w / 2.0, cy + h * 0.1);
        pb.line_to(cx - w * 0.02, cy + h * 0.1);
        pb.line_to(cx - w * 0.18, cy + h / 2.0);
        pb.line_to(cx + w / 2.0, cy - h * 0.1);
        pb.line_to(cx + w * 0.02, cy - h * 0.1);
        pb.close();
        if let Some(path) = pb.finish() {
            let mut clear = paint(t.ink);
            clear.blend_mode = tiny_skia::BlendMode::Clear;
            let halo = Stroke {
                width: (s / 10.0).max(1.5),
                line_join: tiny_skia::LineJoin::Round,
                ..Stroke::default()
            };
            pm.stroke_path(&path, &clear, &halo, Transform::identity(), None);
            pm.fill_path(
                &path,
                &paint(t.ink),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }
    pm
}

/// Straight-alpha BGRA rows, top-down: what a 32-bit icon DIB wants.
pub fn to_bgra(pm: &Pixmap) -> Vec<u8> {
    let mut out = Vec::with_capacity(pm.data().len());
    for px in pm.pixels() {
        let c = px.demultiply();
        out.extend_from_slice(&[c.blue(), c.green(), c.red(), c.alpha()]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(pm: &Pixmap, x: u32, y: u32) -> (u8, u8, u8, u8) {
        let c = pm.pixel(x, y).unwrap().demultiply();
        (c.red(), c.green(), c.blue(), c.alpha())
    }

    fn rgb(c: Rgba) -> (u8, u8, u8, u8) {
        (c.r, c.g, c.b, 255)
    }

    fn gauge(p: u8, state: GaugeState) -> Gauge {
        Gauge {
            percent: Some(p),
            state,
            approximate: false,
        }
    }

    #[test]
    fn fill_is_proportional_and_coloured() {
        let t = &Theme::DARK;
        let pm = render(32, gauge(50, GaugeState::Normal), t);
        let y = 32 - 7; // inside the bar
        assert_eq!(px(&pm, 5, y), rgb(t.ink));
        assert_eq!(px(&pm, 24, y).3, 0, "right half is empty at 50%");
        let low = render(32, gauge(20, GaugeState::Low), t);
        assert_eq!(px(&low, 4, y), rgb(t.warn));
        let crit = render(32, gauge(10, GaugeState::Critical), &Theme::LIGHT);
        assert_eq!(px(&crit, 4, y), rgb(Theme::LIGHT.danger));
    }

    #[test]
    fn number_only_from_24_px() {
        let t = &Theme::LIGHT;
        let big = render(32, gauge(47, GaugeState::Normal), t);
        let top_lit = (0..32).any(|x| px(&big, x, 1).3 > 0);
        assert!(top_lit, "digits drawn in the top rows");
        let small = render(16, gauge(47, GaugeState::Normal), t);
        let top_lit = (0..16).any(|x| px(&small, x, 1).3 > 0);
        assert!(!top_lit, "no digits at 16 px");
        // "100" fits at 24 px.
        let full = render(24, gauge(100, GaugeState::Normal), t);
        assert_eq!(px(&full, 0, 1).3, 0);
        assert_eq!(px(&full, 23, 1).3, 0);
    }

    #[test]
    fn unknown_has_no_fill_and_charging_has_a_bolt() {
        let t = &Theme::DARK;
        let unknown = render(32, Gauge::UNKNOWN, t);
        assert_eq!(px(&unknown, 8, 32 - 7).3, 0, "no fill");
        let charging = render(32, gauge(40, GaugeState::Charging), t);
        let near = |a: (u8, u8, u8, u8), b: Rgba| {
            a.3 > 200 && a.0.abs_diff(b.r) < 40 && a.1.abs_diff(b.g) < 40 && a.2.abs_diff(b.b) < 40
        };
        let all = |f: &dyn Fn((u8, u8, u8, u8)) -> bool| {
            (0..32)
                .flat_map(|x| (0..32).map(move |y| (x, y)))
                .filter(|&(x, y)| f(px(&charging, x, y)))
                .count()
        };
        assert!(all(&|p| near(p, t.ink)) > 10, "bolt drawn in ink");
        assert!(all(&|p| near(p, t.accent)) > 10, "fill still accent");
    }

    #[test]
    fn bgra_is_straight_alpha() {
        let pm = render(16, gauge(100, GaugeState::Normal), &Theme::LIGHT);
        let data = to_bgra(&pm);
        assert_eq!(data.len(), 16 * 16 * 4);
        let ink = Theme::LIGHT.ink;
        let i = (8 * 16 + 4) * 4; // inside the fill
        assert_eq!(&data[i..i + 4], &[ink.b, ink.g, ink.r, 255]);
    }
}
