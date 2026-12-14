//! `config.toml` and the device cache, both under `%APPDATA%\OpenMode`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use om_core::{DeviceKind, Error, Result};
use serde::{Deserialize, Serialize};

/// User settings. Every field has a default, so a partial or missing file works.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Battery poll interval for connected devices, in seconds.
    pub poll_interval_secs: u64,
    /// "Low battery" threshold in percent (tray colour, toast).
    pub low_battery_percent: u8,
    /// "Critical battery" threshold in percent.
    pub critical_battery_percent: u8,
    /// Show every device's battery on the taskbar (tray app, DECISIONS #10).
    pub show_taskbar: bool,
    /// Light or dark for the flyout and the control window: follow Windows, or fixed.
    pub theme: ThemePref,
    /// Id of the profile picked by hand (applied at start and on connect).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// App rules: switch profile while an app is in front. Off until you add one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<AppRule>,
}

/// "When `exe` is in front, use `profile`; go back when it closes."
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRule {
    /// Executable file name, compared without case (`VALORANT-Win64-Shipping.exe`).
    pub exe: String,
    /// Profile id.
    pub profile: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Also switch the monitors' desktop size and scaling (off by default:
    /// DISPLAY-MODES-PLAN §3). Without it the rule's profile leaves them as
    /// they are.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub display: bool,
}

fn yes() -> bool {
    true
}

impl AppRule {
    /// True if `exe_path` (a full path or a file name) is this rule's app.
    pub fn matches(&self, exe_path: &str) -> bool {
        let name = exe_path.rsplit(['\\', '/']).next().unwrap_or(exe_path);
        self.enabled && name.eq_ignore_ascii_case(self.exe.trim())
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            poll_interval_secs: 60,
            low_battery_percent: 30,
            critical_battery_percent: 15,
            show_taskbar: true,
            theme: ThemePref::System,
            profile: None,
            rules: Vec::new(),
        }
    }
}

/// The app theme: follow Windows ("Choose your app mode"), or always light/dark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePref {
    /// Dark or not, given whether Windows apps are dark.
    pub fn dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

impl Config {
    pub fn poll_interval(&self) -> Duration {
        Duration::from_secs(self.poll_interval_secs.clamp(5, 3600))
    }

    /// Loads `path`; a missing file gives the defaults.
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text)
                .map_err(|e| Error::InvalidValue(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(Error::Io(format!("{}: {e}", path.display()))),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        write_toml(path, self)
    }
}

/// What we remember about a device between runs, so a device that is asleep
/// at startup still shows its real name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedDevice {
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Cache {
    #[serde(default)]
    pub devices: BTreeMap<String, CachedDevice>,
    /// Devices whose buttons we changed and haven't given back yet (by key).
    /// Kept across a crash, so only buttons *we* left changed are repaired
    /// on the next connect, never another app's remaps.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub buttons_changed: std::collections::BTreeSet<String>,
    /// Each mouse's button bindings and DPI stages, as set on its page (by
    /// key). Applied again whenever it connects.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub setups: BTreeMap<String, crate::bindings::DeviceSetup>,
    /// Write-only settings (EQ bands), by device key then setting id: the
    /// value OpenMode last sent. Shown as the device's value, and sent again
    /// each time the device connects.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sent: BTreeMap<String, BTreeMap<String, crate::profiles::ProfileValue>>,
    /// Monitors whose desktop OpenMode changed, with what it set (by key).
    /// Windows can't report scaling back, and after a crash these are put
    /// back to Windows' saved layout on the next start.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub desktops: BTreeMap<String, crate::profiles::DesktopEntry>,
    /// Windows' own pointer settings from before OpenMode changed them, while
    /// a profile sets them. Put back when no profile does, on exit, and on
    /// the next start after a crash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer_before: Option<crate::pointer::PointerSettings>,
}

impl Cache {
    /// Loads `path`; a missing or unreadable cache is simply empty.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        write_toml(path, self)
    }
}

pub fn kind_to_str(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Mouse => "mouse",
        DeviceKind::Keyboard => "keyboard",
        DeviceKind::Headset => "headset",
        DeviceKind::Receiver => "receiver",
        DeviceKind::Monitor => "monitor",
        _ => "other",
    }
}

pub fn kind_from_str(s: &str) -> DeviceKind {
    match s {
        "mouse" => DeviceKind::Mouse,
        "keyboard" => DeviceKind::Keyboard,
        "headset" => DeviceKind::Headset,
        "receiver" => DeviceKind::Receiver,
        "monitor" => DeviceKind::Monitor,
        _ => DeviceKind::Other,
    }
}

/// The data folder's name before the app was renamed OpenMode (2026-11-29).
pub const LEGACY_DIR: &str = "open-peripherals";

/// Moves `%APPDATA%\open-peripherals` (config, profiles, cache, crash log) to
/// `%APPDATA%\OpenMode` once, when only the old one exists. Returns whether
/// it moved. If the move fails the old folder stays and the app starts with
/// defaults.
pub fn migrate_legacy_data_dir() -> bool {
    let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) else {
        return false;
    };
    migrate_dir(&appdata.join(LEGACY_DIR), &appdata.join("OpenMode"))
}

fn migrate_dir(old: &Path, new: &Path) -> bool {
    !new.exists() && old.is_dir() && std::fs::rename(old, new).is_ok()
}

/// `%APPDATA%\OpenMode`, or `None` if APPDATA is not set.
pub fn data_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("OpenMode"))
}

fn write_toml<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let text = toml::to_string_pretty(value).map_err(|e| Error::Io(e.to_string()))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| Error::Io(format!("{}: {e}", dir.display())))?;
    }
    // Write to a temp file and rename, so a crash never leaves half a file.
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text).map_err(|e| Error::Io(format!("{}: {e}", tmp.display())))?;
    std::fs::rename(&tmp, path).map_err(|e| Error::Io(format!("{}: {e}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("om-engine-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("file.toml")
    }

    #[test]
    fn config_defaults_and_partial_files() {
        let p = temp("cfg");
        assert_eq!(Config::load(&p).unwrap(), Config::default());
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "poll_interval_secs = 30\n").unwrap();
        let c = Config::load(&p).unwrap();
        assert_eq!(c.poll_interval_secs, 30);
        assert_eq!(c.low_battery_percent, 30);
        assert_eq!(c.theme, ThemePref::System);
        std::fs::write(&p, "poll_interval_secs = \"x\"\n").unwrap();
        assert!(Config::load(&p).is_err());
    }

    #[test]
    fn config_round_trip_and_clamp() {
        let p = temp("cfg-rt");
        let c = Config {
            poll_interval_secs: 1,
            theme: ThemePref::Dark,
            ..Config::default()
        };
        c.save(&p).unwrap();
        assert_eq!(Config::load(&p).unwrap(), c);
        assert_eq!(c.poll_interval(), Duration::from_secs(5));
    }

    #[test]
    fn cache_round_trip() {
        let p = temp("cache");
        assert_eq!(Cache::load(&p), Cache::default());
        let mut c = Cache::default();
        c.devices.insert(
            "046d:c54d/315236653432.1".into(),
            CachedDevice {
                name: "PRO X 2".into(),
                kind: "mouse".into(),
            },
        );
        c.save(&p).unwrap();
        assert_eq!(Cache::load(&p), c);
        std::fs::write(&p, "garbage = [").unwrap();
        assert_eq!(Cache::load(&p), Cache::default());
    }

    #[test]
    fn theme_pref() {
        assert!(ThemePref::System.dark(true) && !ThemePref::System.dark(false));
        assert!(ThemePref::Dark.dark(false) && !ThemePref::Light.dark(true));
        let c: Config = toml::from_str("theme = \"light\"\n").unwrap();
        assert_eq!(c.theme, ThemePref::Light);
    }

    #[test]
    fn app_rules() {
        let c: Config = toml::from_str(
            "profile = \"work\"\n[[rules]]\nexe = \"VALORANT-Win64-Shipping.exe\"\nprofile = \"valorant\"\n",
        )
        .unwrap();
        assert_eq!(c.profile.as_deref(), Some("work"));
        let r = &c.rules[0];
        assert!(r.enabled);
        assert!(!r.display, "rules leave monitors alone unless asked");
        assert!(r.matches(
            r"C:\Riot Games\VALORANT\live\ShooterGame\Binaries\Win64\valorant-win64-shipping.exe"
        ));
        assert!(r.matches("VALORANT-Win64-Shipping.exe"));
        assert!(!r.matches(r"C:\Windows\explorer.exe"));
        let off = AppRule {
            enabled: false,
            ..r.clone()
        };
        assert!(!off.matches("VALORANT-Win64-Shipping.exe"));
        // Defaults leave both out of the file.
        let text = toml::to_string(&Config::default()).unwrap();
        assert!(
            !text.contains("rules") && !text.contains("profile"),
            "{text}"
        );
    }

    #[test]
    fn legacy_folder_moves_once() {
        let root = temp("legacy").parent().unwrap().to_path_buf();
        let (old, new) = (root.join("old"), root.join("new"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(
            old.join("config.toml"),
            "theme = \"dark\"
",
        )
        .unwrap();
        assert!(migrate_dir(&old, &new));
        assert!(new.join("config.toml").exists() && !old.exists());
        // Already moved, or nothing to move: no-op.
        assert!(!migrate_dir(&old, &new));
        std::fs::create_dir_all(&old).unwrap();
        assert!(!migrate_dir(&old, &new), "never overwrites the new folder");
    }

    #[test]
    fn kinds() {
        for k in [
            DeviceKind::Mouse,
            DeviceKind::Keyboard,
            DeviceKind::Headset,
            DeviceKind::Receiver,
            DeviceKind::Other,
        ] {
            assert_eq!(kind_from_str(kind_to_str(k)), k);
        }
    }
}
