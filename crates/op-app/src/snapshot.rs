//! Dev only (`--features ui-snapshot`): `open-peripherals --ui-snapshot <dir>`
//! renders the tray icons and the flyout, with live engine data, to PNG files
//! through the same code paths as the running app.

use std::cell::RefCell;
use std::path::Path;
use std::time::{Duration, Instant};

use op_engine::{Config, Engine, Snapshot, default_cache_path};
use tiny_skia::{IntSize, Pixmap};

use crate::app::{Gdi, compose_layout};
use crate::flyout::{self, Font};
use crate::model::{Gauge, GaugeState, Thresholds, tray_gauge};
use crate::theme::Theme;
use crate::{icon, win};

/// Nearest-neighbour upscale so small icons are easy to inspect.
fn upscale(pm: &Pixmap, k: u32) -> Pixmap {
    let mut out = Pixmap::new(pm.width() * k, pm.height() * k).expect("size");
    let src = pm.pixels();
    let w = pm.width();
    let dst = out.pixels_mut();
    for y in 0..pm.height() * k {
        for x in 0..w * k {
            dst[(y * w * k + x) as usize] = src[((y / k) * w + x / k) as usize];
        }
    }
    out
}

pub fn run(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let engine = Engine::start(Config::default(), default_cache_path());
    let rx = engine.subscribe();
    // Wait for real readings (up to 5 s).
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut snap = Snapshot::default();
    while Instant::now() < deadline {
        if let Ok(s) = rx.recv_timeout(Duration::from_millis(200)) {
            snap = (*s).clone();
            if !snap.devices.is_empty()
                && snap
                    .devices
                    .iter()
                    .all(|d| d.battery.is_some() || !d.has_battery)
            {
                break;
            }
        }
    }
    let t = Thresholds {
        low: 30,
        critical: 15,
    };

    // Tray icons: the live one plus every state, at each tray size, both taskbar themes.
    let live = tray_gauge(&snap, t);
    let cases = [
        ("live", live),
        (
            "normal",
            Gauge {
                percent: Some(47),
                state: GaugeState::Normal,
                approximate: false,
            },
        ),
        (
            "low",
            Gauge {
                percent: Some(25),
                state: GaugeState::Low,
                approximate: false,
            },
        ),
        (
            "critical",
            Gauge {
                percent: Some(9),
                state: GaugeState::Critical,
                approximate: false,
            },
        ),
        (
            "charging",
            Gauge {
                percent: Some(58),
                state: GaugeState::Charging,
                approximate: false,
            },
        ),
        (
            "full",
            Gauge {
                percent: Some(100),
                state: GaugeState::Normal,
                approximate: false,
            },
        ),
        ("unknown", Gauge::UNKNOWN),
    ];
    for dark in [true, false] {
        // One sheet per theme: rows = cases, columns = 16/20/24/32 px, on the taskbar colour.
        let k = 4;
        let sizes = [16u32, 20, 24, 32];
        let cell = 32 * k + 16;
        let mut sheet =
            Pixmap::new(cell * sizes.len() as u32, cell * cases.len() as u32).expect("sheet");
        let bg = if dark { (32, 32, 32) } else { (243, 243, 243) }; // Windows 11 taskbar
        sheet.fill(tiny_skia::Color::from_rgba8(bg.0, bg.1, bg.2, 255));
        for (row, (_, g)) in cases.iter().enumerate() {
            for (col, &s) in sizes.iter().enumerate() {
                let pm = upscale(&icon::render(s, *g, Theme::for_dark(dark)), k);
                sheet.draw_pixmap(
                    (col as u32 * cell + 8) as i32,
                    (row as u32 * cell + 8) as i32,
                    pm.as_ref(),
                    &tiny_skia::PixmapPaint::default(),
                    tiny_skia::Transform::identity(),
                    None,
                );
            }
        }
        let name = if dark {
            "icons-dark-taskbar.png"
        } else {
            "icons-light-taskbar.png"
        };
        sheet
            .save_png(dir.join(name))
            .map_err(std::io::Error::other)?;
    }

    // Flyout, both themes, at 100 % and 150 %.
    for dark in [false, true] {
        for sc in [1.0f32, 1.5] {
            let gdi = RefCell::new(Gdi::new());
            let measure = |f: &Font, s: &str, sc: f32| gdi.borrow_mut().measure(f, s, sc);
            let l = flyout::layout(
                &snap,
                Theme::for_dark(dark),
                t,
                sc,
                &win::local_hm(),
                &measure,
            );
            let mut saved = Ok(());
            compose_layout(&l, |_, bgra, w, h| {
                let mut rgba = Vec::with_capacity(bgra.len());
                for px in bgra.chunks_exact(4) {
                    rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
                }
                let size = IntSize::from_wh(w as u32, h as u32).expect("size");
                let pm = Pixmap::from_vec(rgba, size).expect("pixmap");
                let name = format!(
                    "flyout-{}-{}.png",
                    if dark { "dark" } else { "light" },
                    (sc * 100.0) as u32
                );
                saved = pm.save_png(dir.join(name)).map_err(std::io::Error::other);
            });
            saved?;
        }
    }
    println!(
        "wrote PNGs to {} ({} devices in the snapshot)",
        dir.display(),
        snap.devices.len()
    );
    Ok(())
}
