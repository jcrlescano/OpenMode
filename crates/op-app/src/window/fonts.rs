//! The design system's fonts (all SIL OFL 1.1), embedded in the binary and
//! registered with GPUI when the control window starts. See
//! `assets/fonts/README.md` for sources and licences.

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};

static EMBEDDED: AtomicBool = AtomicBool::new(false);

const FILES: [&[u8]; 7] = [
    include_bytes!("../../assets/fonts/SpaceGrotesk-Medium.ttf"),
    include_bytes!("../../assets/fonts/SpaceGrotesk-Bold.ttf"),
    include_bytes!("../../assets/fonts/IBMPlexSans-Regular.ttf"),
    include_bytes!("../../assets/fonts/IBMPlexSans-Medium.ttf"),
    include_bytes!("../../assets/fonts/IBMPlexSans-SemiBold.ttf"),
    include_bytes!("../../assets/fonts/IBMPlexMono-Regular.ttf"),
    include_bytes!("../../assets/fonts/IBMPlexMono-Medium.ttf"),
];

/// Registers the fonts. If that fails the window uses the design system's
/// fallbacks (Segoe UI Variable, Cascadia Mono).
pub fn register(cx: &mut gpui::App) {
    let files = FILES.iter().map(|b| Cow::Borrowed(*b)).collect();
    EMBEDDED.store(cx.text_system().add_fonts(files).is_ok(), Ordering::Relaxed);
}

fn pick(embedded: &'static str, fallback: &'static str) -> &'static str {
    if EMBEDDED.load(Ordering::Relaxed) {
        embedded
    } else {
        fallback
    }
}

/// `body` text.
pub fn sans() -> &'static str {
    pick("IBM Plex Sans", "Segoe UI Variable Text")
}

/// `title` and `heading`.
pub fn display() -> &'static str {
    pick("Space Grotesk", "Segoe UI Variable Display")
}

/// Numbers (`data`, `data-xl`).
pub fn mono() -> &'static str {
    pick("IBM Plex Mono", "Cascadia Mono")
}

#[cfg(test)]
mod tests {
    fn be16(b: &[u8], at: usize) -> usize {
        usize::from(u16::from_be_bytes([b[at], b[at + 1]]))
    }

    fn be32(b: &[u8], at: usize) -> usize {
        u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as usize
    }

    /// The Windows (platform 3) name with `id` from the font's `name` table.
    fn name(font: &[u8], id: usize) -> Option<String> {
        let tables = be16(font, 4);
        let rec = (0..tables)
            .map(|i| 12 + i * 16)
            .find(|&r| &font[r..r + 4] == b"name")?;
        let base = be32(font, rec + 8);
        let (count, strings) = (be16(font, base + 2), base + be16(font, base + 4));
        (0..count).map(|i| base + 6 + i * 12).find_map(|r| {
            (be16(font, r) == 3 && be16(font, r + 6) == id).then(|| {
                let (len, off) = (be16(font, r + 8), strings + be16(font, r + 10));
                let units: Vec<u16> = font[off..off + len]
                    .chunks(2)
                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                    .collect();
                String::from_utf16_lossy(&units)
            })
        })
    }

    #[test]
    fn files_are_truetype_with_the_families_we_ask_for() {
        let expected = [
            "Space Grotesk",
            "Space Grotesk",
            "IBM Plex Sans",
            "IBM Plex Sans",
            "IBM Plex Sans",
            "IBM Plex Mono",
            "IBM Plex Mono",
        ];
        for (f, want) in super::FILES.iter().zip(expected) {
            assert_eq!(&f[..4], &[0, 1, 0, 0]);
            // Typographic family (16) if present, else the legacy family (1).
            let family = name(f, 16).or_else(|| name(f, 1)).unwrap();
            assert_eq!(family, want);
        }
    }
}
