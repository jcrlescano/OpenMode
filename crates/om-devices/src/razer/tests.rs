use super::*;
use om_hid::MockTransport;
use om_protocols::razer::{REPORT_LEN, request};

const SPEC: &KeyboardSpec = &razer::ORNATA_V3_TKL;

fn hid() -> HidInfo {
    HidInfo {
        vid: 0x1532,
        pid: 0x02A3,
        usage_page: 1,
        usage: 2,
        ..Default::default()
    }
}

/// The request as it goes on the wire: report id 0, then the report.
fn wire(cmd: Command, args: &[u8]) -> Vec<u8> {
    let mut v = vec![0];
    v.extend_from_slice(&request(SPEC.txn, cmd, args));
    v
}

/// The device's answer: the request echoed with `status` and reply arguments.
fn answer(cmd: Command, status: u8, args: &[u8]) -> Vec<u8> {
    let mut r = request(SPEC.txn, cmd, args);
    r[0] = status;
    r[REPORT_LEN - 2] = razer::crc(&r);
    let mut v = vec![0];
    v.extend_from_slice(&r);
    v
}

/// One request and its successful answer. GET requests carry the selector
/// bytes; the reply carries them followed by the value.
fn ok(m: MockTransport, cmd: Command, req: &[u8], reply: &[u8]) -> MockTransport {
    m.exchange(&wire(cmd, req), &answer(cmd, 2, reply))
}

fn serial(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.resize(22, 0);
    v
}

fn opened(m: MockTransport) -> MockTransport {
    let m = ok(m, razer::SERIAL, &[], &serial("PM2241H01234567"));
    ok(m, razer::FIRMWARE, &[], &[1, 2])
}

fn open(m: MockTransport) -> Box<dyn Endpoint> {
    RAZER.open(Box::new(m), &mut crate::no_siblings).unwrap()
}

const SEL: [u8; 2] = [razer::VARSTORE, razer::LED_ZERO];

fn effect_reply(effect: u8, p1: u8, rgb: [u8; 3]) -> Vec<u8> {
    let [r, g, b] = rgb;
    vec![SEL[0], SEL[1], effect, p1, 0, 1, r, g, b]
}

#[test]
fn opens_with_serial_and_firmware() {
    let mut ep = open(opened(MockTransport::new(hid())));
    let devs = ep.devices();
    let d = &devs[0];
    assert_eq!(d.info().name, "Razer Ornata V3 Tenkeyless");
    assert_eq!(d.info().key.as_str(), "1532:02a3/PM2241H01234567");
    assert_eq!(d.info().kind, DeviceKind::Keyboard);
    assert_eq!(d.info().support, Support::Verified);
}

#[test]
fn busy_answers_are_read_again() {
    let m = MockTransport::new(hid())
        .expect(&wire(razer::SERIAL, &[]))
        .reply(&answer(razer::SERIAL, 1, &[]))
        .reply(&answer(razer::SERIAL, 2, &serial("X1")));
    let m = ok(m, razer::FIRMWARE, &[], &[1, 0]);
    let mut ep = open(m);
    assert_eq!(ep.devices()[0].info().key.as_str(), "1532:02a3/X1");
}

#[test]
fn no_answer_means_not_ready() {
    let m = MockTransport::new(hid())
        .expect(&wire(razer::SERIAL, &[]))
        .reply(&answer(razer::SERIAL, 3, &[]));
    assert!(RAZER.open(Box::new(m), &mut crate::no_siblings).is_err());
}

#[test]
fn reads_and_writes_settings() {
    let mut m = opened(MockTransport::new(hid()));
    // Reads: effect (static red), colour, brightness 50% (0x80), game mode off.
    m = ok(
        m,
        razer::GET_EFFECT,
        &SEL,
        &effect_reply(1, 0, [0xFF, 0, 0]),
    );
    m = ok(
        m,
        razer::GET_EFFECT,
        &SEL,
        &effect_reply(1, 0, [0xFF, 0, 0]),
    );
    m = ok(m, razer::GET_BRIGHTNESS, &SEL, &[SEL[0], SEL[1], 0x80]);
    m = ok(
        m,
        razer::GET_LED_STATE,
        &[razer::VARSTORE, razer::LED_GAME],
        &[razer::VARSTORE, razer::LED_GAME, 0],
    );
    // Writes: brightness 100% (0xFF), game mode on, colour blue (static: re-sent).
    let full = [SEL[0], SEL[1], 0xFF];
    m = ok(m, razer::SET_BRIGHTNESS, &full, &full);
    let game = [razer::VARSTORE, razer::LED_GAME, 1];
    m = ok(m, razer::SET_LED_STATE, &game, &game);
    m = ok(
        m,
        razer::GET_EFFECT,
        &SEL,
        &effect_reply(1, 0, [0xFF, 0, 0]),
    );
    // Any colour, not just a named one.
    let blue = [SEL[0], SEL[1], 1, 0, 0, 1, 0x33, 0x66, 0xFF];
    m = ok(m, razer::SET_EFFECT.sized(9), &blue, &blue);
    // Effect to spectrum: no colour on the wire.
    let spectrum = [SEL[0], SEL[1], 3, 0, 0, 0];
    m = ok(m, razer::SET_EFFECT, &spectrum, &spectrum);
    // Colour while spectrum: remembered, nothing written after the read.
    m = ok(m, razer::GET_EFFECT, &SEL, &[SEL[0], SEL[1], 3, 0, 0, 0]);
    // Then breathing picks up that colour.
    let breathe = [SEL[0], SEL[1], 2, 1, 0, 1, 0xFF, 0x80, 0];
    m = ok(m, razer::SET_EFFECT.sized(9), &breathe, &breathe);

    let mut ep = open(m);
    let mut devs = ep.devices();
    let s = devs[0].settings().unwrap();
    let ids_: Vec<_> = s.describe().iter().map(|d| d.id).collect();
    assert_eq!(ids_, vec![EFFECT, COLOR, BRIGHTNESS, GAME_MODE]);
    assert_eq!(s.get(EFFECT).unwrap(), Value::Int(1));
    assert_eq!(s.get(COLOR).unwrap(), Value::Int(0xFF0000));
    assert_eq!(s.get(BRIGHTNESS).unwrap(), Value::Int(50));
    assert_eq!(s.get(GAME_MODE).unwrap(), Value::Bool(false));
    assert_eq!(s.get(ids::REPORT_RATE), Err(Error::Unsupported));

    // Invalid values never reach the wire.
    assert!(s.set(BRIGHTNESS, Value::Int(101)).is_err());
    assert!(
        s.set(COLOR, Value::Int(0x100_0000)).is_err(),
        "not an RGB colour"
    );
    assert!(s.set(EFFECT, Value::Int(4)).is_err());

    s.set(BRIGHTNESS, Value::Int(100)).unwrap();
    s.set(GAME_MODE, Value::Bool(true)).unwrap();
    s.set(COLOR, Value::Int(0x3366FF)).unwrap();
    s.set(EFFECT, Value::Int(3)).unwrap();
    s.set(COLOR, Value::Int(0xFF8000)).unwrap();
    s.set(EFFECT, Value::Int(2)).unwrap();
}

#[test]
fn not_supported_is_unsupported() {
    let m = opened(MockTransport::new(hid())).exchange(
        &wire(razer::GET_BRIGHTNESS, &SEL),
        &answer(razer::GET_BRIGHTNESS, 5, &SEL),
    );
    let mut ep = open(m);
    let mut devs = ep.devices();
    let s = devs[0].settings().unwrap();
    assert_eq!(s.get(BRIGHTNESS), Err(Error::Unsupported));
}

#[test]
fn lighting_zone_takes_any_colour() {
    let odd = [SEL[0], SEL[1], 1, 0, 0, 1, 0x12, 0x34, 0x56];
    let m = ok(
        opened(MockTransport::new(hid())),
        razer::SET_EFFECT.sized(9),
        &odd,
        &odd,
    );
    let m = ok(m, razer::GET_EFFECT, &SEL, &odd);
    let mut ep = open(m);
    let mut devs = ep.devices();
    let l = devs[0].lighting().unwrap();
    assert_eq!(l.zones().unwrap().len(), 1);
    let e = LightEffect::Static(Rgb(0x12, 0x34, 0x56));
    l.set(0, &e).unwrap();
    assert_eq!(l.get(0).unwrap(), Some(e));
    assert!(l.get(1).is_err());
}

#[test]
fn brightness_percent_round_trips() {
    for p in 0..=100 {
        assert_eq!(byte_to_pct(pct_to_byte(p)), p);
    }
    assert_eq!(pct_to_byte(100), 255);
    assert_eq!(pct_to_byte(0), 0);
    assert_eq!(rgb_int(int_rgb(0x12_34_56)), 0x12_34_56);
}

#[test]
fn replays_captured_om_get() {
    let text = include_str!("../../../../tests/fixtures/razer/ornata-v3-tkl-02a3-get.txt");
    let mut m = MockTransport::new(hid());
    for line in text.lines() {
        let Some((dir @ ("->" | "<-"), hex)) = line.split_once(' ') else {
            continue;
        };
        let bytes: Vec<u8> = hex
            .split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect();
        m = if dir == "->" {
            m.expect(&bytes)
        } else {
            m.reply(&bytes)
        };
    }
    let mut ep = open(m);
    let mut devs = ep.devices();
    assert_eq!(devs[0].info().key.as_str(), "1532:02a3/SI2313F92201691");
    let s = devs[0].settings().unwrap();
    assert_eq!(s.get(EFFECT), Ok(Value::Int(3)), "spectrum");
    // Spectrum has no colour: the one the next colour effect would use.
    assert_eq!(s.get(COLOR), Ok(Value::Int(0x00FF00)));
    assert_eq!(s.get(BRIGHTNESS), Ok(Value::Int(20)));
    assert_eq!(s.get(GAME_MODE), Ok(Value::Bool(false)));
}

#[test]
fn colour_matters_only_for_colour_effects() {
    let d = descs(SPEC);
    let labels: Vec<_> = d.iter().map(|x| x.label).collect();
    assert_eq!(
        labels,
        [
            "Effect",
            "Colour",
            "Brightness",
            "Game mode (Windows key off)"
        ]
    );
    let dep = d[1].depends_on.expect("colour depends on the effect");
    assert_eq!(dep.id, EFFECT);
    assert!(dep.met_by(Some(Value::Int(1))), "static");
    assert!(dep.met_by(Some(Value::Int(2))), "breathing");
    assert!(!dep.met_by(Some(Value::Int(3))), "spectrum");
    assert!(!dep.met_by(Some(Value::Int(0))), "off");
    assert!(!dep.met_by(None), "unknown effect");
    assert!(
        d.iter()
            .filter(|x| x.id != COLOR)
            .all(|x| x.depends_on.is_none())
    );
}
