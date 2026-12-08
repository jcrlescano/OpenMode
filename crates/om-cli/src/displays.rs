//! `om displays`: every active monitor with its key, GPU, current mode, the
//! modes the driver lists, whether its gamma ramp is neutral and (NVIDIA)
//! its vibrance and hue. `om displays MONITOR vibrance|hue N` is the spike-S6
//! write: it shows the value before, writes, and reads it back.

use om_core::{Device, Mode};
use om_display::{DisplayBackend, Monitor};
use om_protocols::color;

pub const USAGE: &str = "\
om displays [--modes] [--edid]
                              List the monitors (read-only): key, GPU, current
                              mode, gamma ramp. --modes lists every mode the
                              driver offers; --edid prints the raw EDID.
    om displays MONITOR vibrance LEVEL | hue DEGREES
                              NVIDIA only: set digital vibrance (0-100, 50 =
                              neutral) or hue (0-359) and read it back.
    om displays MONITOR desktop WxH [aspect|fullscreen|none]
                              Set a temporary desktop size and GPU scaling
                              (default full-screen); the signal and refresh
                              rate stay as they are.
    om displays restore       Every monitor back to Windows' saved layout.
";

pub fn run(args: &[String]) -> Result<(), String> {
    #[cfg(windows)]
    match args.first().map(String::as_str) {
        Some("restore") => return desktop::restore(),
        _ if args.get(1).map(String::as_str) == Some("desktop") => return desktop::set(args),
        _ => {}
    }
    if let [monitor, what, value] = args {
        return set_color(monitor, what, value);
    }
    let all_modes = args.iter().any(|a| a == "--modes");
    let raw_edid = args.iter().any(|a| a == "--edid");
    #[cfg(windows)]
    let mut backend = om_display::WinDisplays::new();
    #[cfg(not(windows))]
    let mut backend = om_display::MockDisplays::default();
    let list = om_display::monitors(&mut backend).map_err(|e| e.to_string())?;
    if list.is_empty() {
        println!("(no active monitors)");
    }
    for m in list {
        show(&mut backend, m, all_modes, raw_edid);
    }
    Ok(())
}

fn rates(modes: &[Mode], w: u32, h: u32) -> String {
    let mut hz: Vec<u32> = modes
        .iter()
        .filter(|m| m.width == w && m.height == h)
        .map(|m| m.refresh_mhz / 1000)
        .collect();
    hz.sort_unstable_by(|a, b| b.cmp(a));
    hz.dedup();
    hz.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")
}

fn show(backend: &mut dyn DisplayBackend, mut m: Monitor, all_modes: bool, raw_edid: bool) {
    let name = m.info().name.clone();
    let key = m.info().key.clone();
    let i = m.monitor.clone();
    println!("{name}  ({key})");
    println!("  {:<12} {} on {}", "GPU", i.gpu, i.gdi_name);
    println!("  {:<12} {} {}", "Windows id", i.pnp_id, i.instance);
    match i.parsed_edid() {
        Some(e) => println!(
            "  {:<12} {} product {:04X}, serial {}, made {}{}",
            "EDID",
            e.maker,
            e.product,
            e.serial_text
                .clone()
                .or(e.serial.map(|s| format!("{s:08X}")))
                .unwrap_or_else(|| "none".into()),
            e.year,
            if e.week > 0 && e.week <= 54 {
                format!(" week {}", e.week)
            } else {
                String::new()
            }
        ),
        None if i.edid.is_some() => println!("  {:<12} present but not valid", "EDID"),
        None => println!("  {:<12} not in the registry", "EDID"),
    }
    let dm = m.display_mode().expect("a monitor has display modes");
    let current = dm.current().ok();
    let modes = dm.modes().unwrap_or_default();
    match current {
        Some(c) => {
            let listed = modes.iter().any(|x| x.same_as(&c));
            println!(
                "  {:<12} {c}{}",
                "Mode",
                if listed {
                    ""
                } else {
                    "  (not in the driver's list)"
                }
            );
            println!(
                "  {:<12} {} Hz at this resolution",
                "Rates",
                rates(&modes, c.width, c.height)
            );
        }
        None => println!("  {:<12} ?", "Mode"),
    }
    let mut sizes: Vec<(u32, u32)> = modes.iter().map(|x| (x.width, x.height)).collect();
    sizes.dedup();
    println!(
        "  {:<12} {} modes, {} resolutions",
        "Listed",
        modes.len(),
        sizes.len()
    );
    if all_modes {
        for (w, h) in &sizes {
            println!("      {w} × {h}: {} Hz", rates(&modes, *w, *h));
        }
    }
    println!(
        "  {:<12} {}",
        "HDR",
        match i.hdr {
            Some(true) => "on (colour enhancement is SDR only)",
            Some(false) => "off",
            None => "?",
        }
    );
    match backend.gamma_ramp(&i.gdi_name) {
        Ok(r) if color::is_identity(&r) => println!("  {:<12} neutral (identity)", "Gamma ramp"),
        Ok(r) => println!(
            "  {:<12} changed (up to {} of 65535 from neutral)",
            "Gamma ramp",
            color::distance_from_identity(&r)
        ),
        Err(e) => println!("  {:<12} error: {e}", "Gamma ramp"),
    }
    #[cfg(windows)]
    if i.gpu.contains("NVIDIA") {
        show_nvidia(&i.gdi_name);
    }
    if raw_edid && let Some(b) = &i.edid {
        println!("  EDID ({} bytes):", b.len());
        for row in b.chunks(16) {
            println!("    {}", om_hid::hex(row));
        }
    }
    println!();
}

/// Vibrance and hue from NVAPI (spike S6, read-only).
#[cfg(windows)]
fn show_nvidia(gdi_name: &str) {
    use om_display::nvapi::Nvapi;
    let nv = match Nvapi::load() {
        Ok(n) => n,
        Err(e) => return println!("  {:<12} NVAPI not available: {e}", "Vibrance"),
    };
    let d = match nv.display(gdi_name) {
        Ok(d) => d,
        Err(e) => return println!("  {:<12} no NVIDIA display handle: {e}", "Vibrance"),
    };
    match nv.vibrance(d) {
        Ok(v) => println!(
            "  {:<12} level {} (range {}..={}, default {}, {} getter)",
            "Vibrance",
            v.current,
            v.min,
            v.max,
            v.default.map_or("?".into(), |x| x.to_string()),
            if v.extended { "Ex" } else { "v1" }
        ),
        Err(e) => println!("  {:<12} error: {e}", "Vibrance"),
    }
    if let Ok(v) = nv.vibrance_v1(d) {
        println!(
            "  {:<12} v1 scale: level {} (range {}..={})",
            "", v.current, v.min, v.max
        );
    }
    match nv.hue(d) {
        Ok(h) => println!("  {:<12} {}° (default {}°)", "Hue", h.current, h.default),
        Err(e) => println!("  {:<12} error: {e}", "Hue"),
    }
}

/// `om displays MONITOR vibrance|hue VALUE` (NVIDIA): before, write, read back.
#[cfg(windows)]
fn set_color(monitor: &str, what: &str, value: &str) -> Result<(), String> {
    use om_display::nvapi::Nvapi;
    let mut backend = om_display::WinDisplays::new();
    let want = monitor.to_lowercase();
    let m = om_display::monitors(&mut backend)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|m| {
            m.info().name.to_lowercase().contains(&want)
                || m.info().key.as_str().to_lowercase().contains(&want)
        })
        .ok_or_else(|| format!("no active monitor matches `{monitor}` (see `om displays`)"))?;
    if !m.monitor.gpu.contains("NVIDIA") {
        return Err(format!("{} isn't on an NVIDIA GPU", m.info().name));
    }
    let v: i32 = value
        .trim_end_matches(['%', '°'])
        .parse()
        .map_err(|_| format!("`{value}` is not a number"))?;
    let nv = Nvapi::load().map_err(|e| format!("NVAPI: {e}"))?;
    let d = nv.display(&m.monitor.gdi_name).map_err(|e| e.to_string())?;
    let name = &m.info().name;
    match what {
        "vibrance" => {
            let before = nv.vibrance(d).map_err(|e| e.to_string())?;
            let after = nv.set_vibrance(d, v).map_err(|e| e.to_string())?;
            println!(
                "{name}: vibrance {} -> {} (read back from the driver)",
                before.current, after.current
            );
            if after.current != v {
                return Err(format!(
                    "the driver reports {} instead of {v}",
                    after.current
                ));
            }
        }
        "vibrance-v1" => {
            let before = nv.vibrance_v1(d).map_err(|e| e.to_string())?;
            let after = nv.set_vibrance_v1(d, v).map_err(|e| e.to_string())?;
            println!(
                "{name}: vibrance (v1 scale) {} -> {} (read back from the driver)",
                before.current, after.current
            );
        }
        "hue" => {
            let deg = u32::try_from(v).map_err(|_| format!("hue {v} is negative"))?;
            let before = nv.hue(d).map_err(|e| e.to_string())?;
            let after = nv.set_hue(d, deg).map_err(|e| e.to_string())?;
            println!(
                "{name}: hue {}° -> {}° (read back from the driver)",
                before.current, after.current
            );
            if after.current != deg {
                return Err(format!(
                    "the driver reports {}° instead of {deg}°",
                    after.current
                ));
            }
        }
        other => return Err(format!("`{other}`: use vibrance or hue")),
    }
    Ok(())
}

#[cfg(not(windows))]
fn set_color(_: &str, _: &str, _: &str) -> Result<(), String> {
    Err("vibrance and hue need Windows and an NVIDIA GPU".into())
}

/// `om displays MONITOR desktop WxH [SCALING]` and `om displays restore`.
#[cfg(windows)]
mod desktop {
    use om_core::{Desktop, Device};
    use om_display::DisplayBackend;

    pub fn restore() -> Result<(), String> {
        om_display::WinDisplays::new()
            .restore_layout()
            .map_err(|e| e.to_string())?;
        println!("every monitor is back to Windows' saved layout");
        Ok(())
    }

    pub fn set(args: &[String]) -> Result<(), String> {
        let usage = "usage: om displays MONITOR desktop WxH [aspect|fullscreen|none]";
        let (Some(monitor), Some(size)) = (args.first(), args.get(2)) else {
            return Err(usage.into());
        };
        let text = args[2..].join(" ");
        let d = Desktop::parse(&text).ok_or_else(|| format!("`{size}`: {usage}"))?;
        let mut backend = om_display::WinDisplays::new();
        let want = monitor.to_lowercase();
        let m = om_display::monitors(&mut backend)
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|m| {
                m.info().name.to_lowercase().contains(&want)
                    || m.info().key.as_str().to_lowercase().contains(&want)
            })
            .ok_or_else(|| format!("no active monitor matches `{monitor}` (see `om displays`)"))?;
        if !d.listed_in(&m.monitor.modes) {
            return Err(format!(
                "{} doesn't list {} × {} (see `om displays --modes`)",
                m.info().name,
                d.width,
                d.height
            ));
        }
        backend
            .set_desktops(&[(m.monitor.gdi_name.clone(), d)])
            .map_err(|e| e.to_string())?;
        println!(
            "{}: desktop {d} (temporary: `om displays restore` or a reboot undoes it)",
            m.info().name
        );
        Ok(())
    }
}
