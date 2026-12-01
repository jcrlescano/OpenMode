//! Razer keyboards over 90-byte feature reports (`om_protocols::razer`).
//!
//! The keyboard is one device on its control collection. Lighting (effect,
//! colour, brightness), game mode and, where offered, the polling rate are
//! plain settings, so profiles switch them and the engine applies them again
//! when the keyboard connects. The backlight is also a [`Lighting`] zone for
//! `om lighting`, which takes any colour.

use std::time::Duration;

use om_core::{
    DependsOn, Device, DeviceInfo, DeviceKey, DeviceKind, Error, Group, LightEffect, LightZone,
    Lighting, Result, Rgb, SettingDesc, SettingId, SettingKind, Settings, Support, Unit, Value,
    ids,
};
use om_hid::{HidInfo, Transport};
use om_protocols::razer::{self, Command, KeyboardSpec, Reply, Status};

use crate::{DeviceEvent, Driver, Endpoint, Siblings};

/// Lighting effect, by the device's effect id.
pub const EFFECT: SettingId = SettingId("lighting.effect");
/// Backlight colour as `0xRRGGBB`.
pub const COLOR: SettingId = SettingId("lighting.color");
/// Backlight brightness in percent.
pub const BRIGHTNESS: SettingId = SettingId("lighting.brightness");
/// Game mode: the Windows key does nothing while on.
pub const GAME_MODE: SettingId = SettingId("game_mode");

const EFFECTS: &[(i32, &str)] = &[
    (razer::effect::NONE as i32, "Off"),
    (razer::effect::STATIC as i32, "Static"),
    (razer::effect::BREATHE as i32, "Breathing"),
    (razer::effect::SPECTRUM as i32, "Spectrum"),
];

/// Named swatches the window offers first; any `0xRRGGBB` is accepted.
const COLORS: &[(i32, &str)] = &[
    (0xFF_FF_FF, "White"),
    (0xFF_00_00, "Red"),
    (0xFF_80_00, "Orange"),
    (0xFF_FF_00, "Yellow"),
    (0x00_FF_00, "Green"),
    (0x00_FF_FF, "Cyan"),
    (0x00_00_FF, "Blue"),
    (0x80_00_FF, "Purple"),
    (0xFF_00_FF, "Pink"),
];

/// The colour used for a colour effect until one is read or set.
const DEFAULT_COLOR: Rgb = Rgb(0x00, 0xFF, 0x00);

/// How long the firmware gets before each read of its answer.
const REPLY_WAIT: Duration = Duration::from_millis(2);
/// Reads of a busy answer before giving up.
const BUSY_TRIES: usize = 20;

#[derive(Debug)]
pub struct RazerDriver;

pub static RAZER: RazerDriver = RazerDriver;

impl Driver for RazerDriver {
    fn name(&self) -> &'static str {
        "razer"
    }

    fn matches(&self, info: &HidInfo) -> bool {
        razer::find(info.vid, info.pid, info.usage_page, info.usage).is_some()
    }

    fn open(
        &self,
        transport: Box<dyn Transport>,
        _siblings: &mut Siblings<'_>,
    ) -> Result<Box<dyn Endpoint>> {
        let i = transport.info();
        let spec = razer::find(i.vid, i.pid, i.usage_page, i.usage).ok_or(Error::Unsupported)?;
        Ok(Box::new(RazerEndpoint::open(spec, transport)?))
    }
}

fn rgb_int(c: Rgb) -> i32 {
    (i32::from(c.0) << 16) | (i32::from(c.1) << 8) | i32::from(c.2)
}

fn int_rgb(v: i32) -> Rgb {
    let [_, r, g, b] = v.to_be_bytes();
    Rgb(r, g, b)
}

/// Percent → 0..=255, and back. Exact both ways for whole percents.
fn pct_to_byte(p: i32) -> u8 {
    u8::try_from((p.clamp(0, 100) * 255 + 50) / 100).unwrap_or(255)
}

fn byte_to_pct(b: u8) -> i32 {
    (i32::from(b) * 100 + 127) / 255
}

/// The effect setting's key for an effect.
fn effect_key(e: &LightEffect) -> i32 {
    match e {
        LightEffect::Off => razer::effect::NONE.into(),
        LightEffect::Static(_) => razer::effect::STATIC.into(),
        LightEffect::Breathe { .. } => razer::effect::BREATHE.into(),
        LightEffect::Cycle { .. } => razer::effect::SPECTRUM.into(),
        LightEffect::Other(id) => (*id).into(),
    }
}

fn effect_color(e: &LightEffect) -> Option<Rgb> {
    match e {
        LightEffect::Static(c) | LightEffect::Breathe { color: c, .. } => Some(*c),
        _ => None,
    }
}

/// One Razer keyboard.
pub struct RazerKeyboard {
    spec: &'static KeyboardSpec,
    t: Box<dyn Transport>,
    info: DeviceInfo,
    firmware: Option<String>,
    /// The colour for colour effects: the last one read or set.
    color: Rgb,
    descs: Vec<SettingDesc>,
}

impl std::fmt::Debug for RazerKeyboard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RazerKeyboard")
            .field("spec", &self.spec.name)
            .field("info", &self.info)
            .field("firmware", &self.firmware)
            .finish_non_exhaustive()
    }
}

fn descs(spec: &KeyboardSpec) -> Vec<SettingDesc> {
    let untested = !spec.confirmed;
    let mut v = vec![
        SettingDesc {
            id: EFFECT,
            label: "Effect",
            group: Group::Lighting,
            kind: SettingKind::Choice(EFFECTS),
            write_only: false,
            untested,
            depends_on: None,
        },
        SettingDesc {
            id: COLOR,
            label: "Colour",
            group: Group::Lighting,
            kind: SettingKind::Color { presets: COLORS },
            write_only: false,
            untested,
            depends_on: Some(DependsOn {
                id: EFFECT,
                values: &[razer::effect::STATIC as i32, razer::effect::BREATHE as i32],
                hint: "Used by Static and Breathing",
            }),
        },
        SettingDesc {
            id: BRIGHTNESS,
            label: "Brightness",
            group: Group::Lighting,
            kind: SettingKind::Range {
                min: 0,
                max: 100,
                step: 1,
                unit: Unit::Percent,
            },
            write_only: false,
            untested,
            depends_on: None,
        },
    ];
    if spec.game_mode {
        v.push(SettingDesc {
            id: GAME_MODE,
            label: "Game mode (Windows key off)",
            group: Group::Other,
            kind: SettingKind::Toggle,
            write_only: false,
            untested,
            depends_on: None,
        });
    }
    if spec.polling {
        v.push(SettingDesc {
            id: ids::REPORT_RATE,
            label: "Polling rate",
            group: Group::Performance,
            kind: SettingKind::Choice(&[(125, "125 Hz"), (500, "500 Hz"), (1000, "1000 Hz")]),
            write_only: false,
            untested,
            depends_on: None,
        });
    }
    v
}

impl RazerKeyboard {
    /// Reads the serial (for a stable key) and the firmware version.
    fn open(spec: &'static KeyboardSpec, t: Box<dyn Transport>) -> Result<Self> {
        let hid = t.info().clone();
        let mut k = Self {
            spec,
            t,
            info: DeviceInfo {
                key: DeviceKey::from_parts(hid.vid, hid.pid, "kbd"),
                name: spec.name.into(),
                vendor: "Razer",
                kind: DeviceKind::Keyboard,
                vid: hid.vid,
                pid: hid.pid,
                support: if spec.confirmed {
                    Support::Verified
                } else {
                    Support::Untested
                },
            },
            firmware: None,
            color: DEFAULT_COLOR,
            descs: descs(spec),
        };
        // The first answer proves the channel works; without it the keyboard
        // isn't ready (the engine retries).
        let serial = k.call(razer::SERIAL, &[])?;
        if let Some(s) = razer::serial(&serial.args) {
            k.info.key = DeviceKey::from_parts(hid.vid, hid.pid, &s);
        }
        k.firmware = k
            .call(razer::FIRMWARE, &[])
            .ok()
            .map(|r| razer::firmware(&r.args));
        Ok(k)
    }

    /// Firmware version, e.g. `v1.2`.
    pub fn firmware(&self) -> Option<&str> {
        self.firmware.as_deref()
    }

    /// Sends one request and waits for its finished answer.
    fn call(&mut self, cmd: Command, args: &[u8]) -> Result<Reply> {
        let mut out = [0u8; 1 + razer::REPORT_LEN];
        out[1..].copy_from_slice(&razer::request(self.spec.txn, cmd, args));
        if crate::trace_enabled() {
            eprintln!("-> {}", om_hid::hex(&out));
        }
        self.t.send_feature(&out)?;
        for _ in 0..BUSY_TRIES {
            std::thread::sleep(REPLY_WAIT);
            let mut buf = [0u8; 1 + razer::REPORT_LEN];
            let n = self.t.get_feature(&mut buf)?;
            if crate::trace_enabled() {
                eprintln!("<- {}", om_hid::hex(&buf[..n]));
            }
            // buf[0] is the report id.
            let reply = Reply::parse(buf.get(1..n).unwrap_or_default())
                .map_err(|e| Error::Protocol(format!("razer: {e}")))?;
            match reply.status {
                Status::Busy => continue,
                Status::Ok if reply.answers(cmd) => return Ok(reply),
                Status::Ok => {
                    return Err(Error::Protocol(format!(
                        "razer: asked {:02X}:{:02X}, answer is {:02X}:{:02X}",
                        cmd.class, cmd.id, reply.class, reply.id
                    )));
                }
                Status::NotSupported => return Err(Error::Unsupported),
                s => {
                    return Err(Error::Protocol(format!(
                        "razer: {:02X}:{:02X} answered {s:?}",
                        cmd.class, cmd.id
                    )));
                }
            }
        }
        Err(Error::Timeout)
    }

    fn read_effect(&mut self) -> Result<LightEffect> {
        let r = self.call(razer::GET_EFFECT, &[razer::VARSTORE, self.spec.led])?;
        let e = razer::effect_of(&r.args)
            .ok_or_else(|| Error::Protocol("razer: short effect reply".into()))?;
        if let Some(c) = effect_color(&e) {
            self.color = c;
        }
        Ok(e)
    }

    fn write_effect(&mut self, e: &LightEffect) -> Result<()> {
        let (cmd, args) = razer::set_effect(razer::VARSTORE, self.spec.led, e)
            .ok_or_else(|| Error::InvalidValue(format!("razer: can't set {}", e.name())))?;
        self.call(cmd, &args)?;
        if let Some(c) = effect_color(e) {
            self.color = c;
        }
        Ok(())
    }

    /// The effect for setting key `key`, in the current colour.
    fn effect_for(&self, key: i32) -> Option<LightEffect> {
        let color = self.color;
        Some(match u8::try_from(key).ok()? {
            razer::effect::NONE => LightEffect::Off,
            razer::effect::STATIC => LightEffect::Static(color),
            razer::effect::BREATHE => LightEffect::Breathe {
                color,
                period_ms: 0,
                intensity: 0,
            },
            razer::effect::SPECTRUM => LightEffect::Cycle {
                period_ms: 0,
                intensity: 0,
            },
            _ => return None,
        })
    }
}

impl Device for RazerKeyboard {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn settings(&mut self) -> Option<&mut dyn Settings> {
        Some(self)
    }

    fn lighting(&mut self) -> Option<&mut dyn Lighting> {
        Some(self)
    }
}

impl Settings for RazerKeyboard {
    fn describe(&self) -> &[SettingDesc] {
        &self.descs
    }

    fn get(&mut self, id: SettingId) -> Result<Value> {
        self.find(id).ok_or(Error::Unsupported)?;
        let led = self.spec.led;
        match id {
            EFFECT => Ok(Value::Int(effect_key(&self.read_effect()?))),
            // Effects without a colour keep the one they'll use next.
            COLOR => {
                self.read_effect()?;
                Ok(Value::Int(rgb_int(self.color)))
            }
            BRIGHTNESS => {
                let r = self.call(razer::GET_BRIGHTNESS, &[razer::VARSTORE, led])?;
                Ok(Value::Int(byte_to_pct(r.args[2])))
            }
            GAME_MODE => {
                let r = self.call(razer::GET_LED_STATE, &[razer::VARSTORE, razer::LED_GAME])?;
                Ok(Value::Bool(r.args[2] != 0))
            }
            ids::REPORT_RATE => {
                let r = self.call(razer::GET_POLLING_RATE, &[])?;
                razer::rate_hz(r.args[0])
                    .map(|hz| Value::Int(hz.into()))
                    .ok_or_else(|| Error::Protocol(format!("razer: rate code {}", r.args[0])))
            }
            _ => Err(Error::Unsupported),
        }
    }

    /// Writes the value. The caller (engine, `om set`) reads it back.
    fn set(&mut self, id: SettingId, value: Value) -> Result<()> {
        let desc = *self.find(id).ok_or(Error::Unsupported)?;
        desc.validate(value)?;
        let led = self.spec.led;
        match (id, value) {
            (EFFECT, Value::Int(k)) => {
                let e = self
                    .effect_for(k)
                    .ok_or_else(|| Error::InvalidValue(format!("{id}: {k}")))?;
                self.write_effect(&e)
            }
            (COLOR, Value::Int(v)) => {
                let color = int_rgb(v);
                match self.read_effect()? {
                    LightEffect::Static(_) => self.write_effect(&LightEffect::Static(color)),
                    LightEffect::Breathe {
                        period_ms,
                        intensity,
                        ..
                    } => self.write_effect(&LightEffect::Breathe {
                        color,
                        period_ms,
                        intensity,
                    }),
                    // No colour on screen: keep it for the next colour effect.
                    _ => {
                        self.color = color;
                        Ok(())
                    }
                }
            }
            (BRIGHTNESS, Value::Int(p)) => self
                .call(
                    razer::SET_BRIGHTNESS,
                    &[razer::VARSTORE, led, pct_to_byte(p)],
                )
                .map(|_| ()),
            (GAME_MODE, Value::Bool(on)) => self
                .call(
                    razer::SET_LED_STATE,
                    &[razer::VARSTORE, razer::LED_GAME, u8::from(on)],
                )
                .map(|_| ()),
            (ids::REPORT_RATE, Value::Int(hz)) => {
                let code = u16::try_from(hz)
                    .ok()
                    .and_then(razer::rate_code)
                    .ok_or_else(|| Error::InvalidValue(format!("{id}: {hz}")))?;
                self.call(razer::SET_POLLING_RATE, &[code]).map(|_| ())
            }
            _ => Err(Error::Unsupported),
        }
    }
}

impl Lighting for RazerKeyboard {
    fn zones(&mut self) -> Result<Vec<LightZone>> {
        Ok(vec![LightZone {
            index: 0,
            location: "keyboard",
            effects: ["off", "static", "breathe", "cycle"]
                .map(String::from)
                .to_vec(),
            readable: true,
        }])
    }

    fn get(&mut self, zone: u8) -> Result<Option<LightEffect>> {
        if zone != 0 {
            return Err(Error::InvalidValue(format!("no lighting zone {zone}")));
        }
        self.read_effect().map(Some)
    }

    fn set(&mut self, zone: u8, effect: &LightEffect) -> Result<()> {
        if zone != 0 {
            return Err(Error::InvalidValue(format!("no lighting zone {zone}")));
        }
        self.write_effect(effect)
    }
}

pub struct RazerEndpoint {
    hid: HidInfo,
    keyboard: RazerKeyboard,
}

impl std::fmt::Debug for RazerEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RazerEndpoint")
            .field("keyboard", &self.keyboard)
            .finish_non_exhaustive()
    }
}

impl RazerEndpoint {
    pub fn open(spec: &'static KeyboardSpec, t: Box<dyn Transport>) -> Result<Self> {
        let hid = t.info().clone();
        Ok(Self {
            hid,
            keyboard: RazerKeyboard::open(spec, t)?,
        })
    }

    pub fn keyboard(&self) -> &RazerKeyboard {
        &self.keyboard
    }
}

impl Endpoint for RazerEndpoint {
    fn info(&self) -> &HidInfo {
        &self.hid
    }

    fn devices(&mut self) -> Vec<&mut dyn Device> {
        vec![&mut self.keyboard]
    }

    /// The control collection sends nothing we use.
    fn on_input(&mut self, _report: &[u8]) -> Vec<DeviceEvent> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests;
