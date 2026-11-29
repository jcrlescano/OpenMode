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
//! ```
//!
//! Nothing here touches a device: applying is the engine's job
//! (`Core::apply_profile`), which writes only what differs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use om_core::{Error, Result, Value};
use serde::{Deserialize, Serialize};

use crate::state::Snapshot;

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
    /// DPI stages, cycled by `dpi_button` (host mode only; docs/spikes/S5.md).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dpi_stages: Vec<u32>,
    /// The physical button (1-based) that cycles the stages; its normal
    /// click is off while the profile is in use. On the PRO X SUPERLIGHT 2:
    /// 4 = back, 5 = forward.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dpi_button: Option<u16>,
    /// Button remaps (host-side, host mode only; docs/M9-PLAN.md): button
    /// id -> the id it acts as, 0 = off. Ids are the mouse's own
    /// (`ButtonControl::id`); on the PRO X SUPERLIGHT 2 4 = back, 5 = forward.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub buttons: BTreeMap<String, u16>,
}

impl DeviceProfile {
    pub fn is_empty(&self) -> bool {
        self.dpi.is_none()
            && self.settings.is_empty()
            && self.dpi_stages.is_empty()
            && self.buttons.is_empty()
    }

    /// Stages and a button to cycle them, both set.
    pub fn has_stages(&self) -> bool {
        !self.dpi_stages.is_empty() && self.dpi_button.is_some()
    }

    /// The remaps as button actions; keys that aren't numbers are skipped.
    pub fn button_actions(&self) -> Vec<(u16, om_core::ButtonAction)> {
        self.buttons
            .iter()
            .filter_map(|(k, &t)| {
                let id = k.trim().parse::<u16>().ok()?;
                let a = if t == 0 {
                    om_core::ButtonAction::Off
                } else {
                    om_core::normalize(id, om_core::ButtonAction::Remap(t))
                };
                Some((id, a))
            })
            .collect()
    }

    /// Sets (or, with `None`, clears) one remap.
    pub fn set_button(&mut self, id: u16, target: Option<u16>) {
        match target {
            Some(t) if t != id => {
                self.buttons.insert(id.to_string(), t);
            }
            _ => {
                self.buttons.remove(&id.to_string());
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Profile {
    /// The file stem; not stored in the file.
    #[serde(skip)]
    pub id: String,
    pub name: String,
    /// By device key (`DeviceKey::as_str`).
    #[serde(default)]
    pub devices: BTreeMap<String, DeviceProfile>,
}

impl Profile {
    /// A profile holding what every connected device has now: its DPI and
    /// every readable, writable setting.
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
                settings: BTreeMap::new(),
                dpi_stages: d
                    .stages
                    .as_ref()
                    .map(|s| s.list.clone())
                    .unwrap_or_default(),
                dpi_button: d.stages.as_ref().map(|s| s.button),
                buttons: BTreeMap::new(),
            };
            for s in &d.settings {
                if let (Some(v), false) = (s.value, s.desc.write_only) {
                    dp.settings.insert(s.desc.id.as_str().to_owned(), v.into());
                }
            }
            if !dp.is_empty() {
                devices.insert(d.key.as_str().to_owned(), dp);
            }
        }
        Self {
            id: String::new(),
            name: name.trim().to_owned(),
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
                settings: BTreeMap::new(),
                dpi_stages: d
                    .stages
                    .as_ref()
                    .map(|s| s.list.clone())
                    .unwrap_or_default(),
                dpi_button: d.stages.as_ref().map(|s| s.button),
                buttons: BTreeMap::new(),
            };
            for s in d.settings.iter().filter(|s| !s.write_only) {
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
            devices: out,
        }
    }

    /// "Save current settings": takes each device's values from `now`, but
    /// keeps the DPI stages and their button where `now` has none (stages
    /// only show in the current state while they run), and always keeps the
    /// button remaps (they are set in the profile, never read from the
    /// mouse). Devices that are away keep what the profile had for them.
    pub fn merge_current(&mut self, now: Profile) {
        for (key, mut new) in now.devices {
            if let Some(old) = self.devices.get(&key) {
                if new.dpi_stages.is_empty() {
                    new.dpi_stages.clone_from(&old.dpi_stages);
                    new.dpi_button = old.dpi_button;
                }
                new.buttons.clone_from(&old.buttons);
            }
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
            },
            value: Some(Value::Bool(true)),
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
        assert_eq!(d.settings.len(), 1, "write-only settings are left out");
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
    fn saving_current_settings_keeps_the_stages() {
        let mut p = Profile::parse(
            "g",
            "name = \"G\"
[devices.m]
dpi = 800
dpi_stages = [400, 800, 1600]
dpi_button = 5
buttons = { \"4\" = 3 }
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
",
        )
        .unwrap();
        p.merge_current(now);
        let m = &p.devices["m"];
        assert_eq!(m.dpi, Some(1600));
        assert_eq!(m.dpi_stages, vec![400, 800, 1600]);
        assert_eq!(m.dpi_button, Some(5));
        assert_eq!(m.buttons["4"], 3);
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
mod button_tests {
    use super::*;
    use om_core::ButtonAction;

    #[test]
    fn remaps_round_trip_and_read_as_actions() {
        let p = Profile::parse(
            "b",
            "name = \"B\"\n[devices.m]\nbuttons = { \"4\" = 5, \"5\" = 4, \"3\" = 0, \"x\" = 1, \"2\" = 2 }\n",
        )
        .unwrap();
        let d = &p.devices["m"];
        assert!(!d.is_empty());
        assert_eq!(
            d.button_actions(),
            vec![
                (2, ButtonAction::Default),
                (3, ButtonAction::Off),
                (4, ButtonAction::Remap(5)),
                (5, ButtonAction::Remap(4)),
            ]
        );
        let text = p.to_toml().unwrap();
        assert_eq!(Profile::parse("b", &text).unwrap(), p);

        let mut e = DeviceProfile::default();
        e.set_button(4, Some(5));
        e.set_button(5, Some(0));
        assert_eq!(e.buttons.len(), 2);
        e.set_button(4, Some(4));
        e.set_button(5, None);
        assert!(e.buttons.is_empty());
    }
}
