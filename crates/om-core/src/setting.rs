use std::fmt;

use crate::{Error, Result};

/// Stable setting identifier, e.g. `"report_rate"` or `"sidetone.level"`.
/// Well-known ids live in [`crate::ids`] so the same knob means the same thing
/// across vendors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SettingId(pub &'static str);

impl SettingId {
    pub fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for SettingId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// UI grouping for generic settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Group {
    Performance,
    Audio,
    Power,
    Lighting,
    /// Equalizer bands: the UI draws them on their own page, not as rows.
    Equalizer,
    Other,
}

/// Unit shown next to a range value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Unit {
    None,
    Percent,
    Minutes,
    Milliseconds,
    Hertz,
    Millimeters,
    /// Tenths of a decibel (an EQ band's gain: `-35` = -3.5 dB).
    DecibelTenths,
}

/// The shape of a setting, which decides the widget the UI draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKind {
    /// On/off switch. Takes [`Value::Bool`].
    Toggle,
    /// Slider. Takes [`Value::Int`] in `min..=max` on `step`.
    Range {
        min: i32,
        max: i32,
        step: i32,
        unit: Unit,
    },
    /// Dropdown or segmented control. Takes [`Value::Int`] equal to one of the keys.
    Choice(&'static [(i32, &'static str)]),
    /// Any RGB colour as [`Value::Int`] `0xRRGGBB`; the presets are named
    /// swatches the UI offers first.
    Color {
        presets: &'static [(i32, &'static str)],
    },
}

/// A setting value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Value {
    Bool(bool),
    Int(i32),
}

/// Describes one scalar knob a driver exposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingDesc {
    pub id: SettingId,
    pub label: &'static str,
    pub group: Group,
    pub kind: SettingKind,
    /// The device cannot report the value back; the UI shows the last value set.
    pub write_only: bool,
    /// The bytes are known but not confirmed on this model yet, even when the
    /// rest of the device is verified. The UI asks before the first write.
    pub untested: bool,
    /// The setting only matters while another one has certain values (a
    /// colour that only some lighting effects use). The UI greys it out the
    /// rest of the time; reads and writes still work.
    pub depends_on: Option<DependsOn>,
}

/// "Only while setting `id` is one of `values`" (see [`SettingDesc::depends_on`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DependsOn {
    pub id: SettingId,
    /// `Value::Int` values of `id` that make this setting matter.
    pub values: &'static [i32],
    /// Shown while it doesn't matter, e.g. "Used by Static and Breathing".
    pub hint: &'static str,
}

impl DependsOn {
    /// True if `other` (the value of `id`) makes the setting matter.
    pub fn met_by(&self, other: Option<Value>) -> bool {
        matches!(other, Some(Value::Int(v)) if self.values.contains(&v))
    }
}

impl SettingDesc {
    /// Checks that `value` fits this setting's kind.
    pub fn validate(&self, value: Value) -> Result<()> {
        let id = self.id;
        match (self.kind, value) {
            (SettingKind::Toggle, Value::Bool(_)) => Ok(()),
            (SettingKind::Range { min, max, step, .. }, Value::Int(v)) => {
                if v < min || v > max {
                    Err(Error::InvalidValue(format!(
                        "{id}: {v} is outside {min}..={max}"
                    )))
                } else if step > 1 && (v - min) % step != 0 {
                    Err(Error::InvalidValue(format!(
                        "{id}: {v} is not on a step of {step}"
                    )))
                } else {
                    Ok(())
                }
            }
            (SettingKind::Choice(choices), Value::Int(v)) => {
                if choices.iter().any(|(k, _)| *k == v) {
                    Ok(())
                } else {
                    Err(Error::InvalidValue(format!(
                        "{id}: {v} is not one of the choices"
                    )))
                }
            }
            (SettingKind::Color { .. }, Value::Int(v)) => {
                if (0..=0xFF_FFFF).contains(&v) {
                    Ok(())
                } else {
                    Err(Error::InvalidValue(format!(
                        "{id}: {v:#X} is not an RGB colour"
                    )))
                }
            }
            (_, v) => Err(Error::InvalidValue(format!("{id}: wrong value type {v:?}"))),
        }
    }
}

/// Generic settings capability.
pub trait Settings {
    fn describe(&self) -> &[SettingDesc];
    fn get(&mut self, id: SettingId) -> Result<Value>;
    fn set(&mut self, id: SettingId, value: Value) -> Result<()>;

    /// Looks up a description by id.
    fn find(&self, id: SettingId) -> Option<&SettingDesc> {
        self.describe().iter().find(|d| d.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids;

    const RATE: SettingDesc = SettingDesc {
        id: ids::REPORT_RATE,
        label: "Polling rate",
        group: Group::Performance,
        kind: SettingKind::Choice(&[(125, "125 Hz"), (500, "500 Hz"), (1000, "1000 Hz")]),
        write_only: false,
        untested: false,
        depends_on: None,
    };
    const LEVEL: SettingDesc = SettingDesc {
        id: ids::SIDETONE_LEVEL,
        label: "Sidetone level",
        group: Group::Audio,
        kind: SettingKind::Range {
            min: 0,
            max: 100,
            step: 5,
            unit: Unit::Percent,
        },
        write_only: true,
        untested: false,
        depends_on: None,
    };
    const TOGGLE: SettingDesc = SettingDesc {
        id: ids::SIDETONE,
        label: "Sidetone",
        group: Group::Audio,
        kind: SettingKind::Toggle,
        write_only: false,
        untested: false,
        depends_on: None,
    };

    #[test]
    fn choice_validation() {
        assert!(RATE.validate(Value::Int(1000)).is_ok());
        assert!(RATE.validate(Value::Int(250)).is_err());
        assert!(RATE.validate(Value::Bool(true)).is_err());
    }

    #[test]
    fn range_validation() {
        assert!(LEVEL.validate(Value::Int(0)).is_ok());
        assert!(LEVEL.validate(Value::Int(55)).is_ok());
        assert!(LEVEL.validate(Value::Int(53)).is_err());
        assert!(LEVEL.validate(Value::Int(105)).is_err());
    }

    #[test]
    fn colour_validation() {
        let c = SettingDesc {
            kind: SettingKind::Color {
                presets: &[(0xFF0000, "Red")],
            },
            ..TOGGLE
        };
        assert!(c.validate(Value::Int(0x12_34_56)).is_ok(), "any colour");
        assert!(c.validate(Value::Int(0)).is_ok());
        assert!(c.validate(Value::Int(0x100_0000)).is_err());
        assert!(c.validate(Value::Int(-1)).is_err());
        assert!(c.validate(Value::Bool(true)).is_err());
    }

    #[test]
    fn toggle_validation() {
        assert!(TOGGLE.validate(Value::Bool(false)).is_ok());
        assert!(TOGGLE.validate(Value::Int(1)).is_err());
    }

    struct Fake([SettingDesc; 2]);
    impl Settings for Fake {
        fn describe(&self) -> &[SettingDesc] {
            &self.0
        }
        fn get(&mut self, _: SettingId) -> Result<Value> {
            Err(Error::Unsupported)
        }
        fn set(&mut self, _: SettingId, _: Value) -> Result<()> {
            Err(Error::Unsupported)
        }
    }

    #[test]
    fn find_by_id() {
        let f = Fake([RATE, TOGGLE]);
        assert_eq!(f.find(ids::SIDETONE).map(|d| d.label), Some("Sidetone"));
        assert!(f.find(ids::AUTO_OFF_MINUTES).is_none());
    }
}
