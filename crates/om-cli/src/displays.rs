//! `om displays`: every active monitor with its key, GPU, current mode, the
//! modes the driver lists and whether its gamma ramp is neutral. Read-only.

use om_core::{Device, Mode};
use om_display::{DisplayBackend, Monitor};
use om_protocols::color;

pub const USAGE: &str = "\
om displays [--modes] [--edid]
                              List the monitors (read-only): key, GPU, current
                              mode, gamma ramp. --modes lists every mode the
                              driver offers; --edid prints the raw EDID.
";

pub fn run(args: &[String]) -> Result<(), String> {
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
    match backend.gamma_ramp(&i.gdi_name) {
        Ok(r) if color::is_identity(&r) => println!("  {:<12} neutral (identity)", "Gamma ramp"),
        Ok(r) => println!(
            "  {:<12} changed (up to {} of 65535 from neutral)",
            "Gamma ramp",
            color::distance_from_identity(&r)
        ),
        Err(e) => println!("  {:<12} error: {e}", "Gamma ramp"),
    }
    if raw_edid && let Some(b) = &i.edid {
        println!("  EDID ({} bytes):", b.len());
        for row in b.chunks(16) {
            println!("    {}", om_hid::hex(row));
        }
    }
    println!();
}
