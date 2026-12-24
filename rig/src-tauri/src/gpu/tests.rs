//! All against a made-up card.

use super::*;
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

const CARD: &str = "CARD";

struct Fake {
    controls: Vec<Control>,
    written: Vec<(String, Value)>,
    /// How many of the next writes fail.
    refuse: u32,
    /// Accept every write and do nothing, as when another program holds the setting.
    ignore: bool,
    present: bool,
    file: PathBuf,
    /// What the trial file held at each write.
    on_disk: Vec<Option<Record>>,
}

#[derive(Clone)]
struct Shared(Rc<RefCell<Fake>>);

fn stock() -> Value {
    json!([[50, 23], [70, 30], [80, 45], [90, 65], [100, 90]])
}

impl Shared {
    fn new(file: &Path) -> Self {
        let r = |min: f64, max: f64| Kind::Range { min, max, step: 1.0, unit: "%".into() };
        let c = |id: &str, kind, value: Value, confirm| Control { confirm, ..control(id, id, "", "", kind, Some(value.clone()), Some(value)) };
        let curve = Kind::Curve { x_min: 25.0, x_max: 110.0, x_unit: "°C".into(), y_min: 15.0, y_max: 100.0, y_unit: "%".into(), points: 5 };
        Shared(Rc::new(RefCell::new(Fake {
            controls: vec![
                c("power_limit", r(-10.0, 15.0), json!(0), true),
                c("fan_curve", curve, stock(), true),
                c("zero_rpm", Kind::Toggle, json!(true), true),
                c("anti_lag", Kind::Toggle, json!(true), false),
                c("chill", Kind::Toggle, json!(false), false),
                c("chill_min", r(30.0, 300.0), json!(70), false),
                c("chill_max", r(30.0, 300.0), json!(140), false),
            ],
            written: Vec::new(),
            refuse: 0,
            ignore: false,
            present: true,
            file: file.into(),
            on_disk: Vec::new(),
        })))
    }
    fn value(&self, id: &str) -> Value {
        self.0.borrow().controls.iter().find(|c| c.id == id).unwrap().value.clone()
    }
    fn put(&self, id: &str, v: Value) {
        self.0.borrow_mut().controls.iter_mut().find(|c| c.id == id).unwrap().value = v;
    }
}

impl Backend for Shared {
    fn adapters(&mut self) -> Vec<Adapter> {
        let f = self.0.borrow();
        if !f.present {
            return Vec::new();
        }
        vec![Adapter { id: CARD.into(), name: "Fake".into(), vendor: "AMD".into(), driver: "1".into(), metrics: Metrics::default(), controls: f.controls.clone(), note: None }]
    }
    fn metrics(&mut self) -> Vec<(String, Metrics)> {
        Vec::new()
    }
    fn write(&mut self, _: &str, id: &str, value: &Value) -> Result<(), String> {
        {
            let mut f = self.0.borrow_mut();
            let disk = std::fs::read(&f.file).ok().and_then(|b| serde_json::from_slice(&b).ok());
            f.on_disk.push(disk);
            f.written.push((id.into(), value.clone()));
            if f.refuse > 0 {
                f.refuse -= 1;
                return Err("No.".into());
            }
            if f.ignore {
                return Ok(());
            }
        }
        self.put(id, value.clone());
        // As AMD documents: the other one goes off by itself.
        match (id, value) {
            ("chill", Value::Bool(true)) => self.put("anti_lag", json!(false)),
            ("anti_lag", Value::Bool(true)) => self.put("chill", json!(false)),
            _ => {}
        }
        Ok(())
    }
    fn reset(&mut self, _: &str) -> Result<(), String> {
        self.0.borrow_mut().controls.iter_mut().filter(|c| c.confirm).for_each(|c| c.value = c.default.clone());
        Ok(())
    }
}

struct Bench {
    card: Shared,
    engine: Engine<Shared>,
    t0: Instant,
    file: PathBuf,
}
impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.file.parent().unwrap());
    }
}

fn bench(name: &str) -> Bench {
    let dir = std::env::temp_dir().join(format!("acerig-gpu-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("gpu-trial.json");
    let (card, t0) = (Shared::new(&file), Instant::now());
    Bench { engine: Engine::new(card.clone(), file.clone(), t0), card, t0, file }
}
fn s(n: u64) -> Duration {
    Duration::from_secs(n)
}

#[test]
fn a_power_change_goes_back_unless_kept() {
    let mut b = bench("back");
    let st = b.engine.set(CARD, "power_limit", &json!(10), b.t0).unwrap();
    assert_eq!(st.pending, Some(Pending { id: "power_limit".into(), label: "power_limit".into(), seconds_left: 15 }));
    // The way back was on disk before the driver was touched.
    let disk = b.card.0.borrow().on_disk[0].clone().unwrap();
    assert_eq!(disk.before[0], ("power_limit".to_string(), json!(0)));
    assert_eq!(disk.before.len(), 3);
    b.engine.tick(b.t0 + s(14));
    assert_eq!(b.card.value("power_limit"), json!(10));
    b.engine.tick(b.t0 + s(15));
    assert_eq!(b.card.value("power_limit"), json!(0));
    assert!(b.engine.trial.is_none() && !b.file.exists());
    assert!(b.engine.keep(b.t0 + s(16)).is_err());
}

#[test]
fn a_kept_change_stays() {
    let mut b = bench("keep");
    b.engine.set(CARD, "zero_rpm", &json!(false), b.t0).unwrap();
    assert_eq!(b.engine.keep(b.t0 + s(5)).unwrap().pending, None);
    b.engine.tick(b.t0 + s(60));
    assert_eq!(b.card.value("zero_rpm"), json!(false));
    assert!(!b.file.exists());
}

#[test]
fn keeping_too_late_does_not_keep() {
    let mut b = bench("late");
    b.engine.set(CARD, "power_limit", &json!(10), b.t0).unwrap();
    assert!(b.engine.keep(b.t0 + s(20)).is_err());
    assert_eq!(b.card.value("power_limit"), json!(0));
}

#[test]
fn moving_the_same_slider_again_still_goes_back_to_the_start() {
    let mut b = bench("again");
    b.engine.set(CARD, "power_limit", &json!(5), b.t0).unwrap();
    let st = b.engine.set(CARD, "power_limit", &json!(9), b.t0 + s(10)).unwrap();
    assert_eq!(st.pending.unwrap().seconds_left, 15);
    let e = b.engine.set(CARD, "zero_rpm", &json!(false), b.t0 + s(11)).unwrap_err();
    assert!(e.contains("Keep or undo"), "{e}");
    b.engine.undo(b.t0 + s(12)).unwrap();
    assert_eq!(b.card.value("power_limit"), json!(0));
}

#[test]
fn a_trial_cut_short_is_put_right_at_the_next_start() {
    let mut b = bench("crash");
    b.engine.set(CARD, "power_limit", &json!(12), b.t0).unwrap();
    // The program ends here, and the card is slow to appear next time.
    b.card.0.borrow_mut().present = false;
    let mut next = Engine::new(b.card.clone(), b.file.clone(), b.t0);
    assert!(b.file.exists() && next.trial.is_some());
    b.card.0.borrow_mut().present = true;
    next.tick(b.t0 + AGAIN);
    assert_eq!(b.card.value("power_limit"), json!(0));
    assert!(next.trial.is_none() && !b.file.exists());
    assert!(next.state(b.t0).adapters[0].note.as_ref().unwrap().contains("back as it was"));
}

#[test]
fn a_refused_way_back_is_tried_until_it_works() {
    let mut b = bench("retry");
    b.engine.set(CARD, "power_limit", &json!(12), b.t0).unwrap();
    b.card.0.borrow_mut().refuse = 3;
    b.engine.tick(b.t0 + s(15));
    assert_eq!(b.card.value("power_limit"), json!(12));
    assert!(b.file.exists());
    assert!(b.engine.keep(b.t0 + s(16)).is_err());
    b.engine.tick(b.t0 + s(20));
    assert_eq!(b.card.value("power_limit"), json!(0));
    assert!(!b.file.exists());
}

#[test]
fn a_driver_restart_during_a_trial_still_ends_with_the_earlier_values() {
    let mut b = bench("restart");
    b.engine.set(CARD, "power_limit", &json!(12), b.t0).unwrap();
    b.card.0.borrow_mut().present = false;
    b.engine.tick(b.t0 + s(15));
    let st = b.engine.state(b.t0 + s(16));
    assert_eq!(st.pending.unwrap().seconds_left, 0);
    assert!(b.file.exists());
    b.card.0.borrow_mut().present = true;
    b.engine.tick(b.t0 + s(20));
    assert_eq!(b.card.value("power_limit"), json!(0));
}

#[test]
fn a_change_that_waited_out_a_stuck_driver_is_dropped() {
    let mut b = bench("stale");
    let Some(old) = Instant::now().checked_sub(PATIENCE) else { return };
    let (tx, rx) = sync_channel(1);
    serve(&mut b.engine, Job::Do(Op::Set(CARD.into(), "power_limit".into(), json!(10)), old, tx));
    assert!(rx.recv().is_err());
    assert!(b.card.0.borrow().written.is_empty());
    let (tx, rx) = sync_channel(1);
    serve(&mut b.engine, Job::Do(Op::Undo, old, tx));
    assert!(rx.recv().unwrap().is_ok());
}

#[test]
fn what_the_driver_really_took_is_reported() {
    let mut b = bench("ignored");
    b.card.0.borrow_mut().ignore = true;
    let e = b.engine.set(CARD, "power_limit", &json!(10), b.t0).unwrap_err();
    assert!(e.contains("still 0"), "{e}");
    assert!(b.engine.trial.is_none() && !b.file.exists());
}

#[test]
fn a_refused_change_leaves_no_trial() {
    let mut b = bench("refused");
    b.card.0.borrow_mut().refuse = 1;
    assert_eq!(b.engine.set(CARD, "power_limit", &json!(10), b.t0).unwrap_err(), "No.");
    assert!(b.engine.trial.is_none() && !b.file.exists());
}

#[test]
fn nothing_changes_when_the_way_back_cannot_be_saved() {
    let mut b = bench("disk");
    std::fs::create_dir_all(b.file.with_extension("tmp")).unwrap();
    assert!(b.engine.set(CARD, "power_limit", &json!(10), b.t0).is_err());
    assert!(b.card.0.borrow().written.is_empty());
}

#[test]
fn an_unknown_earlier_value_stops_the_change() {
    let mut b = bench("unknown");
    b.card.put("zero_rpm", Value::Null);
    assert!(b.engine.set(CARD, "power_limit", &json!(10), b.t0).is_err());
    assert!(b.card.0.borrow().written.is_empty());
}

#[test]
fn features_that_exclude_each_other_say_so() {
    let mut b = bench("pair");
    let st = b.engine.set(CARD, "chill", &json!(true), b.t0).unwrap();
    assert_eq!(st.adapters[0].note.as_deref(), Some("The driver also changed anti_lag to off."));
    assert_eq!(st.pending, None);
    b.card.0.borrow_mut().refuse = 1;
    let e = b.engine.set(CARD, "anti_lag", &json!(true), b.t0).unwrap_err();
    assert!(e.contains("chill, which is on"), "{e}");
}

#[test]
fn values_are_checked_before_the_driver_sees_them() {
    let mut b = bench("check");
    for (id, v) in [("power_limit", json!(16)), ("power_limit", json!("5")), ("zero_rpm", json!(1)), ("chill_min", json!(150)), ("chill_max", json!(60)), ("clock", json!(1))] {
        assert!(b.engine.set(CARD, id, &v, b.t0).is_err(), "{id} {v}");
    }
    b.card.0.borrow_mut().controls[0].locked = Some("Locked.".into());
    assert_eq!(b.engine.set(CARD, "power_limit", &json!(5), b.t0).unwrap_err(), "Locked.");
    assert!(b.card.0.borrow().written.is_empty());
}

#[test]
fn a_reset_ends_a_trial() {
    let mut b = bench("reset");
    b.engine.set(CARD, "power_limit", &json!(10), b.t0).unwrap();
    assert_eq!(b.engine.reset(CARD, b.t0 + s(3)).unwrap().pending, None);
    assert_eq!(b.card.value("power_limit"), json!(0));
    assert!(!b.file.exists());
}

#[test]
fn an_unreadable_record_is_set_aside_and_said() {
    let b = bench("bad");
    std::fs::create_dir_all(b.file.parent().unwrap()).unwrap();
    std::fs::write(&b.file, b"{half").unwrap();
    let mut e = Engine::new(b.card.clone(), b.file.clone(), b.t0);
    assert!(e.trial.is_none() && !b.file.exists());
    assert!(e.state(b.t0).adapters[0].note.is_some());
}

#[test]
fn a_fan_curve_cannot_cook_the_card() {
    let mut b = bench("curve");
    let mut set = |v: Value| b.engine.set(CARD, "fan_curve", &v, b.t0);
    let e = set(json!([[50, 40], [60, 30], [80, 50], [90, 70], [100, 100]])).unwrap_err();
    assert!(e.contains("may not fall"), "{e}");
    let e = set(json!([[50, 20], [60, 20], [80, 20], [90, 20], [100, 100]])).unwrap_err();
    assert!(e.contains("°C the fan must run"), "{e}");
    // Fast enough at each point of its own, but it stops rising too early.
    assert!(set(json!([[30, 20], [40, 20], [50, 20], [60, 30], [70, 35]])).is_err());
    assert!(set(json!([[50, 20], [50, 20], [80, 50], [90, 70], [100, 100]])).is_err());
    assert!(set(json!([[50, 20], [80, 50], [100, 100]])).is_err());
    assert!(set(json!([[50, 10], [70, 30], [80, 50], [90, 70], [100, 100]])).is_err());
    let good = json!([[45, 25], [65, 35], [75, 45], [85, 70], [95, 100]]);
    assert_eq!(set(good).unwrap().pending.unwrap().id, "fan_curve");
    // Going back to the driver's own is always allowed.
    assert!(set(stock()).is_ok());
}
