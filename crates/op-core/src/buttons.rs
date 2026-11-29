use crate::Result;

/// Physical button reports, and turning one button's normal click off, so a
/// button can drive the app (DPI stages). HID++ 0x8110 MouseButtonSpy on
/// Logitech mice (docs/spikes/S5.md). Both live in the device's RAM.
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
}
