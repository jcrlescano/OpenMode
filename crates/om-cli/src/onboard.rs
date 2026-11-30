//! `om onboard`: read a Logitech mouse's onboard profile memory (HID++
//! 0x8100), **read-only** (docs/protocols/logitech-hidpp.md). `--save FILE` writes every
//! sector as hex, the capture that onboard writes will be checked against.

use std::fmt::Write as _;

use om_devices::find_sibling;
use om_devices::logitech::{HidppEndpoint, OnboardDump};
use om_hid::{HidBackend, Transport};
use om_protocols::hidpp::onboard::binding_text;

pub const USAGE: &str = "\
    om onboard [DEVICE] [--save FILE]
                              Read the profiles stored in a Logitech mouse's own
                              memory (HID++ 0x8100): DPI stages, report rate,
                              buttons, CRC. Read-only. --save writes the raw
                              sectors (a capture for tests/fixtures/logitech/).
";

pub fn run(args: &[String]) -> Result<(), String> {
    let mut filter = None;
    let mut save = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--save" {
            save = Some(it.next().ok_or("--save needs a file name")?.clone());
        } else {
            filter = Some(a.to_lowercase());
        }
    }
    let mut hid = HidBackend::new().map_err(|e| e.to_string())?;
    let list = hid.enumerate().map_err(|e| e.to_string())?;
    let mut shown = 0;
    for info in list.iter().filter(|i| i.is(0x046D, 0xFF00, 0x0002)) {
        let Ok(t) = hid.open(info) else { continue };
        let short = find_sibling(&list, info, 0xFF00, 0x0001)
            .and_then(|s| hid.open(s).ok())
            .map(|t| Box::new(t) as Box<dyn Transport>);
        let Ok(mut ep) = HidppEndpoint::open(Box::new(t), short) else {
            continue;
        };
        for d in ep.hidpp_devices_mut() {
            let (name, key) = {
                let i = om_core::Device::info(d);
                (i.name.clone(), i.key.to_string())
            };
            if filter.as_ref().is_some_and(|f| {
                !name.to_lowercase().contains(f) && !key.to_lowercase().contains(f)
            }) {
                continue;
            }
            let dump = match d.read_onboard() {
                Ok(dump) => dump,
                Err(om_core::Error::Unsupported) => continue,
                Err(e) => {
                    println!("{name}  ({key}): {e}");
                    shown += 1;
                    continue;
                }
            };
            print!("{}", report(&name, &key, &dump));
            if let Some(path) = &save {
                std::fs::write(path, capture(&name, &key, &dump))
                    .map_err(|e| format!("{path}: {e}"))?;
                println!("saved the raw sectors to {path}");
            }
            shown += 1;
        }
    }
    if shown == 0 {
        return Err("no Logitech mouse with onboard profiles (0x8100) found (is it on?)".into());
    }
    Ok(())
}

pub fn report(name: &str, key: &str, d: &OnboardDump) -> String {
    let mut s = String::new();
    let desc = &d.description;
    let _ = writeln!(s, "{name}  ({key})");
    let _ = writeln!(
        s,
        "  memory: format {}, {} profiles, {} buttons, {} sectors of {} bytes; directory CRC {}",
        desc.profile_format,
        desc.profile_count,
        desc.button_count,
        desc.sector_count,
        desc.sector_size,
        if d.directory_crc_ok { "ok" } else { "BAD" }
    );
    for (e, p) in &d.profiles {
        let used = if d.current == Some(e.sector) {
            "  (in use)"
        } else {
            ""
        };
        let on = if e.enabled { "enabled" } else { "disabled" };
        match p {
            Err(err) => {
                let _ = writeln!(s, "  sector {:04X} {on}: {err}", e.sector);
            }
            Ok(p) => {
                let rate = p.report_rate_hz().map_or_else(
                    || format!("rate byte {}", p.report_rate),
                    |hz| format!("{hz} Hz"),
                );
                let dpi: Vec<String> = p
                    .dpi
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        if i == usize::from(p.default_dpi_index) {
                            format!("[{v}]")
                        } else {
                            v.to_string()
                        }
                    })
                    .collect();
                let _ = writeln!(
                    s,
                    "  sector {:04X} {on}{used}: \"{}\", {rate}, DPI {}, CRC {}",
                    e.sector,
                    p.name,
                    dpi.join(" "),
                    if p.crc_ok { "ok" } else { "BAD (not used)" }
                );
                for (i, b) in p.buttons.iter().enumerate() {
                    let _ = writeln!(s, "      button {}: {}", i + 1, binding_text(b));
                }
            }
        }
    }
    s
}

/// The capture file: one `sector XXXX: hex…` line per sector.
pub fn capture(name: &str, key: &str, d: &OnboardDump) -> String {
    let mut s = format!(
        "# OpenMode onboard memory capture (om onboard --save), read-only\n# {name} ({key})\n# {:?}\n",
        d.description
    );
    for (sector, bytes) in &d.sectors {
        let _ = writeln!(s, "sector {sector:04X}: {}", om_hid::hex(bytes));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use om_protocols::hidpp::onboard::{Binding, Description, DirEntry, Profile};

    #[test]
    fn report_and_capture_text() {
        let dump = OnboardDump {
            description: Description {
                memory_model: 1,
                profile_format: 3,
                macro_format: 1,
                profile_count: 1,
                profile_count_oob: 0,
                button_count: 1,
                sector_count: 16,
                sector_size: 255,
                mechanical_layout: 0,
            },
            current: Some(1),
            directory: vec![DirEntry {
                sector: 1,
                enabled: true,
            }],
            sectors: vec![(0, vec![0x00, 0x01]), (1, vec![0xAB])],
            profiles: vec![(
                DirEntry {
                    sector: 1,
                    enabled: true,
                },
                Ok(Profile {
                    report_rate: 1,
                    default_dpi_index: 1,
                    shift_dpi_index: 0,
                    dpi: vec![800, 1600],
                    dpi_led: om_core::Rgb(0, 0, 0),
                    power_mode: 0,
                    angle_snap: 0,
                    write_count: 3,
                    buttons: vec![Binding::Mouse(1)],
                    name: "Game".into(),
                    crc_ok: true,
                }),
            )],
            directory_crc_ok: true,
        };
        let r = report("PRO X 2", "k", &dump);
        assert!(
            r.contains("sector 0001 enabled  (in use): \"Game\", 1000 Hz, DPI 800 [1600], CRC ok"),
            "{r}"
        );
        assert!(r.contains("button 1: mouse left"), "{r}");
        let c = capture("PRO X 2", "k", &dump);
        assert!(c.contains("sector 0000: 00 01\n"), "{c}");
        assert!(c.contains("sector 0001: AB\n"), "{c}");
    }
}
