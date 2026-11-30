//! Button remapping on HID++ 2.0 mice (docs/protocols/logitech-hidpp.md):
//! - **0x1B04 ReprogControlsV4** where the mouse has it: remap a control onto
//!   another of its group, or divert it to the app.
//! - Else the **0x8110 MouseButtonSpy mapping**: each physical button sends
//!   HID button 1–16, or nothing (the PRO X SUPERLIGHT 2, docs/protocols/logitech-hidpp.md).
//!   "Divert" is a button sending nothing with the spy on.
//!
//! Both are looked up on first use, so discovery is unchanged.

use om_core::{ButtonAction, ButtonControl, ButtonSpy, Buttons, Error, Result, normalize};
use om_protocols::hidpp::reprog::{self, Change, ControlInfo};
use om_protocols::hidpp::{feature, spy};

use super::HidppDevice;

/// Which feature drives the buttons, found on first use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Feature {
    Reprog {
        index: u8,
        controls: Vec<ControlInfo>,
    },
    Spy {
        count: usize,
    },
    None,
}

/// Button state kept per connection.
#[derive(Debug, Clone, Default)]
pub(super) struct State {
    feature: Option<Feature>,
    /// 0x8110: buttons we turned off *to divert them* (the mapping says 0 for
    /// both, the difference is whether the app listens).
    diverted: Vec<u16>,
    /// 0x8110: the spy was started by us.
    spy_on: bool,
}

/// The usual meaning of HID mouse button `n`.
pub fn hid_button_name(n: u16) -> String {
    match n {
        1 => om_core::LEFT_CLICK.into(),
        2 => "Right click".into(),
        3 => "Middle click".into(),
        4 => "Back".into(),
        5 => "Forward".into(),
        n => format!("Button {n}"),
    }
}

fn control_name(cid: u16) -> String {
    reprog::name(cid).map_or_else(|| format!("Control 0x{cid:04X}"), str::to_owned)
}

impl HidppDevice {
    fn buttons_feature(&mut self) -> Result<Feature> {
        if let Some(f) = &self.buttons.feature {
            return Ok(f.clone());
        }
        let f = if let Some(index) = self.lookup(feature::REPROG_CONTROLS_V4)? {
            let count = reprog::parse_count(&self.client.request(
                self.index,
                index,
                reprog::FN_COUNT,
                &[],
            )?)?;
            let mut controls = Vec::with_capacity(count);
            for i in 0..count {
                let i = u8::try_from(i).unwrap_or(u8::MAX);
                let p = self
                    .client
                    .request(self.index, index, reprog::FN_INFO, &[i])?;
                controls.push(reprog::parse_info(&p)?);
            }
            Feature::Reprog { index, controls }
        } else if self.lookup(spy::FEATURE)?.is_some() {
            Feature::Spy {
                count: self.button_count()?,
            }
        } else {
            Feature::None
        };
        self.buttons.feature = Some(f.clone());
        Ok(f)
    }

    fn reporting(&self, index: u8, cid: u16) -> Result<reprog::Reporting> {
        let p = self.client.request(
            self.index,
            index,
            reprog::FN_GET_REPORTING,
            &reprog::reporting_params(cid),
        )?;
        reprog::parse_reporting(&p, cid)
    }

    /// The device has a buttons feature (after the first lookup).
    pub(super) fn has_buttons(&self) -> bool {
        !matches!(self.buttons.feature, Some(Feature::None))
    }
}

/// The 0x8110 mapping that makes `want` true (unlisted buttons: default).
fn spy_mapping(count: usize, want: &[(u16, ButtonAction)]) -> Vec<u8> {
    let mut m = om_core::normal_mapping(count);
    for &(id, action) in want {
        let Some(slot) = usize::from(id).checked_sub(1).and_then(|i| m.get_mut(i)) else {
            continue;
        };
        *slot = match action {
            ButtonAction::Default => id as u8,
            ButtonAction::Remap(t) => t as u8,
            ButtonAction::Off | ButtonAction::Divert => 0,
        };
    }
    m
}

/// What a 0x8110 mapping says, per button.
fn spy_actions(mapping: &[u8], diverted: &[u16]) -> Vec<(u16, ButtonAction)> {
    mapping
        .iter()
        .enumerate()
        .map(|(i, &m)| {
            let id = i as u16 + 1;
            let a = match m {
                0 if diverted.contains(&id) => ButtonAction::Divert,
                0 => ButtonAction::Off,
                t => normalize(id, ButtonAction::Remap(u16::from(t))),
            };
            (id, a)
        })
        .collect()
}

/// What 0x1B04 reporting says.
fn reprog_action(r: &reprog::Reporting) -> ButtonAction {
    if r.diverted() {
        ButtonAction::Divert
    } else {
        normalize(r.cid, ButtonAction::Remap(r.target))
    }
}

/// The setCidReporting change that turns `now` into `want`, if any. The
/// persistent divert flag is never touched (that's the vendor app's).
fn reprog_change(now: &reprog::Reporting, want: ButtonAction) -> Option<Change> {
    let (divert, target) = match want {
        ButtonAction::Divert => (true, now.cid),
        ButtonAction::Remap(t) => (false, t),
        ButtonAction::Default | ButtonAction::Off => (false, now.cid),
    };
    let change = Change {
        divert: (now.diverted() != divert).then_some(divert),
        persist: None,
        remap: (now.target != target).then_some(target),
    };
    (change != Change::default()).then_some(change)
}

impl Buttons for HidppDevice {
    fn controls(&mut self) -> Result<Vec<ButtonControl>> {
        match self.buttons_feature()? {
            Feature::Spy { count } => {
                let names: Vec<(u16, String)> = (1..=count as u16)
                    .map(|n| (n, hid_button_name(n)))
                    .collect();
                Ok((1..=count as u16)
                    .map(|id| {
                        let mut targets = names.clone();
                        targets.rotate_left(usize::from(id - 1));
                        ButtonControl {
                            id,
                            name: hid_button_name(id),
                            targets,
                            can_off: true,
                            can_divert: true,
                        }
                    })
                    .collect())
            }
            Feature::Reprog { controls, .. } => Ok(controls
                .iter()
                .filter(|c| c.remappable() || c.divertable())
                .map(|c| ButtonControl {
                    id: c.cid,
                    name: control_name(c.cid),
                    targets: reprog::targets(c, &controls)
                        .into_iter()
                        .map(|t| (t, control_name(t)))
                        .collect(),
                    can_off: false,
                    can_divert: c.divertable(),
                })
                .collect()),
            Feature::None => Err(Error::Unsupported),
        }
    }

    fn actions(&mut self) -> Result<Vec<(u16, ButtonAction)>> {
        match self.buttons_feature()? {
            Feature::Spy { .. } => {
                let m = self.button_mapping()?;
                Ok(spy_actions(&m, &self.buttons.diverted))
            }
            Feature::Reprog { index, .. } => {
                let ids: Vec<u16> = self.controls()?.iter().map(|c| c.id).collect();
                ids.into_iter()
                    .map(|cid| Ok((cid, reprog_action(&self.reporting(index, cid)?))))
                    .collect()
            }
            Feature::None => Err(Error::Unsupported),
        }
    }

    fn apply(&mut self, want: &[(u16, ButtonAction)]) -> Result<()> {
        let controls = self.controls()?;
        for &(id, action) in want {
            let c = controls
                .iter()
                .find(|c| c.id == id)
                .ok_or_else(|| Error::InvalidValue(format!("no button {id} on this mouse")))?;
            if !c.allows(action) {
                return Err(Error::InvalidValue(format!(
                    "{}: can't be set to {action:?}",
                    c.name
                )));
            }
        }
        om_core::check_left_click(&controls, want)?;
        let action_for = |id: u16| {
            want.iter()
                .find(|(i, _)| *i == id)
                .map_or(ButtonAction::Default, |(_, a)| normalize(id, *a))
        };
        match self.buttons_feature()? {
            Feature::Spy { count } => {
                let target = spy_mapping(count, want);
                if self.button_mapping()? != target {
                    self.set_button_mapping(&target)?;
                }
                let diverted: Vec<u16> = (1..=count as u16)
                    .filter(|&id| action_for(id) == ButtonAction::Divert)
                    .collect();
                if !diverted.is_empty() {
                    // Idempotent; sent every time so a mouse that lost it gets it back.
                    self.set_spy(true)?;
                    self.buttons.spy_on = true;
                } else if self.buttons.spy_on {
                    self.set_spy(false)?;
                    self.buttons.spy_on = false;
                }
                self.buttons.diverted = diverted;
                Ok(())
            }
            Feature::Reprog { index, .. } => {
                for c in &controls {
                    let want = action_for(c.id);
                    let now = self.reporting(index, c.id)?;
                    let Some(change) = reprog_change(&now, want) else {
                        continue;
                    };
                    self.client.request(
                        self.index,
                        index,
                        reprog::FN_SET_REPORTING,
                        &reprog::set_params(c.id, change),
                    )?;
                    let back = self.reporting(index, c.id)?;
                    if reprog_change(&back, want).is_some() {
                        return Err(Error::Protocol(format!(
                            "{}: wrote {want:?}, the mouse reports {:?}",
                            c.name,
                            reprog_action(&back)
                        )));
                    }
                }
                Ok(())
            }
            Feature::None => Err(Error::Unsupported),
        }
    }
}

impl HidppDevice {
    /// Held buttons, if `report` is a button event from this device: 0x8110
    /// spy events (physical button numbers) or 0x1B04 diverted events (control ids).
    pub(super) fn parse_buttons_event(&self, report: &[u8], feature: u8) -> Option<Vec<u16>> {
        if self.feature_index(spy::FEATURE) == Some(feature) {
            let mask = spy::parse_event(report, feature)?;
            return Some(
                (0..16)
                    .filter(|b| mask & (1 << b) != 0)
                    .map(|b| b + 1)
                    .collect(),
            );
        }
        if self.feature_index(feature::REPROG_CONTROLS_V4) == Some(feature) {
            return reprog::parse_diverted(report, feature);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spy_mapping_composes_remaps_and_the_stage_button() {
        // Back acts as forward, the wheel click is off, forward is diverted.
        let want = [
            (4, ButtonAction::Remap(5)),
            (5, ButtonAction::Divert),
            (3, ButtonAction::Off),
        ];
        assert_eq!(spy_mapping(5, &want), vec![1, 2, 0, 5, 0]);
        assert_eq!(spy_mapping(5, &[]), vec![1, 2, 3, 4, 5]);
        assert_eq!(
            spy_mapping(5, &[(9, ButtonAction::Off)]),
            vec![1, 2, 3, 4, 5]
        );
        assert_eq!(
            spy_actions(&[1, 2, 0, 5, 0], &[5]),
            vec![
                (1, ButtonAction::Default),
                (2, ButtonAction::Default),
                (3, ButtonAction::Off),
                (4, ButtonAction::Remap(5)),
                (5, ButtonAction::Divert),
            ]
        );
    }

    #[test]
    fn reprog_changes_only_what_differs() {
        let plain = reprog::Reporting {
            cid: 0x56,
            flags: 0,
            target: 0x56,
        };
        assert_eq!(reprog_change(&plain, ButtonAction::Default), None);
        assert_eq!(
            reprog_change(&plain, ButtonAction::Remap(0x53)),
            Some(Change {
                remap: Some(0x53),
                ..Change::default()
            })
        );
        assert_eq!(
            reprog_change(&plain, ButtonAction::Divert),
            Some(Change {
                divert: Some(true),
                ..Change::default()
            })
        );
        let diverted_remapped = reprog::Reporting {
            cid: 0x56,
            flags: reprog::report::DIVERTED,
            target: 0x53,
        };
        assert_eq!(reprog_action(&diverted_remapped), ButtonAction::Divert);
        assert_eq!(
            reprog_change(&diverted_remapped, ButtonAction::Default),
            Some(Change {
                divert: Some(false),
                persist: None,
                remap: Some(0x56),
            })
        );
        assert_eq!(hid_button_name(5), "Forward");
        assert_eq!(control_name(0x00FD), "DPI switch");
        assert_eq!(control_name(0x0999), "Control 0x0999");
    }
}
