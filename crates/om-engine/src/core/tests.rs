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

#[test]
fn stage_button_steps_through_stages_on_press_only() {
    let mut s = StageRun {
        list: vec![400, 800, 1600],
        index: 1,
        button: 5,
        held: Vec::new(),
    };
    // Other buttons do nothing; button 5 goes down -> next stage.
    assert_eq!(s.press(&[1]), None);
    assert_eq!(s.press(&[]), None);
    assert_eq!(s.press(&[5]), Some(1600));
    // Still held (or held with another button): no repeat.
    assert_eq!(s.press(&[1, 5]), None);
    assert_eq!(s.press(&[]), None);
    // Wraps around.
    assert_eq!(s.press(&[5]), Some(400));
    assert_eq!(s.index, 0);
    // 0x1B04 control ids work the same way.
    let mut dpi = StageRun {
        button: 0x00FD,
        held: Vec::new(),
        ..s.clone()
    };
    assert_eq!(dpi.press(&[0x00FD]), Some(800));
}

#[test]
fn remaps_and_the_stage_button_share_the_buttons() {
    use om_core::ButtonAction::{Divert, Off, Remap};
    let dp = mouse_profile(
        "dpi_stages = [400, 800]\ndpi_button = 5\nbuttons = { \"4\" = 5, \"5\" = 4, \"3\" = 0 }",
    );
    let (want, stages) = wanted_buttons(Some(&dp));
    // Forward's remap gives way to the stage button.
    assert_eq!(want, vec![(3, Off), (4, Remap(5)), (5, Divert)]);
    assert_eq!(stages, Some((vec![400, 800], 5)));

    let only_remaps = mouse_profile("buttons = { \"4\" = 5 }");
    assert_eq!(
        wanted_buttons(Some(&only_remaps)),
        (vec![(4, Remap(5))], None)
    );
    // Stages without a button don't run.
    let no_button = mouse_profile("dpi_stages = [400]");
    assert_eq!(wanted_buttons(Some(&no_button)), (vec![], None));
    assert_eq!(wanted_buttons(None), (vec![], None));
}

#[test]
fn stages_round_trip_in_profile_files() {
    let p = Profile::parse(
        "g",
        "name = \"G\"\n[devices.\"046d:c54d/1\"]\ndpi = 800\ndpi_stages = [400, 800, 1600]\ndpi_button = 5\n",
    )
    .unwrap();
    let d = &p.devices["046d:c54d/1"];
    assert!(d.has_stages());
    assert_eq!(d.dpi_stages, vec![400, 800, 1600]);
    assert_eq!(d.dpi_button, Some(5));
    let text = p.to_toml().unwrap();
    assert!(text.contains("dpi_button = 5"), "{text}");
    // Without a button, stages are kept but not run.
    let q = Profile::parse("h", "name = \"H\"\n[devices.k]\ndpi_stages = [400]\n").unwrap();
    assert!(!q.devices["k"].has_stages());
}
