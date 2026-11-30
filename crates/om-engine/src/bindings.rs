//! What a mouse button does, as the user set it on the device page
//! (docs/ARCHITECTURE.md, "Buttons and DPI stages").
//!
//! A [`Binding`] is either done by the mouse itself (its own function,
//! another mouse button, or off: the 0x8110 / 0x1B04 mapping), or *diverted*
//! to OpenMode, which then does the action: a key or shortcut, a media key,
//! or a DPI action. Diverted actions only work while OpenMode runs.
//!
//! In profile and cache files:
//! ```toml
//! buttons = { "4" = { keys = "Ctrl+C" }, "5" = { dpi = "stages" }, "3" = "off" }
//! ```
//! (The M8/M9 round 1 form, a bare number = "acts as button N", 0 = off, is
//! still read.)

use std::collections::BTreeMap;

use om_core::{ButtonAction, normalize};
use serde::{Deserialize, Serialize};

/// What one button does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", from = "BindingFile")]
pub enum Binding {
    /// Its own function.
    Default,
    /// Acts as another button of the mouse (by `ButtonControl::id`).
    Button(u16),
    /// Does nothing.
    Off,
    /// A key or shortcut, e.g. `Ctrl+C`, `F13` ([`parse_keys`]).
    Keys(String),
    Media(Media),
    Dpi(DpiAction),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Media {
    PlayPause,
    Next,
    Previous,
    VolumeUp,
    VolumeDown,
    Mute,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DpiAction {
    /// Next DPI stage, wrapping around.
    Stages,
    /// Next stage up / down (no wrap); without stages, about 25% up / down.
    Up,
    Down,
    /// This DPI while held, then back.
    Shift(u32),
}

/// Reads the current form and the round-1 form (a bare number).
#[derive(Deserialize)]
#[serde(untagged)]
enum BindingFile {
    Old(u16),
    New(Tagged),
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Tagged {
    Default,
    Button(u16),
    Off,
    Keys(String),
    Media(Media),
    Dpi(DpiAction),
}

impl From<BindingFile> for Binding {
    fn from(f: BindingFile) -> Self {
        match f {
            BindingFile::Old(0) => Self::Off,
            BindingFile::Old(n) => Self::Button(n),
            BindingFile::New(t) => match t {
                Tagged::Default => Self::Default,
                Tagged::Button(n) => Self::Button(n),
                Tagged::Off => Self::Off,
                Tagged::Keys(k) => Self::Keys(k),
                Tagged::Media(m) => Self::Media(m),
                Tagged::Dpi(d) => Self::Dpi(d),
            },
        }
    }
}

impl Binding {
    /// What the mouse itself must do for this binding on button `id`.
    pub fn device_action(&self, id: u16) -> ButtonAction {
        match self {
            Self::Default => ButtonAction::Default,
            Self::Button(t) => normalize(id, ButtonAction::Remap(*t)),
            Self::Off => ButtonAction::Off,
            Self::Keys(_) | Self::Media(_) | Self::Dpi(_) => ButtonAction::Divert,
        }
    }

    /// OpenMode does it (the button is diverted), so it needs the app running.
    pub fn by_app(&self) -> bool {
        matches!(self, Self::Keys(_) | Self::Media(_) | Self::Dpi(_))
    }
}

/// Every button's binding on one device, and its DPI stages: what the user
/// set on the device page. Kept in `cache.toml` and saved into profiles.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DeviceSetup {
    /// Button id (as text) -> binding; buttons not listed do their default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub buttons: BTreeMap<String, Binding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dpi_stages: Vec<u32>,
}

impl DeviceSetup {
    pub fn is_empty(&self) -> bool {
        self.buttons.is_empty() && self.dpi_stages.is_empty()
    }

    /// Bindings by numeric id, defaults left out, unreadable keys skipped.
    pub fn bindings(&self) -> Vec<(u16, Binding)> {
        self.buttons
            .iter()
            .filter_map(|(k, b)| Some((k.trim().parse().ok()?, b.clone())))
            .filter(|(id, b)| b.device_action(*id) != ButtonAction::Default || b.by_app())
            .collect()
    }

    pub fn binding(&self, id: u16) -> Binding {
        self.buttons
            .get(&id.to_string())
            .cloned()
            .unwrap_or(Binding::Default)
    }

    /// Sets one button; `Default` (or a remap onto itself) removes it.
    pub fn set(&mut self, id: u16, b: Binding) {
        if b.device_action(id) == ButtonAction::Default && !b.by_app() {
            self.buttons.remove(&id.to_string());
        } else {
            self.buttons.insert(id.to_string(), b);
        }
    }

    /// The first button that steps through the stages.
    pub fn stage_button(&self) -> Option<u16> {
        self.bindings()
            .into_iter()
            .find(|(_, b)| *b == Binding::Dpi(DpiAction::Stages))
            .map(|(id, _)| id)
    }
}

// ------------------------------------------------------------------- keys

/// Windows virtual-key codes by name (case-insensitive), modifiers first.
const KEYS: &[(&str, u16)] = &[
    ("Ctrl", 0x11),
    ("Shift", 0x10),
    ("Alt", 0x12),
    ("Win", 0x5B),
    ("Tab", 0x09),
    ("Enter", 0x0D),
    ("Esc", 0x1B),
    ("Space", 0x20),
    ("Backspace", 0x08),
    ("Delete", 0x2E),
    ("Insert", 0x2D),
    ("Home", 0x24),
    ("End", 0x23),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    ("PrintScreen", 0x2C),
    ("CapsLock", 0x14),
    ("Menu", 0x5D),
    ("-", 0xBD),
    ("=", 0xBB),
    ("[", 0xDB),
    ("]", 0xDD),
    (";", 0xBA),
    ("'", 0xDE),
    (",", 0xBC),
    (".", 0xBE),
    ("/", 0xBF),
    ("\\", 0xDC),
    ("`", 0xC0),
];

const ALIASES: &[(&str, &str)] = &[
    ("control", "Ctrl"),
    ("cmd", "Win"),
    ("super", "Win"),
    ("meta", "Win"),
    ("windows", "Win"),
    ("escape", "Esc"),
    ("return", "Enter"),
    ("del", "Delete"),
    ("ins", "Insert"),
    ("pgup", "PageUp"),
    ("pgdn", "PageDown"),
    ("prtsc", "PrintScreen"),
    ("minus", "-"),
    ("equal", "="),
    ("comma", ","),
    ("period", "."),
];

fn is_modifier(vk: u16) -> bool {
    matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B)
}

/// One key name -> (canonical name, virtual-key code).
fn key(name: &str) -> Option<(String, u16)> {
    let n = name.trim();
    let n = ALIASES
        .iter()
        .find(|(a, _)| a.eq_ignore_ascii_case(n))
        .map_or(n, |(_, c)| c);
    if let Some((c, vk)) = KEYS.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)) {
        return Some(((*c).to_owned(), *vk));
    }
    let up = n.to_ascii_uppercase();
    let b = up.as_bytes();
    if b.len() == 1 && (b[0].is_ascii_uppercase() || b[0].is_ascii_digit()) {
        return Some((up.clone(), u16::from(b[0])));
    }
    if let Some(num) = up.strip_prefix('F').and_then(|d| d.parse::<u16>().ok())
        && (1..=24).contains(&num)
    {
        return Some((format!("F{num}"), 0x70 + num - 1));
    }
    None
}

/// Parses `Ctrl+Shift+M` into virtual-key codes: modifiers in a fixed order
/// (Ctrl, Shift, Alt, Win), then exactly one other key, or a lone modifier.
/// Errors name the part that wasn't understood.
pub fn parse_keys(spec: &str) -> Result<Vec<u16>, String> {
    Ok(keys_and_name(spec)?.0)
}

/// The canonical spelling: `ctrl + c` -> `Ctrl+C`.
pub fn canonical_keys(spec: &str) -> Result<String, String> {
    Ok(keys_and_name(spec)?.1)
}

fn keys_and_name(spec: &str) -> Result<(Vec<u16>, String), String> {
    let mut mods: Vec<(String, u16)> = Vec::new();
    let mut main: Option<(String, u16)> = None;
    // `+` is a separator, so "Ctrl++" isn't writable; "=" stands in for it.
    for part in spec.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        let k = key(part).ok_or_else(|| format!("unknown key `{part}`"))?;
        if is_modifier(k.1) {
            if !mods.iter().any(|m| m.1 == k.1) {
                mods.push(k);
            }
        } else if main.replace(k).is_some() {
            return Err(format!(
                "`{spec}`: one key besides Ctrl, Shift, Alt and Win"
            ));
        }
    }
    let order = |vk: u16| match vk {
        0x11 => 0,
        0x10 => 1,
        0x12 => 2,
        _ => 3,
    };
    mods.sort_by_key(|m| order(m.1));
    let all: Vec<(String, u16)> = mods.into_iter().chain(main).collect();
    if all.is_empty() {
        return Err("no key given".into());
    }
    let name = all
        .iter()
        .map(|k| k.0.as_str())
        .collect::<Vec<_>>()
        .join("+");
    Ok((all.into_iter().map(|k| k.1).collect(), name))
}

impl Media {
    pub fn vk(self) -> u16 {
        match self {
            Self::PlayPause => 0xB3,
            Self::Next => 0xB0,
            Self::Previous => 0xB1,
            Self::VolumeUp => 0xAF,
            Self::VolumeDown => 0xAE,
            Self::Mute => 0xAD,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PlayPause => "Play / pause",
            Self::Next => "Next track",
            Self::Previous => "Previous track",
            Self::VolumeUp => "Volume up",
            Self::VolumeDown => "Volume down",
            Self::Mute => "Mute",
        }
    }

    pub const ALL: [Media; 6] = [
        Self::PlayPause,
        Self::Next,
        Self::Previous,
        Self::VolumeUp,
        Self::VolumeDown,
        Self::Mute,
    ];
}

/// Presses or releases keys for diverted buttons (`SendInput` on Windows).
/// Keys go down in order and come up in reverse.
pub trait InputSink: Send {
    fn keys(&mut self, vks: &[u16], down: bool);
}

/// Sends nothing (tests, non-Windows).
#[derive(Debug, Default)]
pub struct NoInput;

impl InputSink for NoInput {
    fn keys(&mut self, _: &[u16], _: bool) {}
}

/// `SendInput` with both the virtual key and its scan code, so games that
/// read scan codes (raw input) see it too.
#[cfg(windows)]
#[derive(Debug, Default)]
pub struct WinInput;

#[cfg(windows)]
impl InputSink for WinInput {
    fn keys(&mut self, vks: &[u16], down: bool) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
            MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput,
        };
        let extended =
            |vk: u16| matches!(vk, 0x21..=0x28 | 0x2C | 0x2D | 0x2E | 0x5B | 0x5D | 0xAD..=0xB3);
        let order: Vec<u16> = if down {
            vks.to_vec()
        } else {
            vks.iter().rev().copied().collect()
        };
        let inputs: Vec<INPUT> = order
            .iter()
            .map(|&vk| {
                let mut flags = if down { 0 } else { KEYEVENTF_KEYUP };
                if extended(vk) {
                    flags |= KEYEVENTF_EXTENDEDKEY;
                }
                // SAFETY: a pure lookup, no pointers.
                let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16;
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: vk,
                            wScan: scan,
                            dwFlags: flags,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                }
            })
            .collect();
        if inputs.is_empty() {
            return;
        }
        // SAFETY: `inputs` is a valid array of `inputs.len()` INPUTs.
        unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
        }
    }
}

/// The platform's sink.
pub fn platform_input() -> Box<dyn InputSink> {
    #[cfg(windows)]
    {
        Box::new(WinInput)
    }
    #[cfg(not(windows))]
    {
        Box::new(NoInput)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_parse_in_a_fixed_order() {
        assert_eq!(parse_keys("Ctrl+C").unwrap(), vec![0x11, 0x43]);
        assert_eq!(
            parse_keys("shift + ctrl + m").unwrap(),
            vec![0x11, 0x10, 0x4D]
        );
        assert_eq!(canonical_keys("alt+tab").unwrap(), "Alt+Tab");
        assert_eq!(canonical_keys("win+d").unwrap(), "Win+D");
        assert_eq!(parse_keys("F13").unwrap(), vec![0x7C]);
        assert_eq!(parse_keys("F24").unwrap(), vec![0x87]);
        assert_eq!(parse_keys("5").unwrap(), vec![0x35]);
        assert_eq!(canonical_keys("escape").unwrap(), "Esc");
        assert_eq!(parse_keys("Shift").unwrap(), vec![0x10]);
        assert!(parse_keys("Ctrl+C+V").is_err());
        assert!(parse_keys("F25").is_err());
        assert!(parse_keys("Hyper+C").is_err());
        assert!(parse_keys("").is_err());
    }

    #[test]
    fn bindings_round_trip_and_read_the_old_form() {
        let text = r#"
buttons = { "4" = { keys = "Ctrl+C" }, "5" = { dpi = "stages" }, "3" = "off", "2" = { dpi = { shift = 400 } }, "1" = { media = "play_pause" }, "6" = 7, "7" = 0 }
dpi_stages = [400, 800]
"#;
        let s: DeviceSetup = toml::from_str(text).unwrap();
        assert_eq!(s.binding(4), Binding::Keys("Ctrl+C".into()));
        assert_eq!(s.binding(5), Binding::Dpi(DpiAction::Stages));
        assert_eq!(s.binding(3), Binding::Off);
        assert_eq!(s.binding(2), Binding::Dpi(DpiAction::Shift(400)));
        assert_eq!(s.binding(1), Binding::Media(Media::PlayPause));
        assert_eq!(s.binding(6), Binding::Button(7), "round-1 form");
        assert_eq!(s.binding(7), Binding::Off, "round-1 off");
        assert_eq!(s.binding(9), Binding::Default);
        assert_eq!(s.stage_button(), Some(5));
        let back: DeviceSetup = toml::from_str(&toml::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn device_actions() {
        assert_eq!(Binding::Button(4).device_action(4), ButtonAction::Default);
        assert_eq!(Binding::Button(5).device_action(4), ButtonAction::Remap(5));
        assert_eq!(
            Binding::Keys("A".into()).device_action(4),
            ButtonAction::Divert
        );
        let mut s = DeviceSetup::default();
        s.set(4, Binding::Keys("A".into()));
        s.set(5, Binding::Button(5));
        assert_eq!(s.buttons.len(), 1, "a remap onto itself is the default");
        s.set(4, Binding::Default);
        assert!(s.is_empty());
        assert_eq!(Media::Mute.vk(), 0xAD);
    }
}
