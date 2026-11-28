# Button

The standard action button.

**The consumer provides:** a label (a verb in sentence case), a `variant` (`primary | secondary | ghost | danger`), and optionally `disabled`.

- Use at most one `primary` per panel or dialog. It's the action that writes to the device ("Apply", "Save to mouse").
- `secondary` is for safe actions ("Refresh now", "Export profile"), and `ghost` is for dismissing.
- `danger` is only for actions that are destructive or hard to undo: "Reset buttons", "Delete profile", "Switch to host mode" when that discards onboard settings. They always go through a confirmation dialog.
- While a write is in progress, disable the button and change its label to "Saving…". After the write is read back, show the result in the panel, not in the button.
- Focus ring: 2px solid `accent`, 2px offset.
