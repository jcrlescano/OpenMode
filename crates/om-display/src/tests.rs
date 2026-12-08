use super::*;
use om_protocols::color;

fn info(pnp: &str, instance: &str, edid: Option<Vec<u8>>) -> MonitorInfo {
    MonitorInfo {
        pnp_id: pnp.into(),
        instance: instance.into(),
        friendly_name: "Friendly".into(),
        gdi_name: r"\\.\DISPLAY1".into(),
        gpu: "GPU".into(),
        current: Mode::new(1920, 1080, 179_960),
        modes: vec![Mode::new(1920, 1080, 180_000), Mode::new(1280, 720, 60_000)],
        edid,
        hdr: Some(false),
    }
}

/// A minimal valid EDID: maker `GSM`, product 0x5C8C, numeric serial, optional name.
fn edid(serial: u32, name: Option<&str>) -> Vec<u8> {
    let mut b = vec![0u8; 128];
    b[..8].copy_from_slice(&[0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0]);
    // G=7, S=19, M=13
    let m: u16 = (7 << 10) | (19 << 5) | 13;
    b[8..10].copy_from_slice(&m.to_be_bytes());
    b[10..12].copy_from_slice(&0x5C8Cu16.to_le_bytes());
    b[12..16].copy_from_slice(&serial.to_le_bytes());
    if let Some(n) = name {
        b[72..77].copy_from_slice(&[0, 0, 0, 0xFC, 0]);
        let mut text = n.as_bytes().to_vec();
        text.push(0x0A);
        text.resize(13, b' ');
        b[77..90].copy_from_slice(&text);
    }
    let sum = b.iter().fold(0u8, |a, &x| a.wrapping_add(x));
    b[127] = 0u8.wrapping_sub(sum);
    b
}

#[test]
fn keys_prefer_the_edid_serial_then_the_connector() {
    let with_serial = info("GSM5C8C", "5&1a&0&UID4353", Some(edid(0x1A2B3C, None)));
    assert_eq!(with_serial.key().as_str(), "display:GSM5C8C/001A2B3C");
    let no_serial = info("GSM5C8C", "5&1a&0&UID4353", Some(edid(0, None)));
    assert_eq!(no_serial.key().as_str(), "display:GSM5C8C/UID4353");
    let nothing = info("MSI3DB6", "odd", None);
    assert_eq!(nothing.key().as_str(), "display:MSI3DB6/odd");
}

#[test]
fn names_prefer_the_edid_name() {
    assert_eq!(
        info("GSM5C8C", "x", Some(edid(1, Some("LG ULTRAGEAR")))).name(),
        "LG ULTRAGEAR"
    );
    assert_eq!(info("GSM5C8C", "x", None).name(), "Friendly");
    let mut bare = info("GSM5C8C", "x", None);
    bare.friendly_name.clear();
    assert_eq!(bare.name(), "GSM5C8C");
}

#[test]
fn a_monitor_is_a_device_with_modes() {
    let mut backend = MockDisplays {
        monitors: vec![info("GSM5C8C", "5&1a&0&UID4353", Some(edid(0, Some("LG"))))],
        ramps: vec![(r"\\.\DISPLAY1".into(), color::identity())],
        ..MockDisplays::default()
    };
    let mut list = monitors(&mut backend).unwrap();
    let m = &mut list[0];
    assert_eq!(m.info().kind, DeviceKind::Monitor);
    assert_eq!(m.info().support, Support::Verified);
    assert_eq!((m.info().vid, m.info().pid), (maker_code("GSM"), 0x5C8C));
    assert!(m.settings().is_none());
    let dm = m.display_mode().unwrap();
    assert_eq!(dm.current().unwrap(), Mode::new(1920, 1080, 179_960));
    assert!(dm.modes().unwrap()[0].same_as(&dm.current().unwrap()));
    assert!(color::is_identity(
        &backend.gamma_ramp(r"\\.\DISPLAY1").unwrap()
    ));
    assert!(backend.gamma_ramp(r"\\.\DISPLAY9").is_err());
}

#[test]
fn the_mock_sets_desktops_and_restores_the_saved_layout() {
    use om_core::{Desktop, Scaling};
    let mut mon = info("GSM5C8C", "5&1a&0&UID4353", None);
    mon.modes.push(Mode::new(1280, 960, 180_000));
    let mut backend = MockDisplays {
        monitors: vec![mon],
        ..MockDisplays::default()
    };
    let lg = backend.monitors[0].gdi_name.clone();
    let cs = Desktop::new(1280, 960, Scaling::Fullscreen);
    backend.set_desktops(&[(lg.clone(), cs)]).unwrap();
    assert_eq!(backend.monitors[0].current, Mode::new(1280, 960, 179_960));
    // Not listed, integer, or a monitor that isn't there: refused, nothing changes.
    let bad = [
        Desktop::new(800, 600, Scaling::Aspect),
        Desktop::new(1280, 960, Scaling::Integer),
    ];
    for d in bad {
        assert!(backend.set_desktops(&[(lg.clone(), d)]).is_err());
    }
    assert!(backend.set_desktops(&[("nope".into(), cs)]).is_err());
    assert_eq!(backend.sets.len(), 1);
    backend.restore_layout().unwrap();
    assert_eq!(backend.monitors[0].current, Mode::new(1920, 1080, 179_960));
    assert_eq!(backend.restores, 1);
}
