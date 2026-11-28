use std::fmt;

/// Result alias used across the workspace.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Errors shared by transports, codecs and drivers.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The OS or the HID layer failed (open, read, write).
    Io(String),
    /// No reply arrived in time.
    Timeout,
    /// The interface is gone (unplugged, receiver removed).
    Disconnected,
    /// The device is asleep or switched off. A connection state, not a failure:
    /// callers map it to [`crate::Connection::Asleep`].
    Asleep,
    /// The device answered with a protocol-level error code.
    Device { code: u8 },
    /// The bytes did not decode (wrong length, unexpected echo, out-of-range field).
    Protocol(String),
    /// The device or driver does not support the request.
    Unsupported,
    /// A value outside what the setting accepts.
    InvalidValue(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(msg) => write!(f, "I/O error: {msg}"),
            Error::Timeout => f.write_str("timed out waiting for the device"),
            Error::Disconnected => f.write_str("device disconnected"),
            Error::Asleep => f.write_str("device is asleep or off"),
            Error::Device { code } => write!(f, "device returned error 0x{code:02X}"),
            Error::Protocol(msg) => write!(f, "protocol error: {msg}"),
            Error::Unsupported => f.write_str("not supported by this device"),
            Error::InvalidValue(msg) => write!(f, "invalid value: {msg}"),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_is_readable() {
        assert_eq!(
            Error::Device { code: 0x09 }.to_string(),
            "device returned error 0x09"
        );
        assert_eq!(Error::Asleep.to_string(), "device is asleep or off");
    }
}
