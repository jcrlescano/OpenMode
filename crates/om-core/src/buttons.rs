use crate::Result;

/// Physical button reports, and turning one button's normal click off, so a
/// button can drive the app (DPI stages). HID++ 0x8110 MouseButtonSpy on
/// Logitech mice (docs/protocols/logitech-hidpp.md). Both live in the device's RAM.
///
/// Buttons are numbered from 1 in the device's own order (on the PRO X
/// SUPERLIGHT 2: 1 left, 2 right, 3 wheel, 4 back, 5 forward).
pub trait ButtonSpy {
    fn button_count(&mut self) -> Result<usize>;

    /// Per physical button, the HID button it sends (0 = its click is off).
    fn button_mapping(&mut self) -> Result<Vec<u8>>;

    /// Writes the mapping and checks the device reports it back.
    fn set_button_mapping(&mut self, mapping: &[u8]) -> Result<()>;

    /// Starts or stops button events (`DeviceEvent::Buttons`).
    fn set_spy(&mut self, on: bool) -> Result<()>;
}

/// Every button sending its own click: `1 2 3 …`.
pub fn normal_mapping(count: usize) -> Vec<u8> {
    (1..=count.min(16) as u8).collect()
}

/// The normal mapping with `button`'s click off.
pub fn mapping_without(count: usize, button: usize) -> Vec<u8> {
    let mut m = normal_mapping(count);
    if let Some(b) = button.checked_sub(1).and_then(|i| m.get_mut(i)) {
        *b = 0;
    }
    m
}

/// What one button (control) does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ButtonAction {
    /// Its own function.
    Default,
    /// Acts as another control (an id from [`ButtonControl::targets`]).
    Remap(u16),
    /// Does nothing.
    Off,
    /// Its presses go to the app only (`DeviceEvent::Buttons`), not to Windows.
    Divert,
}

/// One remappable button, as the device describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonControl {
    /// Stable per device: the physical button number (0x8110) or the
    /// control id (0x1B04).
    pub id: u16,
    pub name: String,
    /// Ids it can act as, with their names; its own id first.
    pub targets: Vec<(u16, String)>,
    pub can_off: bool,
    pub can_divert: bool,
}

impl ButtonControl {
    /// True if the device accepts `action` for this control.
    pub fn allows(&self, action: ButtonAction) -> bool {
        match action {
            ButtonAction::Default => true,
            ButtonAction::Remap(t) => self.targets.iter().any(|(id, _)| *id == t),
            ButtonAction::Off => self.can_off,
            ButtonAction::Divert => self.can_divert,
        }
    }
}

/// Button remapping (HID++ 0x1B04 ReprogControlsV4, or the 0x8110 mapping).
/// Everything is host-side and volatile: it lives in the device's RAM and
/// is gone after a power cycle (unlike onboard profiles).
pub trait Buttons {
    /// The controls (read once per connection, then cached).
    fn controls(&mut self) -> Result<Vec<ButtonControl>>;

    /// What each control does now, in the order of [`Buttons::controls`].
    fn actions(&mut self) -> Result<Vec<(u16, ButtonAction)>>;

    /// Makes the listed controls do what they say and every other control
    /// its default, writing only what differs, then reads it all back.
    /// `apply(&[])` resets every control.
    fn apply(&mut self, want: &[(u16, ButtonAction)]) -> Result<()>;
}

/// `action` with remaps onto the control itself folded into `Default`.
pub fn normalize(id: u16, action: ButtonAction) -> ButtonAction {
    match action {
        ButtonAction::Remap(t) if t == id => ButtonAction::Default,
        a => a,
    }
}

/// The name drivers give the primary button ([`ButtonControl::name`]).
pub const LEFT_CLICK: &str = "Left click";

/// Refuses a set of actions that leaves no button doing a left click (a
/// mouse you can't click with is hard to put back). Fine for devices whose
/// controls don't include a left click.
pub fn check_left_click(controls: &[ButtonControl], want: &[(u16, ButtonAction)]) -> Result<()> {
    let Some(left) = controls.iter().find(|c| c.name == LEFT_CLICK).map(|c| c.id) else {
        return Ok(());
    };
    let sends_left = controls.iter().any(|c| {
        let a = want
            .iter()
            .find(|(id, _)| *id == c.id)
            .map_or(ButtonAction::Default, |(_, a)| normalize(c.id, *a));
        match a {
            ButtonAction::Default => c.id == left,
            ButtonAction::Remap(t) => t == left,
            ButtonAction::Off | ButtonAction::Divert => false,
        }
    });
    if sends_left {
        Ok(())
    } else {
        Err(crate::Error::InvalidValue(
            "no button would do a left click; keep one".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mappings() {
        assert_eq!(normal_mapping(5), vec![1, 2, 3, 4, 5]);
        assert_eq!(mapping_without(5, 5), vec![1, 2, 3, 4, 0]);
        assert_eq!(mapping_without(5, 0), vec![1, 2, 3, 4, 5]);
        assert_eq!(mapping_without(5, 9), vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn allowed_actions() {
        let c = ButtonControl {
            id: 4,
            name: "Back".into(),
            targets: vec![(4, "Back".into()), (5, "Forward".into())],
            can_off: true,
            can_divert: false,
        };
        assert!(c.allows(ButtonAction::Remap(5)));
        assert!(!c.allows(ButtonAction::Remap(9)));
        assert!(c.allows(ButtonAction::Off));
        assert!(!c.allows(ButtonAction::Divert));
        assert_eq!(normalize(4, ButtonAction::Remap(4)), ButtonAction::Default);
        assert_eq!(normalize(4, ButtonAction::Remap(5)), ButtonAction::Remap(5));
    }
}

#[cfg(test)]
mod left_click_tests {
    use super::*;

    fn c(id: u16, name: &str) -> ButtonControl {
        ButtonControl {
            id,
            name: name.into(),
            targets: vec![(1, LEFT_CLICK.into()), (2, "Right click".into())],
            can_off: true,
            can_divert: true,
        }
    }

    #[test]
    fn a_left_click_must_stay() {
        let cs = [c(1, LEFT_CLICK), c(2, "Right click")];
        assert!(check_left_click(&cs, &[]).is_ok());
        assert!(check_left_click(&cs, &[(1, ButtonAction::Off)]).is_err());
        assert!(check_left_click(&cs, &[(1, ButtonAction::Divert)]).is_err());
        // Swapped: right does the left click.
        let swap = [(1, ButtonAction::Remap(2)), (2, ButtonAction::Remap(1))];
        assert!(check_left_click(&cs, &swap).is_ok());
        assert!(check_left_click(&cs, &[(1, ButtonAction::Remap(2))]).is_err());
        assert!(check_left_click(&[c(4, "Back")], &[(4, ButtonAction::Off)]).is_ok());
    }
}
