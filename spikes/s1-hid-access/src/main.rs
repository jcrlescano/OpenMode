//! Spike S1: can hidapi (windows-native) open the vendor interfaces and talk
//! to the devices, with and without G HUB / NGENUITY running?
//!
//! Read-only. Sends only queries:
//! - Logitech FF00:0002: IRoot ping, IRoot getFeature(0x1004), 0x1004 get
//!   status, and the device name (0x0005).
//! - HyperX FF43:0202 (Cloud Alpha Wireless): `21 BB 03`, `21 BB 0B`, `21 BB 0C`.
//! - HyperX FF13:0001 (Cloud III family) only with `--cloud3`: `66 89`, `66 8A`.
//!
//! Usage: s1-hid-access [--verbose] [--cloud3]

use std::time::{Duration, Instant};

use op_hid::{HidBackend, HidInfo, Transport, hex};
use spike_util::{HYPERX_HP, Hidpp, device_indexes, logitech_long, print_vendor_apps};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let verbose = args.iter().any(|a| a == "--verbose" || a == "-v");
    let cloud3 = args.iter().any(|a| a == "--cloud3");

    print_vendor_apps();
    let mut hid = HidBackend::new().expect("hidapi init");
    let list = hid.enumerate().expect("enumerate");

    let logi = logitech_long(&list);
    println!("\n== Logitech FF00:0002 interfaces: {}", logi.len());
    for info in &logi {
        logitech(&hid, info, verbose);
    }

    let alpha: Vec<&HidInfo> = list
        .iter()
        .filter(|i| i.is(HYPERX_HP, 0xFF43, 0x0202))
        .collect();
    println!(
        "\n== HyperX FF43:0202 interfaces (Cloud Alpha Wireless): {}",
        alpha.len()
    );
    for info in alpha {
        hyperx(
            &hid,
            info,
            &[
                &[0x21, 0xBB, 0x03],
                &[0x21, 0xBB, 0x0B],
                &[0x21, 0xBB, 0x0C],
            ],
            3,
        );
    }

    let c3: Vec<&HidInfo> = list
        .iter()
        .filter(|i| i.is(HYPERX_HP, 0xFF13, 0x0001))
        .collect();
    println!(
        "\n== HyperX FF13:0001 interfaces (Cloud III family): {}",
        c3.len()
    );
    for info in c3 {
        if cloud3 {
            hyperx(&hid, info, &[&[0x66, 0x89], &[0x66, 0x8A]], 2);
        } else {
            println!(
                "  {:04X}:{:04X} {}  (skipped; pass --cloud3 to send the battery query)",
                info.vid,
                info.pid,
                info.product.as_deref().unwrap_or("?")
            );
        }
    }
}

fn header(info: &HidInfo) {
    println!(
        "\n-- {:04X}:{:04X} {:04X}:{:04X} in={} out={} {}\n   {}",
        info.vid,
        info.pid,
        info.usage_page,
        info.usage,
        info.in_len,
        info.out_len,
        info.product.as_deref().unwrap_or("?"),
        info.path
    );
}

fn logitech(hid: &HidBackend, info: &HidInfo, verbose: bool) {
    header(info);
    let mut t = match hid.open(info) {
        Ok(t) => {
            println!("   open: OK");
            t
        }
        Err(e) => {
            println!("   open: FAILED ({e})");
            return;
        }
    };
    for &index in device_indexes(info) {
        let mut h = Hidpp {
            t: &mut t,
            index,
            verbose,
        };
        let start = Instant::now();
        match h.ping() {
            Ok((maj, min)) => println!(
                "   index 0x{index:02X}: ping OK, HID++ {maj}.{min} ({} ms)",
                start.elapsed().as_millis()
            ),
            Err(e) => {
                println!("   index 0x{index:02X}: ping failed: {e}");
                continue;
            }
        }
        match h.name() {
            Ok(Some(n)) => println!("   name (0x0005): {n}"),
            Ok(None) => println!("   name: 0x0005 not present"),
            Err(e) => println!("   name: {e}"),
        }
        let start = Instant::now();
        match h.feature(0x1004) {
            Ok(Some((idx, ty, ver))) => {
                println!(
                    "   getFeature(0x1004) -> index 0x{idx:02X}, type 0x{ty:02X}, version {ver} ({} ms)",
                    start.elapsed().as_millis()
                );
                match h.request(idx, 0x1, &[]) {
                    Ok(r) => println!(
                        "   0x1004 status: raw [{}] -> {}%, level flags 0x{:02X}, charging {}, ext power {}",
                        hex(&r[..4]),
                        r[0],
                        r[1],
                        r[2],
                        r[3]
                    ),
                    Err(e) => println!("   0x1004 status: {e}"),
                }
            }
            Ok(None) => println!("   getFeature(0x1004): not present"),
            Err(e) => println!("   getFeature(0x1004): {e}"),
        }
        // First index that answers is the device; no need to try the rest.
        break;
    }
}

fn hyperx(hid: &HidBackend, info: &HidInfo, queries: &[&[u8]], echo_len: usize) {
    header(info);
    let mut t = match hid.open(info) {
        Ok(t) => {
            println!("   open: OK");
            t
        }
        Err(e) => {
            println!("   open: FAILED ({e})");
            return;
        }
    };
    for q in queries {
        println!("   -> {}", hex(q));
        if let Err(e) = t.write(q) {
            println!("   write failed: {e}");
            continue;
        }
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut buf = [0u8; 128];
        let mut matched = false;
        while Instant::now() < deadline {
            match t.read_timeout(&mut buf, Duration::from_millis(100)) {
                Ok(0) => {}
                Ok(n) => {
                    let r = &buf[..n];
                    let ours = n >= echo_len && r[..echo_len] == q[..echo_len];
                    println!(
                        "   <- [{n:>2}] {}{}",
                        hex(r),
                        if ours { "   <== reply" } else { "" }
                    );
                    if ours {
                        matched = true;
                        break;
                    }
                }
                Err(e) => {
                    println!("   read failed: {e}");
                    break;
                }
            }
        }
        if !matched {
            println!("   (no matching reply within 1 s)");
        }
    }
}
