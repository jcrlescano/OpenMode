//! NVIDIA digital vibrance and hue through NVAPI (spike S6, read-only).
//!
//! `nvapi64.dll` ships with the NVIDIA driver; it is loaded from System32 at
//! runtime and every function is looked up by id through
//! `nvapi_QueryInterface`. The ids and struct layouts are facts from NVIDIA's
//! own NVAPI SDK headers (github.com/NVIDIA/nvapi, MIT); no SDK code is
//! copied or linked (DECISIONS #5).

use std::ffi::{CString, c_void};
use std::mem::size_of;

use om_core::{Error, Result};
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};

/// Function ids. The first three are in NVIDIA's public `nvapi_interface.h`;
/// the vibrance and hue ones are private to the driver and come from
/// NvAPIWrapper's id table (MIT), cross-checked with vibranceGUI. On the
/// RTX 4070 Ti the getters answer with correctly versioned structs.
mod id {
    pub const INITIALIZE: u32 = 0x0150_E828;
    pub const UNLOAD: u32 = 0xD22B_DD7E;
    pub const GET_ASSOCIATED_NVIDIA_DISPLAY_HANDLE: u32 = 0x35C2_9134;
    pub const GET_DVC_INFO: u32 = 0x4085_DE45;
    pub const GET_DVC_INFO_EX: u32 = 0x0E45_002D;
    pub const SET_DVC_LEVEL: u32 = 0x1724_09B4;
    pub const SET_DVC_LEVEL_EX: u32 = 0x4A82_C2B1;
    pub const GET_HUE_INFO: u32 = 0x95B6_4341;
    pub const SET_HUE_ANGLE: u32 = 0xF5A0_F22C;
}

/// `NVAPI_OK`.
const OK: i32 = 0;

/// A struct version word: its size, and version `v` in the high half.
const fn version<T>(v: u32) -> u32 {
    size_of::<T>() as u32 | (v << 16)
}

/// `NV_DISPLAY_DVC_INFO` (v1).
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
struct DvcInfo {
    version: u32,
    current: u32,
    min: u32,
    max: u32,
}

/// `NV_DISPLAY_DVC_INFO_EX` (v1): signed, with the default level.
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
struct DvcInfoEx {
    version: u32,
    current: i32,
    min: i32,
    max: i32,
    default: i32,
}

/// `NV_DISPLAY_HUE_INFO` (v1), in degrees.
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
struct HueInfo {
    version: u32,
    current: u32,
    default: u32,
}

type QueryInterface = unsafe extern "C" fn(u32) -> *const c_void;
type NoArgs = unsafe extern "C" fn() -> i32;
type GetHandle = unsafe extern "C" fn(*const u8, *mut *mut c_void) -> i32;
type GetInfo<T> = unsafe extern "C" fn(*mut c_void, u32, *mut T) -> i32;
type SetInfo<T> = unsafe extern "C" fn(*mut c_void, u32, *const T) -> i32;
type SetValue = unsafe extern "C" fn(*mut c_void, u32, i32) -> i32;

/// Vibrance as the driver reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Vibrance {
    pub current: i32,
    pub min: i32,
    pub max: i32,
    /// The neutral level (NVIDIA panel's 50 %), if the driver says.
    pub default: Option<i32>,
    /// Read with the `Ex` getter (signed range) or the old one.
    pub extended: bool,
}

/// Hue in degrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hue {
    pub current: u32,
    pub default: u32,
}

/// A loaded, initialised NVAPI. Unloaded on drop.
#[derive(Debug)]
pub struct Nvapi {
    lib: HMODULE,
    qi: QueryInterface,
}

fn status(what: &str, rc: i32) -> Result<()> {
    if rc == OK {
        Ok(())
    } else {
        Err(Error::Io(format!("NVAPI {what} returned {rc}")))
    }
}

impl Nvapi {
    /// Loads `nvapi64.dll` from System32 and initialises it. Fails when no
    /// NVIDIA driver is installed.
    pub fn load() -> Result<Self> {
        let name: Vec<u16> = "nvapi64.dll\0".encode_utf16().collect();
        // SAFETY: `name` is NUL-terminated; System32 only, so no planted copy loads.
        let lib = unsafe {
            LoadLibraryExW(
                name.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if lib.is_null() {
            return Err(Error::Unsupported);
        }
        // SAFETY: `lib` is loaded; the name is a NUL-terminated ASCII string.
        let Some(qi) = (unsafe { GetProcAddress(lib, c"nvapi_QueryInterface".as_ptr().cast()) })
        else {
            // SAFETY: loaded above, freed once.
            unsafe { FreeLibrary(lib) };
            return Err(Error::Unsupported);
        };
        // SAFETY: `nvapi_QueryInterface` has this signature in every NVAPI.
        let qi: QueryInterface = unsafe { std::mem::transmute(qi) };
        let n = Self { lib, qi };
        let init: NoArgs = n.func(id::INITIALIZE)?;
        // SAFETY: NvAPI_Initialize takes no arguments.
        status("Initialize", unsafe { init() })?;
        Ok(n)
    }

    /// Looks a function up by id.
    fn func<F: Copy>(&self, id: u32) -> Result<F> {
        // SAFETY: QueryInterface takes any id and returns null if unknown.
        let p = unsafe { (self.qi)(id) };
        if p.is_null() {
            return Err(Error::Unsupported);
        }
        debug_assert_eq!(size_of::<F>(), size_of::<*const c_void>());
        // SAFETY: `F` is the function-pointer type documented for this id.
        Ok(unsafe { std::mem::transmute_copy(&p) })
    }

    /// The NVIDIA display handle for a GDI output (`\\.\DISPLAY1`).
    pub fn display(&self, gdi_name: &str) -> Result<NvDisplay> {
        let f: GetHandle = self.func(id::GET_ASSOCIATED_NVIDIA_DISPLAY_HANDLE)?;
        let name = CString::new(gdi_name).map_err(|_| Error::InvalidValue(gdi_name.into()))?;
        let mut h = std::ptr::null_mut();
        // SAFETY: `name` is NUL-terminated and `h` is a valid out-pointer.
        status("GetAssociatedNvidiaDisplayHandle", unsafe {
            f(name.as_ptr().cast(), &mut h)
        })?;
        Ok(NvDisplay(h))
    }

    /// The display's vibrance on the old (v1, unsigned) scale only.
    pub fn vibrance_v1(&self, d: NvDisplay) -> Result<Vibrance> {
        let f: GetInfo<DvcInfo> = self.func(id::GET_DVC_INFO)?;
        let mut i = DvcInfo {
            version: version::<DvcInfo>(1),
            ..Default::default()
        };
        // SAFETY: `i` is the versioned v1 struct this getter fills.
        status("GetDVCInfo", unsafe { f(d.0, 0, &mut i) })?;
        Ok(Vibrance {
            current: i.current as i32,
            min: i.min as i32,
            max: i.max as i32,
            default: None,
            extended: false,
        })
    }

    /// The display's vibrance (the `Ex` getter first, then the old one).
    pub fn vibrance(&self, d: NvDisplay) -> Result<Vibrance> {
        if let Ok(f) = self.func::<GetInfo<DvcInfoEx>>(id::GET_DVC_INFO_EX) {
            let mut i = DvcInfoEx {
                version: version::<DvcInfoEx>(1),
                ..Default::default()
            };
            // SAFETY: `i` is the versioned struct this getter fills; output 0 = the display's own.
            if unsafe { f(d.0, 0, &mut i) } == OK {
                return Ok(Vibrance {
                    current: i.current,
                    min: i.min,
                    max: i.max,
                    default: Some(i.default),
                    extended: true,
                });
            }
        }
        let f: GetInfo<DvcInfo> = self.func(id::GET_DVC_INFO)?;
        let mut i = DvcInfo {
            version: version::<DvcInfo>(1),
            ..Default::default()
        };
        // SAFETY: as above, for the v1 struct.
        status("GetDVCInfo", unsafe { f(d.0, 0, &mut i) })?;
        Ok(Vibrance {
            current: i.current as i32,
            min: i.min as i32,
            max: i.max as i32,
            default: None,
            extended: false,
        })
    }

    /// The display's hue angle.
    pub fn hue(&self, d: NvDisplay) -> Result<Hue> {
        let f: GetInfo<HueInfo> = self.func(id::GET_HUE_INFO)?;
        let mut i = HueInfo {
            version: version::<HueInfo>(1),
            ..Default::default()
        };
        // SAFETY: `i` is the versioned struct this getter fills.
        status("GetHUEInfo", unsafe { f(d.0, 0, &mut i) })?;
        Ok(Hue {
            current: i.current,
            default: i.default,
        })
    }
}

impl Nvapi {
    /// Sets the vibrance level (within the range `vibrance` reports) and
    /// reads it back. The caller shows the before-value and has the user's OK.
    pub fn set_vibrance(&self, d: NvDisplay, level: i32) -> Result<Vibrance> {
        let now = self.vibrance(d)?;
        if level < now.min || level > now.max {
            return Err(Error::InvalidValue(format!(
                "vibrance {level} is outside {}..={}",
                now.min, now.max
            )));
        }
        if now.extended {
            let f: SetInfo<DvcInfoEx> = self.func(id::SET_DVC_LEVEL_EX)?;
            let i = DvcInfoEx {
                version: version::<DvcInfoEx>(1),
                current: level,
                min: now.min,
                max: now.max,
                default: now.default.unwrap_or_default(),
            };
            // SAFETY: the setter reads the same versioned struct the getter fills.
            status("SetDVCLevelEx", unsafe { f(d.0, 0, &i) })?;
        } else {
            let f: SetValue = self.func(id::SET_DVC_LEVEL)?;
            // SAFETY: (handle, output, level), as documented for this id.
            status("SetDVCLevel", unsafe { f(d.0, 0, level) })?;
        }
        self.vibrance(d)
    }

    /// Sets vibrance with the old setter, on the v1 scale (0 = neutral), and
    /// reads it back on that scale.
    pub fn set_vibrance_v1(&self, d: NvDisplay, level: i32) -> Result<Vibrance> {
        let now = self.vibrance_v1(d)?;
        if level < now.min || level > now.max {
            return Err(Error::InvalidValue(format!(
                "v1 vibrance {level} is outside {}..={}",
                now.min, now.max
            )));
        }
        let f: SetValue = self.func(id::SET_DVC_LEVEL)?;
        // SAFETY: (handle, output, level), as documented for this id.
        status("SetDVCLevel", unsafe { f(d.0, 0, level) })?;
        self.vibrance_v1(d)
    }

    /// Sets the hue angle (0–359°) and reads it back.
    pub fn set_hue(&self, d: NvDisplay, degrees: u32) -> Result<Hue> {
        if degrees > 359 {
            return Err(Error::InvalidValue(format!(
                "hue {degrees}° is outside 0..=359"
            )));
        }
        self.hue(d)?;
        let f: SetValue = self.func(id::SET_HUE_ANGLE)?;
        // SAFETY: (handle, output, angle), as documented for this id.
        status("SetHUEAngle", unsafe { f(d.0, 0, degrees as i32) })?;
        self.hue(d)
    }
}

impl Drop for Nvapi {
    fn drop(&mut self) {
        if let Ok(unload) = self.func::<NoArgs>(id::UNLOAD) {
            // SAFETY: NvAPI_Unload takes no arguments; called once.
            unsafe { unload() };
        }
        // SAFETY: loaded in `load`, freed once.
        unsafe { FreeLibrary(self.lib) };
    }
}

/// An NVIDIA display handle (valid while the `Nvapi` it came from lives).
#[derive(Debug, Clone, Copy)]
pub struct NvDisplay(*mut c_void);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn struct_versions_match_the_sdk() {
        assert_eq!(version::<DvcInfo>(1), 0x0001_0010);
        assert_eq!(version::<DvcInfoEx>(1), 0x0001_0014);
        assert_eq!(version::<HueInfo>(1), 0x0001_000C);
    }
}
