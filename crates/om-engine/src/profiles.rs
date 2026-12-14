//! Host profiles: one TOML file per profile under
//! `%APPDATA%\OpenMode\profiles\`. A profile holds, per device key,
//! the DPI and any generic settings (`id = value`), so it works the same for
//! every driver (ARCHITECTURE "Profiles and app switching").
//!
//! ```toml
//! name = "Valorant"
//!
//! [devices."046d:c54d/315236653432.1"]
//! name = "PRO X 2"
//! dpi = 800
//! settings = { host_mode = true, report_rate = 1000 }
//!
//! [devices."display:GSM5C8C/405NTFA14219"]
//! name = "LG ULTRAGEAR"
//! desktop = { width = 1280, height = 960, scaling = "fullscreen" }
//!
//! [pointer]
//! speed = 12
//! enhance_precision = false
//! ```
//!
//! `[pointer]` is Windows' own pointer speed and "Enhance pointer
//! precision" (`pointer.rs`). Windows has one of each for every mouse, so it
//! sits next to the devices rather than under one of them.
//!
//! Nothing here touches a device: applying is the engine's job
//! (`Core::apply_profile`), which writes only what differs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use om_core::{Desktop, Error, Result, Scaling, Value};
use serde::{Deserialize, Serialize};

use crate::bindings::{Binding, DeviceSetup, DpiAction};
use crate::state::Snapshot;

/// A monitor's desktop size and GPU scaling in a profile file
/// (DISPLAY-MODES-PLAN §4). The signal and refresh rate are left alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopEntry {
    pub width: u32,
    pub height: u32,
    #[serde(default = "fullscreen")]
    pub scaling: ScalingName,
}

fn fullscreen() -> ScalingName {
    ScalingName::Fullscreen
}

/// `om_core::Scaling` as it's written in files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScalingName {
    Aspect,
    Fullscreen,
    None,
    Integer,
}

impl From<ScalingName> for Scaling {
    fn from(s: ScalingName) -> Self {
        match s {
            ScalingName::Aspect => Scaling::Aspect,
            ScalingName::Fullscreen => Scaling::Fullscreen,
            ScalingName::None => Scaling::None,
            ScalingName::Integer => Scaling::Integer,
        }
    }
}

impl From<Scaling> for ScalingName {
    fn from(s: Scaling) -> Self {
        match s {
            Scaling::Aspect => ScalingName::Aspect,
            Scaling::Fullscreen => ScalingName::Fullscreen,
            Scaling::None => ScalingName::None,
            Scaling::Integer => ScalingName::Integer,
        }
    }
}

impl From<DesktopEntry> for Desktop {
    fn from(d: DesktopEntry) -> Self {
        Desktop::new(d.width, d.height, d.scaling.into())
    }
}

impl From<Desktop> for DesktopEntry {
    fn from(d: Desktop) -> Self {
        Self {
            width: d.width,
            height: d.height,
            scaling: d.scaling.into(),
        }
    }
}

/// Windows' pointer settings in a profile file. Each one left out is
/// Windows' own value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PointerEntry {
    /// Pointer speed, 1–20 (Windows' default is 10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<u8>,
    /// "Enhance pointer precision" (mouse acceleration).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enhance_precision: Option<bool>,
}

impl PointerEntry {
    pub fn is_empty(&self) -> bool {
        self.speed.is_none() && self.enhance_precision.is_none()
    }

    /// `self`'s values, and `under`'s where `self` has none.
    #[must_use]
    pub fn over(self, under: PointerEntry) -> PointerEntry {
        PointerEntry {
            speed: self.speed.or(under.speed),
            enhance_precision: self.enhance_precision.or(under.enhance_precision),
        }
    }
}

/// A setting value in a profile file: `true`/`false` or a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProfileValue {
    Bool(bool),
    Int(i32),
}

impl From<ProfileValue> for Value {
    fn from(v: ProfileValue) -> Self {
        match v {
            ProfileValue::Bool(b) => Value::Bool(b),
            ProfileValue::Int(i) => Value::Int(i),
        }
    }
}

impl From<Value> for ProfileValue {
    fn from(v: Value) -> Self {
        match v {
            Value::Bool(b) => ProfileValue::Bool(b),
            Value::Int(i) => ProfileValue::Int(i),
        }
    }
}

/// What a profile sets on one device.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DeviceProfile {
    /// The device's name when the profile was made (shown while it's away).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// DPI (the same on both axes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dpi: Option<u32>,
    /// Generic settings by id (`host_mode`, `report_rate`, `sidetone`, …).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, ProfileValue>,
    /// DPI stages (set on the device page; docs/protocols/logitech-hidpp.md).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dpi_stages: Vec<u32>,
    /// Round-1 form (M8): the button that steps through the stages. Read,
    /// never written: it becomes a `{ dpi = "stages" }` binding.
    #[serde(default, skip_serializing)]
    pub dpi_button: Option<u16>,
    /// What each button does (bindings::Binding), by button id. `None`: the
    /// profile doesn't touch the buttons; `Some(empty)`: every button back
    /// to its default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buttons: Option<BTreeMap<String, Binding>>,
    /// Monitors: the desktop size and scaling. `None`: Windows' own layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop: Option<DesktopEntry>,
}

impl DeviceProfile {
    pub fn is_empty(&self) -> bool {
        self.dpi.is_none()
            && self.settings.is_empty()
            && self.dpi_stages.is_empty()
            && self.buttons.is_none()
            && self.dpi_button.is_none()
            && self.desktop.is_none()
    }

    /// The button bindings this profile sets, with the round-1 `dpi_button`
    /// folded in; `None` if it sets none.
    pub fn bindings(&self) -> Option<BTreeMap<String, Binding>> {
        if self.buttons.is_none() && self.dpi_button.is_none() {
            return None;
        }
        let mut b = self.buttons.clone().unwrap_or_default();
        if let Some(id) = self.dpi_button {
            b.entry(id.to_string())
                .or_insert(Binding::Dpi(DpiAction::Stages));
        }
        Some(b)
    }

    /// Takes the buttons and stages of a device's live setup.
    fn take_setup(&mut self, setup: &DeviceSetup) {
        self.buttons = Some(setup.buttons.clone());
        self.dpi_stages.clone_from(&setup.dpi_stages);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Profile {
    /// The file stem; not stored in the file.
    #[serde(skip)]
    pub id: String,
    pub name: String,
    /// Windows' pointer speed and precision: one for every mouse.
    #[serde(default, skip_serializing_if = "PointerEntry::is_empty")]
    pub pointer: PointerEntry,
    /// By device key (`DeviceKey::as_str`).
    #[serde(default)]
    pub devices: BTreeMap<String, DeviceProfile>,
}

impl Profile {
    /// A profile holding what every connected device has now: its DPI,
    /// every readable, writable setting, and (mice) its buttons and stages.
    pub fn from_snapshot(name: &str, snap: &Snapshot) -> Self {
        let mut devices = BTreeMap::new();
        for d in &snap.devices {
            if d.connection != om_core::Connection::Connected {
                continue;
            }
            let mut dp = DeviceProfile {
                name: Some(d.name.clone()),
                dpi: d
                    .dpi
                    .as_ref()
                    .filter(|i| i.current.x == i.current.y)
                    .map(|i| i.current.x),
                ..DeviceProfile::default()
            };
            dp.desktop = d.display.as_ref().and_then(|x| x.desktop).map(Into::into);
            if d.buttons.is_some() {
                dp.take_setup(&d.setup);
            }
            for s in &d.settings {
                // Write-only ones (EQ) count once OpenMode has sent them.
                if let Some(v) = s.value {
                    dp.settings.insert(s.desc.id.as_str().to_owned(), v.into());
                }
            }
            if !dp.is_empty() {
                devices.insert(d.key.as_str().to_owned(), dp);
            }
        }
        // The pointer settings aren't taken: they stay Windows' own until
        // set on a mouse page.
        Self {
            id: String::new(),
            name: name.trim().to_owned(),
            pointer: PointerEntry::default(),
            devices,
        }
    }

    /// Like [`Profile::from_snapshot`], from the control window's view of the
    /// devices (IPC DTOs).
    pub fn from_devices(name: &str, devices: &[crate::ipc::DeviceDto]) -> Self {
        let mut out = BTreeMap::new();
        for d in devices.iter().filter(|d| d.connection == "connected") {
            let mut dp = DeviceProfile {
                name: Some(d.name.clone()),
                dpi: d.dpi.as_ref().filter(|i| i.x == i.y).map(|i| i.x),
                ..DeviceProfile::default()
            };
            dp.desktop = d.display.as_ref().and_then(|x| x.desktop);
            if d.buttons.is_some() {
                dp.take_setup(&d.setup);
            }
            for s in &d.settings {
                if let Some(v) = s.value {
                    dp.settings.insert(s.id.clone(), Value::from(v).into());
                }
            }
            if !dp.is_empty() {
                out.insert(d.key.clone(), dp);
            }
        }
        Self {
            id: String::new(),
            name: name.trim().to_owned(),
            pointer: PointerEntry::default(),
            devices: out,
        }
    }

    /// "Save current settings": each connected device's values come from
    /// `now`; devices that are away keep what the profile had for them, and
    /// the pointer settings stay as they were.
    pub fn merge_current(&mut self, now: Profile) {
        for (key, new) in now.devices {
            self.devices.insert(key, new);
        }
    }

    /// Parses a profile file's text; `id` comes from the file name.
    pub fn parse(id: &str, text: &str) -> Result<Self> {
        let mut p: Profile =
            toml::from_str(text).map_err(|e| Error::InvalidValue(format!("{id}: {e}")))?;
        p.id = id.to_owned();
        if p.name.trim().is_empty() {
            p.name = id.to_owned();
        }
        Ok(p)
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(|e| Error::Io(e.to_string()))
    }
}

/// `%APPDATA%\OpenMode\profiles`
pub fn default_dir() -> Option<PathBuf> {
    // Debug builds: OP_PROFILES_DIR points somewhere else (layout checks
    // with sample profiles, without touching the real folder).
    if cfg!(debug_assertions)
        && let Some(d) = std::env::var_os("OP_PROFILES_DIR")
    {
        return Some(PathBuf::from(d));
    }
    crate::config::data_dir().map(|d| d.join("profiles"))
}

/// The profiles in `dir`, sorted by name, and a message for each file that
/// could not be read. A missing folder is simply empty.
pub fn list(dir: &Path) -> (Vec<Profile>, Vec<String>) {
    let (mut ok, mut bad) = (Vec::new(), Vec::new());
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (ok, bad);
    };
    for e in entries.flatten() {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()) != Some("toml") {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        match std::fs::read_to_string(&path)
            .map_err(|e| Error::Io(e.to_string()))
            .and_then(|t| Profile::parse(id, &t))
        {
            Ok(p) => ok.push(p),
            Err(e) => bad.push(e.to_string()),
        }
    }
    ok.sort_by_key(|p| p.name.to_lowercase());
    (ok, bad)
}

pub fn load(dir: &Path, id: &str) -> Result<Profile> {
    check_id(id)?;
    let path = dir.join(format!("{id}.toml"));
    let text = std::fs::read_to_string(&path)
        .map_err(|e| Error::Io(format!("{}: {e}", path.display())))?;
    Profile::parse(id, &text)
}

/// Writes `p` to `<dir>/<p.id>.toml` (temp file + rename).
pub fn save(dir: &Path, p: &Profile) -> Result<()> {
    check_id(&p.id)?;
    std::fs::create_dir_all(dir).map_err(|e| Error::Io(format!("{}: {e}", dir.display())))?;
    let path = dir.join(format!("{}.toml", p.id));
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, p.to_toml()?).map_err(|e| Error::Io(format!("{}: {e}", tmp.display())))?;
    std::fs::rename(&tmp, &path).map_err(|e| Error::Io(format!("{}: {e}", path.display())))
}

/// Removes the profile's file.
pub fn delete(dir: &Path, id: &str) -> Result<()> {
    check_id(id)?;
    let path = dir.join(format!("{id}.toml"));
    std::fs::remove_file(&path).map_err(|e| Error::Io(format!("{}: {e}", path.display())))
}

/// A file id for `name` that no profile in `dir` uses yet ("Valorant" ->
/// "valorant", then "valorant-2", …).
pub fn new_id(dir: &Path, name: &str) -> String {
    let mut base: String = name
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    base = base
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if base.is_empty() {
        base = "profile".into();
    }
    base.truncate(40);
    let mut id = base.clone();
    let mut n = 2;
    while dir.join(format!("{id}.toml")).exists() {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// Reads a profile from any file (Import); it gets a new id in `dir`.
pub fn import(dir: &Path, from: &Path) -> Result<Profile> {
    let text =
        std::fs::read_to_string(from).map_err(|e| Error::Io(format!("{}: {e}", from.display())))?;
    let mut p = Profile::parse("imported", &text)?;
    p.id = new_id(dir, &p.name);
    save(dir, &p)?;
    Ok(p)
}

/// Ids are file stems we made: lowercase letters, digits and dashes. This
/// keeps a request from naming a path outside the folder.
fn check_id(id: &str) -> Result<()> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(())
    } else {
        Err(Error::InvalidValue(format!("bad profile id `{id}`")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{DeviceState, DpiInfo, SettingState};
    use om_core::{
        Connection, DeviceKey, DeviceKind, DpiCaps, DpiRange, DpiStage, Group, SettingDesc,
        SettingId, SettingKind, Support,
    };

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("om-engine-profiles-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn mouse(connection: Connection) -> DeviceState {
        let toggle = |id: &'static str, write_only| SettingState {
            desc: SettingDesc {
                id: SettingId(id),
                label: id,
                group: Group::Performance,
                kind: SettingKind::Toggle,
                write_only,
                untested: false,
                depends_on: None,
            },
            // A write-only value is only known once OpenMode has sent it.
            value: (!write_only).then_some(Value::Bool(true)),
        };
        DeviceState {
            key: DeviceKey::new("046d:c54d/1"),
            name: "PRO X 2".into(),
            vendor: "Logitech",
            kind: DeviceKind::Mouse,
            support: Support::Verified,
            connection,
            battery: None,
            error: None,
            has_battery: true,
            display: None,
            dpi: Some(DpiInfo {
                current: DpiStage { x: 1600, y: 1600 },
                caps: DpiCaps {
                    ranges: vec![DpiRange {
                        min: 100,
                        max: 32000,
                        step: 50,
                    }],
                    max_stages: 1,
                    separate_xy: false,
                },
            }),
            settings: vec![toggle("host_mode", false), toggle("reset", true)],
            stages: None,
            buttons: None,
            setup: Default::default(),
        }
    }

    #[test]
    fn from_snapshot_takes_connected_devices_and_readable_settings() {
        let snap = Snapshot {
            generation: 1,
            devices: vec![mouse(Connection::Connected)],
            ..Snapshot::default()
        };
        let p = Profile::from_snapshot(" Valorant ", &snap);
        assert_eq!(p.name, "Valorant");
        let d = &p.devices["046d:c54d/1"];
        assert_eq!(d.dpi, Some(1600));
        assert_eq!(
            d.settings.len(),
            1,
            "a write-only value never sent is left out"
        );
        assert_eq!(d.settings["host_mode"], ProfileValue::Bool(true));

        let asleep = Snapshot {
            generation: 1,
            devices: vec![mouse(Connection::Asleep)],
            ..Snapshot::default()
        };
        assert!(Profile::from_snapshot("x", &asleep).devices.is_empty());
    }

    #[test]
    fn from_devices_matches_from_snapshot() {
        let snap = Snapshot {
            generation: 1,
            devices: vec![mouse(Connection::Connected)],
            ..Snapshot::default()
        };
        let dtos: Vec<crate::ipc::DeviceDto> = snap.devices.iter().map(Into::into).collect();
        assert_eq!(
            Profile::from_devices("V", &dtos),
            Profile::from_snapshot("V", &snap)
        );
    }

    #[test]
    fn saving_current_settings_replaces_connected_devices_only() {
        let mut p = Profile::parse(
            "g",
            "name = \"G\"
[devices.m]
dpi = 800
dpi_stages = [400, 800, 1600]
[devices.away]
dpi = 400
",
        )
        .unwrap();
        let now = Profile::parse(
            "now",
            "name = \"now\"
[devices.m]
dpi = 1600
settings = { host_mode = true }
buttons = {}
",
        )
        .unwrap();
        p.merge_current(now);
        let m = &p.devices["m"];
        assert_eq!(m.dpi, Some(1600));
        assert!(m.dpi_stages.is_empty(), "the mouse has no stages now");
        assert_eq!(m.buttons, Some(BTreeMap::new()));
        assert_eq!(m.settings["host_mode"], ProfileValue::Bool(true));
        assert_eq!(p.devices["away"].dpi, Some(400));
    }

    #[test]
    fn file_round_trip_list_delete() {
        let dir = temp("rt");
        assert!(list(&dir).0.is_empty());
        let snap = Snapshot {
            generation: 1,
            devices: vec![mouse(Connection::Connected)],
            ..Snapshot::default()
        };
        let mut p = Profile::from_snapshot("Valorant", &snap);
        p.id = new_id(&dir, &p.name);
        assert_eq!(p.id, "valorant");
        save(&dir, &p).unwrap();
        assert_eq!(new_id(&dir, "Valorant"), "valorant-2");
        assert_eq!(load(&dir, "valorant").unwrap(), p);

        std::fs::write(dir.join("broken.toml"), "name = [").unwrap();
        let (ok, bad) = list(&dir);
        assert_eq!(ok, vec![p.clone()]);
        assert_eq!(bad.len(), 1);

        let text = p.to_toml().unwrap();
        assert!(text.contains("dpi = 1600"), "{text}");
        assert!(text.contains("host_mode = true"), "{text}");

        delete(&dir, "valorant").unwrap();
        assert!(load(&dir, "valorant").is_err());
    }

    #[test]
    fn hand_written_files_and_ids() {
        let p = Profile::parse(
            "work",
            "name = \"Work\"\n[devices.\"03f0:06be/X\"]\nsettings = { sidetone = false, \"auto_off.minutes\" = 20 }\n",
        )
        .unwrap();
        let s = &p.devices["03f0:06be/X"].settings;
        assert_eq!(s["sidetone"], ProfileValue::Bool(false));
        assert_eq!(s["auto_off.minutes"], ProfileValue::Int(20));
        assert_eq!(Value::from(s["auto_off.minutes"]), Value::Int(20));

        let dir = temp("ids");
        assert_eq!(new_id(&dir, "  My  Game!! "), "my-game");
        assert_eq!(new_id(&dir, "???"), "profile");
        assert!(load(&dir, "../config").is_err());
        assert!(delete(&dir, "a/b").is_err());
    }
}

#[cfg(test)]
mod pointer_tests {
    use super::*;

    #[test]
    fn pointer_settings_sit_next_to_the_devices() {
        let p = Profile::parse(
            "cs2",
            "name = \"CS2\"\n[pointer]\nspeed = 12\nenhance_precision = false\n[devices.m]\ndpi = 800\n",
        )
        .unwrap();
        assert_eq!(
            p.pointer,
            PointerEntry {
                speed: Some(12),
                enhance_precision: Some(false)
            }
        );
        let again = Profile::parse("cs2", &p.to_toml().unwrap()).unwrap();
        assert_eq!(again, p);

        // Left out: Windows' own, and not written back.
        let p = Profile::parse("w", "name = \"W\"\n").unwrap();
        assert!(p.pointer.is_empty());
        assert!(!p.to_toml().unwrap().contains("pointer"));

        // "Save current settings" keeps them.
        let mut p = Profile::parse("cs2", "name = \"CS2\"\npointer = { speed = 4 }\n").unwrap();
        p.merge_current(Profile::default());
        assert_eq!(p.pointer.speed, Some(4));
    }

    #[test]
    fn a_rules_pointer_values_go_over_the_picked_profiles() {
        let rule = PointerEntry {
            speed: None,
            enhance_precision: Some(false),
        };
        let base = PointerEntry {
            speed: Some(14),
            enhance_precision: Some(true),
        };
        assert_eq!(
            rule.over(base),
            PointerEntry {
                speed: Some(14),
                enhance_precision: Some(false)
            }
        );
    }
}

#[cfg(test)]
mod button_tests {
    use super::*;

    #[test]
    fn bindings_and_the_round_1_forms() {
        let p = Profile::parse(
            "b",
            "name = \"B\"\n[devices.m]\ndpi_stages = [400, 800]\ndpi_button = 5\nbuttons = { \"4\" = 5, \"3\" = 0, \"2\" = { keys = \"Ctrl+C\" } }\n[devices.n]\ndpi = 800\n",
        )
        .unwrap();
        let b = p.devices["m"].bindings().unwrap();
        assert_eq!(b["4"], Binding::Button(5));
        assert_eq!(b["3"], Binding::Off);
        assert_eq!(b["2"], Binding::Keys("Ctrl+C".into()));
        assert_eq!(b["5"], Binding::Dpi(DpiAction::Stages), "from dpi_button");
        assert_eq!(p.devices["n"].bindings(), None, "doesn't touch the buttons");

        // Written back in the new form only.
        let text = p.to_toml().unwrap();
        assert!(!text.contains("dpi_button"), "{text}");
        let again = Profile::parse("b", &text).unwrap();
        assert_eq!(again.devices["m"].buttons.as_ref().unwrap()["2"], b["2"]);
    }
}
