//! Throwaway helpers shared by the spikes: a minimal HID++ 2.0 request/reply
//! loop and vendor-app detection. The real codec lands in om-protocols (M2).

use std::time::{Duration, Instant};

use om_hid::{HidInfo, Transport, hex};

pub const LOGITECH: u16 = 0x046D;
pub const HYPERX_HP: u16 = 0x03F0;
/// Our HID++ software id (docs/protocols/logitech-hidpp.md).
pub const SW_ID: u8 = 0x0A;

/// Known wired (direct) Logitech PIDs: the device answers on index 0xFF.
const WIRED_PIDS: &[u16] = &[0xC09B];

/// Device indexes to try, in order, for an interface.
pub fn device_indexes(info: &HidInfo) -> &'static [u8] {
    if WIRED_PIDS.contains(&info.pid) {
        &[0xFF, 0x01]
    } else {
        &[0x01, 0xFF]
    }
}

/// Every Logitech long-report (FF00:0002) interface.
pub fn logitech_long(list: &[HidInfo]) -> Vec<HidInfo> {
    list.iter()
        .filter(|i| i.is(LOGITECH, 0xFF00, 0x0002))
        .cloned()
        .collect()
}

#[derive(Debug)]
pub enum HidppError {
    /// HID++ 2.0 error reply (feature index 0xFF) or HID++ 1.0 (0x8F).
    Device(u8),
    Timeout,
    Io(String),
}

impl std::fmt::Display for HidppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HidppError::Device(c) => write!(f, "HID++ error 0x{c:02X} ({})", error_name(*c)),
            HidppError::Timeout => f.write_str("no reply within 1 s"),
            HidppError::Io(e) => write!(f, "I/O: {e}"),
        }
    }
}

pub fn error_name(code: u8) -> &'static str {
    match code {
        0x01 => "unknown",
        0x02 => "invalid argument",
        0x03 => "out of range",
        0x04 => "hardware error",
        0x05 => "logitech internal",
        0x06 => "invalid feature index",
        0x07 => "invalid function",
        0x08 => "busy",
        0x09 => "unsupported / unreachable (asleep?)",
        _ => "?",
    }
}

/// Minimal HID++ 2.0 client over one long-report interface.
pub struct Hidpp<'a> {
    pub t: &'a mut dyn Transport,
    pub index: u8,
    /// Print every frame sent and received (including other apps' traffic).
    pub verbose: bool,
}

impl Hidpp<'_> {
    /// Sends `[0x11, index, feature, fn<<4 | sw, params…]` and waits for our reply.
    /// Returns the 16 parameter bytes of the reply.
    pub fn request(
        &mut self,
        feature: u8,
        func: u8,
        params: &[u8],
    ) -> Result<[u8; 16], HidppError> {
        let fn_sw = (func << 4) | SW_ID;
        let mut frame = [0u8; 20];
        frame[0] = 0x11;
        frame[1] = self.index;
        frame[2] = feature;
        frame[3] = fn_sw;
        frame[4..4 + params.len()].copy_from_slice(params);
        if self.verbose {
            println!("    -> {}", hex(&frame));
        }
        self.t
            .write(&frame)
            .map_err(|e| HidppError::Io(e.to_string()))?;

        let deadline = Instant::now() + Duration::from_secs(1);
        let mut buf = [0u8; 64];
        while Instant::now() < deadline {
            let n = self
                .t
                .read_timeout(&mut buf, Duration::from_millis(100))
                .map_err(|e| HidppError::Io(e.to_string()))?;
            if n < 4 {
                continue;
            }
            let r = &buf[..n];
            if self.verbose {
                println!("    <- {}", hex(r));
            }
            if r[1] != self.index {
                continue;
            }
            // HID++ 2.0 reply to us.
            if r[2] == feature && r[3] == fn_sw && (r[0] == 0x11 || r[0] == 0x10) {
                let mut out = [0u8; 16];
                let len = (n - 4).min(16);
                out[..len].copy_from_slice(&r[4..4 + len]);
                return Ok(out);
            }
            // HID++ 2.0 error: [id, idx, 0xFF, feature, fn|sw, code]
            if n >= 6 && r[2] == 0xFF && r[3] == feature && r[4] == fn_sw {
                return Err(HidppError::Device(r[5]));
            }
            // HID++ 1.0 error: [0x10, idx, 0x8F, feature, fn|sw, code]
            if n >= 6 && r[0] == 0x10 && r[2] == 0x8F && r[3] == feature && r[4] == fn_sw {
                return Err(HidppError::Device(r[5]));
            }
            // Anything else is another app's traffic or a notification.
        }
        Err(HidppError::Timeout)
    }

    /// IRoot ping: returns the protocol version (major, minor).
    pub fn ping(&mut self) -> Result<(u8, u8), HidppError> {
        let r = self.request(0x00, 0x1, &[0, 0, 0xAA])?;
        Ok((r[0], r[1]))
    }

    /// IRoot getFeature: returns `(index, type, version)`, or `None` if absent.
    pub fn feature(&mut self, id: u16) -> Result<Option<(u8, u8, u8)>, HidppError> {
        let r = self.request(0x00, 0x0, &id.to_be_bytes())?;
        Ok((r[0] != 0).then_some((r[0], r[1], r[2])))
    }

    /// Device name over 0x0005 (fn0 length, fn1 chunks).
    pub fn name(&mut self) -> Result<Option<String>, HidppError> {
        let Some((idx, _, _)) = self.feature(0x0005)? else {
            return Ok(None);
        };
        let len = usize::from(self.request(idx, 0x0, &[])?[0]);
        let mut name = Vec::with_capacity(len);
        while name.len() < len {
            let offset = u8::try_from(name.len()).unwrap_or(u8::MAX);
            let chunk = self.request(idx, 0x1, &[offset])?;
            let take = (len - name.len()).min(16);
            name.extend_from_slice(&chunk[..take]);
        }
        Ok(Some(String::from_utf8_lossy(&name).into_owned()))
    }
}

/// Names of running vendor apps that may hold or fight over the devices.
pub fn vendor_apps_running() -> Vec<String> {
    let Ok(out) = std::process::Command::new("tasklist")
        .args(["/FO", "CSV", "/NH"])
        .output()
    else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut found: Vec<String> = text
        .lines()
        .filter_map(|l| l.split(',').next())
        .map(|n| n.trim_matches('"').to_owned())
        .filter(|n| {
            let l = n.to_ascii_lowercase();
            l.contains("lghub") || l.contains("ngenuity") || l.contains("logioptions")
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

/// Prints a one-line summary of vendor apps, for the spike write-ups.
pub fn print_vendor_apps() {
    let apps = vendor_apps_running();
    if apps.is_empty() {
        println!("vendor apps running: none (G HUB / NGENUITY closed)");
    } else {
        println!("vendor apps running: {}", apps.join(", "));
    }
}
