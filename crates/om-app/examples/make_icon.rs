//! Draws the OpenMode app icon and writes `assets/OpenMode.ico` (16–256 px,
//! PNG entries) and `docs/design/brand/openmode-256.png`.
//!
//! ```text
//! cargo run -p om-app --example make_icon --features ui-snapshot
//! ```
//!
//! The mark: the accent square (`accent` #2b55c9), a white ring that is open
//! at the top right ("open"), and a white dot in the opening ("mode").
//! Small sizes get a thicker ring and a bigger dot so they still read at
//! 16 px. The same geometry is in `docs/design/brand/openmode.svg`.

use std::f32::consts::PI;
use std::path::Path;

use tiny_skia::{Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

const ACCENT: (u8, u8, u8) = (0x2b, 0x55, 0xc9);
const SIZES: [u32; 7] = [16, 20, 24, 32, 48, 64, 256];

/// Geometry on a 256 grid, tuned per size.
struct Mark {
    corner: f32,
    ring_r: f32,
    stroke: f32,
    dot_r: f32,
    /// The opening, in degrees, centred on `gap_at` (clockwise from +x, y down).
    gap: f32,
    gap_at: f32,
}

fn mark(size: u32) -> Mark {
    if size <= 24 {
        Mark {
            corner: 48.0,
            ring_r: 66.0,
            stroke: 40.0,
            dot_r: 26.0,
            gap: 100.0,
            gap_at: -45.0,
        }
    } else {
        Mark {
            corner: 56.0,
            ring_r: 68.0,
            stroke: 30.0,
            dot_r: 19.0,
            gap: 84.0,
            gap_at: -45.0,
        }
    }
}

/// A circular arc as cubic Béziers (≤ 90° each), from `a0` to `a1` degrees.
fn arc(pb: &mut PathBuilder, cx: f32, cy: f32, r: f32, a0: f32, a1: f32) {
    let segments = ((a1 - a0).abs() / 90.0).ceil().max(1.0) as usize;
    let step = (a1 - a0) / segments as f32;
    let pt = |deg: f32| {
        let t = deg * PI / 180.0;
        (cx + r * t.cos(), cy + r * t.sin())
    };
    let (x0, y0) = pt(a0);
    pb.move_to(x0, y0);
    for i in 0..segments {
        let s = a0 + step * i as f32;
        let e = s + step;
        let k = 4.0 / 3.0 * ((e - s) * PI / 720.0).tan();
        let (sx, sy) = pt(s);
        let (ex, ey) = pt(e);
        let (st, et) = (s * PI / 180.0, e * PI / 180.0);
        pb.cubic_to(
            sx - k * r * st.sin(),
            sy + k * r * st.cos(),
            ex + k * r * et.sin(),
            ey - k * r * et.cos(),
            ex,
            ey,
        );
    }
}

fn draw(size: u32) -> Pixmap {
    let m = mark(size);
    let mut px = Pixmap::new(size, size).expect("size");
    let scale = size as f32 / 256.0;
    let t = Transform::from_scale(scale, scale);

    // The square.
    let mut bg = Paint::default();
    bg.set_color_rgba8(ACCENT.0, ACCENT.1, ACCENT.2, 255);
    bg.anti_alias = true;
    let r = m.corner;
    let mut pb = PathBuilder::new();
    pb.move_to(r, 0.0);
    pb.line_to(256.0 - r, 0.0);
    pb.quad_to(256.0, 0.0, 256.0, r);
    pb.line_to(256.0, 256.0 - r);
    pb.quad_to(256.0, 256.0, 256.0 - r, 256.0);
    pb.line_to(r, 256.0);
    pb.quad_to(0.0, 256.0, 0.0, 256.0 - r);
    pb.line_to(0.0, r);
    pb.quad_to(0.0, 0.0, r, 0.0);
    pb.close();
    px.fill_path(
        &pb.finish().expect("square"),
        &bg,
        FillRule::Winding,
        t,
        None,
    );

    let mut white = Paint::default();
    white.set_color(Color::WHITE);
    white.anti_alias = true;

    // The ring, open around `gap_at`.
    let (cx, cy) = (128.0, 128.0);
    let start = m.gap_at + m.gap / 2.0;
    let end = m.gap_at - m.gap / 2.0 + 360.0;
    let mut pb = PathBuilder::new();
    arc(&mut pb, cx, cy, m.ring_r, start, end);
    let stroke = Stroke {
        width: m.stroke,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    px.stroke_path(&pb.finish().expect("ring"), &white, &stroke, t, None);

    // The dot, in the opening on the ring's line.
    let a = m.gap_at * PI / 180.0;
    let (dx, dy) = (cx + m.ring_r * a.cos(), cy + m.ring_r * a.sin());
    let dot = PathBuilder::from_circle(dx, dy, m.dot_r).expect("dot");
    px.fill_path(&dot, &white, FillRule::Winding, t, None);
    px
}

/// An .ico with one PNG entry per size (Windows Vista and later read these).
fn ico(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, png) in images {
        let dim = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in images {
        out.extend_from_slice(png);
    }
    out
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let images: Vec<(u32, Vec<u8>)> = SIZES
        .iter()
        .map(|&s| (s, draw(s).encode_png().expect("png")))
        .collect();
    let ico_path = root.join("assets/OpenMode.ico");
    std::fs::write(&ico_path, ico(&images)).expect("write ico");
    let brand = root.join("../../docs/design/brand");
    std::fs::create_dir_all(&brand).expect("brand dir");
    let big = &images.last().expect("256").1;
    std::fs::write(brand.join("openmode-256.png"), big).expect("write png");
    for (s, png) in &images {
        if *s == 32 || *s == 16 {
            std::fs::write(brand.join(format!("openmode-{s}.png")), png).expect("write png");
        }
    }
    println!(
        "wrote {} and docs/design/brand/openmode-*.png",
        ico_path.display()
    );
}
