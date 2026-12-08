//! Core types shared by every OpenMode crate.
//!
//! This crate has no dependencies and no I/O. It defines:
//! - device identity and description ([`DeviceKey`], [`DeviceInfo`]),
//! - the [`Device`] accessor trait and the typed capabilities ([`Battery`], [`Dpi`],
//!   [`DisplayMode`]),
//! - the generic setting schema ([`SettingDesc`], [`SettingKind`], [`Value`], [`Settings`]),
//! - the shared [`Error`] type.

mod battery;
mod buttons;
mod device;
mod display;
mod dpi;
mod error;
pub mod ids;
mod info;
mod lighting;
mod setting;

pub use battery::{Battery, ChargeState, Reading};
pub use buttons::{
    ButtonAction, ButtonControl, ButtonSpy, Buttons, LEFT_CLICK, check_left_click, mapping_without,
    normal_mapping, normalize,
};
pub use device::Device;
pub use display::{Desktop, DisplayMode, Mode, Scaling};
pub use dpi::{Dpi, DpiCaps, DpiRange, DpiStage, DpiState};
pub use error::{Error, Result};
pub use info::{Connection, DeviceInfo, DeviceKey, DeviceKind, Support};
pub use lighting::{LightEffect, LightZone, Lighting, Rgb};
pub use setting::{DependsOn, Group, SettingDesc, SettingId, SettingKind, Settings, Unit, Value};
