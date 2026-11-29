//! Request/reply over one HID++ interface, shared by every device on it.
//!
//! On Windows a receiver's short (`0x10`) and long (`0x11`) reports live in
//! separate collections (`FF00:0001` and `FF00:0002`). Requests go out as
//! long reports, but HID++ 1.0 replies from the receiver itself (connection
//! notices, "device unreachable" errors) arrive as short reports, so the
//! client listens on both.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use om_core::{Error, Result};
use om_hid::Transport;
use om_protocols::hidpp::{self, Frame, LONG_LEN};

/// How long to wait for a reply. Receivers answer for sleeping devices within
/// a few ms, so this only bites when something is really wrong.
pub(crate) const REPLY_TIMEOUT: Duration = Duration::from_millis(1000);
const READ_SLICE: Duration = Duration::from_millis(20);
/// Reports not meant for us are kept for `Endpoint::pending`, up to this many.
const STASH_MAX: usize = 64;

pub(crate) struct Client {
    long: RefCell<Box<dyn Transport>>,
    short: Option<RefCell<Box<dyn Transport>>>,
    stash: RefCell<VecDeque<Vec<u8>>>,
    trace: bool,
}

impl Client {
    pub(crate) fn new(long: Box<dyn Transport>, short: Option<Box<dyn Transport>>) -> Self {
        Self {
            long: RefCell::new(long),
            short: short.map(RefCell::new),
            stash: RefCell::new(VecDeque::new()),
            trace: crate::trace_enabled(),
        }
    }

    pub(crate) fn info(&self) -> om_hid::HidInfo {
        self.long.borrow().info().clone()
    }

    pub(crate) fn has_short(&self) -> bool {
        self.short.is_some()
    }

    /// Sends one request and returns the reply's 16 parameter bytes.
    /// Error replies map to [`Error::Asleep`] or [`Error::Device`].
    pub(crate) fn request(
        &self,
        device: u8,
        feature: u8,
        function: u8,
        params: &[u8],
    ) -> Result<[u8; 16]> {
        let req = hidpp::encode(device, feature, function, params);
        self.drain();
        if self.trace {
            eprintln!("-> {}", om_hid::hex(&req));
        }
        self.long.borrow_mut().write(&req)?;

        let deadline = Instant::now() + REPLY_TIMEOUT;
        let mut buf = [0u8; 64];
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(Error::Timeout);
            }
            let slice = READ_SLICE.min(deadline - now);
            let n = self.long.borrow_mut().read_timeout(&mut buf, slice)?;
            if n > 0
                && let Some(r) = self.check(&req, &buf[..n])
            {
                return r;
            }
            if let Some(short) = &self.short {
                let n = short.borrow_mut().read_timeout(&mut buf, Duration::ZERO)?;
                if n > 0
                    && let Some(r) = self.check(&req, &buf[..n])
                {
                    return r;
                }
            }
        }
    }

    /// `Some` if `report` answers `req`; otherwise keeps notifications.
    fn check(&self, req: &[u8], report: &[u8]) -> Option<Result<[u8; 16]>> {
        if self.trace {
            eprintln!("<- {}", om_hid::hex(report));
        }
        match hidpp::decode(report) {
            Ok(Frame::Message(m)) if m.answers(req) => Some(Ok(m.params)),
            Ok(Frame::Error(e)) if e.answers(req) => Some(Err(e.to_error())),
            Ok(Frame::Message(m)) if m.is_notification() || m.report == hidpp::REPORT_SHORT => {
                self.keep(report);
                None
            }
            _ => None,
        }
    }

    /// Handles queued while nobody was asking (another reader thread already
    /// forwarded them). Notifications are kept; the rest is dropped.
    fn drain(&self) {
        let mut buf = [0u8; 64];
        for t in std::iter::once(&self.long).chain(self.short.as_ref()) {
            for _ in 0..64 {
                match t.borrow_mut().read_timeout(&mut buf, Duration::ZERO) {
                    Ok(n) if n > 0 => {}
                    _ => break,
                }
            }
        }
    }

    fn keep(&self, report: &[u8]) {
        let mut s = self.stash.borrow_mut();
        if s.len() == STASH_MAX {
            s.pop_front();
        }
        s.push_back(report[..report.len().min(LONG_LEN)].to_vec());
    }

    pub(crate) fn take_stash(&self) -> Vec<Vec<u8>> {
        self.stash.borrow_mut().drain(..).collect()
    }
}
