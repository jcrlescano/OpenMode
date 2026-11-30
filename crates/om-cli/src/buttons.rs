//! `om buttons`: list and remap a mouse's buttons (HID++ 0x1B04, or the
//! 0x8110 mapping on mice like the PRO X SUPERLIGHT 2; docs/protocols/logitech-hidpp.md).
//!
//! Remaps live in the mouse's RAM: a power cycle (on battery) puts them back,
//! and so does `om buttons DEVICE reset`.

use om_core::{ButtonAction, ButtonControl, Device};

pub const USAGE: &str = "\
    om buttons [DEVICE]       List each mouse's buttons and what they do now
                              (read-only).
    om buttons DEVICE set ID TARGET|off|default
                              Make button ID act as button TARGET (ids from the
                              list), or turn it off, and read it back. Example:
                              om buttons \"PRO X\" set 4 5   (back acts as forward)
    om buttons DEVICE reset   Every button back to its own function.
";

pub fn run(args: &[String]) -> Result<(), String> {
    match (args.first(), args.get(1).map(String::as_str)) {
        (None, _) => list(None),
        (Some(d), None) => list(Some(d)),
        (Some(d), Some("reset")) => change(d, None),
        (Some(d), Some("set")) => {
            let id = args
                .get(2)
                .and_then(|a| parse_id(a))
                .ok_or("usage: om buttons DEVICE set ID TARGET|off|default")?;
            let action = match args.get(3).map(String::as_str) {
                Some("off") => ButtonAction::Off,
                Some("default") => ButtonAction::Default,
                Some(t) => ButtonAction::Remap(
                    parse_id(t).ok_or("TARGET is a button id, `off` or `default`")?,
                ),
                None => return Err("usage: om buttons DEVICE set ID TARGET|off|default".into()),
            };
            change(d, Some((id, action)))
        }
        (Some(_), Some(other)) => Err(format!("unknown `om buttons … {other}`\n\n{USAGE}")),
    }
}

/// Decimal, or hex with `0x` (0x1B04 control ids are usually written in hex).
fn parse_id(s: &str) -> Option<u16> {
    match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(h) => u16::from_str_radix(h, 16).ok(),
        None => s.parse().ok(),
    }
}

pub fn action_text(c: &ButtonControl, a: ButtonAction) -> String {
    let name = |t: u16| {
        c.targets
            .iter()
            .find(|(id, _)| *id == t)
            .map_or_else(|| format!("button {t}"), |(_, n)| n.clone())
    };
    match a {
        ButtonAction::Default => format!("{} (default)", c.name),
        ButtonAction::Remap(t) => format!("acts as {} ({t})", name(t)),
        ButtonAction::Off => "off".into(),
        ButtonAction::Divert => "sent to the app only".into(),
    }
}

fn print_buttons(d: &mut dyn Device) -> Result<(), String> {
    if crate::host_mode(d) == Some(false) {
        println!("  (onboard mode: the mouse ignores remaps until host mode is on)");
    }
    let b = d.buttons().ok_or("no remappable buttons")?;
    let controls = b.controls().map_err(|e| e.to_string())?;
    let actions = b.actions().map_err(|e| e.to_string())?;
    for c in &controls {
        let a = actions
            .iter()
            .find(|(id, _)| *id == c.id)
            .map_or(ButtonAction::Default, |(_, a)| *a);
        let targets: Vec<String> = c.targets.iter().map(|(id, _)| id.to_string()).collect();
        println!(
            "  {:>5}  {:<14} {:<28} targets {}{}",
            c.id,
            c.name,
            action_text(c, a),
            targets.join(" "),
            if c.can_off { ", off" } else { "" }
        );
    }
    Ok(())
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
            if d.buttons().is_none() {
                continue;
            }
            println!("{}  ({})", info.name, info.key);
            if let Err(e) = print_buttons(d) {
                println!("  {e}");
            }
            shown += 1;
        }
    }
    if shown == 0 {
        return Err("no mouse with remappable buttons found (is it on? close G HUB)".into());
    }
    Ok(())
}

/// `None` resets every button; `Some` changes one and keeps the others.
fn change(device: &str, one: Option<(u16, ButtonAction)>) -> Result<(), String> {
    let mut eps = crate::open_endpoints()?;
    let (ei, di) = crate::find_one(&mut eps, device)?;
    let mut devs = eps[ei].devices();
    let d = &mut *devs[di];
    if one.is_some() && crate::host_mode(d) == Some(false) {
        return Err(crate::ONBOARD_HELP.replace("DEVICE", &format!("\"{device}\"")));
    }
    let b = d.buttons().ok_or("this device has no remappable buttons")?;
    let controls = b.controls().map_err(|e| e.to_string())?;
    let before = b.actions().map_err(|e| e.to_string())?;
    let want: Vec<(u16, ButtonAction)> = match one {
        None => Vec::new(),
        Some((id, action)) => {
            let c = controls
                .iter()
                .find(|c| c.id == id)
                .ok_or_else(|| format!("no button {id} (`om buttons` lists them)"))?;
            if !c.allows(action) {
                return Err(format!(
                    "{}: can't do that (targets: see `om buttons`)",
                    c.name
                ));
            }
            // Keep the other remaps; a diverted button needs a listener, so it goes back.
            let mut w: Vec<_> = before
                .iter()
                .copied()
                .filter(|(i, a)| {
                    *i != id && !matches!(a, ButtonAction::Default | ButtonAction::Divert)
                })
                .collect();
            w.push((id, action));
            w
        }
    };
    b.apply(&want).map_err(|e| e.to_string())?;
    let after = b.actions().map_err(|e| e.to_string())?;
    for c in &controls {
        let get = |list: &[(u16, ButtonAction)]| {
            list.iter()
                .find(|(i, _)| *i == c.id)
                .map_or(ButtonAction::Default, |(_, a)| *a)
        };
        let (old, new) = (get(&before), get(&after));
        if old != new {
            println!(
                "{} {}: {} -> {} (read back from the device)",
                d.info().name,
                c.name,
                action_text(c, old),
                action_text(c, new)
            );
        }
    }
    if before == after {
        println!("nothing to change");
    } else if one.is_some() {
        println!("put it back with: om buttons \"{device}\" reset");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_texts() {
        assert_eq!(parse_id("5"), Some(5));
        assert_eq!(parse_id("0x00FD"), Some(0xFD));
        assert_eq!(parse_id("x"), None);
        let c = ButtonControl {
            id: 4,
            name: "Back".into(),
            targets: vec![(4, "Back".into()), (5, "Forward".into())],
            can_off: true,
            can_divert: true,
        };
        assert_eq!(
            action_text(&c, ButtonAction::Remap(5)),
            "acts as Forward (5)"
        );
        assert_eq!(action_text(&c, ButtonAction::Default), "Back (default)");
    }
}
