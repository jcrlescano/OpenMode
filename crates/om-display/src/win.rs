//! Windows monitors: CCD (`QueryDisplayConfig`) for the active paths and
//! their exact refresh rates, GDI for the mode list, the GPU name and the
//! gamma ramp, and the registry for the EDID. Writes only desktop sizes and
//! scaling (`set_desktops`), never to Windows' saved layout.

use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use om_core::{Desktop, Error, Mode, Result, Scaling};
use om_protocols::color::{self, Ramp};
use windows_sys::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_MODE_INFO,
    DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SCALING_ASPECTRATIOCENTEREDMAX, DISPLAYCONFIG_SCALING_CENTERED,
    DISPLAYCONFIG_SCALING_STRETCHED, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
    QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig, SDC_ALLOW_CHANGES, SDC_APPLY,
    SDC_USE_DATABASE_CURRENT, SDC_USE_SUPPLIED_DISPLAY_CONFIG, SDC_VALIDATE, SetDisplayConfig,
};
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
use windows_sys::Win32::Graphics::Gdi::{
    CreateDCW, DEVMODEW, DISPLAY_DEVICEW, DeleteDC, EnumDisplayDevicesW, EnumDisplaySettingsExW,
};
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_BINARY, RegGetValueW};
use windows_sys::Win32::UI::ColorSystem::GetDeviceGammaRamp;

use crate::{DisplayBackend, MonitorInfo};

/// The real backend.
#[derive(Debug, Default)]
pub struct WinDisplays;

impl WinDisplays {
    pub fn new() -> Self {
        Self
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn from_wide(w: &[u16]) -> String {
    let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..end])
}

fn win_err(what: &str, code: u32) -> Error {
    Error::Io(format!("{what} failed (Windows error {code})"))
}

/// The active CCD paths and their modes.
fn query() -> Result<(Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>)> {
    // The topology can change between the size query and the query: retry.
    for _ in 0..4 {
        let (mut np, mut nm) = (0u32, 0u32);
        // SAFETY: both out-pointers are valid u32s.
        let rc = unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) };
        if rc != ERROR_SUCCESS {
            return Err(win_err("GetDisplayConfigBufferSizes", rc));
        }
        // SAFETY: both are plain C structs for which all-zero is a valid value.
        let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> = vec![unsafe { zeroed() }; np as usize];
        // SAFETY: as above.
        let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = vec![unsafe { zeroed() }; nm as usize];
        // SAFETY: the arrays hold `np` and `nm` elements, as the counts say;
        // the topology pointer may be null with QDC_ONLY_ACTIVE_PATHS.
        let rc = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut np,
                paths.as_mut_ptr(),
                &mut nm,
                modes.as_mut_ptr(),
                null_mut(),
            )
        };
        if rc == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if rc != ERROR_SUCCESS {
            return Err(win_err("QueryDisplayConfig", rc));
        }
        paths.truncate(np as usize);
        modes.truncate(nm as usize);
        return Ok((paths, modes));
    }
    Err(Error::Io("the display layout kept changing".into()))
}

fn target_name(p: &DISPLAYCONFIG_PATH_INFO) -> Result<DISPLAYCONFIG_TARGET_DEVICE_NAME> {
    // SAFETY: a plain C struct; all-zero is valid.
    let mut t: DISPLAYCONFIG_TARGET_DEVICE_NAME = unsafe { zeroed() };
    t.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
        size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
        adapterId: p.targetInfo.adapterId,
        id: p.targetInfo.id,
    };
    // SAFETY: the header's size matches the struct it heads.
    let rc = unsafe { DisplayConfigGetDeviceInfo(&mut t.header) };
    if rc != 0 {
        return Err(win_err("DisplayConfigGetDeviceInfo(target)", rc as u32));
    }
    Ok(t)
}

/// HDR on? Bit 1 of the advanced-colour flags is "enabled"; `None` if the
/// query fails (older Windows, some virtual displays).
fn hdr(p: &DISPLAYCONFIG_PATH_INFO) -> Option<bool> {
    // SAFETY: a plain C struct; all-zero is valid.
    let mut a: DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO = unsafe { zeroed() };
    a.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
        size: size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32,
        adapterId: p.targetInfo.adapterId,
        id: p.targetInfo.id,
    };
    // SAFETY: the header's size matches the struct it heads.
    if unsafe { DisplayConfigGetDeviceInfo(&mut a.header) } != 0 {
        return None;
    }
    // SAFETY: the union is a plain u32 of flags.
    let flags = unsafe { a.Anonymous.value };
    Some(flags & 0b10 != 0)
}

fn source_name(p: &DISPLAYCONFIG_PATH_INFO) -> Result<String> {
    // SAFETY: a plain C struct; all-zero is valid.
    let mut s: DISPLAYCONFIG_SOURCE_DEVICE_NAME = unsafe { zeroed() };
    s.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
        size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
        adapterId: p.sourceInfo.adapterId,
        id: p.sourceInfo.id,
    };
    // SAFETY: the header's size matches the struct it heads.
    let rc = unsafe { DisplayConfigGetDeviceInfo(&mut s.header) };
    if rc != 0 {
        return Err(win_err("DisplayConfigGetDeviceInfo(source)", rc as u32));
    }
    Ok(from_wide(&s.viewGdiDeviceName))
}

/// The GPU name for a GDI source (`\\.\DISPLAY1` → `NVIDIA GeForce …`).
fn gpu_name(gdi: &str) -> String {
    for i in 0.. {
        // SAFETY: a plain C struct; all-zero is valid, and `cb` is set.
        let mut d: DISPLAY_DEVICEW = unsafe { zeroed() };
        d.cb = size_of::<DISPLAY_DEVICEW>() as u32;
        // SAFETY: `d` is a valid DISPLAY_DEVICEW with `cb` set; a null device lists adapters.
        if unsafe { EnumDisplayDevicesW(null(), i, &mut d, 0) } == 0 {
            break;
        }
        if from_wide(&d.DeviceName) == gdi {
            return from_wide(&d.DeviceString);
        }
    }
    String::new()
}

/// Every mode GDI lists for the source, deduplicated, largest first.
fn mode_list(gdi: &str) -> Vec<Mode> {
    let name = wide(gdi);
    let mut out = Vec::new();
    for i in 0.. {
        // SAFETY: a plain C struct; all-zero is valid, and `dmSize` is set.
        let mut dm: DEVMODEW = unsafe { zeroed() };
        dm.dmSize = size_of::<DEVMODEW>() as u16;
        // SAFETY: `name` is NUL-terminated and `dm` is a valid DEVMODEW.
        if unsafe { EnumDisplaySettingsExW(name.as_ptr(), i, &mut dm, 0) } == 0 {
            break;
        }
        // Interlaced and low-colour duplicates add nothing a profile can use.
        if dm.dmBitsPerPel != 32 || dm.dmDisplayFrequency <= 1 {
            continue;
        }
        out.push(Mode::new(
            dm.dmPelsWidth,
            dm.dmPelsHeight,
            dm.dmDisplayFrequency * 1000,
        ));
    }
    out.sort_by(|a, b| b.cmp(a));
    out.dedup();
    out
}

/// The EDID from the monitor's registry key. The device path looks like
/// `\\?\DISPLAY#GSM5C8C#5&1a2b&0&UID4353#{guid}`.
fn edid(pnp_id: &str, instance: &str) -> Option<Vec<u8>> {
    let key = wide(&format!(
        "SYSTEM\\CurrentControlSet\\Enum\\DISPLAY\\{pnp_id}\\{instance}\\Device Parameters"
    ));
    let value = wide("EDID");
    let mut buf = vec![0u8; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: the strings are NUL-terminated, `buf` holds `len` bytes, and
    // the type out-pointer may be null.
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_BINARY,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    buf.truncate(len as usize);
    Some(buf)
}

/// `(pnp id, instance)` from a monitor device path.
fn split_path(path: &str) -> Option<(String, String)> {
    let mut parts = path.split('#');
    let _ = parts.next()?; // \\?\DISPLAY
    let pnp = parts.next()?;
    let inst = parts.next()?;
    Some((pnp.to_owned(), inst.to_owned()))
}

impl DisplayBackend for WinDisplays {
    fn monitors(&mut self) -> Result<Vec<MonitorInfo>> {
        let (paths, modes) = query()?;
        let mut out = Vec::new();
        for p in &paths {
            let t = target_name(p)?;
            let path = from_wide(&t.monitorDevicePath);
            let Some((pnp_id, instance)) = split_path(&path) else {
                continue;
            };
            let gdi_name = source_name(p)?;
            // SAFETY: reading the union's index field, which CCD always sets
            // (the virtual-mode-aware variant isn't asked for).
            let idx = unsafe { p.sourceInfo.Anonymous.modeInfoIdx } as usize;
            let (width, height) = match modes.get(idx) {
                Some(m) if m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE => {
                    // SAFETY: `infoType` says this entry is a source mode.
                    let s = unsafe { m.Anonymous.sourceMode };
                    (s.width, s.height)
                }
                _ => continue,
            };
            let r = p.targetInfo.refreshRate;
            let refresh_mhz = if r.Denominator == 0 {
                0
            } else {
                ((u64::from(r.Numerator) * 1000 + u64::from(r.Denominator) / 2)
                    / u64::from(r.Denominator)) as u32
            };
            out.push(MonitorInfo {
                edid: edid(&pnp_id, &instance),
                hdr: hdr(p),
                friendly_name: from_wide(&t.monitorFriendlyDeviceName),
                gpu: gpu_name(&gdi_name),
                current: Mode::new(width, height, refresh_mhz),
                modes: mode_list(&gdi_name),
                pnp_id,
                instance,
                gdi_name,
            });
        }
        Ok(out)
    }

    fn gamma_ramp(&mut self, gdi_name: &str) -> Result<Ramp> {
        let name = wide(gdi_name);
        // SAFETY: `name` is NUL-terminated; the other arguments may be null.
        let dc = unsafe { CreateDCW(null(), name.as_ptr(), null(), null()) };
        if dc.is_null() {
            return Err(Error::Io(format!("can't open {gdi_name}")));
        }
        let mut flat = [0u16; 768];
        // SAFETY: `dc` is a live display DC and `flat` is the 3 × 256 WORD buffer GDI expects.
        let ok = unsafe { GetDeviceGammaRamp(dc, flat.as_mut_ptr().cast()) };
        // SAFETY: `dc` came from CreateDCW and is deleted once.
        unsafe { DeleteDC(dc) };
        if ok == 0 {
            return Err(Error::Io(format!(
                "can't read the gamma ramp of {gdi_name}"
            )));
        }
        Ok(color::from_flat(&flat))
    }

    fn set_desktops(&mut self, changes: &[(String, Desktop)]) -> Result<()> {
        if changes.is_empty() {
            return Ok(());
        }
        let (mut paths, mut modes) = query()?;
        let mut found = 0;
        for p in &mut paths {
            let name = source_name(p)?;
            let Some((_, d)) = changes.iter().find(|(g, _)| *g == name) else {
                continue;
            };
            p.targetInfo.scaling = ccd_scaling(d.scaling)?;
            // SAFETY: a plain index field (not the virtual-mode-aware variant).
            let si = unsafe { p.sourceInfo.Anonymous.modeInfoIdx } as usize;
            let m = modes
                .get_mut(si)
                .filter(|m| m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE)
                .ok_or_else(|| Error::Io(format!("{name} has no desktop mode")))?;
            // `infoType` says this is the source mode. Only the desktop size
            // changes; the target mode (the signal) is kept, so the GPU scales.
            m.Anonymous.sourceMode.width = d.width;
            m.Anonymous.sourceMode.height = d.height;
            found += 1;
        }
        if found != changes.len() {
            return Err(Error::Disconnected);
        }
        // Validated first; never saved to Windows' database (temporary).
        let base = SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES;
        set_config(&paths, &modes, base | SDC_VALIDATE)
            .map_err(|e| Error::InvalidValue(format!("Windows refuses this layout: {e}")))?;
        set_config(&paths, &modes, base | SDC_APPLY)
    }

    fn restore_layout(&mut self) -> Result<()> {
        // SAFETY: no arrays are passed with SDC_USE_DATABASE_CURRENT.
        let rc =
            unsafe { SetDisplayConfig(0, null(), 0, null(), SDC_APPLY | SDC_USE_DATABASE_CURRENT) };
        if rc != 0 {
            return Err(win_err("SetDisplayConfig(saved layout)", rc as u32));
        }
        Ok(())
    }
}

/// The CCD value for `s`. Integer scaling isn't in CCD (it's NVIDIA's own).
fn ccd_scaling(s: Scaling) -> Result<i32> {
    Ok(match s {
        Scaling::Aspect => DISPLAYCONFIG_SCALING_ASPECTRATIOCENTEREDMAX,
        Scaling::Fullscreen => DISPLAYCONFIG_SCALING_STRETCHED,
        Scaling::None => DISPLAYCONFIG_SCALING_CENTERED,
        Scaling::Integer => return Err(Error::Unsupported),
    })
}

fn set_config(
    paths: &[DISPLAYCONFIG_PATH_INFO],
    modes: &[DISPLAYCONFIG_MODE_INFO],
    flags: u32,
) -> Result<()> {
    // SAFETY: each array goes with its own length.
    let rc = unsafe {
        SetDisplayConfig(
            paths.len() as u32,
            paths.as_ptr(),
            modes.len() as u32,
            modes.as_ptr(),
            flags,
        )
    };
    if rc != 0 {
        return Err(win_err("SetDisplayConfig", rc as u32));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_monitor_paths() {
        let p = r"\\?\DISPLAY#GSM5C8C#5&1a2b3c&0&UID4353#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
        assert_eq!(
            split_path(p),
            Some(("GSM5C8C".into(), "5&1a2b3c&0&UID4353".into()))
        );
        assert_eq!(split_path("nonsense"), None);
    }
}
