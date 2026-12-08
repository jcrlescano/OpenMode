//! `om`: developer CLI for OpenMode.
//!
//! - `om probe [--all]` lists HID interfaces.
//! - `om sniff <path | #row>` hex-dumps input reports until Ctrl+C.
//! - `om desc <path | #row>` lists the report ids and lengths an interface declares.
//! - `om read` prints every supported device with its battery and state.
//! - `om get [device]` prints DPI and every setting (read-only).
//! - `om set <device> <setting> <value>` changes DPI or a setting, then reads it back.
//! - `om ipc [refresh]` talks to the running app through its pipes (test client).
//! - `om watch` runs the engine and prints every change until Ctrl+C.
//! - `om spy …` checks HID++ 0x8110 MouseButtonSpy (docs/protocols/logitech-hidpp.md).
//! - `om buttons …` lists and remaps mouse buttons (docs/protocols/logitech-hidpp.md).

mod buttons;
mod displays;
mod lighting;
mod onboard;
mod run;
mod spy;

use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use om_hid::{HidBackend, HidInfo, Transport, hex};

const USAGE: &str = "\
om: OpenMode developer CLI

USAGE:
    om probe [--all]          List HID interfaces (vendors we care about first;
                              --all also shows system mice/keyboards etc.)
    om sniff <path | #N | VVVV:PPPP>
                              Hex-dump input reports until Ctrl+C, from one
                              interface (#N = row in `om probe`) or from every
                              collection of a device (VID:PID, e.g. 03F0:06BE).
    om read                   Every supported device with battery, charging and
                              connection state.
    om features               List the HID++ feature table of every Logitech
                              device (read-only).
    om get [DEVICE]           DPI (with the sensor range) and every setting of each
                              device, or of those whose name or key contains DEVICE.
    om set DEVICE SETTING VALUE
                              Change a setting and read it back. SETTING is dpi,
                              report_rate (Hz) or host_mode (on/off), or any id
                              that `om get` lists. Example: om set \"PRO X\" dpi 800
    om ipc [refresh]          Connect to the running app's pipes and print every
                              snapshot (or ask it to refresh). Test client for the
                              control-window IPC.
    om watch                  Run the engine (hotplug, pushes, polling) and print
                              every change until Ctrl+C.
    om help                   Show this text.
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
            None => Err("sniff needs a path or #row (see `om probe --all`)".into()),
        },
        Some("read") => read(),
        Some("get") => get(args.get(1).map(String::as_str)),
        Some("set") => match (args.get(1), args.get(2), args.get(3)) {
            (Some(d), Some(id), Some(v)) => set(d, id, v),
            _ => Err("usage: om set DEVICE SETTING VALUE (e.g. om set \"PRO X\" dpi 800)".into()),
        },
        Some("watch") => watch(),
        Some("ipc") => ipc(args.get(1).map(String::as_str)),
        Some("features") => features(),
        Some("spy") => spy::run(&args[1..]),
        Some("buttons") => buttons::run(&args[1..]),
        Some("lighting") => lighting::run(&args[1..]),
        Some("displays") => displays::run(&args[1..]),
        Some("run") => run::run(&args[1..]),
        Some("onboard") => onboard::run(&args[1..]),
        Some("desc") => match args.get(1) {
            Some(target) => desc(target),
            None => Err("desc needs a path or #row (see `om probe`)".into()),
        },
        None | Some("help" | "-h" | "--help") => {
            print!(
                "{USAGE}{}{}{}{}{}{}",
                buttons::USAGE,
                displays::USAGE,
                run::USAGE,
                lighting::USAGE,
                onboard::USAGE,
                spy::USAGE
            );
            Ok(())
        }
        Some(other) => Err(format!(
            "unknown command `{other}`\n\n{USAGE}{}",
            spy::USAGE
        )),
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
            .ok_or_else(|| format!("no row {n}; `om probe --all` lists {} rows", list.len()));
    }
    list.iter()
        .find(|i| i.path.eq_ignore_ascii_case(target))
        .cloned()
        .ok_or_else(|| format!("no HID interface with path `{target}`"))
}

fn read() -> Result<(), String> {
    use om_core::{Connection, DeviceKind, Error, Support};
    use om_devices::{charge_word, connection_word, driver_for, find_sibling};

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
                DeviceKind::Monitor => "monitor",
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
        println!("(no supported devices found; `om probe` lists what is plugged in)");
    }
    Ok(())
}

/// Opens every supported endpoint (with sibling collections), for commands
/// that talk to devices directly instead of through the engine.
fn open_endpoints() -> Result<Vec<Box<dyn om_devices::Endpoint>>, String> {
    use om_devices::{driver_for, find_sibling};
    let mut hid = HidBackend::new().map_err(|e| e.to_string())?;
    let list = hid.enumerate().map_err(|e| e.to_string())?;
    let hid = hid;
    let mut out = Vec::new();
    for info in &list {
        let Some(driver) = driver_for(info) else {
            continue;
        };
        let Ok(t) = hid.open(info) else { continue };
        let mut siblings = |page: u16, usage: u16| -> Option<Box<dyn Transport>> {
            let s = find_sibling(&list, info, page, usage)?;
            hid.open(s).ok().map(|t| Box::new(t) as Box<dyn Transport>)
        };
        match driver.open(Box::new(t), &mut siblings) {
            Ok(ep) => out.push(ep),
            Err(e) => eprintln!("{:04X}:{:04X} ({}): {e}", info.vid, info.pid, driver.name()),
        }
    }
    Ok(out)
}

fn get(filter: Option<&str>) -> Result<(), String> {
    use om_core::SettingKind;
    let wanted = |name: &str, key: &str| {
        filter.is_none_or(|f| {
            let f = f.to_lowercase();
            name.to_lowercase().contains(&f) || key.to_lowercase().contains(&f)
        })
    };
    let mut shown = 0;
    for mut ep in open_endpoints()? {
        for d in ep.devices() {
            let info = d.info().clone();
            if !wanted(&info.name, info.key.as_str()) {
                continue;
            }
            shown += 1;
            println!("{}  ({})", info.name, info.key);
            match d.dpi() {
                Some(dpi) => {
                    let caps = dpi.caps();
                    let steps: Vec<String> = caps
                        .ranges
                        .iter()
                        .map(|r| {
                            if r.step == 0 {
                                r.min.to_string()
                            } else {
                                format!("{}–{}/{}", r.min, r.max, r.step)
                            }
                        })
                        .collect();
                    match dpi.get() {
                        Ok(s) => {
                            let c = s.current().unwrap_or(om_core::DpiStage::uniform(0));
                            let xy = if c.x == c.y {
                                format!("{}", c.x)
                            } else {
                                format!("{} × {}", c.x, c.y)
                            };
                            println!("  {:<44} {xy}", "DPI");
                        }
                        Err(e) => println!("  {:<44} error: {e}", "DPI"),
                    }
                    println!(
                        "  {:<44} {}–{} ({} ranges: {})",
                        "DPI range",
                        caps.min(),
                        caps.max(),
                        caps.ranges.len(),
                        steps.join(", ")
                    );
                }
                None => println!("  {:<44} -", "DPI"),
            }
            if let Some(s) = d.settings() {
                let descs = s.describe().to_vec();
                for desc in descs {
                    let value = match s.get(desc.id) {
                        Err(_) if desc.write_only => "(write-only)".to_owned(),
                        Ok(v) => show_setting(&desc, v),
                        Err(e) => format!("error: {e}"),
                    };
                    let choices = match desc.kind {
                        SettingKind::Choice(c) | SettingKind::Color { presets: c } => format!(
                            "   [{}]",
                            c.iter().map(|(_, l)| *l).collect::<Vec<_>>().join(", ")
                        ),
                        _ => String::new(),
                    };
                    println!(
                        "  {:<44} {value}{choices}",
                        format!("{} ({})", desc.label, desc.id)
                    );
                }
            }
            println!();
        }
    }
    if shown == 0 {
        println!("(no matching device; `om read` lists them)");
    }
    Ok(())
}

const ONBOARD_HELP: &str = "\
The mouse is in onboard mode: it applies the DPI and polling rate stored in
its own memory, so it ignores changes sent from here.

Switch it to host mode first:
    om set DEVICE host_mode on

In host mode the mouse ignores its stored profile until you switch back
(om set DEVICE host_mode off), which brings the stored values back.";

const HOST_MODE_WARNING: &str = "\
Host mode: the mouse stops applying the profile stored in its memory (DPI,
polling rate) and uses what this app sends instead. Nothing in the mouse's
memory is changed; `host_mode off` brings the stored settings back. The mouse
may return to onboard mode by itself when it is switched off and on.";

fn parse_bool(v: &str) -> Result<bool, String> {
    match v.to_ascii_lowercase().as_str() {
        "on" | "true" | "1" | "yes" => Ok(true),
        "off" | "false" | "0" | "no" => Ok(false),
        _ => Err(format!("`{v}` is not on/off")),
    }
}

/// A setting value for people: on/off, a choice's label, a colour as its
/// preset name or `#RRGGBB`, or the number.
fn show_setting(desc: &om_core::SettingDesc, v: om_core::Value) -> String {
    use om_core::{SettingKind, Value};
    match (v, desc.kind) {
        (Value::Bool(b), _) => if b { "on" } else { "off" }.to_owned(),
        (Value::Int(i), SettingKind::Choice(c)) => c
            .iter()
            .find(|(k, _)| *k == i)
            .map_or(i.to_string(), |(_, l)| (*l).to_owned()),
        (Value::Int(i), SettingKind::Color { presets }) => presets
            .iter()
            .find(|(k, _)| *k == i)
            .map_or(format!("#{i:06X}"), |(_, l)| format!("{l} (#{i:06X})")),
        (Value::Int(i), _) => i.to_string(),
    }
}

/// A value for `desc` from the command line: on/off for a toggle, a
/// choice's label (any case) or number, a colour's preset name or
/// `#RRGGBB`, or a number.
fn parse_setting(desc: &om_core::SettingDesc, v: &str) -> Result<om_core::Value, String> {
    use om_core::{SettingKind, Value};
    let by_label = |list: &[(i32, &str)]| {
        list.iter()
            .find(|(_, l)| l.eq_ignore_ascii_case(v.trim()))
            .map(|(k, _)| Value::Int(*k))
    };
    match desc.kind {
        SettingKind::Toggle => Ok(Value::Bool(parse_bool(v)?)),
        SettingKind::Choice(c) => by_label(c).map_or_else(|| parse_int(v).map(Value::Int), Ok),
        SettingKind::Color { presets } => by_label(presets)
            .or_else(|| om_core::Rgb::parse(v.trim()).map(|c| Value::Int(c.to_int())))
            .ok_or_else(|| {
                let names: Vec<_> = presets.iter().map(|(_, l)| *l).collect();
                format!(
                    "`{v}` is not a colour: use #RRGGBB or one of {}",
                    names.join(", ")
                )
            }),
        _ => Ok(Value::Int(parse_int(v)?)),
    }
}

fn parse_int(v: &str) -> Result<i32, String> {
    let t = v.to_ascii_lowercase();
    let t = t.trim_end_matches("hz").trim_end_matches("dpi").trim();
    t.parse().map_err(|_| format!("`{v}` is not a number"))
}

/// `800` or `800x1600`.
fn parse_dpi(v: &str) -> Result<(u32, u32), String> {
    let lower = v.to_ascii_lowercase();
    let mut parts = lower.split(['x', '×']);
    let x = parts.next().unwrap_or("");
    let x: u32 = x
        .trim()
        .parse()
        .map_err(|_| format!("`{v}` is not a DPI value"))?;
    let y = match parts.next() {
        Some(y) => y
            .trim()
            .parse()
            .map_err(|_| format!("`{v}` is not a DPI value"))?,
        None => x,
    };
    Ok((x, y))
}

fn host_mode(d: &mut dyn om_core::Device) -> Option<bool> {
    let s = d.settings()?;
    s.find(om_core::ids::HOST_MODE)?;
    match s.get(om_core::ids::HOST_MODE) {
        Ok(om_core::Value::Bool(b)) => Some(b),
        _ => None,
    }
}

/// The one device whose name or key contains `device`: (endpoint, device) indexes.
fn find_one(
    eps: &mut [Box<dyn om_devices::Endpoint>],
    device: &str,
) -> Result<(usize, usize), String> {
    let needle = device.to_lowercase();
    let mut found: Vec<(usize, usize, String)> = Vec::new();
    for (ei, ep) in eps.iter_mut().enumerate() {
        for (di, d) in ep.devices().into_iter().enumerate() {
            let i = d.info();
            if i.name.to_lowercase().contains(&needle)
                || i.key.as_str().to_lowercase().contains(&needle)
            {
                found.push((ei, di, i.name.clone()));
            }
        }
    }
    match &found[..] {
        [(e, d, _)] => Ok((*e, *d)),
        [] => Err(format!(
            "no device matches `{device}` (`om read` lists them)"
        )),
        many => {
            let names: Vec<_> = many.iter().map(|(_, _, n)| n.as_str()).collect();
            Err(format!(
                "`{device}` matches several devices: {}",
                names.join(", ")
            ))
        }
    }
}

fn set(device: &str, id: &str, value: &str) -> Result<(), String> {
    use om_core::{DpiStage, DpiState, Value};

    let mut eps = open_endpoints()?;
    let (ei, di) = find_one(&mut eps, device)?;
    let mut devs = eps[ei].devices();
    let d = &mut devs[di];
    let name = d.info().name.clone();

    match id {
        "dpi" => {
            if host_mode(*d) == Some(false) {
                return Err(ONBOARD_HELP.replace("DEVICE", &format!("\"{device}\"")));
            }
            let (x, y) = parse_dpi(value)?;
            let dpi = d
                .dpi()
                .ok_or_else(|| format!("{name} has no DPI control"))?;
            let caps = dpi.caps();
            for v in [x, y] {
                if caps.validate(v).is_err() {
                    return Err(format!(
                        "{v} DPI is not a value this sensor supports ({}–{}); nearest: {}",
                        caps.min(),
                        caps.max(),
                        caps.nearest(v)
                    ));
                }
            }
            let before = dpi.get().ok().and_then(|s| s.current());
            dpi.set(&DpiState {
                stages: vec![DpiStage { x, y }],
                active: 0,
            })
            .map_err(|e| format!("DPI write failed: {e}"))?;
            let after = dpi.get().map_err(|e| e.to_string())?.current();
            let show = |s: Option<DpiStage>| match s {
                Some(s) if s.x == s.y => s.x.to_string(),
                Some(s) => format!("{}x{}", s.x, s.y),
                None => "?".into(),
            };
            println!(
                "{name}: DPI {} -> {} (read back from the mouse)",
                show(before),
                show(after)
            );
            Ok(())
        }
        _ => {
            let s = d
                .settings()
                .ok_or_else(|| format!("{name} has no settings"))?;
            let alias = match id {
                "rate" | "polling_rate" | "polling" => "report_rate",
                other => other,
            };
            let desc = *s
                .describe()
                .iter()
                .find(|x| x.id.as_str() == alias)
                .ok_or_else(|| {
                    let ids: Vec<_> = s.describe().iter().map(|x| x.id.as_str()).collect();
                    format!(
                        "{name} has no setting `{id}` (it has: dpi, {})",
                        ids.join(", ")
                    )
                })?;
            let v = parse_setting(&desc, value)?;
            if desc.id == om_core::ids::REPORT_RATE
                && matches!(s.get(om_core::ids::HOST_MODE), Ok(Value::Bool(false)))
            {
                return Err(ONBOARD_HELP.replace("DEVICE", &format!("\"{device}\"")));
            }
            if desc.id == om_core::ids::HOST_MODE && v == Value::Bool(true) {
                eprintln!("{HOST_MODE_WARNING}\n");
            }
            let before = s.get(desc.id).ok();
            desc.validate(v).map_err(|e| e.to_string())?;
            s.set(desc.id, v)
                .map_err(|e| format!("write failed: {e}"))?;
            if desc.write_only {
                println!(
                    "{name}: {} set to {v:?} (sent; the device can't report it back)",
                    desc.label
                );
                return Ok(());
            }
            // Read back; a wireless rate change can take a moment to apply.
            let mut after = s.get(desc.id).map_err(|e| e.to_string())?;
            if after != v {
                std::thread::sleep(Duration::from_millis(500));
                after = s.get(desc.id).map_err(|e| e.to_string())?;
            }
            let show = |x: Option<Value>| x.map_or("?".into(), |v| show_setting(&desc, v));
            println!(
                "{name}: {} {} -> {} (read back from the device)",
                desc.label,
                show(before),
                show(Some(after))
            );
            if after != v {
                return Err(format!(
                    "the device reports {} instead of {}",
                    show(Some(after)),
                    show(Some(v))
                ));
            }
            Ok(())
        }
    }
}

/// Names for the HID++ features we know of (for `om features`).
fn hidpp_feature_name(id: u16) -> &'static str {
    match id {
        0x0000 => "IRoot",
        0x0001 => "IFeatureSet",
        0x0002 => "IFeatureInfo",
        0x0003 => "DeviceInfo",
        0x0005 => "DeviceNameType",
        0x0007 => "DeviceFriendlyName",
        0x0020 => "ConfigChange",
        0x00C2 => "DFUControl",
        0x00D0 => "DFU",
        0x1000 => "BatteryStatus",
        0x1001 => "BatteryVoltage",
        0x1004 => "UnifiedBattery",
        0x1802 => "DeviceReset",
        0x1803 => "GPIOAccess",
        0x1806 => "ConfigurableDeviceProperties",
        0x1811 => "?",
        0x1815 => "HostsInfo",
        0x18A1 => "?",
        0x1B04 => "ReprogControlsV4",
        0x1D4B => "WirelessDeviceStatus",
        0x1DF3 => "?",
        0x1E00 => "EnableHiddenFeatures",
        0x1E02 => "ManageDeactivatableFeatures",
        0x1EB0 => "TDE",
        0x1F20 => "ADCMeasurement",
        0x2201 => "AdjustableDpi",
        0x2202 => "ExtendedAdjustableDpi",
        0x2250 => "AnalysisMode",
        0x8060 => "ReportRate",
        0x8061 => "ExtendedReportRate",
        0x8070 => "ColorLedEffects",
        0x8071 => "RgbEffects",
        0x8081 => "PerKeyLighting",
        0x8090 => "ModeStatus",
        0x80A4 => "AxisResponseCurve",
        0x8100 => "OnboardProfiles",
        0x8110 => "MouseButtonSpy",
        0x8111 => "LatencyMonitoring",
        _ => "?",
    }
}

fn features() -> Result<(), String> {
    use om_devices::{find_sibling, logitech::HidppEndpoint};

    let mut hid = HidBackend::new().map_err(|e| e.to_string())?;
    let list = hid.enumerate().map_err(|e| e.to_string())?;
    for info in list.iter().filter(|i| i.is(0x046D, 0xFF00, 0x0002)) {
        let t = hid.open(info).map_err(|e| e.to_string())?;
        let short = find_sibling(&list, info, 0xFF00, 0x0001)
            .and_then(|s| hid.open(s).ok())
            .map(|t| Box::new(t) as Box<dyn Transport>);
        let mut ep = HidppEndpoint::open(Box::new(t), short).map_err(|e| e.to_string())?;
        for d in ep.hidpp_devices_mut() {
            let (maj, min) = d.protocol();
            println!(
                "{} (index 0x{:02X}, HID++ {maj}.{min}) on {:04X}:{:04X}",
                om_core::Device::info(d).name,
                d.index(),
                info.vid,
                info.pid
            );
            match d.list_features() {
                Ok(fs) => {
                    println!(
                        "  {:<5} {:<6} {:<5} {:<3} NAME",
                        "INDEX", "ID", "FLAGS", "VER"
                    );
                    for (i, id, flags, ver) in fs {
                        println!(
                            "  0x{i:02X}  0x{id:04X} 0x{flags:02X}  {ver:<3} {}",
                            hidpp_feature_name(id)
                        );
                    }
                }
                Err(e) => println!("  feature table unavailable: {e}"),
            }
        }
    }
    Ok(())
}

/// Test client for the app's IPC pipes (what the control window uses).
fn ipc(cmd: Option<&str>) -> Result<(), String> {
    use om_engine::ipc::pipe::{Commands, Events};
    use om_engine::ipc::{Event, Request};

    let not_running =
        |e: std::io::Error| format!("can't reach the app ({e}); is OpenMode.exe running?");
    if cmd == Some("refresh") {
        let mut c = Commands::connect().map_err(not_running)?;
        let reply = c.request(&Request::Refresh).map_err(|e| e.to_string())?;
        println!("{reply:?}");
        return Ok(());
    }
    let mut ev = Events::connect().map_err(not_running)?;
    let start = Instant::now();
    while let Some(e) = ev.read_event().map_err(|e| e.to_string())? {
        let t = start.elapsed().as_secs_f64();
        match e {
            Event::Hello {
                protocol,
                app_version,
            } => {
                println!("{t:>8.3}s  hello: protocol {protocol}, app {app_version}")
            }
            Event::Snapshot {
                generation,
                devices,
                ..
            } => {
                println!(
                    "{t:>8.3}s  snapshot gen {generation}: {} devices",
                    devices.len()
                );
                for d in devices {
                    let batt = d
                        .battery
                        .as_ref()
                        .map_or("--".into(), |b| format!("{}%", b.percent));
                    let dpi = d
                        .dpi
                        .as_ref()
                        .map_or(String::new(), |x| format!("  dpi {}", x.x));
                    let settings: Vec<String> = d
                        .settings
                        .iter()
                        .map(|s| {
                            format!(
                                "{}={}",
                                s.id,
                                s.value.map_or("?".into(), |v| format!("{v:?}"))
                            )
                        })
                        .collect();
                    println!(
                        "            {:<28} {:<10} {batt:>4}{dpi}  {}",
                        d.name,
                        d.connection,
                        settings.join(" ")
                    );
                }
            }
        }
    }
    println!("the app closed the pipe");
    Ok(())
}

fn watch() -> Result<(), String> {
    use om_devices::{charge_word, connection_word};
    use om_engine::{Config, DeviceState, Engine, default_cache_path, default_config_path};

    let config = match default_config_path() {
        Some(p) => Config::load(&p).map_err(|e| e.to_string())?,
        None => Config::default(),
    };
    eprintln!(
        "engine running (poll every {} s); unplug, replug or charge a device to see events. Ctrl+C to stop.",
        config.poll_interval().as_secs()
    );
    let engine = Engine::start(config, default_cache_path());
    let snapshots = engine.subscribe();

    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = Arc::clone(&stop);
        ctrlc::set_handler(move || stop.store(true, Ordering::SeqCst))
            .map_err(|e| e.to_string())?;
    }

    let describe = |d: &DeviceState| {
        let batt = match d.battery {
            Some(r) => format!(
                "{}% {}{}",
                r.percent,
                charge_word(r.charge),
                r.millivolts
                    .map(|mv| format!(" {mv}mV"))
                    .unwrap_or_default()
            ),
            None if d.has_battery => "battery ?".into(),
            None => match &d.display {
                Some(x) => format!(
                    "{}, gamma {}",
                    x.current,
                    match x.ramp_offset {
                        Some(0..=256) => "neutral",
                        Some(_) => "changed",
                        None => "?",
                    }
                ),
                None => "no battery info".into(),
            },
        };
        let err = d
            .error
            .as_deref()
            .map(|e| format!("  (error: {e})"))
            .unwrap_or_default();
        format!(
            "{:<28} {:<10} {batt}{err}",
            truncate(&d.name, 28),
            connection_word(d.connection)
        )
    };

    let start = Instant::now();
    let mut prev: Vec<DeviceState> = Vec::new();
    while !stop.load(Ordering::SeqCst) {
        let Ok(s) = snapshots.recv_timeout(Duration::from_millis(250)) else {
            continue;
        };
        let t = start.elapsed().as_secs_f64();
        for d in &s.devices {
            match prev.iter().find(|p| p.key == d.key) {
                None => println!("{t:>9.3}s  gen {:<4} + {}", s.generation, describe(d)),
                Some(p) if p != d => {
                    println!("{t:>9.3}s  gen {:<4} ~ {}", s.generation, describe(d))
                }
                _ => {}
            }
        }
        for p in prev.iter().filter(|p| s.device(&p.key).is_none()) {
            println!("{t:>9.3}s  gen {:<4} - {} (removed)", s.generation, p.name);
        }
        prev = s.devices.clone();
    }
    drop(engine);
    eprintln!("stopped");
    Ok(())
}

fn desc(target: &str) -> Result<(), String> {
    use om_hid::descriptor::{ReportKind, reports};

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
    fn parse_values() {
        assert_eq!(parse_dpi("800").unwrap(), (800, 800));
        assert_eq!(parse_dpi("800x1600").unwrap(), (800, 1600));
        assert_eq!(parse_dpi("800X1600").unwrap(), (800, 1600));
        assert!(parse_dpi("fast").is_err());
        assert_eq!(parse_int("500hz").unwrap(), 500);
        assert_eq!(parse_int("1000 Hz").unwrap(), 1000);
        assert!(parse_int("x").is_err());
        assert!(parse_bool("ON").unwrap());
        assert!(!parse_bool("off").unwrap());
        assert!(parse_bool("maybe").is_err());
    }

    #[test]
    fn truncate_long_names() {
        assert_eq!(truncate("short", 10), "short");
        assert_eq!(truncate("abcdefghijk", 5), "abcd…");
    }
}

#[cfg(test)]
mod setting_text_tests {
    use super::*;
    use om_core::{Group, SettingDesc, SettingId, SettingKind, Value};

    const COLOR: SettingDesc = SettingDesc {
        id: SettingId("lighting.color"),
        label: "Lighting colour",
        group: Group::Lighting,
        kind: SettingKind::Color {
            presets: &[(0xFF0000, "Red"), (0x0000FF, "Blue")],
        },
        write_only: false,
        untested: false,
        depends_on: None,
    };

    const EFFECT: SettingDesc = SettingDesc {
        id: SettingId("lighting.effect"),
        label: "Effect",
        kind: SettingKind::Choice(&[(1, "Static"), (3, "Spectrum")]),
        ..COLOR
    };

    #[test]
    fn choices_take_labels_or_numbers() {
        assert_eq!(parse_setting(&EFFECT, "static"), Ok(Value::Int(1)));
        assert_eq!(parse_setting(&EFFECT, "3"), Ok(Value::Int(3)));
        assert_eq!(show_setting(&EFFECT, Value::Int(3)), "Spectrum");
    }

    #[test]
    fn colours_take_names_or_hex() {
        assert_eq!(parse_setting(&COLOR, "red"), Ok(Value::Int(0xFF0000)));
        assert_eq!(parse_setting(&COLOR, "#3366ff"), Ok(Value::Int(0x3366FF)));
        assert_eq!(parse_setting(&COLOR, "3366FF"), Ok(Value::Int(0x3366FF)));
        assert!(parse_setting(&COLOR, "mauve").is_err());
        assert!(
            parse_setting(&COLOR, "255").is_err(),
            "a bare number is ambiguous"
        );
    }

    #[test]
    fn colours_show_name_and_hex() {
        assert_eq!(show_setting(&COLOR, Value::Int(0x0000FF)), "Blue (#0000FF)");
        assert_eq!(show_setting(&COLOR, Value::Int(0x123456)), "#123456");
        let toggle = SettingDesc {
            kind: SettingKind::Toggle,
            ..COLOR
        };
        assert_eq!(show_setting(&toggle, Value::Bool(true)), "on");
    }
}
