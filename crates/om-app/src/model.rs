//! What the tray shows, derived from engine snapshots. Pure functions, no Win32.

use std::collections::HashMap;

use om_core::{ChargeState, Connection, DeviceKey};
use om_engine::{DeviceState, Snapshot};

/// The BatteryGauge states (docs/design/system/components/BatteryGauge).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GaugeState {
    Normal,
    Low,
    Critical,
    Charging,
    /// Asleep, off, or never read.
    Unknown,
}

/// One gauge: percentage (if known), state, approximate flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Gauge {
    pub percent: Option<u8>,
    pub state: GaugeState,
    pub approximate: bool,
}

impl Gauge {
    pub const UNKNOWN: Gauge = Gauge {
        percent: None,
        state: GaugeState::Unknown,
        approximate: false,
    };

    /// Segments lit out of ten: round up, and any value above 0 % lights one.
    pub fn segments(&self) -> u8 {
        match self.percent {
            Some(0) | None => 0,
            Some(p) => p.min(100).div_ceil(10),
        }
    }

    /// `87%`, `~60%`, or `--`.
    pub fn label(&self) -> String {
        match self.percent {
            Some(p) => format!("{}{p}%", if self.approximate { "~" } else { "" }),
            None => "--".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thresholds {
    pub low: u8,
    pub critical: u8,
}

/// Gauge for one device. A sleeping device's last reading is not shown as
/// current: it is `Unknown` (the flyout prints the last value as a caption).
pub fn gauge(d: &DeviceState, t: Thresholds) -> Gauge {
    let Some(r) = d.battery.filter(|_| d.connection == Connection::Connected) else {
        return Gauge::UNKNOWN;
    };
    let state = if r.charge.is_charging() || r.charge == ChargeState::Full && r.percent < 100 {
        GaugeState::Charging
    } else if r.percent <= t.critical {
        GaugeState::Critical
    } else if r.percent <= t.low {
        GaugeState::Low
    } else {
        GaugeState::Normal
    };
    Gauge {
        percent: Some(r.percent),
        state,
        approximate: r.approximate,
    }
}

/// The tray side (icon, tooltip, flyout, taskbar indicator) is for batteries:
/// the snapshot without devices that have none, like a wired keyboard. They
/// still have their page in the control window.
pub fn battery_devices(s: &Snapshot) -> Snapshot {
    Snapshot {
        devices: s
            .devices
            .iter()
            .filter(|d| d.has_battery || d.battery.is_some())
            .cloned()
            .collect(),
        ..s.clone()
    }
}

/// What the tray icon shows: the lowest battery among devices with a current
/// reading; `Unknown` if there is none.
pub fn tray_gauge(s: &Snapshot, t: Thresholds) -> Gauge {
    s.devices
        .iter()
        .map(|d| gauge(d, t))
        .filter(|g| g.percent.is_some())
        .min_by_key(|g| g.percent)
        .unwrap_or(Gauge::UNKNOWN)
}

/// Tooltip: one line per device, e.g. `PRO X 2  47%` / `… 58% charging` / `… asleep`.
/// Windows truncates tray tips at 127 characters.
pub fn tooltip(s: &Snapshot, t: Thresholds) -> String {
    if s.devices.is_empty() {
        return "OpenMode: no devices".into();
    }
    let mut out = String::new();
    for d in &s.devices {
        if !out.is_empty() {
            out.push('\n');
        }
        let g = gauge(d, t);
        let state = match (d.connection, g.state) {
            (Connection::Asleep, _) => " asleep".to_owned(),
            (Connection::Disconnected, _) => " disconnected".to_owned(),
            (_, GaugeState::Charging) => format!(" {} charging", g.label()),
            (_, _) if g.percent.is_some() => format!(" {}", g.label()),
            _ => String::new(),
        };
        out.push_str(&short_name(&d.name));
        out.push_str(&state);
    }
    truncate_chars(out, 127)
}

/// Drops vendor prefixes that make tray lines long ("HyperX Cloud III S Wireless" → "Cloud III S Wireless").
pub fn short_name(name: &str) -> String {
    for p in ["HyperX ", "Logitech G ", "Logitech "] {
        if let Some(rest) = name.strip_prefix(p) {
            return rest.to_owned();
        }
    }
    name.to_owned()
}

fn truncate_chars(s: String, max: usize) -> String {
    if s.chars().count() <= max {
        s
    } else {
        s.chars().take(max - 1).chain(['…']).collect()
    }
}

/// A notification to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub title: String,
    pub body: String,
    pub critical: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Notified {
    None,
    Low,
    Critical,
}

/// Low/critical alerts, once per discharge cycle per device.
/// Re-armed when the device charges or climbs 5 points above "low".
#[derive(Debug, Default)]
pub struct Alerts {
    notified: HashMap<DeviceKey, Notified>,
}

impl Alerts {
    pub fn update(&mut self, s: &Snapshot, t: Thresholds) -> Vec<Toast> {
        let mut out = Vec::new();
        for d in &s.devices {
            let Some(r) = d.battery.filter(|_| d.connection == Connection::Connected) else {
                continue;
            };
            let level = self.notified.entry(d.key.clone()).or_insert(Notified::None);
            if r.charge.is_charging()
                || r.charge == ChargeState::Full
                || r.percent > t.low.saturating_add(5)
            {
                *level = Notified::None;
                continue;
            }
            let want = if r.percent <= t.critical {
                Notified::Critical
            } else if r.percent <= t.low {
                Notified::Low
            } else {
                Notified::None
            };
            if want > *level {
                *level = want;
                let critical = want == Notified::Critical;
                out.push(Toast {
                    title: if critical {
                        "Battery critical"
                    } else {
                        "Battery low"
                    }
                    .into(),
                    body: format!("{} is at {}%. Charge it soon.", d.name, r.percent),
                    critical,
                });
            }
        }
        self.notified.retain(|k, _| s.device(k).is_some());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use om_core::{DeviceKind, Reading, Support};

    const T: Thresholds = Thresholds {
        low: 30,
        critical: 15,
    };

    fn dev(name: &str, pct: Option<u8>, charge: ChargeState, conn: Connection) -> DeviceState {
        DeviceState {
            key: DeviceKey::new(name),
            name: name.into(),
            vendor: "x",
            kind: DeviceKind::Mouse,
            support: Support::Untested,
            connection: conn,
            battery: pct.map(|p| Reading::new(p, charge, "test")),
            error: None,
            has_battery: true,
            dpi: None,
            settings: Vec::new(),
            stages: None,
            buttons: None,
            setup: Default::default(),
            display: None,
        }
    }

    fn snap(devices: Vec<DeviceState>) -> Snapshot {
        Snapshot {
            generation: 1,
            devices,
            ..Snapshot::default()
        }
    }

    #[test]
    fn the_tray_leaves_out_devices_without_a_battery() {
        let mouse = dev(
            "mouse",
            Some(47),
            ChargeState::Discharging,
            Connection::Connected,
        );
        let headset = dev("headset", None, ChargeState::Unknown, Connection::Asleep);
        let keyboard = DeviceState {
            has_battery: false,
            kind: DeviceKind::Keyboard,
            ..dev(
                "keyboard",
                None,
                ChargeState::Unknown,
                Connection::Connected,
            )
        };
        let s = snap(vec![mouse, headset, keyboard]);
        let names: Vec<_> = battery_devices(&s)
            .devices
            .iter()
            .map(|d| d.name.clone())
            .collect();
        assert_eq!(names, ["mouse", "headset"], "an asleep headset stays");
        assert_eq!(battery_devices(&s).generation, s.generation);
    }

    #[test]
    fn gauge_states_and_segments() {
        let g = |p, c| gauge(&dev("m", Some(p), c, Connection::Connected), T);
        assert_eq!(g(87, ChargeState::Discharging).state, GaugeState::Normal);
        assert_eq!(g(87, ChargeState::Discharging).segments(), 9);
        assert_eq!(g(1, ChargeState::Discharging).segments(), 1);
        assert_eq!(g(30, ChargeState::Discharging).state, GaugeState::Low);
        assert_eq!(g(15, ChargeState::Discharging).state, GaugeState::Critical);
        assert_eq!(g(10, ChargeState::Charging).state, GaugeState::Charging);
        assert_eq!(g(100, ChargeState::Full).state, GaugeState::Normal);
        assert_eq!(g(100, ChargeState::Full).segments(), 10);
        let asleep = gauge(
            &dev("m", Some(50), ChargeState::Discharging, Connection::Asleep),
            T,
        );
        assert_eq!(asleep, Gauge::UNKNOWN);
        assert_eq!(asleep.label(), "--");
        assert_eq!(asleep.segments(), 0);
        let approx = Gauge {
            percent: Some(60),
            state: GaugeState::Normal,
            approximate: true,
        };
        assert_eq!(approx.label(), "~60%");
    }

    #[test]
    fn tray_shows_lowest_current_reading() {
        let s = snap(vec![
            dev(
                "a",
                Some(47),
                ChargeState::Discharging,
                Connection::Connected,
            ),
            dev(
                "b",
                Some(30),
                ChargeState::Discharging,
                Connection::Connected,
            ),
            dev("c", Some(5), ChargeState::Discharging, Connection::Asleep),
        ]);
        let g = tray_gauge(&s, T);
        assert_eq!((g.percent, g.state), (Some(30), GaugeState::Low));
        assert_eq!(tray_gauge(&snap(vec![]), T), Gauge::UNKNOWN);
    }

    #[test]
    fn tooltip_lines() {
        let s = snap(vec![
            dev(
                "PRO X 2",
                Some(47),
                ChargeState::Discharging,
                Connection::Connected,
            ),
            dev(
                "HyperX Cloud III S Wireless",
                Some(58),
                ChargeState::Charging,
                Connection::Connected,
            ),
            dev(
                "Logitech G502",
                None,
                ChargeState::Unknown,
                Connection::Asleep,
            ),
        ]);
        assert_eq!(
            tooltip(&s, T),
            "PRO X 2 47%\nCloud III S Wireless 58% charging\nG502 asleep"
        );
        assert_eq!(tooltip(&snap(vec![]), T), "OpenMode: no devices");
        let long = snap(
            (0..20)
                .map(|i| {
                    dev(
                        &format!("Device number {i}"),
                        Some(50),
                        ChargeState::Discharging,
                        Connection::Connected,
                    )
                })
                .collect(),
        );
        assert_eq!(tooltip(&long, T).chars().count(), 127);
    }

    #[test]
    fn alerts_once_per_discharge() {
        let mut a = Alerts::default();
        let at = |p, c| snap(vec![dev("PRO X 2", Some(p), c, Connection::Connected)]);
        assert!(a.update(&at(40, ChargeState::Discharging), T).is_empty());
        let t = a.update(&at(30, ChargeState::Discharging), T);
        assert_eq!(t.len(), 1);
        assert!(!t[0].critical);
        assert_eq!(t[0].body, "PRO X 2 is at 30%. Charge it soon.");
        // Same cycle: no repeat for low, one for critical.
        assert!(a.update(&at(25, ChargeState::Discharging), T).is_empty());
        let t = a.update(&at(15, ChargeState::Discharging), T);
        assert_eq!(
            (t.len(), t[0].critical, t[0].title.as_str()),
            (1, true, "Battery critical")
        );
        assert!(a.update(&at(10, ChargeState::Discharging), T).is_empty());
        // Charging re-arms.
        assert!(a.update(&at(12, ChargeState::Charging), T).is_empty());
        assert_eq!(a.update(&at(12, ChargeState::Discharging), T).len(), 1);
        // A small bounce above low does not re-arm; +5 does.
        let mut a = Alerts::default();
        assert_eq!(a.update(&at(29, ChargeState::Discharging), T).len(), 1);
        assert!(a.update(&at(33, ChargeState::Discharging), T).is_empty());
        assert!(a.update(&at(29, ChargeState::Discharging), T).is_empty());
        assert!(a.update(&at(36, ChargeState::Discharging), T).is_empty());
        assert_eq!(a.update(&at(29, ChargeState::Discharging), T).len(), 1);
    }

    #[test]
    fn asleep_devices_do_not_alert() {
        let mut a = Alerts::default();
        let s = snap(vec![dev(
            "m",
            Some(5),
            ChargeState::Discharging,
            Connection::Asleep,
        )]);
        assert!(a.update(&s, T).is_empty());
    }
}
