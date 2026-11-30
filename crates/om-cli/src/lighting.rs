//! `om lighting`: zones and effects over HID++ 0x8070 / 0x8071
//! (docs/protocols/logitech-hidpp.md). Not checked on hardware yet.

use om_core::{LightEffect, Rgb};

pub const USAGE: &str = "\
    om lighting [DEVICE]      List lighting zones, their effects and the current
                              one (read-only). Devices without lighting are skipped.
    om lighting DEVICE ZONE off | static RRGGBB | breathe RRGGBB MS | cycle MS
                              Set a zone's effect, and read it back where the
                              device allows (0x8071 can't).
";

pub fn run(args: &[String]) -> Result<(), String> {
    match args {
        [] => list(None),
        [d] => list(Some(d)),
        [d, zone, effect @ ..] => {
            let zone: u8 = zone
                .parse()
                .map_err(|_| "ZONE is a number (see `om lighting`)")?;
            set(d, zone, &parse_effect(effect)?)
        }
    }
}

fn parse_effect(a: &[String]) -> Result<LightEffect, String> {
    let rgb = |s: Option<&String>| {
        s.and_then(|s| Rgb::parse(s))
            .ok_or_else(|| "colours are RRGGBB, e.g. FF8000".to_owned())
    };
    let ms = |s: Option<&String>| {
        s.and_then(|s| s.parse::<u16>().ok())
            .ok_or_else(|| "MS is a period in milliseconds (up to 65535)".to_owned())
    };
    match a.first().map(String::as_str) {
        Some("off") => Ok(LightEffect::Off),
        Some("static") => Ok(LightEffect::Static(rgb(a.get(1))?)),
        Some("breathe") => Ok(LightEffect::Breathe {
            color: rgb(a.get(1))?,
            period_ms: ms(a.get(2))?,
            intensity: 100,
        }),
        Some("cycle") => Ok(LightEffect::Cycle {
            period_ms: ms(a.get(1))?,
            intensity: 100,
        }),
        _ => Err(format!("unknown effect\n\n{USAGE}")),
    }
}

pub fn effect_text(e: &LightEffect) -> String {
    match e {
        LightEffect::Off => "off".into(),
        LightEffect::Static(c) => format!("static {c}"),
        LightEffect::Breathe {
            color, period_ms, ..
        } => format!("breathe {color} {period_ms} ms"),
        LightEffect::Cycle { period_ms, .. } => format!("cycle {period_ms} ms"),
        LightEffect::Other(id) => format!("effect 0x{id:02X}"),
    }
}

fn list(filter: Option<&str>) -> Result<(), String> {
    let mut shown = 0;
    for mut ep in crate::open_endpoints()? {
        for d in ep.devices() {
            let info = d.info().clone();
            if filter.is_some_and(|f| {
                let f = f.to_lowercase();
                !info.name.to_lowercase().contains(&f)
                    && !info.key.as_str().to_lowercase().contains(&f)
            }) {
                continue;
            }
            let Some(l) = d.lighting() else { continue };
            let Ok(zones) = l.zones() else { continue };
            println!("{}  ({})  [untested]", info.name, info.key);
            for z in zones {
                let now = match l.get(z.index) {
                    Ok(Some(e)) => effect_text(&e),
                    Ok(None) => "can't be read".into(),
                    Err(e) => format!("error: {e}"),
                };
                println!(
                    "  zone {} {:<12} now {:<22} offers {}",
                    z.index,
                    z.location,
                    now,
                    z.effects.join(", ")
                );
            }
            shown += 1;
        }
    }
    if shown == 0 {
        return Err("no device with lighting (HID++ 0x8070/0x8071) found".into());
    }
    Ok(())
}

fn set(device: &str, zone: u8, effect: &LightEffect) -> Result<(), String> {
    let mut eps = crate::open_endpoints()?;
    let (ei, di) = crate::find_one(&mut eps, device)?;
    let mut devs = eps[ei].devices();
    let d = &mut *devs[di];
    let name = d.info().name.clone();
    let l = d.lighting().ok_or("this device has no lighting")?;
    let before = l.get(zone).map_err(|e| e.to_string())?;
    l.set(zone, effect).map_err(|e| e.to_string())?;
    let after = l.get(zone).map_err(|e| e.to_string())?;
    let show = |e: Option<LightEffect>| e.map_or_else(|| "?".into(), |e| effect_text(&e));
    match after {
        Some(_) => println!(
            "{name} zone {zone}: {} -> {} (read back from the device)",
            show(before),
            show(after.clone())
        ),
        None => println!(
            "{name} zone {zone}: sent {} (this device can't report it back)",
            effect_text(effect)
        ),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn effects_from_words() {
        assert_eq!(parse_effect(&a("off")).unwrap(), LightEffect::Off);
        assert_eq!(
            parse_effect(&a("static FF8000")).unwrap(),
            LightEffect::Static(Rgb(0xFF, 0x80, 0))
        );
        assert!(parse_effect(&a("static red")).is_err());
        assert_eq!(
            effect_text(&parse_effect(&a("cycle 3000")).unwrap()),
            "cycle 3000 ms"
        );
        assert!(parse_effect(&a("breathe 00FF00")).is_err());
        assert!(parse_effect(&a("rainbow")).is_err());
    }
}
