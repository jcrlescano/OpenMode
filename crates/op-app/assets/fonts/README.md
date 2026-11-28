# Embedded fonts

The control window (`--window`) loads these from the binary. The tray icon,
flyout and taskbar indicator draw with GDI and keep using system fonts.

| Family | Files | Source (pinned commit) | Licence |
|---|---|---|---|
| Space Grotesk | Medium, Bold (static TTF) | github.com/floriankarsten/space-grotesk @ `03507d024a01282884232081fc6011c09ff4e849`, `fonts/ttf/static/` | SIL OFL 1.1, [OFL-SpaceGrotesk.txt](OFL-SpaceGrotesk.txt) |
| IBM Plex Sans | Regular, Medium, SemiBold | github.com/IBM/plex @ `ba3013d72a8419a22c758cc51c44e04ac7ea565b`, `packages/plex-sans/fonts/complete/ttf/` | SIL OFL 1.1, [OFL-IBMPlexSans.txt](OFL-IBMPlexSans.txt) |
| IBM Plex Mono | Regular, Medium | same commit, `packages/plex-mono/fonts/complete/ttf/` | SIL OFL 1.1, [OFL-IBMPlexMono.txt](OFL-IBMPlexMono.txt) |

The files are unmodified. Space Grotesk has no static SemiBold, so the
design's 600 weight resolves to the nearest static face.
