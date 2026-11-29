use crate::Result;

/// Charging state as reported by the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ChargeState {
    Discharging,
    Charging,
    /// Charging at a reduced rate (weak USB port, HID++ "slow charge").
    ChargingSlow,
    /// On external power and full.
    Full,
    /// The device did not say.
    Unknown,
}

impl ChargeState {
    /// True while external power is feeding the battery.
    pub fn is_charging(self) -> bool {
        matches!(self, ChargeState::Charging | ChargeState::ChargingSlow)
    }
}

/// One battery measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    /// 0..=100.
    pub percent: u8,
    /// True when `percent` is derived (from a level bucket or a voltage curve)
    /// rather than reported directly. The UI shows "~" in front.
    pub approximate: bool,
    pub charge: ChargeState,
    /// Raw cell voltage when the protocol gives it.
    pub millivolts: Option<u16>,
    /// Where the value came from, for `om read` and debugging, e.g. `"hidpp 0x1004"`.
    pub source: &'static str,
}

impl Reading {
    /// A reading with `percent` clamped to 0..=100.
    pub fn new(percent: u8, charge: ChargeState, source: &'static str) -> Self {
        Self {
            percent: percent.min(100),
            approximate: false,
            charge,
            millivolts: None,
            source,
        }
    }

    /// Marks the percentage as derived rather than reported.
    pub fn approximate(mut self) -> Self {
        self.approximate = true;
        self
    }
}

/// Battery capability.
pub trait Battery {
    fn read(&mut self) -> Result<Reading>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_clamps_percent() {
        let r = Reading::new(140, ChargeState::Full, "test");
        assert_eq!(r.percent, 100);
        assert!(!r.approximate);
        assert!(r.approximate().approximate);
    }

    #[test]
    fn charging_states() {
        assert!(ChargeState::Charging.is_charging());
        assert!(ChargeState::ChargingSlow.is_charging());
        assert!(!ChargeState::Full.is_charging());
        assert!(!ChargeState::Discharging.is_charging());
    }
}
