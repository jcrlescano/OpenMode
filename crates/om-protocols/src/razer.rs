//! Razer control reports (docs/protocols/razer.md).
//!
//! Every request and reply is one 90-byte feature report (report id 0, not
//! counted here): a status byte, a transaction id, a command class and id,
//! up to 80 argument bytes, and an XOR checksum. A request is sent with
//! SET_REPORT and its answer read with GET_REPORT; the reply echoes the
//! request with the status filled in and, for a GET, the arguments.
//!
//! Byte layout from public protocol documentation (OpenRazer, GPL-2.0);
//! facts only, no code copied (DECISIONS #5).

use om_core::{LightEffect, Rgb};

/// Report length without the report id.
pub const REPORT_LEN: usize = 90;
/// Argument bytes in a report.
pub const ARGS_LEN: usize = 80;

const STATUS: usize = 0;
const TXN: usize = 1;
const SIZE: usize = 5;
const CLASS: usize = 6;
const ID: usize = 7;
const ARGS: usize = 8;
const CRC: usize = 88;

/// The status byte. Requests go out as `New`; the device answers with one of the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    New,
    /// Still working: read the reply again.
    Busy,
    Ok,
    Failed,
    Timeout,
    /// The device doesn't know the command.
    NotSupported,
    Other(u8),
}

impl Status {
    pub fn from_byte(b: u8) -> Self {
        match b {
            0 => Self::New,
            1 => Self::Busy,
            2 => Self::Ok,
            3 => Self::Failed,
            4 => Self::Timeout,
            5 => Self::NotSupported,
            b => Self::Other(b),
        }
    }
}

/// One command: class, id and argument size. Bit 7 of the id marks a GET.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Command {
    pub class: u8,
    pub id: u8,
    pub size: u8,
}

impl Command {
    pub const fn new(class: u8, id: u8, size: u8) -> Self {
        Self { class, id, size }
    }

    /// True for read commands, which never change the device.
    pub fn is_get(self) -> bool {
        self.id & 0x80 != 0
    }

    /// The same command with another argument size.
    pub const fn sized(self, size: u8) -> Self {
        Self { size, ..self }
    }
}

/// Firmware version: `[major, minor]`.
pub const FIRMWARE: Command = Command::new(0x00, 0x81, 0x02);
/// Serial number: 22 ASCII bytes, NUL-padded.
pub const SERIAL: Command = Command::new(0x00, 0x82, 0x16);
/// Device mode: `[mode, 0]`; 0 = normal, 3 = driver (host) mode.
pub const GET_DEVICE_MODE: Command = Command::new(0x00, 0x84, 0x02);
/// Polling rate: `[code]`, see [`rate_hz`].
pub const GET_POLLING_RATE: Command = Command::new(0x00, 0x85, 0x01);
pub const SET_POLLING_RATE: Command = Command::new(0x00, 0x05, 0x01);
/// One LED's on/off state: `[store, led, on]`.
pub const GET_LED_STATE: Command = Command::new(0x03, 0x80, 0x03);
pub const SET_LED_STATE: Command = Command::new(0x03, 0x00, 0x03);
/// The lighting effect of one LED zone: `[store, led, effect, …]`.
pub const GET_EFFECT: Command = Command::new(0x0F, 0x82, 0x0C);
pub const SET_EFFECT: Command = Command::new(0x0F, 0x02, 0x06);
/// The brightness of one LED zone: `[store, led, 0..=255]`.
pub const GET_BRIGHTNESS: Command = Command::new(0x0F, 0x84, 0x03);
pub const SET_BRIGHTNESS: Command = Command::new(0x0F, 0x04, 0x03);

/// Where a setting is stored: `VARSTORE` is the live (and, on devices with
/// memory, kept) value; `NOSTORE` is live only.
pub const NOSTORE: u8 = 0x00;
pub const VARSTORE: u8 = 0x01;

/// LED ids.
pub const LED_ZERO: u8 = 0x00;
pub const LED_BACKLIGHT: u8 = 0x05;
/// The game mode LED: on means game mode (Windows key off).
pub const LED_GAME: u8 = 0x08;

/// Razer's USB vendor id.
pub const VID: u16 = 0x1532;

/// One keyboard model: where its control reports go and what it offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardSpec {
    pub pid: u16,
    pub name: &'static str,
    /// The collection that declares the 90-byte feature report.
    pub usage_page: u16,
    pub usage: u16,
    /// Transaction id the firmware answers to.
    pub txn: u8,
    /// The LED id of the backlight in the lighting commands.
    pub led: u8,
    /// Offers game mode (the game LED).
    pub game_mode: bool,
    /// Offers a polling-rate setting.
    pub polling: bool,
    /// Every exposed feature was checked on the hardware.
    pub confirmed: bool,
}

/// Razer Ornata V3 Tenkeyless (wired). Its control collection is the
/// "mouse" collection of USB interface 2 (docs/protocols/razer.md).
pub const ORNATA_V3_TKL: KeyboardSpec = KeyboardSpec {
    pid: 0x02A3,
    name: "Razer Ornata V3 Tenkeyless",
    usage_page: 0x0001,
    usage: 0x0002,
    txn: 0x1F,
    led: LED_ZERO,
    game_mode: true,
    polling: false,
    confirmed: false,
};

/// Every known keyboard.
pub const KEYBOARDS: &[KeyboardSpec] = &[ORNATA_V3_TKL];

/// The spec for an HID collection, if it is a known keyboard's control collection.
pub fn find(vid: u16, pid: u16, usage_page: u16, usage: u16) -> Option<&'static KeyboardSpec> {
    if vid != VID {
        return None;
    }
    KEYBOARDS
        .iter()
        .find(|k| k.pid == pid && k.usage_page == usage_page && k.usage == usage)
}

/// Builds a request report. `args` longer than [`ARGS_LEN`] are cut.
pub fn request(txn: u8, cmd: Command, args: &[u8]) -> [u8; REPORT_LEN] {
    let mut r = [0u8; REPORT_LEN];
    r[TXN] = txn;
    r[SIZE] = cmd.size;
    r[CLASS] = cmd.class;
    r[ID] = cmd.id;
    let n = args.len().min(ARGS_LEN);
    r[ARGS..ARGS + n].copy_from_slice(&args[..n]);
    r[CRC] = crc(&r);
    r
}

/// XOR of bytes 2..88 (everything between the transaction id and the checksum).
pub fn crc(report: &[u8; REPORT_LEN]) -> u8 {
    report[2..CRC].iter().fold(0, |a, b| a ^ b)
}

/// A decoded reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: Status,
    pub txn: u8,
    pub class: u8,
    pub id: u8,
    pub size: u8,
    pub args: [u8; ARGS_LEN],
}

/// Why a reply can't be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplyError {
    Short(usize),
    BadCrc { want: u8, got: u8 },
}

impl std::fmt::Display for ReplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Short(n) => write!(f, "reply is {n} bytes, want {REPORT_LEN}"),
            Self::BadCrc { want, got } => {
                write!(f, "reply checksum {got:02X}, computed {want:02X}")
            }
        }
    }
}

impl Reply {
    /// Parses a reply (without the report id).
    pub fn parse(bytes: &[u8]) -> Result<Self, ReplyError> {
        let r: &[u8; REPORT_LEN] = bytes
            .get(..REPORT_LEN)
            .and_then(|b| b.try_into().ok())
            .ok_or(ReplyError::Short(bytes.len()))?;
        let status = Status::from_byte(r[STATUS]);
        // Busy and not-supported replies may carry no checksum; only a
        // finished answer's arguments are trusted.
        if status == Status::Ok && crc(r) != r[CRC] {
            return Err(ReplyError::BadCrc {
                want: crc(r),
                got: r[CRC],
            });
        }
        let mut args = [0u8; ARGS_LEN];
        args.copy_from_slice(&r[ARGS..ARGS + ARGS_LEN]);
        Ok(Self {
            status,
            txn: r[TXN],
            class: r[CLASS],
            id: r[ID],
            size: r[SIZE],
            args,
        })
    }

    /// True if this reply is the answer to `cmd` (same class and id).
    pub fn answers(&self, cmd: Command) -> bool {
        self.class == cmd.class && self.id == cmd.id
    }
}

/// `[major, minor]` → `"v1.2"`.
pub fn firmware(args: &[u8]) -> String {
    format!(
        "v{}.{}",
        args.first().copied().unwrap_or(0),
        args.get(1).copied().unwrap_or(0)
    )
}

/// ASCII up to the first NUL, trimmed; `None` if empty or not printable.
pub fn serial(args: &[u8]) -> Option<String> {
    let end = args.iter().position(|&b| b == 0).unwrap_or(args.len());
    let s = std::str::from_utf8(&args[..end]).ok()?.trim();
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic())).then(|| s.to_owned())
}

/// Polling-rate code → Hz.
pub fn rate_hz(code: u8) -> Option<u16> {
    match code {
        0x01 => Some(1000),
        0x02 => Some(500),
        0x08 => Some(125),
        _ => None,
    }
}

/// Hz → polling-rate code.
pub fn rate_code(hz: u16) -> Option<u8> {
    match hz {
        1000 => Some(0x01),
        500 => Some(0x02),
        125 => Some(0x08),
        _ => None,
    }
}

/// Effect ids of the extended (class 0x0F) lighting commands.
pub mod effect {
    pub const NONE: u8 = 0x00;
    pub const STATIC: u8 = 0x01;
    pub const BREATHE: u8 = 0x02;
    pub const SPECTRUM: u8 = 0x03;
    pub const WAVE: u8 = 0x04;
    pub const REACTIVE: u8 = 0x05;
    pub const STARLIGHT: u8 = 0x07;
    pub const CUSTOM: u8 = 0x08;
}

/// The SET_EFFECT command and its arguments for `e` on `led`. `None` for
/// effects this codec doesn't build (`Other`).
///
/// Breathe and cycle have no speed on these keyboards: `period_ms` and
/// `intensity` are ignored.
pub fn set_effect(store: u8, led: u8, e: &LightEffect) -> Option<(Command, Vec<u8>)> {
    let head = |id: u8| vec![store, led, id];
    let (args, size) = match *e {
        LightEffect::Off => ([head(effect::NONE), vec![0, 0, 0]].concat(), 6),
        LightEffect::Static(Rgb(r, g, b)) => {
            ([head(effect::STATIC), vec![0, 0, 1, r, g, b]].concat(), 9)
        }
        LightEffect::Breathe {
            color: Rgb(r, g, b),
            ..
        } => ([head(effect::BREATHE), vec![1, 0, 1, r, g, b]].concat(), 9),
        LightEffect::Cycle { .. } => ([head(effect::SPECTRUM), vec![0, 0, 0]].concat(), 6),
        LightEffect::Other(_) => return None,
    };
    Some((SET_EFFECT.sized(size), args))
}

/// Decodes GET_EFFECT arguments `[store, led, effect, p1, p2, colours, r, g, b, …]`.
pub fn effect_of(args: &[u8]) -> Option<LightEffect> {
    let id = *args.get(2)?;
    let colour = || {
        let c = args.get(6..9)?;
        Some(Rgb(c[0], c[1], c[2]))
    };
    Some(match id {
        effect::NONE => LightEffect::Off,
        effect::STATIC => LightEffect::Static(colour()?),
        // Single-colour breathing; random or two-colour is shown as its id.
        effect::BREATHE if args.get(3) == Some(&1) => LightEffect::Breathe {
            color: colour()?,
            period_ms: 0,
            intensity: 0,
        },
        effect::SPECTRUM => LightEffect::Cycle {
            period_ms: 0,
            intensity: 0,
        },
        other => LightEffect::Other(u16::from(other)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply_from(req: &[u8; REPORT_LEN], status: u8, args: &[u8]) -> Vec<u8> {
        let mut r = *req;
        r[STATUS] = status;
        r[ARGS..ARGS + args.len()].copy_from_slice(args);
        r[CRC] = crc(&r);
        r.to_vec()
    }

    #[test]
    fn request_layout_and_checksum() {
        let r = request(0x1F, FIRMWARE, &[]);
        assert_eq!(&r[..9], &[0x00, 0x1F, 0, 0, 0, 0x02, 0x00, 0x81, 0x00]);
        // 0x02 ^ 0x00 ^ 0x81
        assert_eq!(r[CRC], 0x83);
        assert_eq!(r[89], 0);
        let r = request(0x1F, GET_LED_STATE, &[VARSTORE, LED_GAME]);
        assert_eq!(&r[5..11], &[0x03, 0x03, 0x80, 0x01, 0x08, 0x00]);
        // size 0x03 ^ class 0x03 cancel out: 0x80 ^ 0x01 ^ 0x08
        assert_eq!(r[CRC], 0x89);
        assert!(GET_LED_STATE.is_get() && !SET_LED_STATE.is_get());
    }

    /// `(request, answer)` pairs from a `-> / <-` capture.
    fn capture(text: &str) -> Vec<([u8; REPORT_LEN], Vec<u8>)> {
        let frames: Vec<(bool, Vec<u8>)> = text
            .lines()
            .filter_map(|l| {
                let (dir, hex) = l.split_once(' ')?;
                let out = match dir {
                    "->" => true,
                    "<-" => false,
                    _ => return None,
                };
                let bytes = hex
                    .split_whitespace()
                    .map(|b| u8::from_str_radix(b, 16).unwrap())
                    .collect();
                Some((out, bytes))
            })
            .collect();
        frames
            .chunks(2)
            .map(|p| {
                assert!(p[0].0 && !p[1].0, "capture alternates -> and <-");
                (p[0].1.as_slice().try_into().unwrap(), p[1].1.clone())
            })
            .collect()
    }

    #[test]
    fn decodes_the_ornata_v3_tkl_capture() {
        let pairs = capture(include_str!(
            "../../../tests/fixtures/razer/ornata-v3-tkl-02a3-spike.txt"
        ));
        assert_eq!(pairs.len(), 10);
        let mut answers = Vec::new();
        for (req, ans) in &pairs {
            // Our encoder builds exactly the request that was sent.
            let cmd = Command::new(req[CLASS], req[ID], req[SIZE]);
            assert_eq!(&request(0x1F, cmd, &req[ARGS..ARGS + 2]), req);
            let r = Reply::parse(ans).unwrap();
            assert!(r.answers(cmd));
            answers.push(r);
        }
        let [sn, fw, mode, rate, game, fx0, fx5, br0, br5, old_br] = &answers[..] else {
            unreachable!()
        };
        assert_eq!(serial(&sn.args).as_deref(), Some("SI2313F92201691"));
        assert_eq!(firmware(&fw.args), "v1.0");
        assert_eq!((mode.status, mode.args[0]), (Status::Ok, 0));
        // No polling-rate command, and no old (class 0x03) brightness.
        assert_eq!(rate.status, Status::NotSupported);
        assert_eq!(old_br.status, Status::NotSupported);
        assert_eq!(&game.args[..3], &[VARSTORE, LED_GAME, 0], "game mode off");
        let cycle = LightEffect::Cycle {
            period_ms: 0,
            intensity: 0,
        };
        // LED 0 and the backlight LED answer alike.
        assert_eq!(effect_of(&fx0.args), Some(cycle.clone()));
        assert_eq!(effect_of(&fx5.args), Some(cycle));
        assert_eq!((br0.args[2], br5.args[2]), (0x33, 0x33));
    }

    #[test]
    fn parses_replies_and_checks_the_checksum() {
        let req = request(0x1F, FIRMWARE, &[]);
        let ok = Reply::parse(&reply_from(&req, 2, &[1, 3])).unwrap();
        assert_eq!(ok.status, Status::Ok);
        assert!(ok.answers(FIRMWARE) && !ok.answers(SERIAL));
        assert_eq!(firmware(&ok.args), "v1.3");

        let mut bad = reply_from(&req, 2, &[1, 3]);
        bad[CRC] ^= 0xFF;
        assert!(matches!(Reply::parse(&bad), Err(ReplyError::BadCrc { .. })));
        assert_eq!(Reply::parse(&bad[..10]), Err(ReplyError::Short(10)));
        // Not-supported replies aren't checksum-checked.
        bad[STATUS] = 5;
        assert_eq!(Reply::parse(&bad).unwrap().status, Status::NotSupported);
        assert_eq!(Status::from_byte(9), Status::Other(9));
    }

    #[test]
    fn finds_keyboards_by_control_collection() {
        assert_eq!(
            find(0x1532, 0x02A3, 1, 2).map(|k| k.name),
            Some("Razer Ornata V3 Tenkeyless")
        );
        // The same keyboard's typing collection, and other vendors, are not it.
        assert!(find(0x1532, 0x02A3, 1, 6).is_none());
        assert!(find(0x046D, 0x02A3, 1, 2).is_none());
    }

    #[test]
    fn serials() {
        assert_eq!(
            serial(b"PM2345H12345678\0\0\0").as_deref(),
            Some("PM2345H12345678")
        );
        assert_eq!(serial(&[0; 22]), None);
        assert_eq!(serial(&[0xFF, 0xFE, 0]), None);
    }

    #[test]
    fn rates() {
        for hz in [125, 500, 1000] {
            assert_eq!(rate_code(hz).and_then(rate_hz), Some(hz));
        }
        assert_eq!(rate_code(250), None);
        assert_eq!(rate_hz(0x04), None);
    }

    #[test]
    fn effects_round_trip() {
        let red = Rgb(0xFF, 0, 0);
        for e in [
            LightEffect::Off,
            LightEffect::Static(red),
            LightEffect::Breathe {
                color: red,
                period_ms: 0,
                intensity: 0,
            },
            LightEffect::Cycle {
                period_ms: 0,
                intensity: 0,
            },
        ] {
            let (cmd, args) = set_effect(VARSTORE, LED_BACKLIGHT, &e).unwrap();
            assert_eq!((cmd.class, cmd.id), (0x0F, 0x02));
            assert_eq!(usize::from(cmd.size), args.len());
            assert_eq!(effect_of(&args), Some(e));
        }
        let (_, args) = set_effect(VARSTORE, LED_BACKLIGHT, &LightEffect::Static(red)).unwrap();
        assert_eq!(args, [0x01, 0x05, 0x01, 0, 0, 1, 0xFF, 0, 0]);
        assert!(set_effect(VARSTORE, LED_BACKLIGHT, &LightEffect::Other(4)).is_none());
        assert_eq!(
            effect_of(&[1, 5, effect::WAVE, 1, 0x28, 0]),
            Some(LightEffect::Other(4))
        );
        assert_eq!(effect_of(&[1, 5]), None);
    }
}
