//! Device glyphs for the control window, the same line icons as the design
//! (docs/design/system README, Iconography): a 24px grid, 1.8px stroke and
//! round caps. GPUI draws an SVG as a mask in the element's text color, so the
//! stroke color here doesn't matter.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};
use om_core::DeviceKind;

const MOUSE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="6" y="3" width="12" height="18" rx="6"/><path d="M12 7v4"/></svg>"#;
const HEADSET: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 15v-3a8 8 0 0 1 16 0v3"/><rect x="3" y="14" width="5" height="7" rx="2"/><rect x="16" y="14" width="5" height="7" rx="2"/></svg>"#;
const KEYBOARD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="6" width="20" height="12" rx="2"/><path d="M6 10h.01M10 10h.01M14 10h.01M18 10h.01M7 14h10"/></svg>"#;
const RECEIVER: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="8" y="9" width="8" height="12" rx="2"/><path d="M10 9V4h4v5"/></svg>"#;
const MONITOR: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="12" rx="2"/><path d="M12 16v4M8 20h8"/></svg>"#;
const OTHER: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="4" width="16" height="16" rx="4"/><path d="M12 9v6M9 12h6"/></svg>"#;

/// The asset path of a device kind's glyph.
pub fn device_glyph(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Mouse => "icons/mouse.svg",
        DeviceKind::Headset => "icons/headset.svg",
        DeviceKind::Keyboard => "icons/keyboard.svg",
        DeviceKind::Receiver => "icons/receiver.svg",
        DeviceKind::Monitor => "icons/monitor.svg",
        _ => "icons/other.svg",
    }
}

/// The window's asset source: the glyphs above, embedded in the binary.
#[derive(Debug, Clone, Copy)]
pub struct Assets;

const ALL: [(&str, &str); 6] = [
    ("icons/monitor.svg", MONITOR),
    ("icons/mouse.svg", MOUSE),
    ("icons/headset.svg", HEADSET),
    ("icons/keyboard.svg", KEYBOARD),
    ("icons/receiver.svg", RECEIVER),
    ("icons/other.svg", OTHER),
];

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ALL
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, svg)| Cow::Borrowed(svg.as_bytes())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ALL
            .iter()
            .filter(|(p, _)| p.starts_with(path))
            .map(|(p, _)| SharedString::from(*p))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_glyph() {
        for k in [
            DeviceKind::Mouse,
            DeviceKind::Headset,
            DeviceKind::Keyboard,
            DeviceKind::Receiver,
            DeviceKind::Monitor,
            DeviceKind::Other,
        ] {
            let svg = Assets.load(device_glyph(k)).unwrap().unwrap();
            assert!(svg.starts_with(b"<svg"));
        }
        assert!(Assets.load("icons/nope.svg").unwrap().is_none());
    }
}
