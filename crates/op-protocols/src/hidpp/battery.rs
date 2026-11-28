//! Battery parsers: UnifiedBattery (0x1004), BatteryStatus (0x1000) and
//! BatteryVoltage (0x1001). Each turns reply parameters into a [`Reading`].

use op_core::{ChargeState, Error, Reading, Result};

/// 0x1004 fn 1: get status. Push events use fn 0 with the same layout.
pub const UNIFIED_FN_STATUS: u8 = 0x1;
/// 0x1000 fn 0: get level and status.
pub const STATUS_FN_LEVEL: u8 = 0x0;
/// 0x1001 fn 0: get voltage.
pub const VOLTAGE_FN_GET: u8 = 0x0;

pub const SOURCE_1004: &str = "hidpp 0x1004";
pub const SOURCE_1000: &str = "hidpp 0x1000";
pub const SOURCE_1001: &str = "hidpp 0x1001";

/// `[percent, level_flags, charging, external_power]`.
pub fn parse_unified(params: &[u8]) -> Result<Reading> {
    let p = need(params, 3, "0x1004 status")?;
    let charge = match p[2] {
        0 => ChargeState::Discharging,
        1 => ChargeState::Charging,
        2 => ChargeState::ChargingSlow,
        3 => ChargeState::Full,
        _ => ChargeState::Unknown,
    };
    if p[0] != 0 {
        return Ok(Reading::new(p[0], charge, SOURCE_1004));
    }
    // No percentage: fall back to the level bucket (highest bit set wins).
    let approx = match p[1] {
        l if l & 0x08 != 0 => 100,
        l if l & 0x04 != 0 => 60,
        l if l & 0x02 != 0 => 15,
        l if l & 0x01 != 0 => 5,
        _ => 0,
    };
    Ok(Reading::new(approx, charge, SOURCE_1004).approximate())
}

/// `[level, next_level, status]`.
pub fn parse_status(params: &[u8]) -> Result<Reading> {
    let p = need(params, 3, "0x1000 status")?;
    let charge = match p[2] {
        0 => ChargeState::Discharging,
        1 => ChargeState::Charging,
        2 | 3 => ChargeState::Full, // almost full, full
        4 => ChargeState::ChargingSlow,
        _ => ChargeState::Unknown, // 5+: invalid battery, thermal or other error
    };
    Ok(Reading::new(p[0], charge, SOURCE_1000))
}

/// `[mv_hi, mv_lo, flags]`. Flags bit 7 = external power; bits 0-2 when
/// charging: 0 charging, 1 full, 2 slow/stopped, other = error.
pub fn parse_voltage(params: &[u8]) -> Result<Reading> {
    let p = need(params, 3, "0x1001 voltage")?;
    let mv = u16::from_be_bytes([p[0], p[1]]);
    let charge = if p[2] & 0x80 == 0 {
        ChargeState::Discharging
    } else {
        match p[2] & 0x07 {
            0 => ChargeState::Charging,
            1 => ChargeState::Full,
            2 => ChargeState::ChargingSlow,
            _ => ChargeState::Unknown,
        }
    };
    let mut r = Reading::new(percent_from_mv(mv), charge, SOURCE_1001).approximate();
    r.millivolts = Some(mv);
    Ok(r)
}

/// Rough single-cell Li-ion discharge curve, linear between points.
pub fn percent_from_mv(mv: u16) -> u8 {
    const CURVE: [(u16, u8); 11] = [
        (3500, 0),
        (3600, 5),
        (3680, 10),
        (3740, 20),
        (3780, 30),
        (3820, 40),
        (3860, 50),
        (3920, 60),
        (3990, 70),
        (4070, 85),
        (4150, 100),
    ];
    if mv <= CURVE[0].0 {
        return 0;
    }
    for w in CURVE.windows(2) {
        let ((v0, p0), (v1, p1)) = (w[0], w[1]);
        if mv <= v1 {
            let span = u32::from(v1 - v0);
            let pos = u32::from(mv - v0);
            return p0 + ((u32::from(p1 - p0) * pos + span / 2) / span) as u8;
        }
    }
    100
}

fn need<'a>(params: &'a [u8], n: usize, what: &str) -> Result<&'a [u8]> {
    if params.len() < n {
        Err(Error::Protocol(format!(
            "{what} reply has {} bytes, need {n}",
            params.len()
        )))
    } else {
        Ok(params)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unified_captured_superlight2() {
        // Captured (S1): `31 04 00 00` = 49 %, level "good", discharging.
        let r = parse_unified(&[0x31, 0x04, 0x00, 0x00]).unwrap();
        assert_eq!(r.percent, 49);
        assert!(!r.approximate);
        assert_eq!(r.charge, ChargeState::Discharging);
        assert_eq!(r.source, SOURCE_1004);
    }

    #[test]
    fn unified_charging_states() {
        let c = |b| parse_unified(&[50, 4, b, 1]).unwrap().charge;
        assert_eq!(c(1), ChargeState::Charging);
        assert_eq!(c(2), ChargeState::ChargingSlow);
        assert_eq!(c(3), ChargeState::Full);
        assert_eq!(c(9), ChargeState::Unknown);
    }

    #[test]
    fn unified_level_fallback() {
        let p = |l| {
            let r = parse_unified(&[0, l, 0]).unwrap();
            assert!(r.approximate);
            r.percent
        };
        assert_eq!(p(0x08), 100);
        assert_eq!(p(0x04), 60);
        assert_eq!(p(0x02), 15);
        assert_eq!(p(0x01), 5);
        assert_eq!(p(0x00), 0);
        assert!(parse_unified(&[1, 2]).is_err());
    }

    #[test]
    fn status_states() {
        let r = |s| parse_status(&[70, 50, s]).unwrap();
        assert_eq!(r(0).charge, ChargeState::Discharging);
        assert_eq!(r(1).charge, ChargeState::Charging);
        assert_eq!(r(2).charge, ChargeState::Full);
        assert_eq!(r(3).charge, ChargeState::Full);
        assert_eq!(r(4).charge, ChargeState::ChargingSlow);
        assert_eq!(r(5).charge, ChargeState::Unknown);
        assert_eq!(r(0).percent, 70);
        assert_eq!(r(0).source, SOURCE_1000);
        assert!(parse_status(&[70]).is_err());
    }

    #[test]
    fn voltage_and_flags() {
        let r = parse_voltage(&[0x0F, 0x3C, 0x00]).unwrap(); // 3900 mV
        assert_eq!(r.millivolts, Some(3900));
        assert!(r.approximate);
        assert_eq!(r.charge, ChargeState::Discharging);
        assert!((55..=60).contains(&r.percent));
        let c = |f| parse_voltage(&[0x10, 0x00, f]).unwrap().charge;
        assert_eq!(c(0x80), ChargeState::Charging);
        assert_eq!(c(0x81), ChargeState::Full);
        assert_eq!(c(0x82), ChargeState::ChargingSlow);
        assert_eq!(c(0x87), ChargeState::Unknown);
        assert!(parse_voltage(&[0x10]).is_err());
    }

    #[test]
    fn voltage_curve_edges() {
        assert_eq!(percent_from_mv(3000), 0);
        assert_eq!(percent_from_mv(3500), 0);
        assert_eq!(percent_from_mv(3600), 5);
        assert_eq!(percent_from_mv(3860), 50);
        assert_eq!(percent_from_mv(4150), 100);
        assert_eq!(percent_from_mv(4300), 100);
    }
}
