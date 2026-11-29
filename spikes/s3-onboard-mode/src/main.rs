//! Spike S3: does the PRO X SUPERLIGHT 2 accept host DPI / report-rate writes
//! after switching 0x8100 to host mode, and what comes back afterwards?
//!
//! Default is READ-ONLY: it reads the onboard mode (0x8100), the sensor DPI
//! ranges and current DPI (0x2202), and the report-rate list and current rate
//! (0x8061), and prints the raw bytes.
//!
//! With `--write` (and a typed confirmation) it then:
//!   1. switches 0x8100 to host mode (if it was onboard),
//!   2. sets a test DPI over 0x2202, waits for you to move the mouse,
//!   3. sets a test report rate over 0x8061, waits again,
//!   4. RESTORES the original rate, DPI and mode, and reads them all back.
//!
//! Ctrl+C at any point also runs the restore.
//!
//! It never touches onboard profile memory (0x8100 functions 5-8) or firmware.
//!
//! Function ids (from public protocol notes, confirm here):
//!   0x8100: fn1 setOnboardMode(mode), fn2 getOnboardMode -> mode; 1 = onboard, 2 = host
//!   0x2202: fn1 getSensorCapabilities(sensor), fn2 getSensorDpiRanges(sensor, dir, page),
//!           fn5 getSensorDpiParameters(sensor) -> [s, x(2), defX(2), y(2), defY(2), lod],
//!           fn6 setSensorDpiParameters(sensor, x(2), y(2), lod)
//!   0x8061: fn1 getReportRateList -> bitmap(2), fn2 getReportRate -> index, fn3 setReportRate(index)
//!           index: 0=125 Hz 1=250 2=500 3=1000 4=2000 5=4000 6=8000

mod ratemeter;

use std::io::{BufRead, Write as _};
use std::sync::{Arc, Mutex};

use om_hid::{HidBackend, HidInfo, hex};
use spike_util::{Hidpp, HidppError, device_indexes, logitech_long, print_vendor_apps};

const RATES_HZ: [u32; 7] = [125, 250, 500, 1000, 2000, 4000, 8000];
const MODE_ONBOARD: u8 = 1;
const MODE_HOST: u8 = 2;

/// Everything needed to put the mouse back the way it was.
#[derive(Debug, Clone)]
struct Restore {
    info: HidInfo,
    index: u8,
    f8100: u8,
    f2202: u8,
    f8061: Option<u8>,
    mode: u8,
    dpi_params: [u8; 6],
    rate_index: Option<u8>,
}

type Plan = Arc<Mutex<Option<Restore>>>;

fn main() {
    let rate_only = std::env::args().any(|a| a == "--rate-only");
    let write = rate_only || std::env::args().any(|a| a == "--write");
    let verbose = std::env::args().any(|a| a == "--verbose" || a == "-v");
    print_vendor_apps();

    let mut hid = HidBackend::new().expect("hidapi init");
    let list = hid.enumerate().expect("enumerate");
    let Some(info) = logitech_long(&list).into_iter().next() else {
        println!("no Logitech FF00:0002 interface found");
        return;
    };
    println!(
        "interface {:04X}:{:04X} {}",
        info.vid,
        info.pid,
        info.product.as_deref().unwrap_or("?")
    );
    let mut t = hid.open(&info).expect("open FF00:0002");

    let mut found = None;
    for &index in device_indexes(&info) {
        let mut h = Hidpp {
            t: &mut t,
            index,
            verbose,
        };
        if let Ok((maj, min)) = h.ping() {
            println!("device index 0x{index:02X}, HID++ {maj}.{min}");
            if let Ok(Some(n)) = h.name() {
                println!("name: {n}");
            }
            found = Some(index);
            break;
        }
    }
    let Some(index) = found else {
        println!("no device answered (is the mouse on and awake?)");
        return;
    };
    let mut h = Hidpp {
        t: &mut t,
        index,
        verbose,
    };

    let f8100 = feature(&mut h, 0x8100, "OnboardProfiles");
    let f2202 = feature(&mut h, 0x2202, "ExtendedAdjustableDpi");
    let f8061 = feature(&mut h, 0x8061, "ExtendedReportRate");
    let f2201 = feature(&mut h, 0x2201, "AdjustableDpi (legacy)");
    let f8060 = feature(&mut h, 0x8060, "ReportRate (legacy)");
    let _ = (f2201, f8060);

    println!("\n== Current state");
    let mode = f8100.and_then(|f| read_mode(&mut h, f));
    let dpi = f2202.and_then(|f| read_dpi(&mut h, f, true));
    let rate = f8061.and_then(|f| read_rate(&mut h, f, true));

    if !write {
        println!("\nRead-only run finished. Re-run with --write to test host-mode writes.");
        return;
    }
    let (Some(f8100), Some(f2202), Some(mode), Some(dpi)) = (f8100, f2202, mode, dpi) else {
        println!("\nmissing 0x8100 or 0x2202 (or their reads failed); not writing anything");
        return;
    };

    // `--rate-only` is the consent itself (no prompt): it only switches to host
    // mode and changes the report rate for a few seconds, then restores both.
    if !rate_only {
        println!(
            "\nThis will switch the mouse to HOST mode, change DPI and report rate, then restore."
        );
        println!("Close G HUB first so it does not fight the change. Type `yes` to continue:");
        if prompt().trim() != "yes" {
            println!("aborted, nothing written");
            return;
        }
    }

    let plan: Plan = Arc::new(Mutex::new(Some(Restore {
        info: info.clone(),
        index,
        f8100,
        f2202,
        f8061,
        mode,
        dpi_params: dpi.params,
        rate_index: rate.map(|r| r.0),
    })));
    {
        let plan = Arc::clone(&plan);
        ctrlc::set_handler(move || {
            if let Some(r) = plan.lock().unwrap().take() {
                println!("\nCtrl+C: restoring original values on a fresh handle...");
                restore_fresh(&r);
            }
            std::process::exit(130);
        })
        .expect("ctrl+c handler");
    }

    let result = if rate_only {
        rate_only_test(&mut h, f8100, f8061, mode, rate)
    } else {
        experiment(&mut h, f8100, f2202, f8061, mode, &dpi, rate)
    };
    if let Err(e) = result {
        println!("\n!! step failed: {e}; restoring now");
    }
    if let Some(r) = plan.lock().unwrap().take() {
        restore(&mut h, &r);
    }

    println!("\n== After restore (should match \"Current state\" above)");
    read_mode(&mut h, f8100);
    read_dpi(&mut h, f2202, false);
    if let Some(f) = f8061 {
        read_rate(&mut h, f, false);
    }
    println!(
        "\nDone. Note in docs/spikes/S3.md whether the cursor speed / rate changed in host mode"
    );
    println!("and whether the onboard values came back after the switch back.");
}

fn experiment(
    h: &mut Hidpp<'_>,
    f8100: u8,
    f2202: u8,
    f8061: Option<u8>,
    mode: u8,
    dpi: &DpiRead,
    rate: Option<(u8, u16)>,
) -> Result<(), HidppError> {
    println!("\nRate check: press Enter. A window opens: click it, then move the mouse in fast circles until it closes.");
    prompt();
    let m = ratemeter::measure("vid_046d&pid_c54d", 3.0);
    println!("   measured before any change: ~{} Hz ({} reports in 3 s)", m.peak_hz, m.total);

    if mode != MODE_HOST {
        println!("\n-- setOnboardMode(host)");
        h.request(f8100, 0x1, &[MODE_HOST])?;
        read_mode(h, f8100);
    }

    let test_dpi: u16 = if dpi.x == 800 { 1600 } else { 800 };
    let y = if dpi.has_y { test_dpi } else { 0 };
    let lod = if dpi.has_lod { dpi.params[5] } else { 0 };
    let [xh, xl] = test_dpi.to_be_bytes();
    let [yh, yl] = y.to_be_bytes();
    println!("\n-- setSensorDpiParameters: {} -> {test_dpi} DPI", dpi.x);
    h.request(f2202, 0x6, &[0x00, xh, xl, yh, yl, lod])?;
    read_dpi(h, f2202, false);
    println!("Move the mouse: is the cursor speed different? Note it, then press Enter.");
    prompt();

    if let (Some(f), Some((current, bitmap))) = (f8061, rate) {
        let target = [3u8, 2, 1, 0]
            .into_iter()
            .find(|&i| i != current && bitmap & (1 << i) != 0);
        if let Some(target) = target {
            println!(
                "\n-- setReportRate: {} Hz -> {} Hz",
                RATES_HZ.get(usize::from(current)).copied().unwrap_or(0),
                RATES_HZ[usize::from(target)]
            );
            let reply = h.request(f, 0x3, &[target])?;
            println!("   setReportRate reply params: [{}]", hex(&reply[..4]));
            // A wireless rate change may only apply after the link renegotiates:
            // read back over a few seconds instead of once.
            for (label, wait_ms) in [
                ("at once", 0u64),
                ("after 300 ms", 300),
                ("after 1 s", 700),
                ("after 3 s", 2000),
            ] {
                std::thread::sleep(std::time::Duration::from_millis(wait_ms));
                print!("   {label:<13}");
                read_rate(h, f, false);
            }
            println!(
                "Rate check again: press Enter, click the window, then move the mouse in fast circles until it closes."
            );
            prompt();
            let m = ratemeter::measure("vid_046d&pid_c54d", 3.0);
            println!("   measured after setReportRate: ~{} Hz ({} reports in 3 s)", m.peak_hz, m.total);
            println!("Press Enter to restore.");
            prompt();
        }
    }
    Ok(())
}

fn restore(h: &mut Hidpp<'_>, r: &Restore) {
    println!("\n-- restoring");
    if let (Some(f), Some(i)) = (r.f8061, r.rate_index) {
        report("report rate", h.request(f, 0x3, &[i]));
    }
    let p = r.dpi_params;
    report(
        "DPI",
        h.request(r.f2202, 0x6, &[p[0], p[1], p[2], p[3], p[4], p[5]]),
    );
    if r.mode != MODE_HOST {
        report("onboard mode", h.request(r.f8100, 0x1, &[r.mode]));
    }
}

/// Restore from the Ctrl+C handler, which cannot borrow main's transport.
fn restore_fresh(r: &Restore) {
    let Ok(hid) = HidBackend::new() else { return };
    let Ok(mut t) = hid.open(&r.info) else {
        println!("could not reopen the interface; replug the receiver to reset host-mode values");
        return;
    };
    let mut h = Hidpp {
        t: &mut t,
        index: r.index,
        verbose: false,
    };
    restore(&mut h, r);
}

fn report(what: &str, r: Result<[u8; 16], HidppError>) {
    match r {
        Ok(_) => println!("   {what}: restored"),
        Err(e) => {
            println!("   {what}: RESTORE FAILED ({e}); replug the receiver / power-cycle the mouse")
        }
    }
}

fn prompt() -> String {
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    line
}

fn feature(h: &mut Hidpp<'_>, id: u16, name: &str) -> Option<u8> {
    match h.feature(id) {
        Ok(Some((idx, ty, ver))) => {
            println!("0x{id:04X} {name:<24} index 0x{idx:02X} type 0x{ty:02X} v{ver}");
            Some(idx)
        }
        Ok(None) => {
            println!("0x{id:04X} {name:<24} not present");
            None
        }
        Err(e) => {
            println!("0x{id:04X} {name:<24} {e}");
            None
        }
    }
}

fn read_mode(h: &mut Hidpp<'_>, f: u8) -> Option<u8> {
    match h.request(f, 0x2, &[]) {
        Ok(r) => {
            let name = match r[0] {
                MODE_ONBOARD => "onboard",
                MODE_HOST => "host",
                _ => "?",
            };
            println!(
                "0x8100 getOnboardMode: raw [{}] -> {} ({name})",
                hex(&r[..4]),
                r[0]
            );
            Some(r[0])
        }
        Err(e) => {
            println!("0x8100 getOnboardMode: {e}");
            None
        }
    }
}

struct DpiRead {
    x: u16,
    has_y: bool,
    has_lod: bool,
    /// The set payload that reproduces the current state: [sensor, x(2), y(2), lod].
    params: [u8; 6],
}

fn read_dpi(h: &mut Hidpp<'_>, f: u8, full: bool) -> Option<DpiRead> {
    let mut has_y = false;
    let mut has_lod = false;
    match h.request(f, 0x1, &[0x00]) {
        Ok(r) => {
            has_y = r[2] & 0x01 != 0;
            has_lod = r[2] & 0x02 != 0;
            if full {
                println!(
                    "0x2202 getSensorCapabilities(0): raw [{}] -> Y axis {has_y}, LOD {has_lod}",
                    hex(&r[..8])
                );
            }
        }
        Err(e) => println!("0x2202 getSensorCapabilities(0): {e}"),
    }
    if full {
        dpi_ranges(h, f);
    }
    match h.request(f, 0x5, &[0x00]) {
        Ok(r) => {
            let x = u16::from_be_bytes([r[1], r[2]]);
            let dx = u16::from_be_bytes([r[3], r[4]]);
            let y = u16::from_be_bytes([r[5], r[6]]);
            let dy = u16::from_be_bytes([r[7], r[8]]);
            println!(
                "0x2202 getSensorDpiParameters(0): raw [{}] -> X {x} (default {dx}), Y {y} (default {dy}), LOD {}",
                hex(&r[..10]),
                r[9]
            );
            if !(50..=50_000).contains(&x) {
                println!(
                    "   !! X DPI {x} looks wrong; the reply layout may differ. Writes disabled."
                );
                return None;
            }
            let ys = if has_y { [r[5], r[6]] } else { [0, 0] };
            let lod = if has_lod { r[9] } else { 0 };
            Some(DpiRead {
                x,
                has_y,
                has_lod,
                params: [0x00, r[1], r[2], ys[0], ys[1], lod],
            })
        }
        Err(e) => {
            println!("0x2202 getSensorDpiParameters(0): {e}");
            None
        }
    }
}

fn dpi_ranges(h: &mut Hidpp<'_>, f: u8) {
    let mut bytes = Vec::new();
    for page in 0u8..8 {
        match h.request(f, 0x2, &[0x00, 0x00, page]) {
            Ok(r) => {
                println!("0x2202 getSensorDpiRanges(0, X, {page}): raw [{}]", hex(&r));
                bytes.extend_from_slice(&r[3..]);
                if bytes.windows(2).any(|w| w == [0, 0]) {
                    break;
                }
            }
            Err(e) => {
                println!("0x2202 getSensorDpiRanges(0, X, {page}): {e}");
                break;
            }
        }
    }
    // 16-bit BE entries; 0 ends; top 3 bits 0b111 = step (low 13 bits), next = upper bound.
    let words: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() && words[i] != 0 {
        let w = words[i];
        if w >> 13 == 0b111 {
            let step = w & 0x1FFF;
            let hi = words.get(i + 1).copied().unwrap_or(0);
            out.push(format!("..step {step}..{hi}"));
            i += 2;
        } else {
            out.push(w.to_string());
            i += 1;
        }
    }
    println!("   decoded X ranges: {}", out.join(" "));
}

fn read_rate(h: &mut Hidpp<'_>, f: u8, full: bool) -> Option<(u8, u16)> {
    // 0x8061 reads are per link: 1 = Lightspeed (receiver), 0 = USB cable.
    let link = if h.index == 0xFF { 0u8 } else { 1u8 };
    let bitmap = match h.request(f, 0x1, &[link]) {
        Ok(r) => {
            let bm = u16::from_be_bytes([r[0], r[1]]);
            if full {
                let rates: Vec<String> = (0..7)
                    .filter(|i| bm & (1 << i) != 0)
                    .map(|i| format!("{} Hz", RATES_HZ[i]))
                    .collect();
                println!(
                    "0x8061 getReportRateList: raw [{}] -> 0x{bm:04X}: {}",
                    hex(&r[..4]),
                    rates.join(", ")
                );
            }
            bm
        }
        Err(e) => {
            println!("0x8061 getReportRateList: {e}");
            return None;
        }
    };
    match h.request(f, 0x2, &[link]) {
        Ok(r) => {
            let hz = RATES_HZ.get(usize::from(r[0])).copied().unwrap_or(0);
            println!(
                "0x8061 getReportRate: raw [{}] -> index {} ({hz} Hz)",
                hex(&r[..4]),
                r[0]
            );
            Some((r[0], bitmap))
        }
        Err(e) => {
            println!("0x8061 getReportRate: {e}");
            None
        }
    }
}

/// `--rate-only`: host mode, one report-rate change, watch for the mouse's
/// rate-change event, read back on the Lightspeed link. Restored by the caller.
fn rate_only_test(
    h: &mut Hidpp<'_>,
    f8100: u8,
    f8061: Option<u8>,
    mode: u8,
    rate: Option<(u8, u16)>,
) -> Result<(), HidppError> {
    let (Some(f), Some((current, bitmap))) = (f8061, rate) else {
        println!("no 0x8061 or no current rate; nothing to test");
        return Ok(());
    };
    if mode != MODE_HOST {
        println!("\n-- setOnboardMode(host)");
        h.request(f8100, 0x1, &[MODE_HOST])?;
        read_mode(h, f8100);
    }
    let Some(target) = [2u8, 3, 1, 0].into_iter().find(|&i| i != current && bitmap & (1 << i) != 0) else {
        return Ok(());
    };
    println!(
        "\n-- setReportRate: {} Hz -> {} Hz",
        RATES_HZ.get(usize::from(current)).copied().unwrap_or(0),
        RATES_HZ[usize::from(target)]
    );
    let reply = h.request(f, 0x3, &[target])?;
    println!("   setReportRate reply params: [{}]", hex(&reply[..4]));
    // The mouse confirms the new active rate with an event: fn 0, [link, index].
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut buf = [0u8; 64];
    let mut seen = false;
    while std::time::Instant::now() < deadline {
        let n = h.t.read_timeout(&mut buf, std::time::Duration::from_millis(100)).unwrap_or(0);
        if n >= 6 && buf[0] == 0x11 && buf[1] == h.index && buf[2] == f && buf[3] & 0xF0 == 0 {
            let hz = RATES_HZ.get(usize::from(buf[5])).copied().unwrap_or(0);
            println!("   rate-change event: [{}] -> link {}, {} Hz", hex(&buf[..8]), buf[4], hz);
            seen = true;
        }
    }
    if !seen {
        println!("   (no rate-change event within 3 s)");
    }
    print!("   read back on Lightspeed: ");
    read_rate(h, f, false);
    Ok(())
}
