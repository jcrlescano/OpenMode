use std::ffi::CString;
use std::fmt;
use std::time::Duration;

use hidapi::{HidApi, HidDevice};
use om_core::{Error, Result};

use crate::{HidInfo, Transport};

fn io(e: hidapi::HidError) -> Error {
    Error::Io(e.to_string())
}

/// Entry point to the OS HID stack.
pub struct HidBackend {
    api: HidApi,
}

impl fmt::Debug for HidBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HidBackend").finish_non_exhaustive()
    }
}

impl HidBackend {
    pub fn new() -> Result<Self> {
        Ok(Self {
            api: HidApi::new().map_err(io)?,
        })
    }

    /// Lists every HID interface, sorted by VID, PID, usage page, usage, path.
    pub fn enumerate(&mut self) -> Result<Vec<HidInfo>> {
        self.api.refresh_devices().map_err(io)?;
        let mut list: Vec<HidInfo> = self
            .api
            .device_list()
            .map(|d| {
                let path = d.path().to_string_lossy().into_owned();
                let (in_len, out_len) = report_lengths(&path);
                HidInfo {
                    vid: d.vendor_id(),
                    pid: d.product_id(),
                    usage_page: d.usage_page(),
                    usage: d.usage(),
                    in_len,
                    out_len,
                    serial: d
                        .serial_number()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                    manufacturer: d.manufacturer_string().map(str::to_owned),
                    product: d.product_string().map(str::to_owned),
                    interface: d.interface_number(),
                    path,
                }
            })
            .collect();
        list.sort_by(|a, b| {
            (a.vid, a.pid, a.usage_page, a.usage, &a.path).cmp(&(
                b.vid,
                b.pid,
                b.usage_page,
                b.usage,
                &b.path,
            ))
        });
        list.dedup_by(|a, b| a.path == b.path);
        Ok(list)
    }

    /// Opens one interface for reading and writing (shared access).
    pub fn open(&self, info: &HidInfo) -> Result<HidTransport> {
        let path = CString::new(info.path.as_str())
            .map_err(|_| Error::InvalidValue("HID path contains a NUL byte".into()))?;
        let dev = self.api.open_path(&path).map_err(io)?;
        Ok(HidTransport {
            dev,
            info: info.clone(),
        })
    }
}

#[cfg(windows)]
fn report_lengths(path: &str) -> (u16, u16) {
    crate::caps::report_lengths(path).unwrap_or((0, 0))
}

#[cfg(not(windows))]
fn report_lengths(_path: &str) -> (u16, u16) {
    (0, 0)
}

/// An open hidapi device.
pub struct HidTransport {
    dev: HidDevice,
    info: HidInfo,
}

impl fmt::Debug for HidTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HidTransport")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

impl Transport for HidTransport {
    fn info(&self) -> &HidInfo {
        &self.info
    }

    fn write(&mut self, report: &[u8]) -> Result<usize> {
        // Windows wants the full output-report length; pad short reports with zeros.
        let want = usize::from(self.info.out_len);
        if want > report.len() {
            let mut padded = report.to_vec();
            padded.resize(want, 0);
            self.dev.write(&padded).map_err(io)
        } else {
            self.dev.write(report).map_err(io)
        }
    }

    fn read_timeout(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize> {
        let ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
        self.dev.read_timeout(buf, ms).map_err(io)
    }

    fn send_feature(&mut self, report: &[u8]) -> Result<()> {
        self.dev.send_feature_report(report).map_err(io)
    }

    fn get_feature(&mut self, buf: &mut [u8]) -> Result<usize> {
        self.dev.get_feature_report(buf).map_err(io)
    }
}

impl HidTransport {
    /// The interface's HID report descriptor (reconstructed by the OS backend).
    pub fn report_descriptor(&self) -> Result<Vec<u8>> {
        let mut buf = vec![0u8; 4096];
        let n = self.dev.get_report_descriptor(&mut buf).map_err(io)?;
        buf.truncate(n);
        Ok(buf)
    }
}
