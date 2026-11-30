//! HID transport layer.
//!
//! - [`Transport`]: the only thing drivers see. One open HID interface.
//! - [`HidBackend`] / [`HidTransport`]: the real implementation over `hidapi`
//!   with its pure-Rust `windows-native` backend (shared access, no C toolchain).
//! - [`MockTransport`]: a scripted request → reply transport for driver tests.

mod backend;
#[cfg(windows)]
mod caps;
pub mod descriptor;
mod mock;

use std::time::Duration;

use om_core::{Error, Result};

pub use backend::{HidBackend, HidTransport};
pub use mock::{MockTransport, Step};

/// One HID interface (a top-level collection on Windows), as enumerated.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HidInfo {
    pub vid: u16,
    pub pid: u16,
    pub usage_page: u16,
    pub usage: u16,
    /// Input report length in bytes, including the report-id byte (0 if unknown).
    pub in_len: u16,
    /// Output report length in bytes, including the report-id byte (0 if unknown).
    pub out_len: u16,
    /// OS path used to open the interface.
    pub path: String,
    pub serial: Option<String>,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    /// USB interface number, -1 when the OS does not say.
    pub interface: i32,
}

impl HidInfo {
    /// True when VID, usage page and usage all match.
    pub fn is(&self, vid: u16, usage_page: u16, usage: u16) -> bool {
        self.vid == vid && self.usage_page == usage_page && self.usage == usage
    }

    /// True for vendor-defined usage pages (`0xFF00..=0xFFFF`), where the
    /// control protocols live.
    pub fn is_vendor_page(&self) -> bool {
        self.usage_page >= 0xFF00
    }
}

/// One open HID interface.
///
/// Every call is blocking. The engine owns transports on its single worker
/// thread, so implementations need neither `Send` nor locking.
pub trait Transport {
    fn info(&self) -> &HidInfo;

    /// Sends one output report. `report[0]` is the report id.
    fn write(&mut self, report: &[u8]) -> Result<usize>;

    /// Waits up to `timeout` for one input report and copies it into `buf`
    /// (report id first). Returns the number of bytes, or `Ok(0)` when nothing
    /// arrived in time.
    fn read_timeout(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize>;

    /// Sends one feature report (SET_REPORT). `report[0]` is the report id.
    /// Protocols that talk through output and input reports never call it.
    fn send_feature(&mut self, report: &[u8]) -> Result<()> {
        let _ = report;
        Err(Error::Unsupported)
    }

    /// Reads one feature report (GET_REPORT) into `buf`. `buf[0]` holds the
    /// report id to ask for and stays first in the answer. Returns the
    /// number of bytes.
    fn get_feature(&mut self, buf: &mut [u8]) -> Result<usize> {
        let _ = buf;
        Err(Error::Unsupported)
    }
}

impl<T: Transport + ?Sized> Transport for Box<T> {
    fn info(&self) -> &HidInfo {
        (**self).info()
    }
    fn write(&mut self, report: &[u8]) -> Result<usize> {
        (**self).write(report)
    }
    fn read_timeout(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize> {
        (**self).read_timeout(buf, timeout)
    }
    fn send_feature(&mut self, report: &[u8]) -> Result<()> {
        (**self).send_feature(report)
    }
    fn get_feature(&mut self, buf: &mut [u8]) -> Result<usize> {
        (**self).get_feature(buf)
    }
}

/// Formats bytes as space-separated upper-case hex, e.g. `11 FF 00 0A`.
pub fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 3);
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        s.push_str(&format!("{b:02X}"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_formats() {
        assert_eq!(hex(&[]), "");
        assert_eq!(hex(&[0x11, 0xFF, 0x00, 0x0A]), "11 FF 00 0A");
    }

    #[test]
    fn info_matching() {
        let info = HidInfo {
            vid: 0x046D,
            usage_page: 0xFF00,
            usage: 2,
            ..Default::default()
        };
        assert!(info.is(0x046D, 0xFF00, 2));
        assert!(!info.is(0x046D, 0xFF00, 1));
        assert!(info.is_vendor_page());
        assert!(
            !HidInfo {
                usage_page: 0x0001,
                ..Default::default()
            }
            .is_vendor_page()
        );
    }
}
