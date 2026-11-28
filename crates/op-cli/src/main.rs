//! `op`: developer CLI for open-peripherals.
//!
//! - `op probe [--all]` lists HID interfaces.
//! - `op sniff <path | #row>` hex-dumps input reports until Ctrl+C.
//! - `op desc <path | #row>` lists the report ids and lengths an interface declares.
//! - `op read` prints every supported device with its battery and state.

use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use op_hid::{HidBackend, HidInfo, Transport, hex};

const USAGE: &str = "\
op: open-peripherals developer CLI

USAGE:
    op probe [--all]          List HID interfaces (vendors we care about first;
                              --all also shows system mice/keyboards etc.)
    op sniff <path | #N | VVVV:PPPP>
                              Hex-dump input reports until Ctrl+C, from one
                              interface (#N = row in `op probe`) or from every
                              collection of a device (VID:PID, e.g. 03F0:06BE).| #N>      Hex-dump input reports from one interface until Ctrl+C.
                              #N is the row number printed by `op probe --all`.
    op read                   Every supported device with battery, charging and
                              connection state.
    op desc <path | #N>       Show the report ids, directions and lengths the
                              interface declares (from its report descriptor).
    op help                   Show this text.
";

/// Vendors whose interfaces are shown by default.
const KNOWN_VENDORS: &[(u16, &str)] = &[
    (0x046D, "Logitech"),
    (0x03F0, "HyperX/HP"),
    (0x0951, "HyperX"),
];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("probe") => probe(args.iter().skip(1).any(|a| a == "--all" || a == "-a")),
        Some("sniff") => match args.get(1) {
            Some(target) => sniff(target),
            None => Err("sniff needs a path or #row (see `op probe --all`)".into()),
        },
        Some("read") => read(),
        Some("desc") => match args.get(1) {
            Some(target) => desc(target),
            None => Err("desc needs a path or #row (see `op probe`)".into()),
        },
        None | Some("help" | "-h" | "--help") => {
            print!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(format!("unknown command `{other}`\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn enumerate() -> Result<Vec<HidInfo>, String> {
    let mut hid = HidBackend::new().map_err(|e| e.to_string())?;
    hid.enumerate().map_err(|e| e.to_string())
}

fn vendor_name(vid: u16) -> Option<&'static str> {
    KNOWN_VENDORS
        .iter()
        .find(|(v, _)| *v == vid)
        .map(|(_, n)| *n)
}

fn probe(all: bool) -> Result<(), String> {
    let list = enumerate()?;
    let shown: Vec<(usize, &HidInfo)> = list
        .iter()
        .enumerate()
        .filter(|(_, i)| all || vendor_name(i.vid).is_some())
        .collect();

    println!(
        "{:>3}  {:<4} {:<4}  {:<4}:{:<4}  {:>3} {:>3}  {:>2}  {:<28} {:<14} PATH",
        "#", "VID", "PID", "PAGE", "USE", "IN", "OUT", "IF", "PRODUCT", "SERIAL"
    );
    for (row, i) in &shown {
        let product = i.product.as_deref().unwrap_or("-");
        println!(
            "{:>3}  {:04X} {:04X}  {:04X}:{:04X}  {:>3} {:>3}  {:>2}  {:<28} {:<14} {}",
            row,
            i.vid,
            i.pid,
            i.usage_page,
            i.usage,
            i.in_len,
            i.out_len,
            i.interface,
            truncate(product, 28),
            truncate(i.serial.as_deref().unwrap_or("-"), 14),
            i.path
        );
    }
    println!(
        "\n{} of {} interfaces shown{}.",
        shown.len(),
        list.len(),
        if all {
            ""
        } else {
            " (Logitech/HyperX only; --all for everything)"
        }
    );
    Ok(())
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        let mut t: String = s.chars().take(max - 1).collect();
        t.push('…');
        t
    }
}

fn resolve(target: &str, list: &[HidInfo]) -> Result<HidInfo, String> {
    if let Some(n) = target.strip_prefix('#') {
        let n: usize = n
            .parse()
            .map_err(|_| format!("`{target}` is not a row number"))?;
        return list
            .get(n)
            .cloned()
            .ok_or_else(|| format!("no row {n}; `op probe --all` lists {} rows", list.len()));
    }
    list.iter()
        .find(|i| i.path.eq_ignore_ascii_case(target))
        .cloned()
        .ok_or_else(|| format!("no HID interface with path `{target}`"))
}

fn read() -> Result<(), String> {
    use op_core::{Connection, DeviceKind, Error, Support};
    use op_devices::{charge_word, connection_word, driver_for, find_sibling};

    let mut hid = HidBackend::new().map_err(|e| e.to_string())?;
    let list = hid.enumerate().map_err(|e| e.to_string())?;
    let hid = hid;

    println!(
        "{:<30} {:<8} {:<10} {:>5}  {:<15} {:<14} {:<9} KEY",
        "DEVICE", "KIND", "LINK", "BATT", "CHARGING", "SOURCE", "SUPPORT"
    );
    let mut count = 0;
    for info in &list {
        let Some(driver) = driver_for(info) else {
            continue;
        };
        let t = match hid.open(info) {
            Ok(t) => t,
            Err(e) => {
                println!(
                    "{:04X}:{:04X} ({}): open failed: {e}",
                    info.vid,
                    info.pid,
                    driver.name()
                );
                continue;
            }
        };
        let mut siblings = |page: u16, usage: u16| -> Option<Box<dyn Transport>> {
            let s = find_sibling(&list, info, page, usage)?;
            hid.open(s).ok().map(|t| Box::new(t) as Box<dyn Transport>)
        };
        let started = Instant::now();
        let mut ep = match driver.open(Box::new(t), &mut siblings) {
            Ok(ep) => ep,
            Err(e) => {
                println!("{:04X}:{:04X} ({}): {e}", info.vid, info.pid, driver.name());
                continue;
            }
        };
        for d in ep.devices() {
            count += 1;
            let info = d.info().clone();
            let (batt, charge, source) = match d.battery().map(|b| b.read()) {
                Some(Ok(r)) => (
                    format!("{}{}%", if r.approximate { "~" } else { "" }, r.percent),
                    charge_word(r.charge).to_owned(),
                    match r.millivolts {
                        Some(mv) => format!("{} {mv}mV", r.source),
                        None => r.source.to_owned(),
                    },
                ),
                Some(Err(Error::Asleep)) => ("-".into(), "-".into(), "asleep/off".into()),
                Some(Err(e)) => ("?".into(), "-".into(), format!("error: {e}")),
                None if d.connection() == Connection::Asleep => {
                    ("-".into(), "-".into(), "asleep/off".into())
                }
                None => ("-".into(), "-".into(), "not supported yet".into()),
            };
            // After the read, so it reflects what the device just said. A device
            // that claims "connected" but has no battery query is really unknown.
            let link = if d.battery().is_none() && d.connection() == Connection::Connected {
                "unknown"
            } else {
                connection_word(d.connection())
            };
            let kind = match info.kind {
                DeviceKind::Mouse => "mouse",
                DeviceKind::Keyboard => "keyboard",
                DeviceKind::Headset => "headset",
                DeviceKind::Receiver => "receiver",
                _ => "other",
            };
            let support = match info.support {
                Support::Verified => "verified",
                Support::Untested => "untested",
                Support::ReadOnly => "read-only",
            };
            println!(
                "{:<30} {:<8} {:<10} {:>5}  {:<15} {:<14} {:<9} {}",
                truncate(&info.name, 30),
                kind,
                link,
                batt,
                charge,
                source,
                support,
                info.key
            );
        }
        let _ = ep.pending();
        eprintln!(
            "    ({} on {:04X}:{:04X} {:04X}:{:04X}, {} ms)",
            driver.name(),
            info.vid,
            info.pid,
            info.usage_page,
            info.usage,
            started.elapsed().as_millis()
        );
    }
    if count == 0 {
        println!("(no supported devices found; `op probe` lists what is plugged in)");
    }
    Ok(())
}

fn desc(target: &str) -> Result<(), String> {
    use op_hid::descriptor::{ReportKind, reports};

    let mut hid = HidBackend::new().map_err(|e| e.to_string())?;
    let list = hid.enumerate().map_err(|e| e.to_string())?;
    let info = resolve(target, &list)?;
    let dev = hid.open(&info).map_err(|e| format!("open failed: {e}"))?;
    let raw = dev.report_descriptor().map_err(|e| e.to_string())?;

    println!(
        "{:04X}:{:04X} page {:04X} usage {:04X} ({}), caps in={} out={}",
        info.vid,
        info.pid,
        info.usage_page,
        info.usage,
        info.product.as_deref().unwrap_or("?"),
        info.in_len,
        info.out_len
    );
    println!("descriptor ({} bytes): {}\n", raw.len(), hex(&raw));
    println!("{:<8} {:>4} {:>8}  PAGE", "KIND", "ID", "BYTES");
    for r in reports(&raw) {
        let kind = match r.kind {
            ReportKind::Input => "input",
            ReportKind::Output => "output",
            ReportKind::Feature => "feature",
        };
        // Bytes on the wire include the report-id byte (or a 0x00 placeholder).
        println!(
            "{kind:<8} 0x{:02X} {:>8}  {:04X}",
            r.id,
            r.len + 1,
            r.usage_page
        );
    }
    Ok(())
}

/// `VVVV:PPPP` → every collection of that device; otherwise one path or `#row`.
fn sniff_targets(target: &str, list: &[HidInfo]) -> Result<Vec<HidInfo>, String> {
    if let Some((v, p)) = target.split_once(':')
        && v.len() == 4
        && p.len() == 4
        && let (Ok(vid), Ok(pid)) = (u16::from_str_radix(v, 16), u16::from_str_radix(p, 16))
    {
        let all: Vec<HidInfo> = list
            .iter()
            .filter(|i| i.vid == vid && i.pid == pid)
            .cloned()
            .collect();
        if all.is_empty() {
            return Err(format!("no HID interface with VID:PID {target}"));
        }
        return Ok(all);
    }
    Ok(vec![resolve(target, list)?])
}

fn sniff(target: &str) -> Result<(), String> {
    let mut hid = HidBackend::new().map_err(|e| e.to_string())?;
    let list = hid.enumerate().map_err(|e| e.to_string())?;
    let targets = sniff_targets(target, &list)?;

    let mut devs = Vec::new();
    for info in targets {
        match hid.open(&info) {
            Ok(d) => {
                eprintln!(
                    "sniffing {:04X}:{:04X} {:04X}:{:04X} ({})",
                    info.vid,
                    info.pid,
                    info.usage_page,
                    info.usage,
                    info.product.as_deref().unwrap_or("?")
                );
                devs.push((info, d));
            }
            Err(e) => eprintln!(
                "skipping {:04X}:{:04X} {:04X}:{:04X}: {e}",
                info.vid, info.pid, info.usage_page, info.usage
            ),
        }
    }
    if devs.is_empty() {
        return Err("could not open any interface".into());
    }

    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = Arc::clone(&stop);
        ctrlc::set_handler(move || stop.store(true, Ordering::SeqCst))
            .map_err(|e| e.to_string())?;
    }
    eprintln!("Ctrl+C to stop");

    // One open handle per collection, polled round-robin on this thread.
    let slice = Duration::from_millis(if devs.len() == 1 { 250 } else { 5 });
    let start = Instant::now();
    let mut buf = vec![0u8; 1024];
    let mut count = 0u64;
    while !stop.load(Ordering::SeqCst) {
        for (info, dev) in &mut devs {
            match dev.read_timeout(&mut buf, slice) {
                Ok(0) => {}
                Ok(n) => {
                    count += 1;
                    println!(
                        "{:>10.3}  {:04X}:{:04X}  [{n:>2}]  {}",
                        start.elapsed().as_secs_f64(),
                        info.usage_page,
                        info.usage,
                        hex(&buf[..n])
                    );
                }
                Err(e) => return Err(format!("read failed on {:04X}: {e}", info.usage_page)),
            }
        }
    }
    eprintln!("stopped, {count} reports");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<HidInfo> {
        vec![
            HidInfo {
                path: r"\\?\hid#a".into(),
                ..Default::default()
            },
            HidInfo {
                path: r"\\?\hid#b".into(),
                ..Default::default()
            },
        ]
    }

    #[test]
    fn resolve_by_row_and_path() {
        assert_eq!(resolve("#1", &list()).unwrap().path, r"\\?\hid#b");
        assert_eq!(resolve(r"\\?\HID#A", &list()).unwrap().path, r"\\?\hid#a");
        assert!(resolve("#9", &list()).is_err());
        assert!(resolve("#x", &list()).is_err());
        assert!(resolve("nope", &list()).is_err());
    }

    #[test]
    fn sniff_targets_by_vid_pid() {
        let mut l = list();
        l[0].vid = 0x03F0;
        l[0].pid = 0x06BE;
        assert_eq!(sniff_targets("03F0:06BE", &l).unwrap().len(), 1);
        assert_eq!(sniff_targets("03f0:06be", &l).unwrap()[0].path, l[0].path);
        assert!(sniff_targets("046D:C54D", &l).is_err());
        assert_eq!(sniff_targets("#1", &l).unwrap()[0].path, l[1].path);
    }

    #[test]
    fn truncate_long_names() {
        assert_eq!(truncate("short", 10), "short");
        assert_eq!(truncate("abcdefghijk", 5), "abcd…");
    }
}
