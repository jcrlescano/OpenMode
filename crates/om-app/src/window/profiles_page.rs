//! The Profiles page (M8): saved profiles, what each sets per device, and
//! the app rules (docs/design/screens/Profiles.dc.html).
//!
//! Profile files are read and written here directly (they are plain files in
//! `%APPDATA%\OpenMode\profiles`); *using* one goes through the tray
//! app's engine (`Request::ApplyProfile`), which writes only what differs and
//! re-applies it when a device connects. Rules live in config.toml, which the
//! tray app reloads when told to.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, ClipboardItem, Context, Font, FontWeight, Hsla, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, PathPromptOptions, Styled, TextRun, canvas, div, prelude::*, px,
};
use om_engine::AppRule;
use om_engine::ipc::{DeviceDto, KindDto, ProfileDto, Request};
use om_engine::profiles::{self, DesktopEntry, PointerEntry, Profile, ProfileValue};

use super::line_edit::LineEdit;
use super::{Page, Root, c, fonts, s};
use crate::rules;

/// The Profiles page's own state, kept in [`Root`].
#[derive(Debug, Default)]
pub(super) struct State {
    /// The profile in force (from the engine) and the hand-picked one.
    pub active: Option<ProfileDto>,
    pub base: Option<String>,
    list: Vec<Profile>,
    /// Files that could not be read.
    problems: Vec<String>,
    selected: Option<String>,
    /// The new name being typed for the selected profile.
    rename: Option<LineEdit>,
    /// Give the name field keyboard focus at the next render.
    pub focus_edit: bool,
    confirm_delete: bool,
    /// Running apps to pick from, while "Add rule" is open.
    apps: Option<Vec<String>>,
    /// A short "Saved." style note under the header.
    note: Option<String>,
    /// The sidebar switcher's list is open.
    menu_open: bool,
}

const EDIT_KEY: &str = "edit-field";
/// Font size of the profile name (title and field).
const NAME_SIZE: f32 = 15.;
/// For ▼ ▲ ✓, which the text fonts may lack.
const SYMBOLS: &str = "Segoe UI Symbol";

fn dir() -> Option<PathBuf> {
    profiles::default_dir()
}

impl Root {
    /// Shows the page with a fresh list.
    pub(super) fn open_profiles(&mut self) {
        self.page = Page::Profiles;
        self.prof.note = None;
        self.prof.rename = None;
        self.prof.confirm_delete = false;
        self.reload_profiles();
        // Open on the profile in use, not whichever was picked last (or the
        // first in the list, all there was before the engine said).
        if let Some(id) = self.profile_in_use().map(|p| p.id.clone()) {
            self.prof.selected = Some(id);
        }
    }

    /// Takes the profile in force from an engine snapshot. When it changes
    /// (the first snapshot, the switcher, an app rule), the page follows it,
    /// unless a name is being typed or a delete waits to be confirmed.
    pub(super) fn set_active_profile(&mut self, profile: Option<ProfileDto>) {
        let old = self.prof.active.as_ref().map(|a| a.id.clone());
        let changed = old != profile.as_ref().map(|a| a.id.clone());
        self.prof.active = profile;
        if changed
            && self.prof.rename.is_none()
            && !self.prof.confirm_delete
            && let Some(id) = self.profile_in_use().map(|p| p.id.clone())
        {
            self.prof.selected = Some(id);
        }
    }

    fn reload_profiles(&mut self) {
        let (list, problems) = dir().map(|d| profiles::list(&d)).unwrap_or_default();
        self.prof.list = list;
        self.prof.problems = problems;
        let keep = self
            .prof
            .selected
            .as_ref()
            .is_some_and(|id| self.prof.list.iter().any(|p| &p.id == id));
        if !keep {
            self.prof.selected = self
                .prof
                .active
                .as_ref()
                .map(|a| a.id.clone())
                .filter(|id| self.prof.list.iter().any(|p| &p.id == id))
                .or_else(|| self.prof.list.first().map(|p| p.id.clone()));
        }
    }

    fn selected_profile(&self) -> Option<&Profile> {
        let id = self.prof.selected.as_ref()?;
        self.prof.list.iter().find(|p| &p.id == id)
    }

    fn fail(&mut self, e: impl std::fmt::Display) {
        self.error = Some(e.to_string());
        self.prof.note = None;
    }

    // ------------------------------------------------------------ actions

    /// New profile from what the devices have now, then type its name.
    fn new_profile(&mut self, cx: &mut Context<Self>) {
        let Some(d) = dir() else {
            return self.fail("Can't find the profiles folder (APPDATA isn't set).");
        };
        let mut n = self.prof.list.len() + 1;
        let name = loop {
            let name = format!("Profile {n}");
            if !self
                .prof
                .list
                .iter()
                .any(|p| p.name.eq_ignore_ascii_case(&name))
            {
                break name;
            }
            n += 1;
        };
        let mut p = Profile::from_devices(&name, &self.devices);
        p.id = profiles::new_id(&d, &name);
        if let Err(e) = profiles::save(&d, &p) {
            return self.fail(e);
        }
        self.prof.selected = Some(p.id.clone());
        self.reload_profiles();
        self.prof.note = Some(format!(
            "Saved what your devices have now as {name}. Type a name and press Enter."
        ));
        self.start_rename(cx);
    }

    fn start_rename(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.selected_profile() else {
            return;
        };
        self.prof.rename = Some(LineEdit::new(&p.name, 40));
        self.handles
            .borrow_mut()
            .entry(EDIT_KEY.to_owned())
            .or_insert_with(|| cx.focus_handle().tab_index(0).tab_stop(true));
        self.prof.focus_edit = true;
    }

    /// A profile name is being typed.
    pub(super) fn prof_renaming(&self) -> bool {
        self.prof.rename.is_some()
    }

    pub(super) fn commit_rename(&mut self) {
        let Some(edit) = self.prof.rename.take() else {
            return;
        };
        let name = edit.text.trim().to_owned();
        let (Some(d), Some(mut p)) = (dir(), self.selected_profile().cloned()) else {
            return;
        };
        if name.is_empty() || name == p.name {
            return;
        }
        p.name = name;
        match profiles::save(&d, &p) {
            Ok(()) => self.reload_profiles(),
            Err(e) => self.fail(e),
        }
    }

    /// Cancels typing a name (Esc). True if something was cancelled.
    pub(super) fn cancel_profile_edit(&mut self) -> bool {
        let was =
            self.prof.rename.is_some() || self.prof.confirm_delete || self.prof.apps.is_some();
        self.prof.rename = None;
        self.prof.confirm_delete = false;
        self.prof.apps = None;
        was
    }

    fn duplicate(&mut self) {
        let (Some(d), Some(mut p)) = (dir(), self.selected_profile().cloned()) else {
            return;
        };
        p.name = format!("{} copy", p.name);
        p.id = profiles::new_id(&d, &p.name);
        match profiles::save(&d, &p) {
            Ok(()) => {
                self.prof.selected = Some(p.id);
                self.reload_profiles();
            }
            Err(e) => self.fail(e),
        }
    }

    fn delete(&mut self) {
        self.prof.confirm_delete = false;
        let (Some(d), Some(id)) = (dir(), self.prof.selected.clone()) else {
            return;
        };
        if let Err(e) = profiles::delete(&d, &id) {
            return self.fail(e);
        }
        // Rules that pointed at it go too; stop using it if it was in use.
        if self.config.rules.iter().any(|r| r.profile == id) {
            self.update_config(|c| c.rules.retain(|r| r.profile != id));
        }
        if self.prof.base.as_deref() == Some(id.as_str()) {
            self.send(
                "profile".into(),
                Request::ApplyProfile {
                    id: None,
                    by_rule: false,
                },
            );
        }
        self.prof.selected = None;
        self.reload_profiles();
    }

    /// Replaces what the profile sets with what the devices have now.
    fn save_current(&mut self) {
        let (Some(d), Some(mut p)) = (dir(), self.selected_profile().cloned()) else {
            return;
        };
        let now = Profile::from_devices(&p.name, &self.devices);
        if now.devices.is_empty() {
            return self.fail("No device is connected, so there is nothing to save.");
        }
        p.merge_current(now);
        match profiles::save(&d, &p) {
            Ok(()) => {
                self.reload_profiles();
                self.prof.note = Some(format!("Saved the current settings into {}.", p.name));
            }
            Err(e) => self.fail(e),
        }
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.selected_profile().cloned() else {
            return;
        };
        let start = std::env::var_os("USERPROFILE")
            .map(|h| PathBuf::from(h).join("Documents"))
            .unwrap_or_default();
        let rx = cx.prompt_for_new_path(&start, Some(&format!("{}.toml", p.id)));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let result = p.to_toml().and_then(|t| {
                std::fs::write(&path, t).map_err(|e| om_core::Error::Io(e.to_string()))
            });
            let _ = this.update(cx, |root, cx| {
                match result {
                    Ok(()) => root.prof.note = Some(format!("Exported to {}.", path.display())),
                    Err(e) => root.fail(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(from) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |root, cx| {
                match dir().map(|d| profiles::import(&d, &from)) {
                    Some(Ok(p)) => {
                        root.prof.selected = Some(p.id.clone());
                        root.reload_profiles();
                        root.prof.note = Some(format!("Imported {}.", p.name));
                    }
                    Some(Err(e)) => root.fail(e),
                    None => root.fail("Can't find the profiles folder."),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn add_rule(&mut self, exe: String) {
        self.prof.apps = None;
        let Some(id) = self.prof.selected.clone() else {
            return;
        };
        self.update_config(|c| {
            c.rules.retain(|r| !r.exe.eq_ignore_ascii_case(&exe));
            c.rules.push(AppRule {
                exe,
                profile: id,
                enabled: true,
                display: false,
            });
        });
    }

    // ------------------------------------------------------------ view

    pub(super) fn profiles_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t;
        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .flex_1()
                    .min_w(px(240.))
                    .child(
                        div()
                            .font_family(fonts::display())
                            .text_size(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Profiles"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(c(t.ink_muted))
                            .child("A profile saves settings for each device. Use it yourself, or let an app rule switch to it."),
                    ),
            )
            .child(self.button("prof-import", "Import", false, true, cx, |this, cx| {
                this.import(cx)
            }))
            .child(self.button("prof-new", "New profile", true, true, cx, |this, cx| {
                this.new_profile(cx)
            }));
        let mut page = div().flex().flex_col().gap(px(24.)).child(header);
        if let Some(e) = &self.error {
            page = page.child(self.banner(t.danger, t.danger_soft, "That didn't work", e, vec![]));
        } else if let Some(n) = &self.prof.note {
            page = page.child(
                div()
                    .text_size(px(13.))
                    .text_color(c(t.ink_muted))
                    .child(s(n.clone())),
            );
        }
        for p in &self.prof.problems {
            page = page.child(self.banner(
                t.warn,
                t.warn_soft,
                "A profile file can't be read",
                p,
                vec![],
            ));
        }

        let list = self.profile_list(cx);
        let detail = div()
            .flex()
            .flex_col()
            .gap(px(24.))
            .flex_1()
            .min_w(px(0.))
            .child(self.profile_detail(cx))
            .child(self.rules_panel(cx));
        let body = if self.wide {
            div()
                .flex()
                .items_start()
                .gap(px(24.))
                .child(div().w(px(240.)).flex_none().child(list))
                .child(detail)
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(24.))
                .child(list)
                .child(detail)
        };
        page.child(body).into_any_element()
    }

    fn profile_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t;
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(8.))
            .rounded(px(12.))
            .bg(c(t.surface_1))
            .border_1()
            .border_color(c(t.line));
        if self.prof.list.is_empty() {
            return panel
                .child(
                    div()
                        .p(px(8.))
                        .text_size(px(13.))
                        .text_color(c(t.ink_muted))
                        .child("No profiles yet. New profile saves what your devices have now."),
                )
                .into_any_element();
        }
        for p in &self.prof.list {
            let selected = self.prof.selected.as_ref() == Some(&p.id);
            let active = self.prof.active.as_ref().filter(|a| a.id == p.id);
            let id = p.id.clone();
            let right: AnyElement = match active {
                Some(a) if a.by_rule => self.pill("App rule", t.accent, t.accent_soft),
                Some(_) => self.pill("In use", t.accent, t.accent_soft),
                None => div()
                    .text_size(px(12.))
                    .text_color(c(t.ink_muted))
                    .child(s(match p.devices.len() {
                        1 => "1 device".to_owned(),
                        n => format!("{n} devices"),
                    }))
                    .into_any_element(),
            };
            panel = panel.child(
                self.nav_item(&format!("prof-{}", p.id), selected, cx, move |this| {
                    this.prof.selected = Some(id.clone());
                    this.prof.rename = None;
                    this.prof.confirm_delete = false;
                    this.prof.note = None;
                })
                .flex()
                .justify_between()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .min_w(px(0.))
                        .truncate()
                        .child(s(p.name.clone())),
                )
                .child(right),
            );
        }
        panel.into_any_element()
    }

    fn profile_detail(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t;
        let Some(p) = self.selected_profile() else {
            return div().into_any_element();
        };
        let in_use = self.prof.base.as_ref() == Some(&p.id);
        let title: AnyElement = match &self.prof.rename {
            Some(edit) => self.name_field(edit, cx),
            None => div()
                .font_family(fonts::display())
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(s(p.name.clone()))
                .into_any_element(),
        };
        let id = p.id.clone();
        let use_btn = if in_use {
            self.button("prof-stop", "Stop using", false, true, cx, |this, _| {
                this.send(
                    "profile".into(),
                    Request::ApplyProfile {
                        id: None,
                        by_rule: false,
                    },
                );
            })
        } else {
            self.button(
                "prof-use",
                "Use this profile",
                true,
                true,
                cx,
                move |this, _| {
                    this.send(
                        "profile".into(),
                        Request::ApplyProfile {
                            id: Some(id.clone()),
                            by_rule: false,
                        },
                    );
                },
            )
        };
        let actions = div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .child(use_btn)
            .child(
                self.button("prof-rename", "Rename", false, true, cx, |this, cx| {
                    this.start_rename(cx)
                }),
            )
            .child(self.button(
                "prof-save",
                "Save current settings",
                false,
                true,
                cx,
                |this, _| this.save_current(),
            ))
            .child(
                self.button("prof-dup", "Duplicate", false, true, cx, |this, _| {
                    this.duplicate()
                }),
            )
            .child(
                self.button("prof-export", "Export", false, true, cx, |this, cx| {
                    this.export(cx)
                }),
            )
            .child(
                self.button("prof-delete", "Delete", false, true, cx, |this, _| {
                    this.prof.confirm_delete = true;
                }),
            );
        let mut panel = self.panel_titled(div().child(title)).child(actions);
        if self.prof.confirm_delete {
            let yes = self.button("prof-delete-yes", "Delete", true, true, cx, |this, _| {
                this.delete()
            });
            let no = self.button("prof-delete-no", "Cancel", false, true, cx, |this, _| {
                this.prof.confirm_delete = false;
            });
            panel = panel.child(self.banner(
                t.danger,
                t.danger_soft,
                &format!("Delete {}?", p.name),
                "The file is removed, and app rules that use it go too. Your devices keep their current settings.",
                vec![no, yes],
            ));
        }
        if p.devices.is_empty() && p.pointer.is_empty() {
            panel = panel.child(
                div()
                    .text_size(px(13.))
                    .text_color(c(t.ink_muted))
                    .child("This profile doesn't set anything yet. Connect a device and use Save current settings."),
            );
        }
        for (key, dp) in &p.devices {
            // By key, or by name (the mouse has another key on its cable).
            let dev = self.devices.iter().find(|d| &d.key == key).or_else(|| {
                dp.name
                    .as_ref()
                    .and_then(|n| self.devices.iter().find(|d| &d.name == n))
            });
            let name = dev
                .map(|d| d.name.clone())
                .or_else(|| dp.name.clone())
                .unwrap_or_else(|| key.clone());
            let mut pairs: Vec<(String, String)> = Vec::new();
            if let Some(e) = dp.desktop {
                pairs.push(("Resolution".into(), super::monitor_page::desktop_text(e)));
            }
            if let Some(x) = dp.dpi {
                pairs.push(("DPI".into(), format!("{x} DPI")));
            }
            for (id, v) in &dp.settings {
                pairs.push(value_text(dev, id, *v));
            }
            if !dp.dpi_stages.is_empty() {
                let list: Vec<String> = dp.dpi_stages.iter().map(u32::to_string).collect();
                pairs.push(("DPI stages".into(), list.join(" · ")));
            }
            if let Some(bs) = dp.bindings() {
                let controls = dev.and_then(|d| d.buttons.as_ref()).map(|b| &b.controls);
                for (id, b) in &bs {
                    let num: Option<u16> = id.parse().ok();
                    let ctl =
                        num.and_then(|n| controls.and_then(|cs| cs.iter().find(|c| c.id == n)));
                    let label = ctl.map_or_else(|| format!("Button {id}"), |c| c.name.clone());
                    pairs.push((label, super::buttons_page::binding_label(b, ctl)));
                }
                if bs.is_empty() {
                    pairs.push(("Buttons".into(), "All default".into()));
                }
            }
            panel = panel
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(t.ink_muted))
                        .child(s(name.to_uppercase())),
                )
                .child(self.kv_owned(&pairs));
        }
        if !p.pointer.is_empty() {
            panel = panel
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(t.ink_muted))
                        .child("WINDOWS POINTER (ALL MICE)"),
                )
                .child(self.kv_owned(&super::pointer_panel::pointer_pairs(p.pointer)));
        }
        if !p.devices.is_empty() || !p.pointer.is_empty() {
            panel = panel.child(
                div()
                    .text_size(px(12.))
                    .text_color(c(t.ink_muted))
                    .child("A profile keeps what you set on each device's page. Change things there, then Save current settings here. A monitor's resolution is kept in the profile in use as soon as you pick it."),
            );
        }
        panel.into_any_element()
    }

    /// Sets (or with `None` removes) monitor `key`'s desktop in profile `id`,
    /// saves the file, and applies it again if the profile is in use.
    pub(super) fn set_desktop(
        &mut self,
        id: &str,
        key: &str,
        name: &str,
        desktop: Option<DesktopEntry>,
    ) {
        let Some(d) = dir() else {
            return;
        };
        let Some(mut p) = self.prof.list.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        // Drop an entry stored under an older key for the same monitor.
        p.devices.retain(|k, dp| {
            k == key || !(k.starts_with("display:") && dp.name.as_deref() == Some(name))
        });
        let dp = p.devices.entry(key.to_owned()).or_default();
        dp.name = Some(name.to_owned());
        dp.desktop = desktop;
        if dp.is_empty() {
            p.devices.remove(key);
        }
        self.save_and_reapply(&d, &p);
    }

    /// Sets Windows' pointer settings in profile `id` (an empty entry:
    /// Windows' own), saves the file, and applies it again if the profile
    /// is in use.
    pub(super) fn set_pointer(&mut self, id: &str, pointer: PointerEntry) {
        let Some(d) = dir() else {
            return;
        };
        let Some(mut p) = self.prof.list.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        p.pointer = pointer;
        self.save_and_reapply(&d, &p);
    }

    /// Saves `p`; if it is the profile in force (picked or by an app rule),
    /// the engine takes the change at once.
    fn save_and_reapply(&mut self, dir: &std::path::Path, p: &Profile) {
        if let Err(e) = profiles::save(dir, p) {
            return self.fail(e);
        }
        self.reload_profiles();
        let by_rule = match self.prof.active.as_ref() {
            Some(a) if a.id == p.id => a.by_rule,
            _ => return,
        };
        self.send(
            "profile".into(),
            Request::ApplyProfile {
                id: Some(p.id.clone()),
                by_rule,
            },
        );
    }

    /// The profile in force, if its file is in the list.
    pub(super) fn profile_in_use(&self) -> Option<&Profile> {
        let id = &self.prof.active.as_ref()?.id;
        self.prof.list.iter().find(|p| &p.id == id)
    }

    fn rules_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t;
        let has_profile = self.prof.selected.is_some();
        let head = div()
            .flex()
            .justify_between()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .font_family(fonts::display())
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("App rules"),
            )
            .child(self.button(
                "rule-add",
                "Add rule",
                false,
                has_profile && self.prof.apps.is_none(),
                cx,
                |this, _| this.prof.apps = Some(rules::running_apps()),
            ));
        let mut panel = self.panel_titled(head);
        if let Some(apps) = &self.prof.apps {
            let target = self
                .selected_profile()
                .map_or_else(String::new, |p| p.name.clone());
            let mut picks = div().flex().flex_wrap().gap(px(8.));
            for (i, exe) in apps.iter().enumerate() {
                let exe2 = exe.clone();
                picks = picks.child(self.button(
                    s(format!("app-{i}")),
                    exe.clone(),
                    false,
                    true,
                    cx,
                    move |this, _| this.add_rule(exe2.clone()),
                ));
            }
            panel = panel
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(c(t.ink_muted))
                        .child(s(format!(
                            "Pick an app that's open now. While it's in front, {target} is used; when it closes, things go back."
                        ))),
                )
                .child(picks)
                .child(self.button("app-cancel", "Cancel", false, true, cx, |this, _| {
                    this.prof.apps = None
                }));
        }
        let rows: Vec<AnyElement> = self
            .config
            .rules
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let target = self
                    .prof
                    .list
                    .iter()
                    .find(|p| p.id == r.profile)
                    .map_or_else(|| r.profile.clone(), |p| p.name.clone());
                let back = self
                    .prof
                    .base
                    .as_ref()
                    .and_then(|b| self.prof.list.iter().find(|p| &p.id == b))
                    .map_or_else(|| "what you had".to_owned(), |p| p.name.clone());
                let toggle = self.switch(
                    s(format!("rule-on-{i}")),
                    r.enabled,
                    true,
                    cx,
                    move |this, _| {
                        this.update_config(|c| {
                            if let Some(r) = c.rules.get_mut(i) {
                                r.enabled = !r.enabled;
                            }
                        })
                    },
                );
                let remove = self.button(
                    s(format!("rule-rm-{i}")),
                    "Remove",
                    false,
                    true,
                    cx,
                    move |this, _| {
                        this.update_config(|c| {
                            if i < c.rules.len() {
                                c.rules.remove(i);
                            }
                        })
                    },
                );
                // Off by default: the resolution changes after the game is
                // already in front (DISPLAY-MODES-PLAN §3).
                let res = self.button(
                    s(format!("rule-res-{i}")),
                    if r.display {
                        "Resolution: switches"
                    } else {
                        "Resolution: stays"
                    },
                    false,
                    true,
                    cx,
                    move |this, _| {
                        this.update_config(|c| {
                            if let Some(r) = c.rules.get_mut(i) {
                                r.display = !r.display;
                            }
                        })
                    },
                );
                let label = format!("When {} is in front", r.exe);
                let hint = format!("Switch to {target}. Switch back to {back} when it closes.");
                self.row(
                    &label,
                    Some(&hint),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(res)
                        .child(remove)
                        .child(toggle)
                        .into_any_element(),
                )
            })
            .collect();
        if rows.is_empty() && self.prof.apps.is_none() {
            panel = panel.child(
                div()
                    .text_size(px(13.))
                    .text_color(c(t.ink_muted))
                    .child("No rules. Add one to switch profile while a game or app is in front."),
            );
        } else if !rows.is_empty() {
            panel = panel.child(self.rows(rows));
        }
        panel.into_any_element()
    }

    /// The sidebar's ProfileSwitcher: the profile in use, and a list that
    /// unfolds in place to pick another (docs/design/system/components/
    /// ProfileSwitcher).
    pub(super) fn profile_switcher(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t;
        let active = self.prof.active.as_ref();
        let open = self.prof.menu_open;
        let name = active.map_or_else(|| "None".to_owned(), |a| a.name.clone());
        let row = div()
            .id("prof-switch")
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(8.))
            .border_1()
            .border_color(c(t.line))
            .bg(c(t.surface_1))
            .cursor_pointer()
            .hover(|st| st.bg(c(t.surface_3)))
            .on_click(cx.listener(|this, _: &gpui::ClickEvent, _, cx| {
                this.prof.menu_open = !this.prof.menu_open;
                if this.prof.menu_open {
                    this.reload_profiles();
                }
                cx.notify();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c(if active.is_some() { t.ink } else { t.ink_muted }))
                    .child(s(name)),
            )
            .when(active.is_some_and(|a| a.by_rule), |r| {
                r.child(self.pill("App rule", t.accent, t.accent_soft))
            })
            .child(
                div()
                    .font_family(SYMBOLS)
                    .text_size(px(11.))
                    .text_color(c(t.ink_muted))
                    .child(if open { "▲" } else { "▼" }),
            );
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            // Clicks inside the switcher are its own; the window closes the
            // list on a click anywhere else.
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|_, _: &gpui::MouseDownEvent, _, cx| cx.stop_propagation()),
            )
            .child(self.focusable("prof-switch", row, cx));
        if !open {
            return col.into_any_element();
        }

        let active_id = active.map(|a| a.id.clone());
        let mut menu = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(4.))
            .rounded(px(8.))
            .border_1()
            .border_color(c(t.line))
            .bg(c(t.surface_1));
        let mut items: Vec<(Option<String>, String)> = vec![(None, "None".to_owned())];
        items.extend(
            self.prof
                .list
                .iter()
                .map(|p| (Some(p.id.clone()), p.name.clone())),
        );
        for (i, (id, label)) in items.into_iter().enumerate() {
            let on = id == active_id;
            let key = format!("prof-pick-{i}");
            let item = div()
                .id(s(key.clone()))
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|st| st.bg(c(t.surface_3)))
                .text_color(c(if on { t.accent } else { t.ink }))
                .when(on, |d| d.font_weight(FontWeight::MEDIUM))
                .child(
                    div()
                        .w(px(14.))
                        .flex_none()
                        .font_family(SYMBOLS)
                        .text_color(c(t.accent))
                        .child(if on { "✓" } else { "" }),
                )
                .child(div().min_w(px(0.)).truncate().child(s(label)))
                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                    this.prof.menu_open = false;
                    this.send(
                        "profile".into(),
                        Request::ApplyProfile {
                            id: id.clone(),
                            by_rule: false,
                        },
                    );
                    cx.notify();
                }));
            menu = menu.child(self.focusable(&key, item, cx));
        }
        let manage = div()
            .id("prof-manage")
            .px(px(8.))
            .pl(px(30.))
            .py(px(6.))
            .mt(px(2.))
            .border_t_1()
            .border_color(c(t.line))
            .text_color(c(t.ink_muted))
            .cursor_pointer()
            .hover(|st| st.bg(c(t.surface_3)))
            .child("Manage profiles…")
            .on_click(cx.listener(|this, _: &gpui::ClickEvent, _, cx| {
                this.prof.menu_open = false;
                this.open_profiles();
                cx.notify();
            }));
        menu = menu.child(self.focusable("prof-manage", manage, cx));
        col = col.child(menu);
        col.into_any_element()
    }

    /// Esc closes the switcher's list. True if it was open.
    pub(super) fn close_profile_menu(&mut self) -> bool {
        std::mem::take(&mut self.prof.menu_open)
    }

    /// Loads the profile list (the sidebar switcher needs it from the start).
    pub(super) fn load_profiles(&mut self) {
        self.reload_profiles();
    }

    /// A one-line name field: type, Backspace, Enter to save, Esc to cancel.
    fn name_field(&self, edit: &LineEdit, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t;
        let text_color = c(t.ink);
        // Text before the cursor, the caret, text after; all selected shows
        // the text on the selection colour.
        let caret = div().w(px(1.5)).h(px(18.)).bg(c(t.accent)).flex_none();
        let tracks = Rc::clone(&self.tracks);
        let mut line = div()
            .relative()
            .flex()
            .items_center()
            .flex_1()
            .min_w(px(0.))
            .h(px(22.))
            .child(
                canvas(
                    move |bounds, _, _| {
                        tracks.borrow_mut().insert(EDIT_KEY.to_owned(), bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        if edit.all {
            line = line
                .child(
                    div()
                        .bg(c(t.accent_soft))
                        .rounded(px(2.))
                        .child(s(edit.text.clone())),
                )
                .child(caret);
        } else {
            let (before, after) = edit.text.split_at(edit.cursor);
            line = line
                .child(div().flex_none().child(s(before.to_owned())))
                .child(caret)
                .child(div().flex_none().child(s(after.to_owned())));
        }
        let field = div()
            .id(EDIT_KEY)
            .flex()
            .items_center()
            .min_w(px(220.))
            .px(px(10.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(c(t.surface_0))
            .border_1()
            .border_color(c(t.accent))
            .cursor_text()
            .font_family(fonts::display())
            .text_size(px(NAME_SIZE))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(text_color)
            .child(line);
        self.focusable(EDIT_KEY, field, cx)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    // Keep the click here (outside clicks save the name).
                    cx.stop_propagation();
                    let Some(edit) = this.prof.rename.as_mut() else {
                        return;
                    };
                    if ev.click_count >= 2 {
                        edit.select_all();
                    } else if let Some(b) = this.tracks.borrow().get(EDIT_KEY) {
                        let x = ev.position.x - b.origin.x;
                        let run = TextRun {
                            len: edit.text.len(),
                            font: Font {
                                weight: FontWeight::SEMIBOLD,
                                ..gpui::font(fonts::display())
                            },
                            color: Hsla::default(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let shaped = window.text_system().shape_line(
                            s(edit.text.clone()),
                            px(NAME_SIZE),
                            &[run],
                            None,
                        );
                        edit.place(shaped.closest_index_for_x(x));
                    }
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                let k = &ev.keystroke;
                let ctrl = k.modifiers.control || k.modifiers.platform;
                if k.key == "enter" {
                    this.commit_rename();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                let Some(edit) = this.prof.rename.as_mut() else {
                    return;
                };
                match k.key.as_str() {
                    "backspace" => edit.backspace(),
                    "delete" => edit.delete(),
                    "left" => edit.left(),
                    "right" => edit.right(),
                    "home" => edit.home(),
                    "end" => edit.end(),
                    // GPUI turns Space into a keyboard "click" and gives no
                    // character for it, so type it here.
                    "space" if !ctrl => edit.insert(" "),
                    "a" if ctrl => edit.select_all(),
                    "c" if ctrl => {
                        cx.write_to_clipboard(ClipboardItem::new_string(edit.text.clone()))
                    }
                    "v" if ctrl => {
                        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                            edit.insert(&text);
                        }
                    }
                    _ if !ctrl && !k.modifiers.alt => match &k.key_char {
                        Some(ch) => edit.insert(ch),
                        None => return,
                    },
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .into_any_element()
    }

    /// `kv` with owned labels.
    fn kv_owned(&self, pairs: &[(String, String)]) -> AnyElement {
        let borrowed: Vec<(&str, String)> =
            pairs.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        self.kv(&borrowed)
    }
}

/// A profile value as people read it, using the device's own labels when it
/// is connected ("Polling rate", "1000 Hz", "On").
/// What `p` sets for monitor `m`: by key, or by name (another port can give
/// the monitor another key).
pub(super) fn monitor_entry<'a>(
    p: &'a Profile,
    m: &DeviceDto,
) -> Option<&'a profiles::DeviceProfile> {
    p.devices.get(&m.key).or_else(|| {
        p.devices
            .iter()
            .find(|(k, d)| k.starts_with("display:") && d.name.as_deref() == Some(m.name.as_str()))
            .map(|(_, d)| d)
    })
}

fn value_text(dev: Option<&DeviceDto>, id: &str, v: ProfileValue) -> (String, String) {
    let setting = dev.and_then(|d| d.settings.iter().find(|x| x.id == id));
    let label = setting.map_or_else(|| humanize(id), |x| x.label.clone());
    let text = match (v, setting.map(|x| &x.kind)) {
        (ProfileValue::Bool(b), _) => if b { "On" } else { "Off" }.to_owned(),
        (ProfileValue::Int(i), Some(KindDto::Choice { choices })) => choices
            .iter()
            .find(|(k, _)| *k == i)
            .map_or_else(|| i.to_string(), |(_, l)| l.clone()),
        (ProfileValue::Int(i), Some(KindDto::Color { presets })) => presets
            .iter()
            .find(|(k, _)| *k == i)
            .map_or_else(|| format!("#{i:06X}"), |(_, l)| l.clone()),
        (ProfileValue::Int(i), Some(KindDto::Range { unit, .. })) if unit == "dB/10" => {
            format!("{} dB", super::eq_page::db_text(i))
        }
        (ProfileValue::Int(i), Some(KindDto::Range { unit, .. })) => format!("{i} {unit}"),
        (ProfileValue::Int(i), _) => i.to_string(),
    };
    (label, text)
}

/// A setting id as words, for devices that aren't here to give their own
/// label ("report_rate" -> "Report rate", "auto_off.minutes" -> "Auto off minutes").
fn humanize(id: &str) -> String {
    let words = id.replace(['_', '.'], " ");
    let mut chars = words.chars();
    chars
        .next()
        .map(|f| f.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use om_engine::ipc::SettingDto;

    #[test]
    fn values_read_like_the_device_page() {
        let dev = DeviceDto {
            key: "k".into(),
            name: "PRO X 2".into(),
            vendor: "Logitech".into(),
            kind: "mouse".into(),
            support: "verified".into(),
            connection: "connected".into(),
            battery: None,
            error: None,
            has_battery: true,
            dpi: None,
            display: None,
            settings: vec![SettingDto {
                id: "report_rate".into(),
                label: "Polling rate".into(),
                group: "performance".into(),
                kind: KindDto::Choice {
                    choices: vec![(1000, "1000 Hz".into())],
                },
                value: None,
                write_only: false,
                untested: false,
                depends_on: None,
            }],
            stages: None,
            buttons: None,
            setup: Default::default(),
        };
        assert_eq!(
            value_text(Some(&dev), "report_rate", ProfileValue::Int(1000)),
            ("Polling rate".into(), "1000 Hz".into())
        );
        assert_eq!(
            value_text(None, "host_mode", ProfileValue::Bool(true)),
            ("Host mode".into(), "On".into())
        );
        assert_eq!(humanize("auto_off.minutes"), "Auto off minutes");
    }
}
