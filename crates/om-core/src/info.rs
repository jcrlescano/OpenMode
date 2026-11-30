use std::fmt;

/// Stable identity of one logical device, valid across reconnects.
///
/// Drivers build it from the most stable thing they have: a serial number or
/// HID++ unit id when known, otherwise VID/PID plus the receiver slot. It is an
/// opaque string so profiles and caches can store it as-is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceKey(String);

impl DeviceKey {
    /// Wraps an already-formatted key.
    pub fn new(key: impl Into<String>) -> Self {
        Self(key.into())
    }

    /// `vvvv:pppp/<discriminator>`, for example `046d:c54d/1` (receiver slot 1)
    /// or `03f0:098d/1A2B3C` (serial).
    pub fn from_parts(vid: u16, pid: u16, discriminator: &str) -> Self {
        Self(format!("{vid:04x}:{pid:04x}/{discriminator}"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DeviceKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What kind of peripheral this is; drives the icon and page layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DeviceKind {
    Mouse,
    Keyboard,
    Headset,
    Receiver,
    /// A display (not HID: fed to the engine by its own backend).
    Monitor,
    Other,
}

/// How far a device's support has been confirmed on real hardware.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Support {
    /// Every exposed feature was checked by someone with the hardware.
    Verified,
    /// Expected to work; writes ask the user to confirm once.
    Untested,
    /// Monitoring only; writes are disabled.
    ReadOnly,
}

/// Link state of a device. "Asleep" is a state, never an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Connection {
    Connected,
    Asleep,
    Disconnected,
}

/// Static description of a device, filled in once per connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub key: DeviceKey,
    pub name: String,
    pub vendor: &'static str,
    pub kind: DeviceKind,
    pub vid: u16,
    pub pid: u16,
    pub support: Support,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_from_parts_is_lowercase_hex() {
        let key = DeviceKey::from_parts(0x046D, 0xC54D, "1");
        assert_eq!(key.as_str(), "046d:c54d/1");
        assert_eq!(key.to_string(), "046d:c54d/1");
        assert_eq!(key, DeviceKey::new("046d:c54d/1"));
    }
}
