use std::collections::VecDeque;
use std::time::Duration;

use om_core::{Error, Result};

use crate::{HidInfo, Transport, hex};

/// One scripted event for [`MockTransport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// The next `write` must send these bytes. Trailing zero padding is
    /// ignored on both sides, so `11 FF 00 0A 10 04` matches the padded
    /// 20-byte frame.
    Expect(Vec<u8>),
    /// The next `read_timeout` returns this report.
    Reply(Vec<u8>),
    /// The next `read_timeout` times out (returns `Ok(0)`).
    Silence,
    /// The next call (read or write) fails with this error.
    Fail(Error),
}

/// A scripted transport that replays request → reply exchanges.
///
/// Steps are consumed in order. A read while the script waits for a write
/// times out (like a real device that has nothing to say), and an unexpected
/// write fails with [`Error::Protocol`]. Call [`MockTransport::assert_done`]
/// at the end of a test to check the whole script ran.
#[derive(Debug, Clone)]
pub struct MockTransport {
    info: HidInfo,
    script: VecDeque<Step>,
    written: Vec<Vec<u8>>,
}

fn trim(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    &bytes[..end]
}

impl MockTransport {
    pub fn new(info: HidInfo) -> Self {
        Self {
            info,
            script: VecDeque::new(),
            written: Vec::new(),
        }
    }

    pub fn step(mut self, step: Step) -> Self {
        self.script.push_back(step);
        self
    }

    pub fn expect(self, bytes: &[u8]) -> Self {
        self.step(Step::Expect(bytes.to_vec()))
    }

    pub fn reply(self, bytes: &[u8]) -> Self {
        self.step(Step::Reply(bytes.to_vec()))
    }

    /// `expect(request)` followed by `reply(reply)`.
    pub fn exchange(self, request: &[u8], reply: &[u8]) -> Self {
        self.expect(request).reply(reply)
    }

    pub fn silence(self) -> Self {
        self.step(Step::Silence)
    }

    pub fn fail(self, error: Error) -> Self {
        self.step(Step::Fail(error))
    }

    /// Queues an unsolicited input report (a push event) at the end of the script.
    pub fn push(&mut self, bytes: &[u8]) {
        self.script.push_back(Step::Reply(bytes.to_vec()));
    }

    /// Every report written so far, as sent.
    pub fn writes(&self) -> &[Vec<u8>] {
        &self.written
    }

    /// Steps not consumed yet.
    pub fn remaining(&self) -> usize {
        self.script.len()
    }

    /// Panics if any scripted step was not consumed.
    #[track_caller]
    pub fn assert_done(&self) {
        assert!(
            self.script.is_empty(),
            "mock script not finished, left: {:?}",
            self.script
        );
    }
}

impl Transport for MockTransport {
    fn info(&self) -> &HidInfo {
        &self.info
    }

    fn write(&mut self, report: &[u8]) -> Result<usize> {
        self.written.push(report.to_vec());
        match self.script.front() {
            Some(Step::Expect(want)) if trim(want) == trim(report) => {
                self.script.pop_front();
                Ok(report.len())
            }
            Some(Step::Fail(_)) => match self.script.pop_front() {
                Some(Step::Fail(e)) => Err(e),
                _ => unreachable!(),
            },
            Some(Step::Expect(want)) => Err(Error::Protocol(format!(
                "mock: wrote [{}], expected [{}]",
                hex(report),
                hex(want)
            ))),
            other => Err(Error::Protocol(format!(
                "mock: unexpected write [{}], next step is {other:?}",
                hex(report)
            ))),
        }
    }

    fn read_timeout(&mut self, buf: &mut [u8], _timeout: Duration) -> Result<usize> {
        match self.script.front() {
            Some(Step::Reply(_) | Step::Silence | Step::Fail(_)) => {}
            // Waiting for a write, or the script is over: nothing to read.
            Some(Step::Expect(_)) | None => return Ok(0),
        }
        match self.script.pop_front() {
            Some(Step::Reply(bytes)) => {
                let n = bytes.len().min(buf.len());
                buf[..n].copy_from_slice(&bytes[..n]);
                Ok(n)
            }
            Some(Step::Silence) => Ok(0),
            Some(Step::Fail(e)) => Err(e),
            _ => unreachable!(),
        }
    }

    /// Checked against the script like [`Transport::write`].
    fn send_feature(&mut self, report: &[u8]) -> Result<()> {
        self.write(report).map(|_| ())
    }

    /// Takes the next `Reply`. Unlike a read, nothing scripted is an error
    /// (a real device always answers GET_REPORT), and `Silence` is a timeout.
    fn get_feature(&mut self, buf: &mut [u8]) -> Result<usize> {
        match self.script.pop_front() {
            Some(Step::Reply(bytes)) => {
                let n = bytes.len().min(buf.len());
                buf[..n].copy_from_slice(&bytes[..n]);
                Ok(n)
            }
            Some(Step::Silence) => Err(Error::Timeout),
            Some(Step::Fail(e)) => Err(e),
            other => {
                if let Some(s) = other {
                    self.script.push_front(s);
                }
                Err(Error::Protocol(
                    "mock: feature report read, but no reply is scripted".into(),
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Duration = Duration::from_millis(10);

    fn info() -> HidInfo {
        HidInfo {
            vid: 0x046D,
            pid: 0xC54D,
            usage_page: 0xFF00,
            usage: 2,
            in_len: 20,
            out_len: 20,
            ..Default::default()
        }
    }

    fn padded(bytes: &[u8]) -> Vec<u8> {
        let mut v = bytes.to_vec();
        v.resize(20, 0);
        v
    }

    #[test]
    fn exchange_round_trip() {
        let mut m = MockTransport::new(info()).exchange(
            &[0x11, 0x01, 0x00, 0x0A, 0x10, 0x04],
            &[0x11, 0x01, 0x00, 0x0A, 0x06],
        );
        assert_eq!(
            m.write(&padded(&[0x11, 0x01, 0x00, 0x0A, 0x10, 0x04]))
                .unwrap(),
            20
        );
        let mut buf = [0u8; 20];
        assert_eq!(m.read_timeout(&mut buf, T).unwrap(), 5);
        assert_eq!(&buf[..5], &[0x11, 0x01, 0x00, 0x0A, 0x06]);
        assert_eq!(m.writes().len(), 1);
        m.assert_done();
    }

    #[test]
    fn padding_is_ignored_but_content_is_not() {
        let mut m = MockTransport::new(info()).expect(&[0x21, 0xBB, 0x0B, 0, 0]);
        assert!(m.write(&[0x21, 0xBB, 0x0C]).is_err());
        assert_eq!(m.remaining(), 1);
        assert!(m.write(&[0x21, 0xBB, 0x0B]).is_ok());
        m.assert_done();
    }

    #[test]
    fn read_while_waiting_for_write_times_out() {
        let mut m = MockTransport::new(info()).expect(&[0x21, 0xBB, 0x0B]);
        let mut buf = [0u8; 8];
        assert_eq!(m.read_timeout(&mut buf, T).unwrap(), 0);
        assert_eq!(m.remaining(), 1);
    }

    #[test]
    fn empty_script_reads_nothing_and_rejects_writes() {
        let mut m = MockTransport::new(info());
        let mut buf = [0u8; 8];
        assert_eq!(m.read_timeout(&mut buf, T).unwrap(), 0);
        assert!(matches!(m.write(&[1, 2, 3]), Err(Error::Protocol(_))));
    }

    #[test]
    fn write_before_pending_reply_is_rejected() {
        let mut m = MockTransport::new(info()).reply(&[0x11, 0x01]);
        assert!(m.write(&[0x11]).is_err());
    }

    #[test]
    fn silence_and_failures() {
        let mut m = MockTransport::new(info())
            .silence()
            .fail(Error::Disconnected)
            .fail(Error::Timeout);
        let mut buf = [0u8; 8];
        assert_eq!(m.read_timeout(&mut buf, T).unwrap(), 0);
        assert_eq!(m.read_timeout(&mut buf, T), Err(Error::Disconnected));
        assert_eq!(m.write(&[0x10]), Err(Error::Timeout));
        m.assert_done();
    }

    #[test]
    fn reply_is_truncated_to_buffer() {
        let mut m = MockTransport::new(info()).reply(&[1, 2, 3, 4, 5]);
        let mut buf = [0u8; 3];
        assert_eq!(m.read_timeout(&mut buf, T).unwrap(), 3);
        assert_eq!(buf, [1, 2, 3]);
    }

    #[test]
    fn push_events_queue_at_the_end() {
        let mut m = MockTransport::new(info());
        m.push(&[0x11, 0x01, 0x04, 0x00, 0x50]);
        let mut buf = [0u8; 20];
        assert_eq!(m.read_timeout(&mut buf, T).unwrap(), 5);
        assert_eq!(buf[4], 0x50);
    }

    #[test]
    #[should_panic(expected = "mock script not finished")]
    fn assert_done_panics_on_leftovers() {
        MockTransport::new(info()).silence().assert_done();
    }

    #[test]
    fn feature_reports() {
        let mut m = MockTransport::new(info())
            .exchange(&[0, 0, 0x1F], &[0, 2, 0x1F, 0, 0, 0, 0, 0x81])
            .silence();
        let mut t: Box<dyn Transport> = Box::new(m.clone());
        t.send_feature(&[0, 0, 0x1F, 0, 0]).unwrap();
        let mut buf = [0u8; 8];
        assert_eq!(t.get_feature(&mut buf).unwrap(), 8);
        assert_eq!(buf[1], 2);
        assert_eq!(t.get_feature(&mut buf), Err(Error::Timeout));
        // A read with nothing scripted fails rather than hanging.
        assert!(matches!(m.get_feature(&mut buf), Err(Error::Protocol(_))));
        assert_eq!(m.remaining(), 3, "a refused read consumes nothing");
    }

    #[test]
    fn works_through_a_box() {
        let mut t: Box<dyn Transport> = Box::new(MockTransport::new(info()).exchange(&[1], &[2]));
        assert_eq!(t.info().pid, 0xC54D);
        t.write(&[1]).unwrap();
        let mut buf = [0u8; 4];
        assert_eq!(t.read_timeout(&mut buf, T).unwrap(), 1);
    }
}
