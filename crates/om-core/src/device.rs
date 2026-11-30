use crate::{
    Battery, ButtonSpy, Buttons, Connection, DeviceInfo, DisplayMode, Dpi, Lighting, Settings,
};

/// One logical device: a set of capabilities found at runtime.
///
/// Every accessor returns `None` by default; a driver overrides only what the
/// device supports. To add a new kind of control, add a trait and one more
/// default-`None` accessor here. No existing driver changes.
pub trait Device {
    fn info(&self) -> &DeviceInfo;

    /// Link state. Drivers that can tell asleep or off from connected override this.
    fn connection(&self) -> Connection {
        Connection::Connected
    }

    fn battery(&mut self) -> Option<&mut dyn Battery> {
        None
    }

    fn dpi(&mut self) -> Option<&mut dyn Dpi> {
        None
    }

    /// Generic scalar knobs described by [`crate::SettingDesc`].
    fn settings(&mut self) -> Option<&mut dyn Settings> {
        None
    }

    /// Button reports and per-button click off (DPI stages).
    fn button_spy(&mut self) -> Option<&mut dyn ButtonSpy> {
        None
    }

    /// Button remapping (host-side, volatile).
    fn buttons(&mut self) -> Option<&mut dyn Buttons> {
        None
    }

    /// Lighting zones and effects.
    fn lighting(&mut self) -> Option<&mut dyn Lighting> {
        None
    }

    /// Resolution and refresh rate (monitors).
    fn display_mode(&mut self) -> Option<&mut dyn DisplayMode> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChargeState, DeviceKey, DeviceKind, Reading, Result, Support};

    struct FixedBattery(u8);
    impl Battery for FixedBattery {
        fn read(&mut self) -> Result<Reading> {
            Ok(Reading::new(self.0, ChargeState::Discharging, "test"))
        }
    }

    struct Headset {
        info: DeviceInfo,
        battery: FixedBattery,
    }
    impl Device for Headset {
        fn info(&self) -> &DeviceInfo {
            &self.info
        }
        fn battery(&mut self) -> Option<&mut dyn Battery> {
            Some(&mut self.battery)
        }
    }

    #[test]
    fn default_accessors_are_none() {
        let mut d = Headset {
            info: DeviceInfo {
                key: DeviceKey::from_parts(0x03F0, 0x098D, "x"),
                name: "Cloud Alpha Wireless".into(),
                vendor: "HyperX",
                kind: DeviceKind::Headset,
                vid: 0x03F0,
                pid: 0x098D,
                support: Support::Untested,
            },
            battery: FixedBattery(42),
        };
        assert_eq!(d.connection(), Connection::Connected);
        assert!(d.dpi().is_none());
        assert!(d.settings().is_none());
        assert_eq!(d.battery().map(|b| b.read().unwrap().percent), Some(42));
        assert_eq!(d.info().kind, DeviceKind::Headset);
    }
}
