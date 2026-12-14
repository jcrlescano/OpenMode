//! Windows' own mouse settings: "Pointer speed" (the 1–20 slider in Mouse
//! Properties) and "Enhance pointer precision" (acceleration).
//!
//! These belong to Windows, not to a mouse: there is one value for every
//! mouse connected, and no device stores it. So a profile keeps them once,
//! next to its devices (`[pointer]` in the profile file), and the last
//! profile applied decides them for all mice.
//!
//! Like monitor resolutions, the change is temporary: it isn't saved to
//! Windows' settings, and OpenMode puts Windows' own values back when no
//! profile sets them, on exit, and on the next start after a crash.

use om_core::Result;
use serde::{Deserialize, Serialize};

/// The slowest pointer speed Windows takes.
pub const SPEED_MIN: u8 = 1;
/// The fastest pointer speed Windows takes.
pub const SPEED_MAX: u8 = 20;
/// Windows' default pointer speed (the middle notch: no scaling).
pub const SPEED_DEFAULT: u8 = 10;

/// Windows' pointer settings as they are now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointerSettings {
    /// Pointer speed, 1–20.
    pub speed: u8,
    /// "Enhance pointer precision" (mouse acceleration).
    pub enhance_precision: bool,
}

impl Default for PointerSettings {
    /// What a fresh Windows install has.
    fn default() -> Self {
        Self {
            speed: SPEED_DEFAULT,
            enhance_precision: true,
        }
    }
}

/// True if Windows takes `speed`.
pub fn valid_speed(speed: u8) -> bool {
    (SPEED_MIN..=SPEED_MAX).contains(&speed)
}

/// The OS side. The engine owns one; tests use [`MockPointer`].
pub trait PointerBackend {
    fn get(&mut self) -> Result<PointerSettings>;
    /// Sets both values for this session (not saved to Windows' settings).
    fn set(&mut self, s: PointerSettings) -> Result<()>;
}

/// A pretend Windows for tests: keeps the values and every write.
#[derive(Debug, Clone, Default)]
pub struct MockPointer {
    pub now: PointerSettings,
    pub sets: Vec<PointerSettings>,
}

impl PointerBackend for MockPointer {
    fn get(&mut self) -> Result<PointerSettings> {
        Ok(self.now)
    }
    fn set(&mut self, s: PointerSettings) -> Result<()> {
        self.now = s;
        self.sets.push(s);
        Ok(())
    }
}

#[cfg(windows)]
pub use win::WinPointer;

#[cfg(windows)]
mod win {
    use core::ffi::c_void;

    use om_core::{Error, Result};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETMOUSE, SPI_GETMOUSESPEED, SPI_SETMOUSE, SPI_SETMOUSESPEED, SPIF_SENDCHANGE,
        SystemParametersInfoW,
    };

    use super::{PointerBackend, PointerSettings, valid_speed};

    /// `SystemParametersInfoW`, the calls Mouse Properties makes.
    #[derive(Debug, Default)]
    pub struct WinPointer;

    impl WinPointer {
        pub fn new() -> Self {
            Self
        }
    }

    fn last_error(what: &str) -> Error {
        Error::Io(format!("{what}: {}", std::io::Error::last_os_error()))
    }

    impl PointerBackend for WinPointer {
        fn get(&mut self) -> Result<PointerSettings> {
            let mut speed: u32 = 0;
            // SAFETY: SPI_GETMOUSESPEED writes one u32 to pvParam, which
            // points at `speed`, alive for the call.
            let ok = unsafe {
                SystemParametersInfoW(SPI_GETMOUSESPEED, 0, (&raw mut speed).cast::<c_void>(), 0)
            };
            if ok == 0 {
                return Err(last_error("reading the pointer speed"));
            }
            // [threshold 1, threshold 2, acceleration]
            let mut mouse = [0i32; 3];
            // SAFETY: SPI_GETMOUSE writes three i32s to pvParam, which points
            // at `mouse`, alive for the call.
            let ok = unsafe {
                SystemParametersInfoW(SPI_GETMOUSE, 0, mouse.as_mut_ptr().cast::<c_void>(), 0)
            };
            if ok == 0 {
                return Err(last_error("reading pointer precision"));
            }
            Ok(PointerSettings {
                speed: u8::try_from(speed).unwrap_or(super::SPEED_DEFAULT),
                enhance_precision: mouse[2] != 0,
            })
        }

        fn set(&mut self, s: PointerSettings) -> Result<()> {
            if !valid_speed(s.speed) {
                return Err(Error::InvalidValue(format!(
                    "pointer speed {} isn't 1–20",
                    s.speed
                )));
            }
            // SAFETY: SPI_SETMOUSESPEED takes the speed itself in pvParam
            // (an integer, not a pointer); nothing is dereferenced.
            let ok = unsafe {
                SystemParametersInfoW(
                    SPI_SETMOUSESPEED,
                    0,
                    std::ptr::without_provenance_mut(usize::from(s.speed)),
                    SPIF_SENDCHANGE,
                )
            };
            if ok == 0 {
                return Err(last_error("setting the pointer speed"));
            }
            // What Mouse Properties writes for the checkbox.
            let mut mouse: [i32; 3] = if s.enhance_precision {
                [6, 10, 1]
            } else {
                [0, 0, 0]
            };
            // SAFETY: SPI_SETMOUSE reads three i32s from pvParam, which
            // points at `mouse`, alive for the call.
            let ok = unsafe {
                SystemParametersInfoW(
                    SPI_SETMOUSE,
                    0,
                    mouse.as_mut_ptr().cast::<c_void>(),
                    SPIF_SENDCHANGE,
                )
            };
            if ok == 0 {
                return Err(last_error("setting pointer precision"));
            }
            Ok(())
        }
    }
}
