//! `om spy`: the hands-on check for HID++ 0x8110 MouseButtonSpy on the
//! PRO X SUPERLIGHT 2 (docs/protocols/logitech-hidpp.md).
//!
//! - `om spy` reads only: host mode, button count, button mapping.
//! - `om spy listen` turns the spy on and prints each button press.
//! - `om spy disable N` also turns button N's normal click off.
//! - `om spy disable N --keep` leaves it like that (power-off test).
//! - `om spy restore [M1 M2 …]` writes a mapping back (default 1 2 3 …).
//!
//! Every write is announced and asked for first, and on Ctrl+C (or an error
//! half-way) everything that was changed is put back: mapping, spy, host mode.

use std::io::{BufRead, Write as _};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use om_core::{Device, Value, ids};
use om_devices::find_sibling;
use om_devices::logitech::{HidppDevice, HidppEndpoint};
use om_hid::{HidBackend, HidInfo, Transport};
use om_protocols::hidpp::spy;

pub const USAGE: &str = "\
    om spy                    Read the mouse's button spy (HID++ 0x8110): host mode,
                              button count, mapping. Read-only.
    om spy listen             Turn the spy on and print each button press until
                              Ctrl+C, then put everything back.
    om spy disable N [--keep] Like listen, with button N's normal click turned off
                              (it still shows up here). --keep leaves it off and
                              exits (to test that power-off brings it back).
    om spy restore [M…]       Write the mapping back (default 1 2 3 …), spy off.
";

pub fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        None | Some("info") => {
            let mut m = Mouse::open()?;
            m.print_state()?;
            Ok(())
        }
        Some("listen") => session(None, false),
        Some("disable") => {
            let n: usize = args
                .get(1)
                .and_then(|a| a.parse().ok())
                .ok_or("usage: om spy disable N [--keep]   (N = button number, see `om spy`)")?;
            session(Some(n), args.iter().any(|a| a == "--keep"))
        }
        Some("restore") => {
            let values: Result<Vec<u8>, _> = args[1..].iter().map(|a| a.parse::<u8>()).collect();
            restore(values.map_err(|_| "usage: om spy restore [M1 M2 …]")?)
        }
        Some(other) => Err(format!("unknown `om spy {other}`\n\n{USAGE}")),
    }
}

/// The first Logitech device with 0x8110, and what we need to talk to it.
struct Mouse {
    hid: HidBackend,
    ep: HidppEndpoint,
    slot: usize,
    long: HidInfo,
    feature: u8,
    count: usize,
}

impl Mouse {
    fn open() -> Result<Self, String> {
        let mut hid = HidBackend::new().map_err(|e| e.to_string())?;
        let list = hid.enumerate().map_err(|e| e.to_string())?;
        for info in list.iter().filter(|i| i.is(0x046D, 0xFF00, 0x0002)) {
            let Ok(t) = hid.open(info) else { continue };
            let short = find_sibling(&list, info, 0xFF00, 0x0001)
                .and_then(|s| hid.open(s).ok())
                .map(|t| Box::new(t) as Box<dyn Transport>);
            let Ok(mut ep) = HidppEndpoint::open(Box::new(t), short) else {
                continue;
            };
            let found = ep
                .hidpp_devices_mut()
                .iter_mut()
                .enumerate()
                .find_map(|(i, d)| {
                    let count =
                        spy::parse_count(&d.call(spy::FEATURE, spy::FN_COUNT, &[]).ok()?).ok()?;
                    Some((i, d.feature_index(spy::FEATURE)?, count))
                });
            if let Some((slot, feature, count)) = found {
                return Ok(Self {
                    hid,
                    ep,
                    slot,
                    long: info.clone(),
                    feature,
                    count,
                });
            }
        }
        Err(
            "no Logitech device with 0x8110 MouseButtonSpy found (is the mouse on? close G HUB)"
                .into(),
        )
    }

    fn dev(&mut self) -> &mut HidppDevice {
        &mut self.ep.hidpp_devices_mut()[self.slot]
    }

    fn host_mode(&mut self) -> Option<bool> {
        let s = self.dev().settings()?;
        match s.get(ids::HOST_MODE) {
            Ok(Value::Bool(b)) => Some(b),
            _ => None,
        }
    }

    fn set_host_mode(&mut self, on: bool) -> Result<(), String> {
        let s = self.dev().settings().ok_or("no host mode setting")?;
        s.set(ids::HOST_MODE, Value::Bool(on))
            .map_err(|e| e.to_string())?;
        match s.get(ids::HOST_MODE) {
            Ok(Value::Bool(b)) if b == on => Ok(()),
            other => Err(format!("host mode: wrote {on}, mouse reports {other:?}")),
        }
    }

    fn mapping(&mut self) -> Result<Vec<u8>, String> {
        let count = self.count;
        let p = self
            .dev()
            .call(spy::FEATURE, spy::FN_GET_MAPPING, &[])
            .map_err(|e| e.to_string())?;
        spy::parse_mapping(&p, count).map_err(|e| e.to_string())
    }

    /// Writes `m` and checks the mouse reports it back.
    fn set_mapping(&mut self, m: &[u8]) -> Result<(), String> {
        self.dev()
            .call(spy::FEATURE, spy::FN_SET_MAPPING, m)
            .map_err(|e| e.to_string())?;
        let back = self.mapping()?;
        if back == m {
            Ok(())
        } else {
            Err(format!(
                "mapping: wrote {}, mouse reports {}",
                show(m),
                show(&back)
            ))
        }
    }

    fn spy(&mut self, on: bool) -> Result<(), String> {
        let f = if on { spy::FN_START } else { spy::FN_STOP };
        self.dev()
            .call(spy::FEATURE, f, &[])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn print_state(&mut self) -> Result<Vec<u8>, String> {
        let name = self.dev().info().name.clone();
        let index = self.dev().index();
        let host = match self.host_mode() {
            Some(true) => "on",
            Some(false) => "off (onboard mode)",
            None => "unknown",
        };
        let mapping = self.mapping()?;
        println!(
            "{name} (device 0x{index:02X}, 0x8110 at feature index 0x{:02X})",
            self.feature
        );
        println!("  host mode  {host}");
        println!("  buttons    {}", self.count);
        println!(
            "  mapping    {}   (physical button -> HID button it sends; 0 = click off)",
            show(&mapping)
        );
        let normal = normal(self.count);
        if mapping != normal {
            let off: Vec<String> = mapping
                .iter()
                .enumerate()
                .filter(|&(i, &b)| usize::from(b) != i + 1)
                .map(|(i, _)| (i + 1).to_string())
                .collect();
            println!(
                "  NOTE       button {} isn't normal, probably left by a run that didn't finish (window closed instead of Ctrl+C). The normal mapping is {}; `om spy restore` writes it.",
                off.join(", "),
                show(&normal)
            );
        }
        Ok(mapping)
    }
}

/// Each physical button sending its own click: `1 2 3 …`.
fn normal(count: usize) -> Vec<u8> {
    (1..=count as u8).collect()
}

fn show(m: &[u8]) -> String {
    m.iter().map(u8::to_string).collect::<Vec<_>>().join(" ")
}

fn ask(question: &str) -> bool {
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    matches!(line.trim(), "y" | "Y" | "yes")
}

/// What a session changed, to put back.
#[derive(Default)]
struct Undo {
    host_mode_was_off: bool,
    mapping: Option<Vec<u8>>,
    spy_on: bool,
}

fn put_back(m: &mut Mouse, undo: &Undo) {
    if undo.spy_on {
        match m.spy(false) {
            Ok(()) => println!("spy off"),
            Err(e) => eprintln!("couldn't turn the spy off: {e}"),
        }
    }
    if let Some(orig) = &undo.mapping {
        match m.set_mapping(orig) {
            Ok(()) => println!("mapping back to {}", show(orig)),
            Err(e) => eprintln!(
                "couldn't put the mapping back ({e}); run `om spy restore {}` or switch the mouse off and on",
                show(orig)
            ),
        }
    }
    if undo.host_mode_was_off {
        match m.set_host_mode(false) {
            Ok(()) => println!("host mode off again (onboard mode)"),
            Err(e) => {
                eprintln!("couldn't turn host mode off ({e}); run `om set \"PRO X\" host_mode off`")
            }
        }
    }
}

fn session(disable: Option<usize>, keep: bool) -> Result<(), String> {
    let mut m = Mouse::open()?;
    let found = m.print_state()?;
    // Put back the normal mapping, not what we found: an earlier run that was
    // killed may have left a button off.
    let orig = normal(m.count);
    if found != orig {
        println!("  (this run puts back {} at the end)", show(&orig));
    }
    println!();
    let target = match disable {
        Some(n) => Some(spy::without(&orig, n).map_err(|e| e.to_string())?),
        None => None,
    };

    // Ask for everything up front, then do it.
    let host = m.host_mode();
    let need_host = match host {
        Some(true) => false,
        Some(false) => {
            if !ask(
                "The spy needs host mode (the mouse stops using its stored DPI and polling rate until it goes back). Turn host mode on for this test?",
            ) {
                return Err("nothing changed".into());
            }
            true
        }
        None => return Err("couldn't read host mode; nothing changed".into()),
    };
    if let (Some(n), Some(t)) = (disable, &target) {
        let q = if keep {
            format!(
                "Turn button {n}'s click off ({} -> {}) and LEAVE it off when this exits?",
                show(&orig),
                show(t)
            )
        } else {
            format!(
                "Turn button {n}'s click off ({} -> {}) until you press Ctrl+C?",
                show(&orig),
                show(t)
            )
        };
        if !ask(&q) {
            return Err("nothing changed".into());
        }
    }
    if !keep && !ask("Turn the spy on and print button presses until Ctrl+C?") {
        return Err("nothing changed".into());
    }

    let mut undo = Undo::default();
    let result = (|| -> Result<(), String> {
        if need_host {
            m.set_host_mode(true)?;
            undo.host_mode_was_off = true;
            println!("host mode on");
        }
        if let Some(t) = &target {
            undo.mapping = Some(orig.clone());
            m.set_mapping(t)?;
            println!("mapping now {} (read back)", show(t));
        }
        m.spy(true)?;
        undo.spy_on = true;
        println!("spy on");
        Ok(())
    })();
    if let Err(e) = result {
        eprintln!("stopped: {e}");
        put_back(&mut m, &undo);
        return Err("put back what was changed".into());
    }

    if keep {
        println!();
        println!("Left as it is. Now:");
        println!(
            "  1. check that button {} no longer clicks (e.g. back/forward in a browser)",
            disable.unwrap_or(0)
        );
        println!("  2. switch the mouse off and on");
        println!(
            "  3. run `om spy`: expect mapping {} and host mode off, and the button clicking again",
            show(&orig)
        );
        println!("If it doesn't come back: `om spy restore {}`", show(&orig));
        return Ok(());
    }

    let listened = listen(&mut m);
    println!();
    put_back(&mut m, &undo);
    listened
}

/// Prints spy events from a second handle on the long collection until Ctrl+C.
fn listen(m: &mut Mouse) -> Result<(), String> {
    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = Arc::clone(&stop);
        ctrlc::set_handler(move || stop.store(true, Ordering::SeqCst))
            .map_err(|e| e.to_string())?;
    }
    let mut reader = m.hid.open(&m.long).map_err(|e| e.to_string())?;
    println!("press buttons (Ctrl+C to stop):");
    let mut prev = 0u16;
    let mut buf = [0u8; 64];
    while !stop.load(Ordering::SeqCst) {
        let n = reader
            .read_timeout(&mut buf, Duration::from_millis(100))
            .map_err(|e| e.to_string())?;
        let Some(mask) = (n > 0)
            .then(|| spy::parse_event(&buf[..n], m.feature))
            .flatten()
        else {
            continue;
        };
        for (button, down) in spy::changes(prev, mask) {
            println!(
                "  button {button} {}   (mask 0x{mask:04X})",
                if down { "down" } else { "up" }
            );
        }
        prev = mask;
    }
    Ok(())
}

fn restore(values: Vec<u8>) -> Result<(), String> {
    let mut m = Mouse::open()?;
    let before = m.print_state()?;
    let target: Vec<u8> = if values.is_empty() {
        normal(m.count)
    } else {
        values
    };
    if target.len() != m.count {
        return Err(format!(
            "this mouse has {} buttons; give {} numbers",
            m.count, m.count
        ));
    }
    if before != target {
        m.set_mapping(&target)?;
        println!("mapping now {} (read back)", show(&target));
    } else {
        println!("mapping already {}", show(&target));
    }
    m.spy(false)?;
    println!("spy off");
    Ok(())
}
