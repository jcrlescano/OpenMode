//! Windows' own pointer settings on a mouse's page: "Pointer speed" and
//! "Enhance pointer precision", as in Windows' Mouse Properties.
//!
//! Windows has one of each for every mouse, so the profile in use keeps them
//! once (not per device), every mouse page shows the same panel, and the last
//! profile applied decides them for all mice (om_engine::pointer).

use std::rc::Rc;

use gpui::{AnyElement, Context, ParentElement, Styled, div, prelude::*, px};
use om_engine::pointer::{PointerSettings, SPEED_DEFAULT, SPEED_MAX, SPEED_MIN};
use om_engine::profiles::PointerEntry;

use super::{Root, SliderSpec, c, s};

/// What a profile sets, as label/value pairs (Profiles page).
pub(super) fn pointer_pairs(e: PointerEntry) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(v) = e.speed {
        out.push(("Pointer speed".into(), speed_text(i64::from(v))));
    }
    if let Some(on) = e.enhance_precision {
        out.push((
            "Enhance pointer precision".into(),
            if on { "On" } else { "Off" }.into(),
        ));
    }
    out
}

/// `12 of 20`.
fn speed_text(v: i64) -> String {
    format!("{v} of {SPEED_MAX}")
}

impl Root {
    pub(super) fn pointer_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t;
        let profile = self.profile_in_use();
        let active = self.prof.active.as_ref();
        let entry = profile.map(|p| p.pointer).unwrap_or_default();
        // What the controls show: the profile's value, else Windows' now.
        let now = self.pointer.unwrap_or_default();
        let shown = PointerSettings {
            speed: entry.speed.unwrap_or(now.speed),
            enhance_precision: entry.enhance_precision.unwrap_or(now.enhance_precision),
        };
        let enabled = profile.is_some() && !self.busy.contains("profile");
        let pid = profile.map(|p| p.id.clone());

        let speed = {
            let pid = pid.clone();
            let spec = SliderSpec {
                id: "pointer-speed".into(),
                min: i64::from(SPEED_MIN),
                max: i64::from(SPEED_MAX),
                log: false,
                vertical: false,
                plane: false,
                key_step: 1,
                snap: Rc::new(|v| v),
                format: Rc::new(speed_text),
                commit: Rc::new(move |this, v| {
                    let Some(pid) = &pid else { return };
                    let speed = u8::try_from(v.clamp(i64::from(SPEED_MIN), i64::from(SPEED_MAX)))
                        .unwrap_or(SPEED_DEFAULT);
                    this.set_pointer(
                        pid,
                        PointerEntry {
                            speed: Some(speed),
                            ..entry
                        },
                    );
                }),
            };
            div()
                .w(px(280.))
                .child(self.slider(spec, i64::from(shown.speed), enabled, cx))
                .into_any_element()
        };

        let precision = {
            let pid = pid.clone();
            let on = shown.enhance_precision;
            self.switch("pointer-precision", on, enabled, cx, move |this, _| {
                if let Some(pid) = &pid {
                    this.set_pointer(
                        pid,
                        PointerEntry {
                            enhance_precision: Some(!on),
                            ..entry
                        },
                    );
                }
            })
        };

        let note = match (profile, active) {
            (None, _) => "No profile is in use. Pick one in the sidebar: each profile can keep its own pointer speed.".to_owned(),
            (Some(p), _) if entry.is_empty() => format!(
                "Windows' own settings. Change one to keep it in {}. It applies to every mouse.",
                p.name
            ),
            (Some(p), Some(a)) if a.by_rule => format!(
                "Kept in {}, which is on because of an app rule. Windows has one pointer speed for every mouse, so this applies to all of them; the last profile used decides it.",
                p.name
            ),
            (Some(p), _) => format!(
                "Kept in {}. Windows has one pointer speed for every mouse, so this applies to all of them; the last profile used decides it.",
                p.name
            ),
        };
        let mut panel = self
            .panel("Windows pointer (applies to all mice)")
            .child(self.rows(vec![
                self.row(
                    "Pointer speed",
                    Some("Windows' speed on top of the DPI. 10 is the default."),
                    speed,
                ),
                self.row(
                    "Enhance pointer precision",
                    Some("Mouse acceleration: faster moves go further."),
                    precision,
                ),
            ]))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(c(t.ink_muted))
                    .child(s(note)),
            );
        if let Some(pid) = pid.filter(|_| !entry.is_empty()) {
            panel = panel.child(div().flex().child(self.button(
                "pointer-windows",
                "Use Windows' own",
                false,
                enabled,
                cx,
                move |this, _| this.set_pointer(&pid, PointerEntry::default()),
            )));
        }
        panel.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_page_lists_only_what_the_profile_sets() {
        assert!(pointer_pairs(PointerEntry::default()).is_empty());
        let pairs = pointer_pairs(PointerEntry {
            speed: Some(12),
            enhance_precision: Some(false),
        });
        assert_eq!(
            pairs,
            vec![
                ("Pointer speed".to_owned(), "12 of 20".to_owned()),
                ("Enhance pointer precision".to_owned(), "Off".to_owned()),
            ]
        );
    }
}
