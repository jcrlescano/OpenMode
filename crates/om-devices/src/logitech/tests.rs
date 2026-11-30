use om_core::{ButtonAction, ChargeState, Connection, DeviceKind, Error};
use om_hid::{HidInfo, MockTransport};
use om_protocols::hidpp::{SW_ID, encode};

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
        // Controls, with the replies captured in spike S3.
        .exchange(&req(1, 0, 0, &[0x22, 0x02]), &reply(1, 0, 0, &[0x09, 0, 0]))
        .exchange(&req(1, 9, 1, &[0]), &reply(1, 9, 1, &hex("00 05 0F")))
        .exchange(
            &req(1, 9, 2, &[0, 0, 0]),
            &reply(
                1,
                9,
                2,
                &hex("00 00 00 00 64 E0 01 00 C8 E0 02 01 F4 E0 05 03"),
            ),
        )
        .exchange(
            &req(1, 9, 2, &[0, 0, 1]),
            &reply(
                1,
                9,
                2,
                &hex("00 00 01 E8 E0 0A 07 D0 E0 14 13 88 E0 32 27 10"),
            ),
        )
        .exchange(
            &req(1, 9, 2, &[0, 0, 2]),
            &reply(
                1,
                9,
                2,
                &hex("00 00 02 E0 64 4E 20 E0 7D 7D 00 E0 C8 AB E0 00"),
            ),
        )
        .exchange(&req(1, 9, 2, &[0, 0, 3]), &reply(1, 9, 2, &hex("00 00 03")))
        .exchange(&req(1, 0, 0, &[0x80, 0x61]), &reply(1, 0, 0, &[0x0C, 0, 0]))
        .exchange(&req(1, 0xC, 1, &[1]), &reply(1, 0xC, 1, &[0x00, 0x7F]))
        .exchange(&req(1, 0, 0, &[0x81, 0x00]), &reply(1, 0, 0, &[0x0D, 0, 0]))
}

fn hex(s: &str) -> Vec<u8> {
    s.split_whitespace()
        .map(|b| u8::from_str_radix(b, 16).unwrap())
        .collect()
}

/// A device without 0x2202, 0x8061 or 0x8100.
fn no_controls(m: MockTransport, dev: u8) -> MockTransport {
    m.exchange(
        &req(dev, 0, 0, &[0x22, 0x02]),
        &reply(dev, 0, 0, &[0, 0, 0]),
    )
    .exchange(
        &req(dev, 0, 0, &[0x80, 0x61]),
        &reply(dev, 0, 0, &[0, 0, 0]),
    )
    .exchange(
        &req(dev, 0, 0, &[0x81, 0x00]),
        &reply(dev, 0, 0, &[0, 0, 0]),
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
    let m = no_controls(
        MockTransport::new(wired)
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
            ),
        0xFF,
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
    let long = no_controls(
        MockTransport::new(receiver(0xC54D, 2))
            .expect(&req(1, 0, 1, &[0, 0, 0xAA]))
            .reply(&pad(&[0x11, 0x01, 0x00, 0x13, 0x04, 0x02, 0xAA]))
            .reply(&pad(&[0x11, 0x01, 0x06, 0x00, 0x2F, 0x04, 0x00, 0x00]))
            .reply(&reply(1, 0, 1, &[4, 2, 0xAA]))
            .exchange(&req(1, 0, 0, &[0x00, 0x05]), &reply(1, 0, 0, &[0, 0, 0]))
            .exchange(&req(1, 0, 0, &[0x10, 0x04]), &reply(1, 0, 0, &[0x06, 0, 5])),
        1,
    );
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
    assert_eq!(d.feature_index(0x2202), Some(0x09));
    assert_eq!(d.feature_index(0x8061), Some(0x0C));
    assert_eq!(d.feature_index(0x8100), Some(0x0D));
    let mut devs = ep.devices();
    let caps = devs[0].dpi().unwrap().caps();
    assert_eq!(
        (caps.min(), caps.max(), caps.ranges.len()),
        (100, 44_000, 9)
    );
    assert_eq!(devs[0].settings().unwrap().describe().len(), 2);
    let r = devs[0].battery().unwrap().read().unwrap();
    assert_eq!((r.percent, r.charge), (47, ChargeState::Discharging));
}

#[test]
fn superlight2_dpi_and_settings() {
    use om_core::{DpiStage, DpiState, Value, ids};
    let long = superlight2_discovery(MockTransport::new(receiver(0xC54D, 2)))
        // dpi().get(): captured S3 parameters, 1600 DPI.
        .exchange(
            &req(1, 9, 5, &[0]),
            &reply(1, 9, 5, &hex("00 06 40 07 D0 06 40 07 D0 02")),
        )
        // settings: rate (index 3 = 1000 Hz), mode (2 = host).
        .exchange(&req(1, 0xC, 2, &[1]), &reply(1, 0xC, 2, &[3]))
        .exchange(&req(1, 0xD, 2, &[]), &reply(1, 0xD, 2, &[2]))
        // dpi().set(800): read LOD, write X/Y/LOD, read back.
        .exchange(
            &req(1, 9, 5, &[0]),
            &reply(1, 9, 5, &hex("00 06 40 07 D0 06 40 07 D0 02")),
        )
        .exchange(
            &req(1, 9, 6, &[0, 0x03, 0x20, 0x03, 0x20, 2]),
            &reply(1, 9, 6, &[0]),
        )
        .exchange(
            &req(1, 9, 5, &[0]),
            &reply(1, 9, 5, &hex("00 03 20 07 D0 03 20 07 D0 02")),
        )
        // settings.set(report_rate, 500): index 2.
        .exchange(&req(1, 0xC, 3, &[2]), &reply(1, 0xC, 3, &[]));
    let mut ep = HidppEndpoint::open(Box::new(long), None).unwrap();
    let mut devs = ep.devices();
    let d = &mut devs[0];

    let dpi = d.dpi().unwrap();
    let caps = dpi.caps();
    assert_eq!(
        (caps.min(), caps.max(), caps.max_stages, caps.separate_xy),
        (100, 44_000, 1, true)
    );
    assert_eq!(dpi.get().unwrap().current(), Some(DpiStage::uniform(1600)));

    let s = d.settings().unwrap();
    let ids_: Vec<_> = s.describe().iter().map(|d| d.id).collect();
    assert_eq!(ids_, vec![ids::REPORT_RATE, ids::HOST_MODE]);
    match s.find(ids::REPORT_RATE).unwrap().kind {
        om_core::SettingKind::Choice(c) => assert_eq!(c.len(), 7),
        k => panic!("{k:?}"),
    }
    assert_eq!(s.get(ids::REPORT_RATE).unwrap(), Value::Int(1000));
    assert_eq!(s.get(ids::HOST_MODE).unwrap(), Value::Bool(true));

    let dpi = d.dpi().unwrap();
    // Not a sensor value: rejected before anything is written.
    let bad = DpiState {
        stages: vec![DpiStage::uniform(803)],
        active: 0,
    };
    assert!(dpi.set(&bad).is_err());
    dpi.set(&DpiState {
        stages: vec![DpiStage::uniform(800)],
        active: 0,
    })
    .unwrap();

    let s = d.settings().unwrap();
    assert!(s.set(ids::REPORT_RATE, Value::Int(300)).is_err());
    s.set(ids::REPORT_RATE, Value::Int(500)).unwrap();
}

#[test]
fn dpi_readback_mismatch_is_an_error() {
    use om_core::{DpiStage, DpiState};
    let long = superlight2_discovery(MockTransport::new(receiver(0xC54D, 2)))
        .exchange(
            &req(1, 9, 5, &[0]),
            &reply(1, 9, 5, &hex("00 06 40 07 D0 06 40 07 D0 02")),
        )
        .exchange(
            &req(1, 9, 6, &[0, 0x03, 0x20, 0x03, 0x20, 2]),
            &reply(1, 9, 6, &[0]),
        )
        // The mouse ignored the write (e.g. onboard mode): still 1600.
        .exchange(
            &req(1, 9, 5, &[0]),
            &reply(1, 9, 5, &hex("00 06 40 07 D0 06 40 07 D0 02")),
        );
    let mut ep = HidppEndpoint::open(Box::new(long), None).unwrap();
    let mut devs = ep.devices();
    let err = devs[0].dpi().unwrap().set(&DpiState {
        stages: vec![DpiStage::uniform(800)],
        active: 0,
    });
    assert!(matches!(err, Err(Error::Protocol(_))), "{err:?}");
}

#[test]
fn button_spy_turns_forward_off_and_reports_presses() {
    // Discovery, then what the engine does to start DPI stages on button 5
    // (index 0x0E and the reports as seen on the SUPERLIGHT 2, docs/protocols/logitech-hidpp.md).
    let long = superlight2_discovery(MockTransport::new(receiver(0xC54D, 2)))
        .exchange(&req(1, 0, 0, &[0x81, 0x10]), &reply(1, 0, 0, &[0x0E, 0, 0]))
        .exchange(&req(1, 0x0E, 0, &[]), &reply(1, 0x0E, 0, &[5]))
        .exchange(&req(1, 0x0E, 4, &[1, 2, 3, 4, 0]), &reply(1, 0x0E, 4, &[]))
        .exchange(&req(1, 0x0E, 0, &[]), &reply(1, 0x0E, 0, &[5]))
        .exchange(&req(1, 0x0E, 3, &[]), &reply(1, 0x0E, 3, &[1, 2, 3, 4, 0]))
        .exchange(&req(1, 0x0E, 1, &[]), &reply(1, 0x0E, 1, &[]));
    let mut ep = HidppEndpoint::open(Box::new(long), None).unwrap();
    {
        let mut devs = ep.devices();
        let spy = devs[0].button_spy().expect("a HID++ 2.0 mouse");
        assert_eq!(spy.button_count().unwrap(), 5);
        spy.set_button_mapping(&[1, 2, 3, 4, 0]).unwrap();
        spy.set_spy(true).unwrap();
    }
    match &ep.on_input(&pad(&[0x11, 0x01, 0x0E, 0x00, 0x00, 0x10]))[..] {
        [DeviceEvent::Buttons { key, held }] => {
            assert_eq!(key.as_str(), "046d:c54d/315236653432.1");
            assert_eq!(held, &[5]);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn buttons_over_8110_swap_back_and_forward_and_divert() {
    // No 0x1B04 on the SUPERLIGHT 2, so the 0x8110 mapping is used.
    let long = superlight2_discovery(MockTransport::new(receiver(0xC54D, 2)))
        .exchange(&req(1, 0, 0, &[0x1B, 0x04]), &reply(1, 0, 0, &[0, 0, 0]))
        .exchange(&req(1, 0, 0, &[0x81, 0x10]), &reply(1, 0, 0, &[0x0E, 0, 0]))
        .exchange(&req(1, 0x0E, 0, &[]), &reply(1, 0x0E, 0, &[5]))
        // apply: read the mapping, write back/forward swapped and the wheel
        // diverted, read it back, start the spy.
        .exchange(&req(1, 0x0E, 0, &[]), &reply(1, 0x0E, 0, &[5]))
        .exchange(&req(1, 0x0E, 3, &[]), &reply(1, 0x0E, 3, &[1, 2, 3, 4, 5]))
        .exchange(&req(1, 0x0E, 4, &[1, 2, 0, 5, 4]), &reply(1, 0x0E, 4, &[]))
        .exchange(&req(1, 0x0E, 0, &[]), &reply(1, 0x0E, 0, &[5]))
        .exchange(&req(1, 0x0E, 3, &[]), &reply(1, 0x0E, 3, &[1, 2, 0, 5, 4]))
        .exchange(&req(1, 0x0E, 1, &[]), &reply(1, 0x0E, 1, &[]))
        // actions
        .exchange(&req(1, 0x0E, 0, &[]), &reply(1, 0x0E, 0, &[5]))
        .exchange(&req(1, 0x0E, 3, &[]), &reply(1, 0x0E, 3, &[1, 2, 0, 5, 4]))
        // reset: normal mapping, spy off
        .exchange(&req(1, 0x0E, 0, &[]), &reply(1, 0x0E, 0, &[5]))
        .exchange(&req(1, 0x0E, 3, &[]), &reply(1, 0x0E, 3, &[1, 2, 0, 5, 4]))
        .exchange(&req(1, 0x0E, 4, &[1, 2, 3, 4, 5]), &reply(1, 0x0E, 4, &[]))
        .exchange(&req(1, 0x0E, 0, &[]), &reply(1, 0x0E, 0, &[5]))
        .exchange(&req(1, 0x0E, 3, &[]), &reply(1, 0x0E, 3, &[1, 2, 3, 4, 5]))
        .exchange(&req(1, 0x0E, 2, &[]), &reply(1, 0x0E, 2, &[]));
    let mut ep = HidppEndpoint::open(Box::new(long), None).unwrap();
    let mut devs = ep.devices();
    let b = devs[0].buttons().expect("a HID++ 2.0 mouse");
    let controls = b.controls().unwrap();
    assert_eq!(controls.len(), 5);
    assert_eq!(controls[3].name, "Back");
    assert_eq!(controls[3].targets[0].0, 4, "own id first");
    assert!(controls[3].can_off && controls[3].can_divert);
    b.apply(&[
        (4, ButtonAction::Remap(5)),
        (5, ButtonAction::Remap(4)),
        (3, ButtonAction::Divert),
    ])
    .unwrap();
    assert_eq!(
        b.actions().unwrap(),
        vec![
            (1, ButtonAction::Default),
            (2, ButtonAction::Default),
            (3, ButtonAction::Divert),
            (4, ButtonAction::Remap(5)),
            (5, ButtonAction::Remap(4)),
        ]
    );
    assert!(b.apply(&[(9, ButtonAction::Off)]).is_err(), "no button 9");
    b.apply(&[]).unwrap();
}

/// A mouse with 0x1B04 at index 7: back (0x53) and forward (0x56) in group 1
/// and remappable onto it, and a divertable DPI switch (0xFD). Documented
/// layout (docs/protocols/logitech-hidpp.md); no capture from real hardware.
fn reprog_mouse(m: MockTransport) -> MockTransport {
    superlight2_discovery(m)
        .exchange(&req(1, 0, 0, &[0x1B, 0x04]), &reply(1, 0, 0, &[0x07, 0, 0]))
        .exchange(&req(1, 7, 0, &[]), &reply(1, 7, 0, &[3]))
        .exchange(
            &req(1, 7, 1, &[0]),
            &reply(1, 7, 1, &hex("00 53 00 53 31 00 01 01 00")),
        )
        .exchange(
            &req(1, 7, 1, &[1]),
            &reply(1, 7, 1, &hex("00 56 00 56 31 00 01 01 00")),
        )
        .exchange(
            &req(1, 7, 1, &[2]),
            &reply(1, 7, 1, &hex("00 FD 00 FD 20 00 00 00 00")),
        )
}

#[test]
fn buttons_over_1b04_remap_divert_and_events() {
    let long = reprog_mouse(MockTransport::new(receiver(0xC54D, 2)))
        // apply: forward -> back, DPI switch diverted; back untouched.
        .exchange(
            &req(1, 7, 2, &[0x00, 0x53]),
            &reply(1, 7, 2, &hex("00 53 00 00 00")),
        )
        .exchange(
            &req(1, 7, 2, &[0x00, 0x56]),
            &reply(1, 7, 2, &hex("00 56 00 00 00")),
        )
        .exchange(
            &req(1, 7, 3, &hex("00 56 00 00 53")),
            &reply(1, 7, 3, &hex("00 56 00 00 53")),
        )
        .exchange(
            &req(1, 7, 2, &[0x00, 0x56]),
            &reply(1, 7, 2, &hex("00 56 00 00 53")),
        )
        .exchange(
            &req(1, 7, 2, &[0x00, 0xFD]),
            &reply(1, 7, 2, &hex("00 FD 00 00 00")),
        )
        .exchange(
            &req(1, 7, 3, &hex("00 FD 03 00 00")),
            &reply(1, 7, 3, &hex("00 FD 03 00 00")),
        )
        .exchange(
            &req(1, 7, 2, &[0x00, 0xFD]),
            &reply(1, 7, 2, &hex("00 FD 01 00 00")),
        )
        // a refused write: the mouse keeps forward on itself
        .exchange(
            &req(1, 7, 2, &[0x00, 0x53]),
            &reply(1, 7, 2, &hex("00 53 00 00 00")),
        )
        .exchange(
            &req(1, 7, 3, &hex("00 53 00 00 56")),
            &reply(1, 7, 3, &hex("00 53 00 00 56")),
        )
        .exchange(
            &req(1, 7, 2, &[0x00, 0x53]),
            &reply(1, 7, 2, &hex("00 53 00 00 00")),
        );
    let mut ep = HidppEndpoint::open(Box::new(long), None).unwrap();
    {
        let mut devs = ep.devices();
        let b = devs[0].buttons().unwrap();
        let controls = b.controls().unwrap();
        assert_eq!(
            controls.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            ["Back", "Forward", "DPI switch"]
        );
        assert_eq!(
            controls[1].targets.iter().map(|t| t.0).collect::<Vec<_>>(),
            [0x56, 0x53]
        );
        assert!(!controls[0].can_off);
        assert!(controls[2].can_divert && controls[2].targets.len() == 1);
        assert!(
            b.apply(&[(0xFD, ButtonAction::Remap(0x53))]).is_err(),
            "not in its group"
        );
        b.apply(&[
            (0x56, ButtonAction::Remap(0x53)),
            (0xFD, ButtonAction::Divert),
        ])
        .unwrap();
        let err = b.apply(&[(0x53, ButtonAction::Remap(0x56))]);
        assert!(matches!(err, Err(Error::Protocol(_))), "{err:?}");
    }
    match &ep.on_input(&pad(&[0x11, 0x01, 0x07, 0x00, 0x00, 0xFD]))[..] {
        [DeviceEvent::Buttons { held, .. }] => assert_eq!(held, &[0xFD]),
        other => panic!("{other:?}"),
    }
}

#[test]
fn buttons_never_leave_the_mouse_without_a_left_click() {
    // Nothing is written: the check comes before any write.
    let long = superlight2_discovery(MockTransport::new(receiver(0xC54D, 2)))
        .exchange(&req(1, 0, 0, &[0x1B, 0x04]), &reply(1, 0, 0, &[0, 0, 0]))
        .exchange(&req(1, 0, 0, &[0x81, 0x10]), &reply(1, 0, 0, &[0x0E, 0, 0]))
        .exchange(&req(1, 0x0E, 0, &[]), &reply(1, 0x0E, 0, &[5]));
    let mut ep = HidppEndpoint::open(Box::new(long), None).unwrap();
    let mut devs = ep.devices();
    let b = devs[0].buttons().unwrap();
    let err = b.apply(&[(1, ButtonAction::Off)]);
    assert!(matches!(err, Err(Error::InvalidValue(_))), "{err:?}");
}

#[test]
fn lighting_over_8070_sets_and_reads_back() {
    // Documented layout (docs/protocols/logitech-hidpp.md); one zone (primary) with off and static.
    let long = superlight2_discovery(MockTransport::new(receiver(0xC54D, 2)))
        .exchange(&req(1, 0, 0, &[0x80, 0x70]), &reply(1, 0, 0, &[0x10, 0, 0]))
        .exchange(&req(1, 0x10, 0, &[]), &reply(1, 0x10, 0, &[1]))
        .exchange(
            &req(1, 0x10, 1, &[0, 0xFF, 0]),
            &reply(1, 0x10, 1, &[0, 0, 1, 2]),
        )
        .exchange(
            &req(1, 0x10, 2, &[0, 0, 0]),
            &reply(1, 0x10, 2, &hex("00 00 00 00 00 01 00 00")),
        )
        .exchange(
            &req(1, 0x10, 2, &[0, 1, 0]),
            &reply(1, 0x10, 2, &hex("00 01 00 01 00 01 00 00")),
        )
        .exchange(
            &req(1, 0x10, 3, &hex("00 01 FF 80 00")),
            &reply(1, 0x10, 3, &[]),
        )
        .exchange(
            &req(1, 0x10, 14, &[0]),
            &reply(1, 0x10, 14, &hex("00 01 FF 80 00")),
        );
    let mut ep = HidppEndpoint::open(Box::new(long), None).unwrap();
    let mut devs = ep.devices();
    let l = devs[0].lighting().expect("a HID++ 2.0 device");
    let zones = l.zones().unwrap();
    assert_eq!(zones.len(), 1);
    assert_eq!(zones[0].location, "Primary");
    assert_eq!(zones[0].effects, ["off", "static"]);
    assert!(zones[0].readable);
    let orange = om_core::LightEffect::Static(om_core::Rgb(0xFF, 0x80, 0));
    assert!(
        l.set(
            0,
            &om_core::LightEffect::Cycle {
                period_ms: 1000,
                intensity: 0
            }
        )
        .is_err(),
        "the zone has no cycle"
    );
    assert!(l.set(3, &orange).is_err(), "no zone 3");
    l.set(0, &orange).unwrap();
}

#[test]
fn lighting_over_8071_is_write_only() {
    let long = superlight2_discovery(MockTransport::new(receiver(0xC54D, 2)))
        .exchange(&req(1, 0, 0, &[0x80, 0x70]), &reply(1, 0, 0, &[0, 0, 0]))
        .exchange(&req(1, 0, 0, &[0x80, 0x71]), &reply(1, 0, 0, &[0x11, 0, 0]))
        .exchange(
            &req(1, 0x11, 0, &[0xFF, 0xFF, 0]),
            &reply(1, 0x11, 0, &[0xFF, 0xFF, 1]),
        )
        .exchange(
            &req(1, 0x11, 0, &[0, 0xFF, 0]),
            &reply(1, 0x11, 0, &[0, 0xFF, 0, 2, 1]),
        )
        .exchange(
            &req(1, 0x11, 0, &[0, 0, 0]),
            &reply(1, 0x11, 0, &hex("00 00 00 01 00 00 00 00")),
        )
        .exchange(
            &req(1, 0x11, 1, &hex("00 00 00 FF 00 00 00 00 00 00 00 00 01")),
            &reply(1, 0x11, 1, &[]),
        );
    let mut ep = HidppEndpoint::open(Box::new(long), None).unwrap();
    let mut devs = ep.devices();
    let l = devs[0].lighting().unwrap();
    let zones = l.zones().unwrap();
    assert_eq!((zones[0].location, zones[0].readable), ("Logo", false));
    assert_eq!(l.get(0).unwrap(), None);
    l.set(0, &om_core::LightEffect::Static(om_core::Rgb(0, 0xFF, 0)))
        .unwrap();
}

/// Scripts the 16-byte reads of one 255-byte sector.
fn script_sector(mut m: MockTransport, sector: u16, bytes: &[u8]) -> MockTransport {
    use om_protocols::hidpp::onboard::{read_params, read_plan};
    for (offset, _) in read_plan(255) {
        let o = usize::from(offset);
        m = m.exchange(
            &req(1, 0x0D, 5, &read_params(sector, offset)),
            &reply(1, 0x0D, 5, &bytes[o..o + 16]),
        );
    }
    m
}

fn sealed(mut s: Vec<u8>) -> Vec<u8> {
    let n = s.len() - 2;
    let crc = om_protocols::hidpp::onboard::crc16(&s[..n]);
    s[n..].copy_from_slice(&crc.to_be_bytes());
    s
}

#[test]
fn onboard_memory_is_read_and_checked() {
    // Documented layout (docs/protocols/logitech-hidpp.md), not a capture: the directory
    // lists profile sectors 1 and 2; sector 2 has a bad CRC.
    let mut dir = vec![0xFF; 255];
    dir[..8].copy_from_slice(&[0x00, 0x01, 0x01, 0x00, 0x00, 0x02, 0x01, 0x00]);
    let dir = sealed(dir);
    let mut p1 = vec![0xFF; 255];
    p1[..5].copy_from_slice(&[1, 0, 0, 0xD0, 0x07]); // 1000 Hz, one stage: 2000 DPI
    p1[5..13].fill(0);
    p1[0xA0..0xD0].fill(0);
    let p1 = sealed(p1);
    let mut p2 = p1.clone();
    p2[3] = 0x20;
    let long = superlight2_discovery(MockTransport::new(receiver(0xC54D, 2)))
        .exchange(
            &req(1, 0x0D, 0, &[]),
            &reply(1, 0x0D, 0, &[1, 3, 1, 2, 0, 5, 16, 0x00, 0xFF, 0x00]),
        )
        .exchange(&req(1, 0x0D, 4, &[]), &reply(1, 0x0D, 4, &[0x00, 0x01]));
    let long = script_sector(long, 0, &dir);
    let long = script_sector(long, 1, &p1);
    let long = script_sector(long, 2, &p2);
    let mut ep = HidppEndpoint::open(Box::new(long), None).unwrap();
    let dump = ep.hidpp_devices_mut()[0].read_onboard().unwrap();
    assert_eq!(dump.description.profile_count, 2);
    assert_eq!(dump.current, Some(1));
    assert!(dump.directory_crc_ok);
    assert_eq!(dump.directory.len(), 2);
    assert_eq!(dump.sectors.len(), 3);
    let first = dump.profiles[0].1.as_ref().unwrap();
    assert!(first.crc_ok);
    assert_eq!(first.dpi, vec![2000]);
    assert_eq!(first.report_rate_hz(), Some(1000));
    assert_eq!(first.buttons.len(), 5);
    assert!(!dump.profiles[1].1.as_ref().unwrap().crc_ok);
}
