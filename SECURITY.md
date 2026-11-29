# Security policy

## Supported versions

Only the latest release gets security fixes. OpenMode is in early development, so please update to the newest version before reporting.

## Reporting a vulnerability

**Please don't open a public issue for a security problem.** Report it privately instead:

1. Go to the repository's **Security** tab.
2. Choose **Report a vulnerability**.
3. Describe the problem, how to reproduce it, and which version and device you used.

You'll get a reply within a week. Once a fix is released, the advisory is published with credit to you, unless you'd rather stay anonymous.

## What counts

OpenMode runs on your PC and writes to your mouse and headset, so these are especially in scope:

- anything that could write to a device's firmware or onboard memory without the user asking
- a way for another process or user to control OpenMode through its named pipes
- a crafted device reply (HID report) that crashes the app or corrupts memory
- tampering with the installer or the release downloads (check them against `SHA256SUMS.txt`)

## How the project is protected

- Dependabot alerts and security updates for Rust crates and GitHub Actions
- Secret scanning with push protection
- CodeQL code scanning on every pull request
- `cargo deny` in CI for dependency licenses and RustSec advisories
