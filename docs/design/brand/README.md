# OpenMode brand

- **Name:** OpenMode (one word, capital O and M). The app was called open-peripherals until 2026-11-29.
- **Mark:** [openmode.svg](openmode.svg). An `accent` (#2b55c9) rounded square, a white ring open at the top right ("open"), and a white dot in the opening ("mode"). Previews: [256](openmode-256.png), [32](openmode-32.png), [16](openmode-16.png).
- **App icon:** `crates/om-app/assets/OpenMode.ico` (16, 20, 24, 32, 48, 64 and 256 px), embedded in `OpenMode.exe` as resource 1, which GPUI uses for the window and Windows for Explorer and the taskbar. Sizes up to 24 px use a thicker ring and a bigger dot.
- **Regenerate:** `cargo run -p om-app --example make_icon --features ui-snapshot` rewrites the .ico and these PNGs.
- The tray icon stays the battery gauge (it shows a number, not the mark).
