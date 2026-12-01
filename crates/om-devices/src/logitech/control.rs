//! Control capabilities on HID++ 2.0 devices: DPI (0x2202), report rate
//! (0x8061) and the host/onboard mode switch (0x8100).
//!
//! Everything is discovered at runtime from the device's own answers (ranges,
//! supported rates); nothing about a model is hard-coded.

use std::sync::Mutex;

use om_core::{
    Dpi, DpiCaps, DpiRange, DpiStage, DpiState, Error, Group, Result, SettingDesc, SettingId,
    SettingKind, Settings, Value, ids,
};
use om_protocols::hidpp::control::{self as c, DpiParams, OnboardMode, RATES_HZ, SensorCaps};
use om_protocols::hidpp::feature;

use super::HidppDevice;

/// The sensor we drive (index 0; the SUPERLIGHT 2 has one).
const SENSOR: u8 = 0;

#[derive(Debug, Clone, Default)]
pub(super) struct Control {
    dpi: Option<DpiFeature>,
    rate: Option<RateFeature>,
    onboard: Option<u8>,
    descs: Vec<SettingDesc>,
}

#[derive(Debug, Clone)]
struct DpiFeature {
    index: u8,
    caps: SensorCaps,
    ranges: Vec<DpiRange>,
}

#[derive(Debug, Clone)]
struct RateFeature {
    index: u8,
    /// The link whose rate we read (Lightspeed through a receiver, else the cable).
    link: u8,
}

/// `report_rate` choices are runtime data (the device's supported list) but
/// `SettingKind::Choice` wants `'static`: keep one leaked slice per distinct
/// list. There are at most 2^7 lists, so this is bounded.
type Choices = &'static [(i32, &'static str)];

fn rate_choices(rates: &[u32]) -> Choices {
    static CACHE: Mutex<Vec<(Vec<u32>, Choices)>> = Mutex::new(Vec::new());
    const LABELS: [&str; 7] = [
        "125 Hz", "250 Hz", "500 Hz", "1000 Hz", "2000 Hz", "4000 Hz", "8000 Hz",
    ];
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, s)) = cache.iter().find(|(r, _)| r == rates) {
        return s;
    }
    let list: Vec<(i32, &'static str)> = rates
        .iter()
        .filter_map(|&hz| {
            RATES_HZ
                .iter()
                .position(|&r| r == hz)
                .map(|i| (hz as i32, LABELS[i]))
        })
        .collect();
    let leaked: Choices = Box::leak(list.into_boxed_slice());
    cache.push((rates.to_vec(), leaked));
    leaked
}

impl HidppDevice {
    /// Looks up the control features and reads what they support. A feature
    /// that answers with an error is skipped; "asleep" aborts discovery.
    pub(super) fn discover_controls(&mut self) -> Result<()> {
        let fatal = |e: &Error| {
            matches!(
                e,
                Error::Asleep | Error::Timeout | Error::Disconnected | Error::Io(_)
            )
        };
        let mut control = Control::default();

        if let Some(index) = self.lookup(feature::EXTENDED_DPI)? {
            match self.read_dpi_feature(index) {
                Ok(d) => control.dpi = Some(d),
                Err(e) if fatal(&e) => return Err(e),
                Err(_) => {}
            }
        }
        if let Some(index) = self.lookup(feature::EXTENDED_REPORT_RATE)? {
            match self
                .client
                .request(self.index, index, c::RATE_FN_LIST, &[self.rate_link()])
                .and_then(|p| c::parse_rate_list(&p))
            {
                Ok(rates) => {
                    control.rate = Some(RateFeature {
                        index,
                        link: self.rate_link(),
                    });
                    control.descs.push(SettingDesc {
                        id: ids::REPORT_RATE,
                        label: "Polling rate",
                        group: Group::Performance,
                        kind: SettingKind::Choice(rate_choices(&rates)),
                        write_only: false,
                        untested: false,
                        depends_on: None,
                    });
                }
                Err(e) if fatal(&e) => return Err(e),
                Err(_) => {}
            }
        }
        if let Some(index) = self.lookup(feature::ONBOARD_PROFILES)? {
            control.onboard = Some(index);
            control.descs.push(SettingDesc {
                id: ids::HOST_MODE,
                label: "Host mode",
                group: Group::Performance,
                kind: SettingKind::Toggle,
                write_only: false,
                untested: false,
                depends_on: None,
            });
        }
        self.control = control;
        Ok(())
    }

    fn read_dpi_feature(&self, index: u8) -> Result<DpiFeature> {
        let caps = c::parse_sensor_caps(&self.client.request(
            self.index,
            index,
            c::DPI_FN_CAPS,
            &[SENSOR],
        )?)?;
        let mut entries = Vec::new();
        for page in 0..c::DPI_MAX_PAGES {
            let p = self.client.request(
                self.index,
                index,
                c::DPI_FN_RANGES,
                &c::ranges_params(SENSOR, page),
            )?;
            entries.extend_from_slice(c::ranges_entries(&p));
            if c::ranges_complete(&entries) {
                break;
            }
        }
        Ok(DpiFeature {
            index,
            caps,
            ranges: c::parse_ranges(&entries)?,
        })
    }

    /// 0x8061 reads are per link: a receiver slot is Lightspeed, index 0xFF the cable.
    fn rate_link(&self) -> u8 {
        if self.index == om_protocols::hidpp::DEVICE_DIRECT {
            c::RateLink::Wired as u8
        } else {
            c::RateLink::Wireless as u8
        }
    }

    pub(super) fn has_dpi(&self) -> bool {
        self.control.dpi.is_some()
    }

    pub(super) fn has_settings(&self) -> bool {
        !self.control.descs.is_empty()
    }

    fn dpi_params(&self) -> Result<(u8, SensorCaps, DpiParams)> {
        let d = self.control.dpi.as_ref().ok_or(Error::Unsupported)?;
        let p = self
            .client
            .request(self.index, d.index, c::DPI_FN_GET, &[SENSOR])?;
        Ok((d.index, d.caps, c::parse_dpi_params(&p)?))
    }

    /// Current host/onboard mode, if the device has 0x8100.
    pub fn onboard_mode(&self) -> Result<OnboardMode> {
        let idx = self.control.onboard.ok_or(Error::Unsupported)?;
        c::parse_mode(
            &self
                .client
                .request(self.index, idx, c::ONBOARD_FN_GET_MODE, &[])?,
        )
    }
}

impl Dpi for HidppDevice {
    fn caps(&self) -> DpiCaps {
        match &self.control.dpi {
            Some(d) => DpiCaps {
                ranges: d.ranges.clone(),
                max_stages: 1,
                separate_xy: d.caps.separate_y,
            },
            None => DpiCaps {
                ranges: Vec::new(),
                max_stages: 0,
                separate_xy: false,
            },
        }
    }

    /// 0x2202 holds only the *current* DPI; stages live in the onboard
    /// profile (M9). So this reports one stage.
    fn get(&mut self) -> Result<DpiState> {
        let (_, caps, p) = self.dpi_params()?;
        let y = if caps.separate_y { p.y } else { p.x };
        Ok(DpiState {
            stages: vec![DpiStage {
                x: u32::from(p.x),
                y: u32::from(y),
            }],
            active: 0,
        })
    }

    /// Writes the current DPI (keeping the lift-off distance) and reads it back.
    fn set(&mut self, state: &DpiState) -> Result<()> {
        let caps = Dpi::caps(self);
        state.validate(&caps)?;
        let stage = state
            .current()
            .ok_or_else(|| Error::InvalidValue("no active stage".into()))?;
        let (index, sensor_caps, now) = self.dpi_params()?;
        let to_u16 = |v: u32| u16::try_from(v).map_err(|_| Error::InvalidValue(format!("{v} DPI")));
        let params = c::set_dpi_params(
            SENSOR,
            to_u16(stage.x)?,
            to_u16(stage.y)?,
            now.lod,
            sensor_caps,
        );
        self.client
            .request(self.index, index, c::DPI_FN_SET, &params)?;
        let back = Dpi::get(self)?;
        if back.current()
            != Some(if sensor_caps.separate_y {
                stage
            } else {
                DpiStage::uniform(stage.x)
            })
        {
            return Err(Error::Protocol(format!(
                "wrote {stage:?}, mouse reports {:?}",
                back.current()
            )));
        }
        Ok(())
    }
}

impl Settings for HidppDevice {
    fn describe(&self) -> &[SettingDesc] {
        &self.control.descs
    }

    fn get(&mut self, id: SettingId) -> Result<Value> {
        if id == ids::REPORT_RATE {
            let r = self.control.rate.as_ref().ok_or(Error::Unsupported)?;
            let p = self
                .client
                .request(self.index, r.index, c::RATE_FN_GET, &[r.link])?;
            return Ok(Value::Int(c::parse_rate(&p)? as i32));
        }
        if id == ids::HOST_MODE {
            return Ok(Value::Bool(self.onboard_mode()? == OnboardMode::Host));
        }
        Err(Error::Unsupported)
    }

    fn set(&mut self, id: SettingId, value: Value) -> Result<()> {
        let desc = *self.find(id).ok_or(Error::Unsupported)?;
        desc.validate(value)?;
        match (id, value) {
            (id, Value::Int(hz)) if id == ids::REPORT_RATE => {
                let r = self.control.rate.as_ref().ok_or(Error::Unsupported)?;
                let index = c::rate_index(hz as u32)?;
                self.client
                    .request(self.index, r.index, c::RATE_FN_SET, &[index])?;
            }
            (id, Value::Bool(host)) if id == ids::HOST_MODE => {
                let idx = self.control.onboard.ok_or(Error::Unsupported)?;
                let mode = if host {
                    OnboardMode::Host
                } else {
                    OnboardMode::Onboard
                };
                self.client
                    .request(self.index, idx, c::ONBOARD_FN_SET_MODE, &[mode.byte()])?;
            }
            _ => return Err(Error::Unsupported),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_choice_lists_are_shared() {
        let a = rate_choices(&[125, 1000, 8000]);
        assert_eq!(a, &[(125, "125 Hz"), (1000, "1000 Hz"), (8000, "8000 Hz")]);
        assert!(std::ptr::eq(a, rate_choices(&[125, 1000, 8000])));
        assert_eq!(rate_choices(&[300]).len(), 0);
    }
}
