use op_core::{ChargeState, Connection, DeviceKind, Error};
use op_hid::{HidInfo, MockTransport};
use op_protocols::hidpp::{SW_ID, encode};

use super::*;
use crate::DeviceEvent;

fn req(dev: u8, feat: u8, func: u8, params: &[u8]) -> Vec<u8> {
    encode(dev, feat, func, params).to_vec()
}

fn reply(dev: u8, feat: u8, func: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = vec![0x11, dev, feat, (func << 4) | SW_ID];
    v.extend_from_slice(payload);
    v.resize(20, 0);
    v
}

fn pad(bytes: &[u8]) -> Vec<u8> {
    let mut v = bytes.to_vec();
    v.resize(20, 0);
    v
}

fn receiver(pid: u16, usage: u16) -> HidInfo {
    HidInfo {
        vid: 0x046D,
        pid,
        usage_page: 0xFF00,
        usage,
        in_len: if usage == 2 { 20 } else { 7 },
        out_len: if usage == 2 { 20 } else { 7 },
        serial: Some("315236653432".into()),
        interface: 2,
        ..Default::default()
    }
}

/// The SUPERLIGHT 2 discovery on slot 1, with the bytes seen in S1/S3.
/// The name feature index (3) is made up; the rest is captured.
fn superlight2_discovery(m: MockTransport) -> MockTransport {
    m.exchange(&req(1, 0, 1, &[0, 0, 0xAA]), &reply(1, 0, 1, &[4, 2, 0xAA]))
        .exchange(&req(1, 0, 0, &[0x00, 0x05]), &reply(1, 0, 0, &[0x03, 0, 0]))
        .exchange(&req(1, 3, 0, &[]), &reply(1, 3, 0, &[7]))
        .exchange(&req(1, 3, 1, &[0]), &reply(1, 3, 1, b"PRO X 2"))
        .exchange(&req(1, 3, 2, &[]), &reply(1, 3, 2, &[3]))
        .exchange(
            &req(1, 0, 0, &[0x10, 0x04]),
            &reply(1, 0, 0, &[0x06, 0x00, 0x05]),
        )
}

#[test]
fn superlight2_on_lightspeed_receiver() {
    let long = superlight2_discovery(MockTransport::new(receiver(0xC54D, 2))).exchange(
        &req(1, 6, 1, &[]),
        &reply(1, 6, 1, &[0x31, 0x04, 0x00, 0x00]),
    );
    let mut ep = HidppEndpoint::open(Box::new(long), None).unwrap();

    let d = &ep.hidpp_devices()[0];
    assert_eq!(d.index(), 1);
    assert_eq!(d.protocol(), (4, 2));
    assert_eq!(d.feature_index(0x1004), Some(6));
    assert_eq!(d.info().name, "PRO X 2");
    assert_eq!(d.info().kind, DeviceKind::Mouse);
    assert_eq!(d.info().key.as_str(), "046d:c54d/315236653432.1");

    let mut devs = ep.devices();
    assert_eq!(devs.len(), 1);
    let r = devs[0].battery().unwrap().read().unwrap();
    assert_eq!(r.percent, 49);
    assert_eq!(r.charge, ChargeState::Discharging);
    assert_eq!(r.source, "hidpp 0x1004");
    assert_eq!(devs[0].connection(), Connection::Connected);
}

#[test]
fn asleep_at_open_then_wakes_and_pushes() {
    // The receiver answers the ping for a sleeping mouse with a HID++ 1.0
    // error on the *short* collection.
    let long = superlight2_discovery(MockTransport::new(receiver(0xC54D, 2)).expect(&req(
        1,
        0,
        1,
        &[0, 0, 0xAA],
    )));
    // `silence` = nothing queued when the client drains before writing.
    let short = MockTransport::new(receiver(0xC54D, 1))
        .silence()
        .reply(&[0x10, 0x01, 0x8F, 0x00, 0x1A, 0x09, 0x00]);
    let mut ep = HidppEndpoint::open(Box::new(long), Some(Box::new(short))).unwrap();
    assert!(ep.client.has_short());

    {
        let mut devs = ep.devices();
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].connection(), Connection::Asleep);
        assert_eq!(devs[0].info().name, "Logitech wireless device");
        assert!(devs[0].battery().is_none());
    }

    // Receiver: "slot 1 linked" -> rediscovery.
    let ev = ep.on_input(&[0x10, 0x01, 0x41, 0x0E, 0x02, 0x9B, 0x40]);
    assert!(ev.contains(&DeviceEvent::DevicesChanged));
    assert!(ev.iter().any(|e| matches!(
        e,
        DeviceEvent::Connection {
            state: Connection::Connected,
            ..
        }
    )));
    assert_eq!(ep.hidpp_devices()[0].info().name, "PRO X 2");

    // Battery push: 0x1004 index 6, fn 0, sw_id 0.
    let mut push = vec![0x11, 0x01, 0x06, 0x00, 0x30, 0x04, 0x00, 0x00];
    push.resize(20, 0);
    match &ep.on_input(&push)[..] {
        [DeviceEvent::Battery { reading, key }] => {
            assert_eq!(reading.percent, 48);
            assert_eq!(key.as_str(), "046d:c54d/315236653432.1");
        }
        other => panic!("unexpected {other:?}"),
    }

    // Our own reply (sw_id 0x0A) is not a push.
    assert!(ep.on_input(&reply(1, 6, 0, &[0x30, 4, 0, 0])).is_empty());

    // Receiver: "slot 1 link lost" -> asleep.
    let ev = ep.on_input(&[0x10, 0x01, 0x41, 0x0E, 0x42, 0x9B, 0x40]);
    assert!(matches!(
        &ev[..],
        [DeviceEvent::Connection {
            state: Connection::Asleep,
            ..
        }]
    ));
    assert_eq!(ep.hidpp_devices()[0].connection(), Connection::Asleep);
}

#[test]
fn wired_device_falls_back_to_battery_status() {
    let wired = HidInfo {
        pid: 0xC09B,
        serial: None,
        ..receiver(0xC09B, 2)
    };
    let m = MockTransport::new(wired)
        .exchange(
            &req(0xFF, 0, 1, &[0, 0, 0xAA]),
            &reply(0xFF, 0, 1, &[4, 2, 0xAA]),
        )
        .exchange(
            &req(0xFF, 0, 0, &[0x00, 0x05]),
            &reply(0xFF, 0, 0, &[0, 0, 0]),
        )
        .exchange(
            &req(0xFF, 0, 0, &[0x10, 0x04]),
            &reply(0xFF, 0, 0, &[0, 0, 0]),
        )
        .exchange(
            &req(0xFF, 0, 0, &[0x10, 0x00]),
            &reply(0xFF, 0, 0, &[0x07, 0, 0]),
        )
        .exchange(&req(0xFF, 7, 0, &[]), &reply(0xFF, 7, 0, &[80, 60, 1]));
    let mut ep = HIDPP.open(Box::new(m), &mut crate::no_siblings).unwrap();
    let mut devs = ep.devices();
    assert_eq!(devs[0].info().key.as_str(), "046d:c09b/hid.255");
    assert_eq!(devs[0].info().name, "Logitech wireless device");
    let r = devs[0].battery().unwrap().read().unwrap();
    assert_eq!(
        (r.percent, r.charge, r.source),
        (80, ChargeState::Charging, "hidpp 0x1000")
    );
}

#[test]
fn battery_errors_map_to_states() {
    let long = superlight2_discovery(MockTransport::new(receiver(0xC54D, 2)))
        .exchange(
            &req(1, 6, 1, &[]),
            &pad(&[0x11, 0x01, 0xFF, 0x06, 0x1A, 0x09]),
        )
        .exchange(
            &req(1, 6, 1, &[]),
            &pad(&[0x11, 0x01, 0xFF, 0x06, 0x1A, 0x05]),
        );
    let mut ep = HidppEndpoint::open(Box::new(long), None).unwrap();
    let mut devs = ep.devices();
    let d = &mut devs[0];
    assert_eq!(d.battery().unwrap().read(), Err(Error::Asleep));
    assert_eq!(d.connection(), Connection::Asleep);
    assert_eq!(
        d.battery().unwrap().read(),
        Err(Error::Device { code: 0x05 })
    );
}

#[test]
fn other_traffic_is_skipped_and_notifications_kept() {
    // While waiting for the ping reply: G HUB's reply (sw_id 0x03) and a
    // battery push (sw_id 0) arrive first.
    let long = MockTransport::new(receiver(0xC54D, 2))
        .expect(&req(1, 0, 1, &[0, 0, 0xAA]))
        .reply(&pad(&[0x11, 0x01, 0x00, 0x13, 0x04, 0x02, 0xAA]))
        .reply(&pad(&[0x11, 0x01, 0x06, 0x00, 0x2F, 0x04, 0x00, 0x00]))
        .reply(&reply(1, 0, 1, &[4, 2, 0xAA]))
        .exchange(&req(1, 0, 0, &[0x00, 0x05]), &reply(1, 0, 0, &[0, 0, 0]))
        .exchange(&req(1, 0, 0, &[0x10, 0x04]), &reply(1, 0, 0, &[0x06, 0, 5]));
    let mut ep = HidppEndpoint::open(Box::new(long), None).unwrap();
    match &ep.pending()[..] {
        [DeviceEvent::Battery { reading, .. }] => assert_eq!(reading.percent, 47),
        other => panic!("unexpected {other:?}"),
    }
    assert!(ep.pending().is_empty());
}

#[test]
fn multi_slot_receiver_skips_empty_slots() {
    let mut m = MockTransport::new(receiver(0xC548, 2));
    for slot in 1..=6u8 {
        m = m.exchange(
            &req(slot, 0, 1, &[0, 0, 0xAA]),
            &pad(&[0x11, slot, 0xFF, 0x00, 0x1A, 0x09]),
        );
    }
    let mut ep = HidppEndpoint::open(Box::new(m), None).unwrap();
    assert!(ep.devices().is_empty());
}

/// Parses a `->` / `<-` hex fixture into a mock script.
fn script_from_fixture(info: HidInfo, text: &str) -> MockTransport {
    let mut m = MockTransport::new(info);
    for line in text.lines().map(str::trim) {
        let (dir, hex) = match line.split_once(' ') {
            Some((d @ ("->" | "<-"), h)) => (d, h),
            _ => continue,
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
    m
}

#[test]
fn replays_captured_superlight2_read() {
    let text = include_str!("../../../../tests/fixtures/logitech/superlight2-c54d-read.txt");
    let m = script_from_fixture(receiver(0xC54D, 2), text);
    let mut ep = HidppEndpoint::open(Box::new(m), None).unwrap();
    let d = &ep.hidpp_devices()[0];
    assert_eq!(d.info().name, "PRO X 2");
    assert_eq!(d.info().kind, DeviceKind::Mouse);
    assert_eq!(d.protocol(), (4, 2));
    assert_eq!(d.feature_index(0x0005), Some(0x03));
    assert_eq!(d.feature_index(0x1004), Some(0x06));
    let mut devs = ep.devices();
    let r = devs[0].battery().unwrap().read().unwrap();
    assert_eq!((r.percent, r.charge), (49, ChargeState::Discharging));
}
