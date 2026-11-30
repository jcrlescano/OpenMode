//! Well-known setting ids. Drivers reuse these so the same knob looks and
//! behaves the same across vendors, and profiles stay portable.

use crate::SettingId;

/// Polling / report rate in Hz.
pub const REPORT_RATE: SettingId = SettingId("report_rate");
/// Lift-off distance.
pub const LIFT_OFF: SettingId = SettingId("lift_off");
/// Host mode (true) vs the mouse's onboard profiles (false).
pub const HOST_MODE: SettingId = SettingId("host_mode");
/// Sidetone on/off.
pub const SIDETONE: SettingId = SettingId("sidetone");
/// Sidetone level.
pub const SIDETONE_LEVEL: SettingId = SettingId("sidetone.level");
/// Auto power-off delay in minutes (0 = never).
pub const AUTO_OFF_MINUTES: SettingId = SettingId("auto_off.minutes");
/// Voice prompts on/off.
pub const VOICE_PROMPTS: SettingId = SettingId("voice_prompts");
/// Microphone monitoring on/off.
pub const MIC_MONITOR: SettingId = SettingId("mic_monitor");
/// Microphone mute on/off.
pub const MIC_MUTE: SettingId = SettingId("mic.mute");
/// Equalizer band gains in tenths of a dB, lowest band first:
/// 32, 64, 125, 250 and 500 Hz, then 1, 2, 4, 8 and 16 kHz.
pub const EQ_BANDS: [SettingId; 10] = [
    SettingId("eq.32"),
    SettingId("eq.64"),
    SettingId("eq.125"),
    SettingId("eq.250"),
    SettingId("eq.500"),
    SettingId("eq.1k"),
    SettingId("eq.2k"),
    SettingId("eq.4k"),
    SettingId("eq.8k"),
    SettingId("eq.16k"),
];
