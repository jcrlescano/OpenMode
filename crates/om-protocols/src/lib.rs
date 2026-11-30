//! Pure protocol codecs. No I/O and no OS dependencies (DECISIONS #4).
//!
//! - [`hidpp`]: Logitech HID++ 2.0 frames, IRoot, IFeatureSet, device name,
//!   battery parsers (0x1000, 0x1001, 0x1004), receiver connection notices.
//! - [`hyperx`]: data-driven HyperX headset specs and reply matching.
//! - [`razer`]: Razer 90-byte control reports (keyboards).

pub mod hidpp;
pub mod hyperx;
pub mod razer;
