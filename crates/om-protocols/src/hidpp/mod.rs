//! Logitech HID++ 2.0 (see docs/protocols/logitech-hidpp.md).
//!
//! Frame layout: `[report_id, device_index, feature_index, fn<<4 | sw_id, params…]`.
//! Long reports (`0x11`) are 20 bytes, short ones (`0x10`) 7 bytes.

pub mod battery;
pub mod control;
mod frame;
pub mod lighting;
pub mod onboard;
pub mod reprog;
pub mod root;
pub mod spy;

pub use frame::{
    DEVICE_DIRECT, ErrorReply, Frame, LONG_LEN, Message, REPORT_LONG, REPORT_SHORT, SHORT_LEN,
    SW_ID, decode, encode,
};

/// Feature ids used by the drivers.
pub mod feature {
    pub const ROOT: u16 = 0x0000;
    pub const FEATURE_SET: u16 = 0x0001;
    pub const DEVICE_INFO: u16 = 0x0003;
    pub const DEVICE_NAME: u16 = 0x0005;
    pub const BATTERY_STATUS: u16 = 0x1000;
    pub const BATTERY_VOLTAGE: u16 = 0x1001;
    pub const UNIFIED_BATTERY: u16 = 0x1004;
    pub const REPROG_CONTROLS_V4: u16 = 0x1B04;
    pub const ADJUSTABLE_DPI: u16 = 0x2201;
    pub const EXTENDED_DPI: u16 = 0x2202;
    pub const REPORT_RATE: u16 = 0x8060;
    pub const EXTENDED_REPORT_RATE: u16 = 0x8061;
    pub const COLOR_LED_EFFECTS: u16 = 0x8070;
    pub const RGB_EFFECTS: u16 = 0x8071;
    pub const ONBOARD_PROFILES: u16 = 0x8100;
    pub const MOUSE_BUTTON_SPY: u16 = 0x8110;
}
