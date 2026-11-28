//! `op`: developer CLI for open-peripherals.
//!
//! - `op probe [--all]` lists HID interfaces.
//! - `op sniff <path | #row>` hex-dumps input reports until Ctrl+C.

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
    op sniff <path | #N>      Hex-dump input reports from one interface until Ctrl+C.
                              #N is the row number printed by `op probe --all`.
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

fn sniff(target: &str) -> Result<(), String> {
    let mut hid = HidBackend::new().map_err(|e| e.to_string())?;
    let list = hid.enumerate().map_err(|e| e.to_string())?;
    let info = resolve(target, &list)?;
    let mut dev = hid.open(&info).map_err(|e| format!("open failed: {e}"))?;

    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = Arc::clone(&stop);
        ctrlc::set_handler(move || stop.store(true, Ordering::SeqCst))
            .map_err(|e| e.to_string())?;
    }

    eprintln!(
        "sniffing {:04X}:{:04X} page {:04X} usage {:04X} ({}), Ctrl+C to stop",
        info.vid,
        info.pid,
        info.usage_page,
        info.usage,
        info.product.as_deref().unwrap_or("?")
    );
    let start = Instant::now();
    let mut buf = vec![0u8; usize::from(info.in_len.max(64))];
    let mut count = 0u64;
    while !stop.load(Ordering::SeqCst) {
        match dev.read_timeout(&mut buf, Duration::from_millis(250)) {
            Ok(0) => {}
            Ok(n) => {
                count += 1;
                println!(
                    "{:>10.3}  [{n:>2}]  {}",
                    start.elapsed().as_secs_f64(),
                    hex(&buf[..n])
                );
            }
            Err(e) => return Err(format!("read failed: {e}")),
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
    fn truncate_long_names() {
        assert_eq!(truncate("short", 10), "short");
        assert_eq!(truncate("abcdefghijk", 5), "abcd…");
    }
}
