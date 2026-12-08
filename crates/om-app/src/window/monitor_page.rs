//! A monitor's page (DISPLAY-MODES-PLAN §5): what it shows now, and the
//! resolution and scaling the profile in use keeps for it.

use std::rc::Rc;

use gpui::{AnyElement, Context, FontWeight, ParentElement, Styled, div, prelude::*, px};
use om_engine::ipc::DeviceDto;
use om_engine::profiles::{DesktopEntry, ScalingName};

use super::{OnPick, Root, c, fonts, profiles_page, s};

/// The scalings offered, in order (integer needs NVAPI: not yet).
const SCALINGS: [ScalingName; 3] = [
    ScalingName::Aspect,
    ScalingName::Fullscreen,
    ScalingName::None,
];

/// How people read a scaling.
pub(super) fn scaling_label(x: ScalingName) -> &'static str {
    match x {
        ScalingName::Aspect => "Aspect ratio",
        ScalingName::Fullscreen => "Full-screen",
        ScalingName::None => "No scaling",
        ScalingName::Integer => "Integer scaling",
    }
}

/// `1280×960 · Full-screen`.
pub(super) fn desktop_text(e: DesktopEntry) -> String {
    format!("{}×{} · {}", e.width, e.height, scaling_label(e.scaling))
}

impl Root {
    pub(super) fn monitor_page(&self, m: &DeviceDto, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t;
        let Some(disp) = m.display.as_ref() else {
            return div().into_any_element();
        };
        let mut page = div().flex().flex_col().gap(px(24.));

        // Header, like a device's.
        page = page.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .font_family(fonts::display())
                        .text_size(px(22.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(s(m.name.clone())),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(self.pill("Connected", t.accent, t.accent_soft))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(c(t.ink_muted))
                                .child(s(format!("{} · {}", m.vendor, disp.gpu))),
                        ),
                ),
        );
        if let Some(e) = &self.error {
            page = page.child(self.banner(t.danger, t.danger_soft, "That didn't work", e, vec![]));
        }

        // The profile in force keeps the monitor's desktop.
        let active = self.prof.active.as_ref();
        let profile = self.profile_in_use();
        let entry = profile
            .and_then(|p| profiles_page::monitor_entry(p, m))
            .and_then(|d| d.desktop);

        let mut sizes: Vec<(u32, u32)> = disp.modes.iter().map(|x| (x.width, x.height)).collect();
        sizes.sort_unstable_by(|a, b| b.cmp(a));
        sizes.dedup();
        let mut options = vec!["Windows default".to_owned()];
        options.extend(sizes.iter().map(|&(w, h)| format!("{w}×{h}")));
        let selected = match entry {
            None => Some(0),
            Some(e) => sizes
                .iter()
                .position(|&s| s == (e.width, e.height))
                .map(|i| i + 1),
        };
        let pid = profile.map(|p| p.id.clone());
        let (key, name) = (m.key.clone(), m.name.clone());
        let on_size: OnPick = Rc::new(move |this, i, _| {
            let Some(pid) = &pid else { return };
            let new = i.checked_sub(1).map(|i| DesktopEntry {
                width: sizes[i].0,
                height: sizes[i].1,
                scaling: entry.map_or(ScalingName::Fullscreen, |e| e.scaling),
            });
            this.set_desktop(pid, &key, &name, new);
        });
        let res = self.dropdown(
            &format!("res-{}", m.key),
            &options,
            selected,
            "Windows default",
            profile.is_some(),
            cx,
            on_size,
        );

        let labels: Vec<String> = SCALINGS
            .iter()
            .map(|x| scaling_label(*x).to_owned())
            .collect();
        let pid = profile.map(|p| p.id.clone());
        let (key, name) = (m.key.clone(), m.name.clone());
        let on_scale: OnPick = Rc::new(move |this, i, _| {
            if let (Some(pid), Some(mut e)) = (&pid, entry) {
                e.scaling = SCALINGS[i];
                this.set_desktop(pid, &key, &name, Some(e));
            }
        });
        let scale = self.dropdown(
            &format!("scale-{}", m.key),
            &labels,
            entry.and_then(|e| SCALINGS.iter().position(|x| *x == e.scaling)),
            "—",
            entry.is_some(),
            cx,
            on_scale,
        );

        let note = match (profile, active) {
            (Some(p), Some(a)) if a.by_rule => format!(
                "Kept in {}, which is on because of an app rule. The refresh rate stays the same.",
                p.name
            ),
            (Some(p), _) => format!(
                "Kept in {}: used whenever that profile is on. The refresh rate stays the same.",
                p.name
            ),
            (None, _) => "No profile is in use. Pick one in the sidebar: each profile keeps its own resolution.".to_owned(),
        };
        let desktop = self
            .panel("Resolution")
            .child(self.rows(vec![
                self.row("Resolution", Some("The desktop size."), res),
                self.row(
                    "Scaling",
                    Some("How a smaller desktop fills the screen."),
                    scale,
                ),
            ]))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(c(t.ink_muted))
                    .child(s(note)),
            )
            .into_any_element();

        // What the monitor has now.
        let cur = disp.current;
        let now_text = match disp.desktop {
            Some(e) => desktop_text(e),
            None => format!("{}×{} · Windows default", cur.width, cur.height),
        };
        let hz = f64::from(cur.refresh_mhz) / 1000.;
        let now = self
            .panel("Now")
            .child(self.kv(&[
                ("Desktop", now_text),
                ("Refresh rate", format!("{hz:.0} Hz")),
                ("Output", disp.output.clone()),
            ]))
            .into_any_element();

        page.child(self.columns(vec![desktop, now]))
            .into_any_element()
    }
}
