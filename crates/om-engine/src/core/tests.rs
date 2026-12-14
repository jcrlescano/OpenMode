use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use om_core::{ChargeState, DeviceKind, ids};
use om_hid::MockTransport;

use super::*;

/// Shared view of what is "plugged in" and the scripts each open() gets.
#[derive(Default)]
struct World {
    list: Vec<HidInfo>,
    scripts: HashMap<String, VecDeque<MockTransport>>,
    started: Vec<usize>,
    stopped: Vec<usize>,
}

type Shared = Rc<RefCell<World>>;

struct MockBackend(Shared);
impl Backend for MockBackend {
    fn enumerate(&mut self) -> Result<Vec<HidInfo>> {
        Ok(self.0.borrow().list.clone())
    }
    fn open(&mut self, info: &HidInfo) -> Result<Box<dyn Transport>> {
        let m = self
            .0
            .borrow_mut()
            .scripts
            .get_mut(&info.path)
            .and_then(VecDeque::pop_front)
            .ok_or(Error::Io("no script".into()))?;
        Ok(Box::new(m))
    }
}

struct MockReaders(Shared);
impl Readers for MockReaders {
    fn start(&mut self, endpoint: usize, _: &[HidInfo]) {
        self.0.borrow_mut().started.push(endpoint);
    }
    fn stop(&mut self, endpoint: usize) {
        self.0.borrow_mut().stopped.push(endpoint);
    }
}

fn core_with(world: &Shared, cache_path: Option<PathBuf>) -> Core {
    Core::new(
        Box::new(MockBackend(Rc::clone(world))),
        Box::new(MockReaders(Rc::clone(world))),
        Config::default(),
        cache_path,
    )
}

fn c3s_info() -> HidInfo {
    HidInfo {
        vid: 0x03F0,
        pid: 0x06BE,
        usage_page: 0x01C0,
        usage: 1,
        serial: Some("C1V5330J8C".into()),
        path: "hid#c3s".into(),
        ..Default::default()
    }
}

fn q(cmd: u8) -> Vec<u8> {
    vec![0x0C, 0x02, 0x03, 0x01, 0x00, cmd]
}

fn r(cmd: u8, rest: &[u8]) -> Vec<u8> {
    let mut v = q(cmd);
    v.extend_from_slice(rest);
    v.resize(64, 0);
    v
}

/// One full Cloud III S read: link on, `pct` %, 3765 mV, not charging.
fn c3s_read(m: MockTransport, pct: u8) -> MockTransport {
    m.exchange(&q(0x02), &r(0x02, &[0x02]))
        .exchange(&q(0x06), &r(0x06, &[pct, 0x0E, 0xB5]))
        .exchange(&q(0x48), &r(0x48, &[0x00]))
}

fn plug(world: &Shared, info: HidInfo, script: MockTransport) {
    let mut w = world.borrow_mut();
    w.scripts
        .entry(info.path.clone())
        .or_default()
        .push_back(script);
    w.list.push(info);
}

const KEY: &str = "03f0:06be/C1V5330J8C";

#[test]
fn rescan_polls_and_publishes_once_per_change() {
    let world = Shared::default();
    plug(
        &world,
        c3s_info(),
        c3s_read(MockTransport::new(c3s_info()), 31),
    );
    let mut core = core_with(&world, None);
    let t0 = Instant::now();

    core.rescan(t0).unwrap();
    assert_eq!(world.borrow().started, vec![1]);
    core.poll_due(t0);
    let s = core.take_snapshot().unwrap();
    assert_eq!(s.generation, 1);
    let d = s.device(&DeviceKey::new(KEY)).unwrap();
    assert_eq!(d.name, "HyperX Cloud III S Wireless");
    assert_eq!(d.connection, Connection::Connected);
    let b = d.battery.unwrap();
    assert_eq!(
        (b.percent, b.charge, b.millivolts),
        (31, ChargeState::Discharging, Some(3765))
    );

    // Nothing changed: no new snapshot, next poll in one interval.
    assert!(core.take_snapshot().is_none());
    assert_eq!(core.next_deadline(t0), t0 + Duration::from_secs(60));
    // Not due yet: no I/O (the mock would fail on an unexpected write).
    core.poll_due(t0 + Duration::from_secs(30));
    assert!(core.take_snapshot().is_none());
}

#[test]
fn pushes_update_state_without_polling() {
    let world = Shared::default();
    plug(
        &world,
        c3s_info(),
        c3s_read(MockTransport::new(c3s_info()), 31),
    );
    let mut core = core_with(&world, None);
    let t0 = Instant::now();
    core.rescan(t0).unwrap();
    core.poll_due(t0);
    core.take_snapshot();

    // Charging starts, then the battery ticks up: both pushed by the dongle.
    let t1 = t0 + Duration::from_secs(10);
    core.input(1, &[0x0D, 0, 0, 0, 0x0A, 0x01], t1);
    core.input(1, &[0x0D, 0, 0, 0, 0x01, 0x20], t1);
    let s = core.take_snapshot().unwrap();
    assert_eq!(s.generation, 2);
    let b = s.device(&DeviceKey::new(KEY)).unwrap().battery.unwrap();
    assert_eq!((b.percent, b.charge), (32, ChargeState::Charging));
    // A push postpones the next poll.
    assert_eq!(core.next_deadline(t1), t1 + Duration::from_secs(60));
    // Input for an unknown endpoint is ignored.
    core.input(99, &[0x0D, 0, 0, 0, 0x01, 0x30], t1);
    assert!(core.take_snapshot().is_none());
}

#[test]
fn headset_off_backs_off_then_wakes_on_link_push() {
    let world = Shared::default();
    let off = |m: MockTransport| m.exchange(&q(0x02), &r(0x02, &[0x01]));
    let script = c3s_read(off(off(off(MockTransport::new(c3s_info())))), 55);
    plug(&world, c3s_info(), script);
    let mut core = core_with(&world, None);
    let t0 = Instant::now();
    core.rescan(t0).unwrap();

    core.poll_due(t0);
    let s = core.take_snapshot().unwrap();
    assert_eq!(s.devices[0].connection, Connection::Asleep);
    let t1 = t0 + Duration::from_secs(60);
    assert_eq!(core.next_deadline(t0), t1);
    core.poll_due(t1);
    let t2 = t1 + Duration::from_secs(120);
    assert_eq!(core.next_deadline(t1), t2);
    core.poll_due(t2);
    assert_eq!(core.next_deadline(t2), t2 + Duration::from_secs(300));

    // Headset switched on: the dongle pushes "connected" and we read at once.
    let t3 = t2 + Duration::from_secs(5);
    core.input(1, &[0x0D, 0, 0, 0, 0x0C, 0x01], t3);
    assert_eq!(core.next_deadline(t3), t3);
    core.poll_due(t3);
    let s = core.take_snapshot().unwrap();
    assert_eq!(s.devices[0].connection, Connection::Connected);
    assert_eq!(s.devices[0].battery.unwrap().percent, 55);
}

#[test]
fn unplug_removes_device_and_stops_reader() {
    let world = Shared::default();
    plug(
        &world,
        c3s_info(),
        c3s_read(MockTransport::new(c3s_info()), 31),
    );
    let mut core = core_with(&world, None);
    let t0 = Instant::now();
    core.rescan(t0).unwrap();
    core.poll_due(t0);
    core.take_snapshot();

    world.borrow_mut().list.clear();
    core.rescan(t0).unwrap();
    assert_eq!(world.borrow().stopped, vec![1]);
    let s = core.take_snapshot().unwrap();
    assert!(s.devices.is_empty());
    assert_eq!(core.next_deadline(t0), t0 + IDLE);

    // Plugged back in: a new endpoint id and a fresh read.
    plug(
        &world,
        c3s_info(),
        c3s_read(MockTransport::new(c3s_info()), 30),
    );
    core.rescan(t0).unwrap();
    assert_eq!(world.borrow().started, vec![1, 2]);
    core.poll_due(t0);
    assert_eq!(
        core.take_snapshot().unwrap().devices[0]
            .battery
            .unwrap()
            .percent,
        30
    );
}

#[test]
fn sleeping_mouse_shows_cached_name() {
    let dir = std::env::temp_dir().join(format!("om-engine-core-{}", std::process::id()));
    let cache_path = dir.join("cache.toml");
    let mut cache = Cache::default();
    cache.devices.insert(
        "046d:c54d/SER.1".into(),
        CachedDevice {
            name: "PRO X 2".into(),
            kind: "mouse".into(),
        },
    );
    cache.save(&cache_path).unwrap();

    let info = HidInfo {
        vid: 0x046D,
        pid: 0xC54D,
        usage_page: 0xFF00,
        usage: 2,
        serial: Some("SER".into()),
        path: "hid#logi".into(),
        ..Default::default()
    };
    let short = HidInfo {
        usage: 1,
        path: "hid#logi-short".into(),
        ..info.clone()
    };
    // The receiver answers the ping on its short collection with HID++ 1.0
    // "unreachable": the mouse is off. (`silence` = nothing queued at drain.)
    let long = MockTransport::new(info.clone()).expect(&ping_frame());
    let short_m = MockTransport::new(short.clone())
        .silence()
        .reply(&[0x10, 0x01, 0x8F, 0x00, 0x1A, 0x09, 0x00]);
    let world = Shared::default();
    plug(&world, info, long);
    plug(&world, short, short_m);
    let mut core = core_with(&world, Some(cache_path));
    let t0 = Instant::now();
    core.rescan(t0).unwrap();
    core.poll_due(t0);
    let s = core.take_snapshot().unwrap();
    let d = &s.devices[0];
    assert_eq!(d.name, "PRO X 2");
    assert_eq!(d.kind, DeviceKind::Mouse);
    assert_eq!(d.connection, Connection::Asleep);
    assert!(!d.has_battery);
    // No battery to poll: wait for the receiver's connection notice.
    assert_eq!(core.next_deadline(t0), t0 + IDLE);
    let _ = std::fs::remove_dir_all(dir);
}

fn ping_frame() -> Vec<u8> {
    let mut v = vec![0x11, 0x01, 0x00, 0x1A, 0x00, 0x00, 0xAA];
    v.resize(20, 0);
    v
}

#[test]
fn commands_on_unsupported_settings() {
    let world = Shared::default();
    plug(
        &world,
        c3s_info(),
        c3s_read(c3s_read(MockTransport::new(c3s_info()), 31), 29),
    );
    let mut core = core_with(&world, None);
    let t0 = Instant::now();
    core.rescan(t0).unwrap();
    core.poll_due(t0);
    core.take_snapshot();

    let key = DeviceKey::new(KEY);
    assert_eq!(core.get(&key, ids::SIDETONE_LEVEL), Err(Error::Unsupported));
    assert_eq!(
        core.set(&key, ids::SIDETONE_LEVEL, Value::Int(5)),
        Err(Error::Unsupported)
    );
    let nobody = DeviceKey::new("nope");
    assert_eq!(
        core.get(&nobody, ids::SIDETONE_LEVEL),
        Err(Error::Disconnected)
    );

    // Refresh reads again even though the interval has not passed.
    core.refresh(t0 + Duration::from_secs(1));
    assert_eq!(
        core.take_snapshot().unwrap().devices[0]
            .battery
            .unwrap()
            .percent,
        29
    );
}

#[test]
fn failed_open_asks_for_a_retry() {
    // Plugged in, but the first open fails (no script yet = "not ready").
    let world = Shared::default();
    world.borrow_mut().list.push(c3s_info());
    let mut core = core_with(&world, None);
    let t0 = Instant::now();
    core.rescan(t0).unwrap();
    assert!(core.wants_retry());
    assert!(world.borrow().started.is_empty());

    // Ready a moment later: the retry opens it and the flag clears.
    world
        .borrow_mut()
        .scripts
        .entry(c3s_info().path)
        .or_default()
        .push_back(c3s_read(MockTransport::new(c3s_info()), 31));
    core.rescan(t0).unwrap();
    assert!(!core.wants_retry());
    assert_eq!(world.borrow().started, vec![1]);
}

#[test]
fn receiver_without_short_collection_is_not_ready() {
    let long = HidInfo {
        vid: 0x046D,
        pid: 0xC54D,
        usage_page: 0xFF00,
        usage: 2,
        serial: Some("SER".into()),
        path: "hid#logi-long".into(),
        ..Default::default()
    };
    let world = Shared::default();
    plug(&world, long, MockTransport::new(HidInfo::default()));
    let mut core = core_with(&world, None);
    core.rescan(Instant::now()).unwrap();
    assert!(core.wants_retry());
    assert!(world.borrow().started.is_empty());
}

/// The four Cloud III S setting reads at discovery: sidetone off, mic not
/// muted, voice prompts on, auto-off 20 min (the values read on the real headset).
fn c3s_controls(m: MockTransport) -> MockTransport {
    m.exchange(&q(0x16), &r(0x16, &[0x00]))
        .exchange(&q(0x04), &r(0x04, &[0x00]))
        .exchange(&q(0x14), &r(0x14, &[0x01]))
        .exchange(&q(0x4B), &r(0x4B, &[0x04, 0xB0]))
}

#[test]
fn settings_are_read_at_discovery_and_after_a_write() {
    let world = Shared::default();
    let script = c3s_read(c3s_controls(MockTransport::new(c3s_info())), 31)
        // set sidetone on: write, read back (engine), then the reload of all four.
        .expect(&[0x0C, 0x02, 0x03, 0x00, 0x00, 0x0D, 0x01])
        .exchange(&q(0x16), &r(0x16, &[0x01]));
    let script = c3s_controls_with_sidetone_on(script);
    plug(&world, c3s_info(), script);
    let mut core = core_with(&world, None);
    let t0 = Instant::now();
    core.rescan(t0).unwrap();
    core.poll_due(t0);
    let s = core.take_snapshot().unwrap();
    let d = &s.devices[0];
    let v = |id| {
        d.settings
            .iter()
            .find(|x| x.desc.id == id)
            .and_then(|x| x.value)
    };
    assert_eq!(v(ids::SIDETONE), Some(Value::Bool(false)));
    assert_eq!(v(ids::VOICE_PROMPTS), Some(Value::Bool(true)));
    assert_eq!(v(ids::AUTO_OFF_MINUTES), Some(Value::Int(20)));
    assert!(d.dpi.is_none());

    let key = DeviceKey::new(KEY);
    assert_eq!(
        core.set(&key, ids::SIDETONE, Value::Bool(true)),
        Ok(Value::Bool(true))
    );
    let s = core.take_snapshot().unwrap();
    let side = s.devices[0]
        .settings
        .iter()
        .find(|x| x.desc.id == ids::SIDETONE)
        .unwrap();
    assert_eq!(side.value, Some(Value::Bool(true)));
}

#[test]
fn eq_bands_are_remembered_and_sent_again_on_connect() {
    let dir = std::env::temp_dir().join(format!("om-engine-eq-{}", std::process::id()));
    let cache_path = dir.join("cache.toml");
    let _ = std::fs::remove_file(&cache_path);
    let key = DeviceKey::new(KEY);
    let band = |s: &Snapshot, i: usize| {
        s.devices[0]
            .settings
            .iter()
            .find(|x| x.desc.id == ids::EQ_BANDS[i])
            .and_then(|x| x.value)
    };
    // 1 kHz to +4.5 dB = 450 = 01 C2. Nothing is read back (write-only).
    let eq_write = [0x0C, 0x02, 0x03, 0x00, 0x00, 0x5F, 0x05, 0x01, 0xC2];

    // First run: discovery asks only the readable settings; the write goes out once.
    let world = Shared::default();
    let script = c3s_controls(MockTransport::new(c3s_info())).expect(&eq_write);
    plug(&world, c3s_info(), c3s_read(script, 31));
    let mut core = core_with(&world, Some(cache_path.clone()));
    let t0 = Instant::now();
    core.rescan(t0).unwrap();
    core.apply_pending();
    core.poll_due(t0);
    let s = core.take_snapshot().unwrap();
    assert_eq!(band(&s, 5), None, "never sent: unknown");
    assert_eq!(
        core.set(&key, ids::EQ_BANDS[5], Value::Int(45)),
        Ok(Value::Int(45))
    );
    let s = core.take_snapshot().unwrap();
    assert_eq!(band(&s, 5), Some(Value::Int(45)));
    assert!(
        std::fs::read_to_string(&cache_path)
            .unwrap()
            .contains("\"eq.1k\" = 45")
    );
    drop(core);

    // Next run: the band shows what was sent, and is sent again on connect.
    let world = Shared::default();
    let script = c3s_controls(MockTransport::new(c3s_info())).expect(&eq_write);
    plug(&world, c3s_info(), c3s_read(script, 31));
    let mut core = core_with(&world, Some(cache_path.clone()));
    core.rescan(t0).unwrap();
    core.apply_pending();
    core.poll_due(t0);
    let s = core.take_snapshot().unwrap();
    assert_eq!(band(&s, 5), Some(Value::Int(45)));
    assert_eq!(band(&s, 0), None);
    // The script is in order: the battery poll only answers if the resend
    // came first.
    assert_eq!(s.devices[0].error, None);
    assert_eq!(s.devices[0].battery.map(|b| b.percent), Some(31));
    let _ = std::fs::remove_dir_all(&dir);
}

fn c3s_controls_with_sidetone_on(m: MockTransport) -> MockTransport {
    m.exchange(&q(0x16), &r(0x16, &[0x01]))
        .exchange(&q(0x04), &r(0x04, &[0x00]))
        .exchange(&q(0x14), &r(0x14, &[0x01]))
        .exchange(&q(0x4B), &r(0x4B, &[0x04, 0xB0]))
}

// ---------------------------------------------------------------- profiles

fn sidetone_profile(on: bool) -> Profile {
    Profile::parse(
        "p",
        &format!("name = \"P\"\n[devices.\"{KEY}\"]\nsettings = {{ sidetone = {on} }}\n"),
    )
    .unwrap()
}

fn set_sidetone(m: MockTransport, on: bool) -> MockTransport {
    let v = u8::from(on);
    m.expect(&[0x0C, 0x02, 0x03, 0x00, 0x00, 0x0D, v])
        .exchange(&q(0x16), &r(0x16, &[v]))
}

#[test]
fn profile_is_applied_when_the_device_shows_up() {
    let world = Shared::default();
    // Discovery reads the controls (sidetone off), the profile turns it on
    // (write, read back, reload), then the first battery poll.
    let script = c3s_controls(MockTransport::new(c3s_info()));
    let script = c3s_controls_with_sidetone_on(set_sidetone(script, true));
    plug(&world, c3s_info(), c3s_read(script, 31));
    let mut core = core_with(&world, None);
    let t0 = Instant::now();

    // Picked while nothing is connected: nothing to write yet.
    assert!(
        core.apply_profile(Some(sidetone_profile(true)), false)
            .is_empty()
    );
    core.rescan(t0).unwrap();
    core.apply_pending();
    core.poll_due(t0);
    let s = core.take_snapshot().unwrap();
    let p = s.profile.as_ref().unwrap();
    assert_eq!((p.id.as_str(), p.by_rule), ("p", false));
    assert_eq!(s.base_profile.as_deref(), Some("p"));
    let side = s.devices[0]
        .settings
        .iter()
        .find(|x| x.desc.id == ids::SIDETONE)
        .unwrap();
    assert_eq!(side.value, Some(Value::Bool(true)));

    // Applying it again writes nothing (the mock would reject a write).
    assert!(
        core.apply_profile(Some(sidetone_profile(true)), false)
            .is_empty()
    );
}

#[test]
fn app_rule_switches_and_puts_back_what_it_changed() {
    let world = Shared::default();
    let script = c3s_controls(MockTransport::new(c3s_info()));
    let script = c3s_read(script, 31);
    // Rule on: sidetone on. Rule ends: sidetone back off.
    let script = c3s_controls_with_sidetone_on(set_sidetone(script, true));
    let script = c3s_controls(set_sidetone(script, false));
    plug(&world, c3s_info(), script);
    let mut core = core_with(&world, None);
    let t0 = Instant::now();
    core.rescan(t0).unwrap();
    core.poll_due(t0);

    let mut rule = sidetone_profile(true);
    rule.id = "game".into();
    assert!(core.apply_profile(Some(rule), true).is_empty());
    let s = core.take_snapshot().unwrap();
    assert_eq!(s.profile.as_ref().map(|p| p.by_rule), Some(true));
    assert_eq!(s.base_profile, None);

    assert!(core.apply_profile(None, true).is_empty());
    let s = core.take_snapshot().unwrap();
    assert_eq!(s.profile, None);
    let side = s.devices[0]
        .settings
        .iter()
        .find(|x| x.desc.id == ids::SIDETONE)
        .unwrap();
    assert_eq!(side.value, Some(Value::Bool(false)));
}

fn mouse_state(host: bool, rate: i32, dpi: u32) -> DeviceState {
    use om_core::{DpiCaps, DpiRange, Group, SettingDesc, SettingKind, Support};
    const RATES: &[(i32, &str)] = &[(500, "500 Hz"), (1000, "1000 Hz")];
    let desc = |id: &'static str, kind| SettingDesc {
        id: SettingId(id),
        label: id,
        group: Group::Performance,
        kind,
        write_only: false,
        untested: false,
        depends_on: None,
    };
    DeviceState {
        key: DeviceKey::new("046d:c54d/1"),
        name: "PRO X 2".into(),
        vendor: "Logitech",
        kind: DeviceKind::Mouse,
        support: Support::Verified,
        connection: Connection::Connected,
        battery: None,
        error: None,
        has_battery: true,
        display: None,
        dpi: Some(DpiInfo {
            current: DpiStage { x: dpi, y: dpi },
            caps: DpiCaps {
                ranges: vec![DpiRange {
                    min: 100,
                    max: 32000,
                    step: 50,
                }],
                max_stages: 1,
                separate_xy: false,
            },
        }),
        settings: vec![
            SettingState {
                desc: desc("report_rate", SettingKind::Choice(RATES)),
                value: Some(Value::Int(rate)),
            },
            SettingState {
                desc: desc("host_mode", SettingKind::Toggle),
                value: Some(Value::Bool(host)),
            },
        ],
        stages: None,
        buttons: None,
        setup: Default::default(),
    }
}

fn mouse_profile(text: &str) -> DeviceProfile {
    toml::from_str(text).unwrap()
}

#[test]
fn plan_writes_host_mode_first_and_only_what_differs() {
    let state = mouse_state(false, 1000, 1600);
    let dp = mouse_profile("dpi = 800\nsettings = { report_rate = 500, host_mode = true }\n");
    assert_eq!(
        plan(&state, &dp),
        vec![
            Write::Setting(SettingId("host_mode"), Value::Bool(true)),
            Write::Setting(SettingId("report_rate"), Value::Int(500)),
            Write::Dpi(800),
        ]
    );
    // Already there: nothing.
    let same = mouse_profile("dpi = 1600\nsettings = { report_rate = 1000, host_mode = false }\n");
    assert!(plan(&state, &same).is_empty());
    // Unknown settings, values the device would refuse, and DPI off the
    // sensor's grid are left out.
    let odd = mouse_profile("dpi = 825\nsettings = { lift_off = 2, report_rate = 333 }\n");
    assert!(plan(&state, &odd).is_empty());
}

#[test]
fn restore_values_are_what_the_device_had() {
    let state = mouse_state(true, 1000, 1600);
    let dp = mouse_profile("dpi = 400\nsettings = { report_rate = 500, lift_off = 1 }\n");
    let before = current_values(&state, &dp);
    assert_eq!(before.dpi, Some(1600));
    assert_eq!(
        before.settings.get("report_rate"),
        Some(&crate::profiles::ProfileValue::Int(1000))
    );
    assert!(!before.settings.contains_key("lift_off"));
}

#[test]
fn profile_entries_follow_the_mouse_onto_its_cable() {
    let p = Profile::parse(
        "p",
        "name = \"P\"\n[devices.\"046d:c54d/1\"]\nname = \"PRO X 2\"\ndpi = 800\n[devices.\"03f0:06be/X\"]\nname = \"Headset\"\n",
    )
    .unwrap();
    let wired = DeviceKey::new("046d:c09b/2.255");
    assert_eq!(
        profile_entry(&p, &wired, "PRO X 2").and_then(|d| d.dpi),
        Some(800)
    );
    assert!(profile_entry(&p, &wired, "Other mouse").is_none());
    // Two entries with the same name: no guessing.
    let twice = Profile::parse(
        "q",
        "name = \"Q\"\n[devices.\"a/1\"]\nname = \"M\"\n[devices.\"b/1\"]\nname = \"M\"\n",
    )
    .unwrap();
    assert!(profile_entry(&twice, &wired, "M").is_none());
}

fn run(bindings: Vec<(u16, Binding)>, stages: Vec<u32>, index: usize) -> ActionRun {
    ActionRun {
        bindings,
        stages,
        index,
        held: Vec::new(),
        shift_back: None,
    }
}

#[test]
fn stage_button_steps_through_stages_on_press_only() {
    let mut s = run(
        vec![(5, Binding::Dpi(DpiAction::Stages))],
        vec![400, 800, 1600],
        1,
    );
    assert_eq!(s.stage_button(), Some(5));
    // Other buttons do nothing; button 5 goes down -> next stage.
    assert_eq!(s.events(&[1], None), vec![]);
    assert_eq!(s.events(&[], None), vec![]);
    assert_eq!(s.events(&[5], None), vec![Effect::Dpi(1600)]);
    // Still held (or held with another button): no repeat.
    assert_eq!(s.events(&[1, 5], None), vec![]);
    assert_eq!(s.events(&[], None), vec![]);
    // Wraps around.
    assert_eq!(s.events(&[5], None), vec![Effect::Dpi(400)]);
    assert_eq!(s.index, 0);
    // 0x1B04 control ids work the same way.
    let mut dpi = run(
        vec![(0xFD, Binding::Dpi(DpiAction::Stages))],
        vec![400, 800],
        0,
    );
    assert_eq!(dpi.events(&[0xFD], None), vec![Effect::Dpi(800)]);
}

#[test]
fn keys_and_media_go_down_and_up_with_the_button() {
    let mut r = run(
        vec![
            (4, Binding::Keys("Ctrl+C".into())),
            (3, Binding::Media(crate::bindings::Media::Mute)),
        ],
        vec![],
        0,
    );
    assert_eq!(
        r.events(&[4], None),
        vec![Effect::Keys(vec![0x11, 0x43], true)]
    );
    assert_eq!(
        r.events(&[3, 4], None),
        vec![Effect::Keys(vec![0xAD], true)]
    );
    // Both let go at once.
    assert_eq!(
        r.events(&[], None),
        vec![
            Effect::Keys(vec![0x11, 0x43], false),
            Effect::Keys(vec![0xAD], false)
        ]
    );
}

#[test]
fn dpi_shift_up_and_down() {
    let mut r = run(
        vec![
            (5, Binding::Dpi(DpiAction::Shift(400))),
            (4, Binding::Dpi(DpiAction::Up)),
            (3, Binding::Dpi(DpiAction::Down)),
        ],
        vec![800, 1600, 3200],
        1,
    );
    // Shift: 400 while held, then back to what it was.
    assert_eq!(r.events(&[5], Some(1600)), vec![Effect::Dpi(400)]);
    assert_eq!(r.events(&[], Some(400)), vec![Effect::Dpi(1600)]);
    // Up and down stop at the ends.
    assert_eq!(r.events(&[4], None), vec![Effect::Dpi(3200)]);
    assert_eq!(r.events(&[], None), vec![]);
    assert_eq!(r.events(&[4], None), vec![Effect::Dpi(3200)]);
    assert_eq!(r.events(&[], None), vec![]);
    for _ in 0..3 {
        r.events(&[3], None);
        r.events(&[], None);
    }
    assert_eq!(r.index, 0);
    // Without stages: a step of about 25%.
    let mut free = run(vec![(4, Binding::Dpi(DpiAction::Up))], vec![], 0);
    assert_eq!(free.events(&[4], Some(800)), vec![Effect::DpiStep(true)]);
}

#[test]
fn the_mouse_does_remaps_and_off_and_diverts_the_rest() {
    use om_core::ButtonAction::{Divert, Off, Remap};
    let s: DeviceSetup = toml::from_str(
        "buttons = { \"4\" = { button = 5 }, \"5\" = { dpi = \"stages\" }, \"3\" = \"off\", \"2\" = { keys = \"F13\" }, \"1\" = \"default\" }",
    )
    .unwrap();
    assert_eq!(
        device_actions(&s),
        vec![(2, Divert), (3, Off), (4, Remap(5)), (5, Divert)]
    );
    assert!(device_actions(&DeviceSetup::default()).is_empty());
}

#[test]
fn round_1_profiles_become_bindings() {
    let p = Profile::parse(
        "g",
        "name = \"G\"\n[devices.\"046d:c54d/1\"]\ndpi = 800\ndpi_stages = [400, 800, 1600]\ndpi_button = 5\n",
    )
    .unwrap();
    let d = &p.devices["046d:c54d/1"];
    assert_eq!(d.dpi_stages, vec![400, 800, 1600]);
    assert_eq!(d.bindings().unwrap()["5"], Binding::Dpi(DpiAction::Stages));
    // Stages without a button: kept, but no button steps through them.
    let q = Profile::parse("h", "name = \"H\"\n[devices.k]\ndpi_stages = [400]\n").unwrap();
    assert_eq!(q.devices["k"].bindings(), None);
}

type KeyLog = Vec<(Vec<u16>, bool)>;

#[derive(Default, Clone)]
struct Keys(std::sync::Arc<std::sync::Mutex<KeyLog>>);

impl InputSink for Keys {
    fn keys(&mut self, vks: &[u16], down: bool) {
        self.0.lock().unwrap().push((vks.to_vec(), down));
    }
}

#[test]
fn held_keys_are_let_go_when_the_run_stops() {
    let world = Shared::default();
    let mut core = core_with(&world, None);
    let sink = Keys::default();
    core.set_input(Box::new(sink.clone()));
    let key = DeviceKey::new("m");
    let mut r = run(vec![(4, Binding::Keys("Shift".into()))], vec![], 0);
    r.events(&[4], None);
    core.runs.insert(key.clone(), r);
    core.stop_run(&key);
    assert_eq!(*sink.0.lock().unwrap(), vec![(vec![0x10], false)]);
    assert!(core.runs.is_empty());
}

/// Monitors the test can change between rescans; `None` makes the read fail.
#[derive(Default)]
struct Screens(Option<Vec<om_display::MonitorInfo>>);

struct SharedScreens(Rc<RefCell<Screens>>);
impl om_display::DisplayBackend for SharedScreens {
    fn monitors(&mut self) -> Result<Vec<om_display::MonitorInfo>> {
        self.0
            .borrow()
            .0
            .clone()
            .ok_or(Error::Io("display read failed".into()))
    }
    fn gamma_ramp(&mut self, gdi_name: &str) -> Result<om_protocols::color::Ramp> {
        // DISPLAY2's ramp has been changed by someone; DISPLAY1's is neutral.
        let mut r = om_protocols::color::identity();
        if gdi_name.ends_with('2') {
            r[0][255] = 60_000;
        }
        Ok(r)
    }
}

fn screen(pnp: &str, inst: &str, gdi: &str, w: u32, h: u32, mhz: u32) -> om_display::MonitorInfo {
    om_display::MonitorInfo {
        pnp_id: pnp.into(),
        instance: inst.into(),
        friendly_name: pnp.into(),
        gdi_name: gdi.into(),
        gpu: "GPU".into(),
        current: om_core::Mode::new(w, h, mhz),
        modes: vec![om_core::Mode::new(w, h, mhz.div_ceil(1000) * 1000)],
        edid: None,
        hdr: Some(false),
    }
}

#[test]
fn monitors_join_the_snapshot_and_follow_display_changes() {
    let world = Shared::default();
    let screens = Rc::new(RefCell::new(Screens(Some(vec![
        screen(
            "MSI3DB6",
            "5&a&1&UID4355",
            r"\.\DISPLAY2",
            3440,
            1440,
            144_000,
        ),
        screen(
            "GSM5C8C",
            "5&a&1&UID4353",
            r"\.\DISPLAY1",
            1920,
            1080,
            179_998,
        ),
    ]))));
    let mut core = core_with(&world, None);
    core.set_displays(Box::new(SharedScreens(Rc::clone(&screens))));
    core.rescan_displays();
    let s = core.take_snapshot().unwrap();
    let keys: Vec<_> = s.devices.iter().map(|d| d.key.as_str()).collect();
    assert_eq!(
        keys,
        ["display:GSM5C8C/UID4353", "display:MSI3DB6/UID4355"],
        "sorted by key"
    );
    let lg = &s.devices[0];
    assert_eq!(lg.kind, DeviceKind::Monitor);
    assert!(!lg.has_battery && lg.settings.is_empty());
    let d = lg.display.as_ref().unwrap();
    assert_eq!(d.current, om_core::Mode::new(1920, 1080, 179_998));
    assert_eq!(
        (d.output.as_str(), d.ramp_offset),
        (r"\.\DISPLAY1", Some(0))
    );
    let msi = s.devices[1].display.as_ref().unwrap();
    assert_eq!(msi.ramp_offset, Some(65_535 - 60_000));

    // Nothing changed: no new snapshot.
    core.rescan_displays();
    assert!(core.take_snapshot().is_none());

    // A failed read keeps what we had.
    screens.borrow_mut().0 = None;
    core.rescan_displays();
    assert!(core.take_snapshot().is_none());

    // The MSI is unplugged; refresh picks it up.
    screens.borrow_mut().0 = Some(vec![screen(
        "GSM5C8C",
        "5&a&1&UID4353",
        r"\.\DISPLAY1",
        1920,
        1080,
        179_998,
    )]);
    core.refresh(Instant::now());
    let s = core.take_snapshot().unwrap();
    assert_eq!(s.devices.len(), 1);

    // The tray and the window don't show monitors yet.
    assert!(s.without_monitors().devices.is_empty());
    let dto = crate::ipc::DeviceDto::from(&s.devices[0]);
    assert_eq!(dto.kind, "monitor");
    assert_eq!(dto.display.unwrap().current.refresh_mhz, 179_998);
}

#[test]
fn no_display_backend_means_no_monitors() {
    let world = Shared::default();
    let mut core = core_with(&world, None);
    core.rescan_displays();
    assert!(core.snapshot().devices.is_empty());
}

/// Live, read-only: the real Windows display backend through the engine,
/// with no HID devices. `cargo test -p om-engine -- --ignored live_monitors --nocapture`
#[cfg(windows)]
#[test]
#[ignore = "reads this PC's monitors"]
fn live_monitors_through_the_engine() {
    let world = Shared::default();
    let mut core = core_with(&world, None);
    core.set_displays(Box::new(om_display::WinDisplays::new()));
    let t = Instant::now();
    core.rescan_displays();
    let took = t.elapsed();
    let s = core.take_snapshot().unwrap();
    assert!(!s.devices.is_empty(), "no monitors found");
    for d in &s.devices {
        let x = d.display.as_ref().unwrap();
        assert!(
            x.modes.iter().any(|m| m.same_as(&x.current)),
            "{}: current mode not listed",
            d.name
        );
        let dto = crate::ipc::DeviceDto::from(d);
        println!(
            "{} {} | {} | {} modes | ramp offset {:?} | {}",
            dto.key,
            dto.name,
            x.current,
            x.modes.len(),
            x.ramp_offset,
            x.gpu
        );
    }
    println!("rescan took {took:?}");
}

/// A `MockDisplays` the test keeps a handle on.
struct SharedMock(Rc<RefCell<om_display::MockDisplays>>);
impl om_display::DisplayBackend for SharedMock {
    fn monitors(&mut self) -> Result<Vec<om_display::MonitorInfo>> {
        self.0.borrow_mut().monitors()
    }
    fn gamma_ramp(&mut self, gdi_name: &str) -> Result<om_protocols::color::Ramp> {
        self.0.borrow_mut().gamma_ramp(gdi_name)
    }
    fn set_desktops(&mut self, changes: &[(String, Desktop)]) -> Result<()> {
        self.0.borrow_mut().set_desktops(changes)
    }
    fn restore_layout(&mut self) -> Result<()> {
        self.0.borrow_mut().restore_layout()
    }
}

const LG: &str = "display:GSM5C8C/UID4353";
const LG_OUT: &str = r"\.\DISPLAY1";

/// The LG (1920 × 1080, also lists 1280 × 960) and the MSI.
fn desk() -> Rc<RefCell<om_display::MockDisplays>> {
    let mut lg = screen("GSM5C8C", "5&a&1&UID4353", LG_OUT, 1920, 1080, 179_998);
    lg.modes.push(om_core::Mode::new(1280, 960, 180_000));
    let msi = screen(
        "MSI3DB6",
        "5&a&1&UID4355",
        r"\.\DISPLAY2",
        3440,
        1440,
        144_000,
    );
    Rc::new(RefCell::new(om_display::MockDisplays {
        monitors: vec![lg, msi],
        ..Default::default()
    }))
}

fn desktop_profile(id: &str, size: &str) -> Profile {
    let (w, h) = size.split_once('x').unwrap();
    Profile::parse(
        id,
        &format!(
            "name = \"{id}\"\n[devices.\"{LG}\"]\nname = \"GSM5C8C\"\n\
             desktop = {{ width = {w}, height = {h}, scaling = \"fullscreen\" }}\n"
        ),
    )
    .unwrap()
}

fn temp_cache(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("om-engine-desk-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("cache.toml")
}

fn lg_size(core: &Core) -> (u32, u32) {
    let d = core
        .snapshot()
        .devices
        .into_iter()
        .find(|d| d.key.as_str() == LG)
        .unwrap();
    let c = d.display.unwrap().current;
    (c.width, c.height)
}

#[test]
fn a_profile_sets_the_desktop_once_and_no_profile_puts_it_back() {
    let world = Shared::default();
    let mock = desk();
    let cache_path = temp_cache("profile");
    let mut core = core_with(&world, Some(cache_path.clone()));
    core.set_displays(Box::new(SharedMock(Rc::clone(&mock))));
    core.rescan_displays();

    let errors = core.apply_profile(Some(desktop_profile("cs2", "1280x960")), false);
    assert!(errors.is_empty(), "{errors:?}");
    let cs = Desktop::new(1280, 960, om_core::Scaling::Fullscreen);
    assert_eq!(mock.borrow().sets, vec![vec![(LG_OUT.to_owned(), cs)]]);
    assert_eq!(lg_size(&core), (1280, 960));
    let lg = core
        .snapshot()
        .devices
        .into_iter()
        .find(|d| d.key.as_str() == LG)
        .unwrap();
    assert_eq!(lg.display.unwrap().desktop, Some(cs));
    assert!(
        std::fs::read_to_string(&cache_path)
            .unwrap()
            .contains("[desktops")
    );

    // Applying it again writes nothing.
    core.apply_profile(Some(desktop_profile("cs2", "1280x960")), false);
    assert_eq!(mock.borrow().sets.len(), 1);

    // "Save current settings" keeps the desktop.
    let saved = Profile::from_snapshot("now", &core.snapshot());
    assert_eq!(saved.devices[LG].desktop, Some(cs.into()));

    // A profile without a desktop (or none at all): Windows' layout.
    core.apply_profile(None, false);
    assert_eq!(mock.borrow().restores, 1);
    assert_eq!(lg_size(&core), (1920, 1080));
    assert!(core.cache.desktops.is_empty());
}

#[test]
fn an_app_rule_switches_the_desktop_and_puts_it_back() {
    let world = Shared::default();
    let mock = desk();
    let mut core = core_with(&world, None);
    core.set_displays(Box::new(SharedMock(Rc::clone(&mock))));
    core.rescan_displays();
    core.apply_profile(Some(desktop_profile("dota", "1920x1080")), false);
    // Dota at native: Windows' layout already has it; only remembered.
    assert_eq!(mock.borrow().sets.len(), 1);

    core.apply_profile(Some(desktop_profile("cs2", "1280x960")), true);
    assert_eq!(lg_size(&core), (1280, 960));
    // The rule ends: back to the hand-picked profile's desktop.
    core.apply_profile(None, true);
    assert_eq!(lg_size(&core), (1920, 1080));
    assert_eq!(mock.borrow().sets.len(), 3);
}

#[test]
fn sizes_the_monitor_doesnt_offer_and_integer_scaling_are_refused() {
    let world = Shared::default();
    let mock = desk();
    let mut core = core_with(&world, None);
    core.set_displays(Box::new(SharedMock(Rc::clone(&mock))));
    core.rescan_displays();
    let errors = core.apply_profile(Some(desktop_profile("x", "800x600")), false);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("isn't offered"));
    let mut p = desktop_profile("x", "1280x960");
    p.devices
        .get_mut(LG)
        .unwrap()
        .desktop
        .as_mut()
        .unwrap()
        .scaling = crate::profiles::ScalingName::Integer;
    let errors = core.apply_profile(Some(p), false);
    assert!(errors[0].contains("integer"), "{errors:?}");
    assert!(mock.borrow().sets.is_empty());
}

#[test]
fn a_crash_is_repaired_on_the_next_start_and_exit_leaves_nothing() {
    let world = Shared::default();
    let cache_path = temp_cache("crash");
    let mut cache = Cache::default();
    cache.desktops.insert(
        LG.into(),
        Desktop::new(1280, 960, om_core::Scaling::Fullscreen).into(),
    );
    cache.save(&cache_path).unwrap();

    let mock = desk();
    let mut core = core_with(&world, Some(cache_path.clone()));
    core.set_displays(Box::new(SharedMock(Rc::clone(&mock))));
    assert_eq!(mock.borrow().restores, 1, "repaired at start");
    assert!(
        !std::fs::read_to_string(&cache_path)
            .unwrap()
            .contains("desktops")
    );

    core.rescan_displays();
    core.apply_profile(Some(desktop_profile("cs2", "1280x960")), false);
    core.stop_all();
    assert_eq!(mock.borrow().restores, 2, "put back on exit");
    assert_eq!(mock.borrow().monitors[0].current.width, 1920);
}

#[test]
fn a_monitor_that_arrives_gets_the_profiles_desktop() {
    let world = Shared::default();
    let mock = desk();
    let lg = mock.borrow_mut().monitors.remove(0);
    let mut core = core_with(&world, None);
    core.set_displays(Box::new(SharedMock(Rc::clone(&mock))));
    core.rescan_displays();
    let errors = core.apply_profile(Some(desktop_profile("cs2", "1280x960")), false);
    assert!(errors.is_empty(), "away: nothing to do yet");
    assert!(mock.borrow().sets.is_empty());

    mock.borrow_mut().monitors.insert(0, lg);
    core.rescan_displays();
    assert_eq!(mock.borrow().sets.len(), 1);
    assert_eq!(lg_size(&core), (1280, 960));
}

// ---------------------------------------------------------------- pointer

/// A `MockPointer` the test keeps a handle on.
struct SharedPointer(Rc<RefCell<crate::pointer::MockPointer>>);
impl PointerBackend for SharedPointer {
    fn get(&mut self) -> Result<PointerSettings> {
        self.0.borrow_mut().get()
    }
    fn set(&mut self, s: PointerSettings) -> Result<()> {
        self.0.borrow_mut().set(s)
    }
}

/// Windows as the user left it: speed 8, precision on.
fn windows_pointer() -> Rc<RefCell<crate::pointer::MockPointer>> {
    Rc::new(RefCell::new(crate::pointer::MockPointer {
        now: PointerSettings {
            speed: 8,
            enhance_precision: true,
        },
        sets: Vec::new(),
    }))
}

fn pointer_profile(id: &str, pointer: &str) -> Profile {
    Profile::parse(id, &format!("name = \"{id}\"\npointer = {{ {pointer} }}\n")).unwrap()
}

fn pointer_of(core: &Core) -> PointerSettings {
    core.snapshot().pointer.unwrap()
}

#[test]
fn a_profile_sets_the_pointer_and_no_profile_puts_windows_values_back() {
    let world = Shared::default();
    let mock = windows_pointer();
    let cache_path = temp_cache("pointer");
    let mut core = core_with(&world, Some(cache_path.clone()));
    core.set_pointer(Box::new(SharedPointer(Rc::clone(&mock))));
    assert_eq!(pointer_of(&core).speed, 8, "read at start");

    let p = pointer_profile("cs2", "speed = 12, enhance_precision = false");
    let errors = core.apply_profile(Some(p.clone()), false);
    assert!(errors.is_empty(), "{errors:?}");
    let cs = PointerSettings {
        speed: 12,
        enhance_precision: false,
    };
    assert_eq!(mock.borrow().sets, vec![cs]);
    assert_eq!(pointer_of(&core), cs);
    assert!(
        std::fs::read_to_string(&cache_path)
            .unwrap()
            .contains("pointer_before")
    );

    // Applying it again writes nothing.
    core.apply_profile(Some(p), false);
    assert_eq!(mock.borrow().sets.len(), 1);

    // A profile that sets only the speed: precision is Windows' own again.
    core.apply_profile(Some(pointer_profile("dota", "speed = 6")), false);
    assert_eq!(
        mock.borrow().now,
        PointerSettings {
            speed: 6,
            enhance_precision: true
        }
    );

    // No profile: Windows' own values, and nothing left to put back.
    core.apply_profile(None, false);
    assert_eq!(mock.borrow().now.speed, 8);
    assert_eq!(core.cache.pointer_before, None);
}

#[test]
fn profiles_without_pointer_settings_leave_windows_alone() {
    let world = Shared::default();
    let mock = windows_pointer();
    let mut core = core_with(&world, None);
    core.set_pointer(Box::new(SharedPointer(Rc::clone(&mock))));
    core.apply_profile(Some(sidetone_profile(true)), false);
    core.apply_profile(None, false);
    assert!(mock.borrow().sets.is_empty());
}

#[test]
fn an_app_rule_switches_the_pointer_and_puts_it_back() {
    let world = Shared::default();
    let mock = windows_pointer();
    let mut core = core_with(&world, None);
    core.set_pointer(Box::new(SharedPointer(Rc::clone(&mock))));
    core.apply_profile(
        Some(pointer_profile(
            "work",
            "speed = 14, enhance_precision = true",
        )),
        false,
    );
    // The rule sets only precision: the speed stays the hand-picked one.
    core.apply_profile(
        Some(pointer_profile("game", "enhance_precision = false")),
        true,
    );
    assert_eq!(
        mock.borrow().now,
        PointerSettings {
            speed: 14,
            enhance_precision: false
        }
    );
    core.apply_profile(None, true);
    assert_eq!(
        mock.borrow().now,
        PointerSettings {
            speed: 14,
            enhance_precision: true
        }
    );
}

#[test]
fn a_speed_windows_doesnt_take_is_refused() {
    let world = Shared::default();
    let mock = windows_pointer();
    let mut core = core_with(&world, None);
    core.set_pointer(Box::new(SharedPointer(Rc::clone(&mock))));
    let errors = core.apply_profile(Some(pointer_profile("x", "speed = 25")), false);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("isn't 1–20"));
    assert!(mock.borrow().sets.is_empty());
}

#[test]
fn the_pointer_is_repaired_after_a_crash_and_put_back_on_exit() {
    let world = Shared::default();
    let cache_path = temp_cache("pointer-crash");
    let cache = Cache {
        pointer_before: Some(PointerSettings {
            speed: 8,
            enhance_precision: true,
        }),
        ..Cache::default()
    };
    cache.save(&cache_path).unwrap();

    // A crash left speed 15 in place.
    let mock = windows_pointer();
    mock.borrow_mut().now.speed = 15;
    let mut core = core_with(&world, Some(cache_path.clone()));
    core.set_pointer(Box::new(SharedPointer(Rc::clone(&mock))));
    assert_eq!(mock.borrow().now.speed, 8, "repaired at start");
    assert!(
        !std::fs::read_to_string(&cache_path)
            .unwrap()
            .contains("pointer_before")
    );

    core.apply_profile(Some(pointer_profile("cs2", "speed = 3")), false);
    assert_eq!(mock.borrow().now.speed, 3);
    core.stop_all();
    assert_eq!(mock.borrow().now.speed, 8, "put back on exit");
    assert_eq!(core.cache.pointer_before, None);
}
