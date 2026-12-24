//! All against a made-up card, which can be as slow and as wrong as a real driver.

use super::*;
use serde_json::json;
use std::cell::{RefCell, RefMut};
use std::collections::VecDeque;
use std::rc::Rc;

const CARD: &str = "CARD";

/// How one write goes: when it takes effect, and what the driver says at once.
#[derive(Clone)]
struct Answer {
    lands: Option<Duration>,
    says: Result<(), String>,
}
fn late(secs: u64) -> Answer {
    Answer { lands: Some(s(secs)), says: Ok(()) }
}
/// The driver reports a failure and does it all the same, `secs` later.
fn timeout(secs: u64) -> Answer {
    Answer { lands: Some(s(secs)), says: Err("The AMD driver took too long.".into()) }
}
fn refused() -> Answer {
    Answer { lands: None, says: Err("No.".into()) }
}
fn ignored() -> Answer {
    Answer { lands: None, says: Ok(()) }
}

struct Fake {
    controls: Vec<Control>,
    now: Instant,
    written: Vec<(String, Value)>,
    /// How the next writes go, one each; after that, `usual`.
    answers: VecDeque<Answer>,
    usual: Answer,
    /// Writes on their way.
    coming: Vec<(Instant, String, Value)>,
    present: bool,
    file: PathBuf,
    /// What the trial file held at each write.
    on_disk: Vec<Option<Record>>,
}

impl Fake {
    fn put(&mut self, id: &str, v: Value) {
        self.controls.iter_mut().find(|c| c.id == id).unwrap().value = v;
    }
    /// Lets through what is due, in the order it falls due.
    fn catch_up(&mut self) {
        self.coming.sort_by_key(|c| c.0);
        while self.coming.first().is_some_and(|c| c.0 <= self.now) {
            let (_, id, v) = self.coming.remove(0);
            self.put(&id, v.clone());
            // As AMD documents: the other one goes off by itself.
            match (id.as_str(), v) {
                ("chill", Value::Bool(true)) => self.put("anti_lag", json!(false)),
                ("anti_lag", Value::Bool(true)) => self.put("chill", json!(false)),
                _ => {}
            }
        }
    }
}

#[derive(Clone)]
struct Shared(Rc<RefCell<Fake>>);

fn stock() -> Value {
    json!([[50, 23], [70, 30], [80, 45], [90, 65], [100, 90]])
}

impl Shared {
    fn new(file: &Path) -> Self {
        let r = |min: f64, max: f64| Kind::Range { min, max, step: 1.0, unit: "%".into() };
        let c = |id: &str, kind, value: Value| control(id, id, "", "", kind, Some(value), None);
        let trial = |c: Control| Control { confirm: true, default: c.value.clone(), ..c };
        let curve = Kind::Curve { x_min: 25.0, x_max: 110.0, x_unit: "°C".into(), y_min: 15.0, y_max: 100.0, y_unit: "%".into(), points: 5 };
        Shared(Rc::new(RefCell::new(Fake {
            controls: vec![
                trial(c("power_limit", r(-10.0, 15.0), json!(0))),
                trial(c("fan_curve", curve, stock())),
                trial(c("zero_rpm", Kind::Toggle, json!(true))),
                c("anti_lag", Kind::Toggle, json!(true)),
                c("chill", Kind::Toggle, json!(false)),
                c("chill_min", r(30.0, 300.0), json!(70)),
                c("chill_max", r(30.0, 300.0), json!(140)),
            ],
            now: Instant::now(),
            written: Vec::new(),
            answers: VecDeque::new(),
            usual: late(0),
            coming: Vec::new(),
            present: true,
            file: file.into(),
            on_disk: Vec::new(),
        })))
    }
    fn f(&self) -> RefMut<'_, Fake> {
        let mut f = self.0.borrow_mut();
        f.catch_up();
        f
    }
    fn value(&self, id: &str) -> Value {
        value_in(&self.f().controls, id).unwrap().clone()
    }
}

impl Backend for Shared {
    fn adapters(&mut self) -> Vec<Adapter> {
        let f = self.f();
        if !f.present {
            return Vec::new();
        }
        vec![Adapter { id: CARD.into(), name: "Fake".into(), vendor: "AMD".into(), driver: "1".into(), metrics: Metrics::default(), controls: f.controls.clone(), note: None }]
    }
    fn metrics(&mut self) -> Vec<(String, Metrics)> {
        Vec::new()
    }
    fn write(&mut self, _: &str, id: &str, value: &Value) -> Result<(), String> {
        let mut f = self.f();
        let disk = std::fs::read(&f.file).ok().and_then(|b| serde_json::from_slice(&b).ok());
        f.on_disk.push(disk);
        f.written.push((id.into(), value.clone()));
        let a = f.answers.pop_front().unwrap_or_else(|| f.usual.clone());
        if let Some(d) = a.lands {
            let at = f.now + d;
            f.coming.push((at, id.into(), value.clone()));
        }
        a.says
    }
    fn reset(&mut self, _: &str) -> Result<(), String> {
        self.f().controls.iter_mut().filter(|c| c.confirm).for_each(|c| c.value = c.default.clone());
        Ok(())
    }
    fn now(&self) -> Instant {
        self.0.borrow().now
    }
    fn pause(&mut self, d: Duration) {
        self.0.borrow_mut().now += d;
    }
}

struct Bench {
    card: Shared,
    engine: Engine<Shared>,
    file: PathBuf,
}
impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.file.parent().unwrap());
    }
}
impl Bench {
    fn set(&mut self, id: &str, v: Value) -> Result<GpuState, String> {
        self.engine.set(CARD, id, &v)
    }
    fn answers(&self, a: impl IntoIterator<Item = Answer>) {
        self.card.f().answers = a.into_iter().collect();
    }
    /// Lets time pass as the owning thread does: asleep until something is due.
    fn pass(&mut self, secs: u64) {
        let end = self.card.now() + s(secs);
        while let Some(d) = self.engine.wait().filter(|d| self.card.now() + *d <= end) {
            self.card.pause(d);
            self.engine.tick();
        }
        let left = end.saturating_duration_since(self.card.now());
        self.card.pause(left);
    }
    /// Ace Rig stops and starts again.
    fn restart(&mut self) {
        self.engine = Engine::new(self.card.clone(), self.file.clone());
    }
    fn power(&self) -> Value {
        self.card.value("power_limit")
    }
    fn done(&self) -> bool {
        self.engine.trial.is_none() && !self.file.exists()
    }
}

fn bench(name: &str) -> Bench {
    let dir = std::env::temp_dir().join(format!("acerig-gpu-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("gpu-trial.json");
    let card = Shared::new(&file);
    Bench { engine: Engine::new(card.clone(), file.clone()), card, file }
}
fn s(n: u64) -> Duration {
    Duration::from_secs(n)
}

// ---------- a driver that behaves ----------

#[test]
fn a_power_change_goes_back_unless_kept() {
    let mut b = bench("back");
    let st = b.set("power_limit", json!(10)).unwrap();
    assert_eq!(st.pending, Some(Pending { id: "power_limit".into(), label: "power_limit".into(), seconds_left: 15 }));
    // The way back was on disk before the driver was touched.
    let disk = b.card.f().on_disk[0].clone().unwrap();
    assert_eq!(disk.before[0], ("power_limit".to_string(), json!(0)));
    assert_eq!((disk.before.len(), disk.tried), (3, json!(10)));
    b.pass(14);
    assert_eq!(b.power(), json!(10));
    b.pass(1);
    assert_eq!(b.power(), json!(0));
    // Back for the user at once, but the record stays until that has held.
    assert_eq!(b.engine.state().pending, None);
    assert!(b.file.exists());
    assert!(b.engine.keep().is_err());
    b.pass(12);
    assert!(b.done());
    assert!(b.engine.keep().is_err());
}

#[test]
fn a_kept_change_stays() {
    let mut b = bench("keep");
    b.set("zero_rpm", json!(false)).unwrap();
    b.pass(5);
    assert_eq!(b.engine.keep().unwrap().pending, None);
    assert!(b.done());
    b.pass(60);
    b.restart();
    assert_eq!(b.card.value("zero_rpm"), json!(false));
}

#[test]
fn keeping_too_late_does_not_keep() {
    let mut b = bench("late");
    b.set("power_limit", json!(10)).unwrap();
    // The thread was busy and has not ticked.
    b.card.pause(s(20));
    assert!(b.engine.keep().is_err());
    assert_eq!(b.power(), json!(0));
}

#[test]
fn moving_the_same_slider_again_still_goes_back_to_the_start() {
    let mut b = bench("again");
    b.set("power_limit", json!(5)).unwrap();
    b.pass(10);
    assert_eq!(b.set("power_limit", json!(9)).unwrap().pending.unwrap().seconds_left, 15);
    let e = b.set("zero_rpm", json!(false)).unwrap_err();
    assert!(e.contains("Keep or undo"), "{e}");
    b.engine.undo().unwrap();
    assert_eq!(b.power(), json!(0));
    // Trying again at once is fine, and still returns to the start.
    b.set("power_limit", json!(7)).unwrap();
    b.pass(30);
    assert_eq!(b.power(), json!(0));
    assert!(b.done());
}

#[test]
fn a_trial_cut_short_is_put_right_at_the_next_start() {
    let mut b = bench("crash");
    b.set("power_limit", json!(12)).unwrap();
    // The card is slow to appear next time.
    b.card.f().present = false;
    b.restart();
    assert!(b.file.exists() && b.engine.trial.is_some());
    b.card.f().present = true;
    b.pass(5);
    assert_eq!(b.power(), json!(0));
    assert!(b.engine.state().adapters[0].note.as_ref().unwrap().contains("back as it was"));
    b.pass(12);
    assert!(b.done());
}

// ---------- a driver that is slow, late or wrong about it ----------

#[test]
fn a_change_that_lands_after_it_was_given_up_on_is_undone() {
    // 4 seconds is longer than the look after a write; the write back is quick, so the change
    // lands on top of it.
    for (name, first) in [("slow-ok", late(4)), ("slow-timeout", timeout(4)), ("slow-9", timeout(9))] {
        let mut b = bench(name);
        b.answers([first]);
        assert!(b.set("power_limit", json!(10)).is_err(), "{name}");
        // Written back although the driver said it had never changed.
        assert_eq!(b.card.f().written.last(), Some(&("power_limit".to_string(), json!(0))), "{name}");
        assert!(b.file.exists(), "{name}");
        b.pass(60);
        assert_eq!(b.power(), json!(0), "{name}");
        assert!(b.done(), "{name}");
    }
}

#[test]
fn a_change_that_shows_a_little_late_is_a_normal_trial() {
    for (name, first) in [("little", late(1)), ("little-timeout", timeout(1))] {
        let mut b = bench(name);
        b.answers([first]);
        assert_eq!(b.set("power_limit", json!(10)).unwrap().pending.unwrap().seconds_left, 15, "{name}");
        b.pass(30);
        assert_eq!(b.power(), json!(0));
        assert!(b.done());
    }
}

#[test]
fn a_write_back_that_is_slow_is_waited_for() {
    let mut b = bench("slow-back");
    b.set("power_limit", json!(10)).unwrap();
    b.card.f().usual = timeout(7);
    assert!(b.engine.undo().is_err());
    // Not there yet, and it says so.
    assert_eq!(b.engine.state().pending.unwrap().seconds_left, 0);
    b.pass(60);
    assert_eq!(b.power(), json!(0));
    assert!(b.done());
}

#[test]
fn quitting_just_after_a_slow_change_ends_with_the_earlier_value() {
    let mut b = bench("quit");
    b.answers([timeout(6)]);
    assert!(b.set("power_limit", json!(10)).is_err());
    // Closing asks for an undo, which finds everything in place.
    b.engine.undo().unwrap();
    assert!(b.file.exists());
    // It lands while Ace Rig is closed.
    b.card.pause(s(30));
    assert_eq!(b.power(), json!(10));
    b.restart();
    assert_eq!(b.power(), json!(0));
    b.pass(12);
    assert!(b.done());
}

#[test]
fn after_a_clean_quit_a_later_change_by_someone_else_is_left_alone() {
    let mut b = bench("else");
    b.set("power_limit", json!(10)).unwrap();
    b.engine.undo().unwrap();
    b.card.f().put("power_limit", json!(-5));
    b.restart();
    assert_eq!(b.power(), json!(-5));
    assert!(b.done());
}

#[test]
fn a_crash_with_a_change_on_its_way_ends_with_the_earlier_value() {
    let mut b = bench("crash-late");
    b.answers([late(8)]);
    // Stopped between the write and the look: only the record and the driver know of it.
    let old = b.engine.controls(CARD).unwrap();
    b.engine.begin(CARD, &old[0], &old, &json!(10)).unwrap();
    b.card.clone().write(CARD, "power_limit", &json!(10)).unwrap();
    b.restart();
    assert_eq!(b.power(), json!(0));
    assert!(b.file.exists());
    b.pass(60);
    assert_eq!(b.power(), json!(0));
    assert!(b.done());
}

#[test]
fn a_refused_way_back_is_tried_until_it_works() {
    let mut b = bench("retry");
    b.set("power_limit", json!(12)).unwrap();
    b.answers([refused(), refused(), refused()]);
    b.pass(15);
    assert_eq!(b.power(), json!(12));
    assert!(b.file.exists() && b.engine.keep().is_err());
    b.pass(30);
    assert_eq!(b.power(), json!(0));
    assert!(b.done());
}

#[test]
fn a_driver_restart_during_a_trial_still_ends_with_the_earlier_values() {
    let mut b = bench("restart");
    b.set("power_limit", json!(12)).unwrap();
    b.card.f().present = false;
    b.pass(20);
    assert_eq!(b.engine.state().pending.unwrap().seconds_left, 0);
    assert!(b.file.exists());
    b.card.f().present = true;
    b.pass(60);
    assert_eq!(b.power(), json!(0));
    assert!(b.done());
}

#[test]
fn a_reset_ends_a_trial_and_a_late_change_does_not_survive_it() {
    let mut b = bench("reset");
    b.set("power_limit", json!(5)).unwrap();
    let at = b.card.now() + s(6);
    b.card.f().coming.push((at, "power_limit".into(), json!(9)));
    assert_eq!(b.engine.reset(CARD).unwrap().pending, None);
    assert_eq!(b.power(), json!(0));
    b.pass(60);
    assert_eq!(b.power(), json!(0));
    assert!(b.done());
}

#[test]
fn a_change_that_waited_out_a_stuck_driver_is_dropped() {
    let mut b = bench("stale");
    let Some(old) = Instant::now().checked_sub(PATIENCE) else { return };
    let (tx, rx) = sync_channel(1);
    serve(&mut b.engine, Job::Do(Op::Set(CARD.into(), "power_limit".into(), json!(10)), old, tx));
    assert!(rx.recv().is_err());
    assert!(b.card.f().written.is_empty());
    let (tx, rx) = sync_channel(1);
    serve(&mut b.engine, Job::Do(Op::Undo, old, tx));
    assert!(rx.recv().unwrap().is_ok());
}

#[test]
fn a_driver_that_does_nothing_is_reported() {
    let mut b = bench("ignored");
    b.card.f().usual = ignored();
    let e = b.set("power_limit", json!(10)).unwrap_err();
    assert!(e.contains("still 0"), "{e}");
    b.pass(15);
    assert!(b.done());
}

#[test]
fn a_driver_that_refuses_everything_leaves_no_trial_for_ever() {
    let mut b = bench("refused");
    b.card.f().usual = refused();
    assert_eq!(b.set("power_limit", json!(10)).unwrap_err(), "No.");
    // Longer than usual, as not even the write back was accepted.
    b.pass(15);
    assert!(b.file.exists());
    b.pass(30);
    assert!(b.done());
}

// ---------- a trial that cannot be put back ----------

#[test]
fn the_user_can_let_go_of_a_trial_whose_card_is_gone() {
    let mut b = bench("gone");
    b.set("power_limit", json!(12)).unwrap();
    b.card.f().present = false;
    b.pass(15);
    // Not on the first failure.
    assert!(b.engine.keep().is_err());
    b.pass(600);
    // Never by itself.
    assert!(b.file.exists() && b.engine.trial.is_some());
    assert!(b.engine.state().pending.unwrap().label.contains("could not be put back"));
    assert_eq!(b.engine.keep().unwrap().pending, None);
    assert!(b.done());
    b.card.f().present = true;
    let note = b.engine.state().adapters[0].note.clone().unwrap();
    assert!(note.contains("not restored"), "{note}");
    assert!(b.set("zero_rpm", json!(false)).is_ok());
}

#[test]
fn the_user_can_let_go_of_a_value_the_driver_no_longer_takes() {
    let mut b = bench("range");
    b.set("power_limit", json!(12)).unwrap();
    b.card.f().usual = refused();
    b.restart();
    let e = b.set("zero_rpm", json!(false)).unwrap_err();
    assert!(e.contains("being put back"), "{e}");
    b.pass(60);
    assert!(b.engine.state().adapters[0].note.as_ref().unwrap().contains("Choose Keep"));
    b.engine.keep().unwrap();
    assert!(b.done());
    assert_eq!(b.power(), json!(12));
}

// ---------- refusing to start ----------

#[test]
fn nothing_changes_when_the_way_back_cannot_be_saved() {
    let mut b = bench("disk");
    std::fs::create_dir_all(b.file.with_extension("tmp")).unwrap();
    std::fs::create_dir_all(b.file.with_file_name("gpu-before.tmp")).unwrap();
    assert!(b.set("power_limit", json!(10)).is_err());
    assert!(b.set("anti_lag", json!(false)).is_err());
    assert!(b.card.f().written.is_empty() && b.engine.trial.is_none());
}

#[test]
fn an_unknown_earlier_value_stops_the_change() {
    let mut b = bench("unknown");
    b.card.f().put("zero_rpm", Value::Null);
    assert!(b.set("power_limit", json!(10)).is_err());
    assert!(b.card.f().written.is_empty());
}

#[test]
fn values_are_checked_before_the_driver_sees_them() {
    let mut b = bench("check");
    for (id, v) in [("power_limit", json!(16)), ("power_limit", json!("5")), ("zero_rpm", json!(1)), ("chill_min", json!(150)), ("chill_max", json!(60)), ("clock", json!(1))] {
        assert!(b.set(id, v.clone()).is_err(), "{id} {v}");
    }
    b.card.f().controls[0].locked = Some("Locked.".into());
    assert_eq!(b.set("power_limit", json!(5)).unwrap_err(), "Locked.");
    assert!(b.card.f().written.is_empty());
}

#[test]
fn an_unreadable_record_is_set_aside_and_said() {
    let mut b = bench("bad");
    std::fs::create_dir_all(b.file.parent().unwrap()).unwrap();
    std::fs::write(&b.file, b"{half").unwrap();
    b.restart();
    assert!(b.done() && b.file.with_extension("unreadable").exists());
    assert!(b.engine.state().adapters[0].note.is_some());
}

// ---------- games and screens ----------

fn default_of(st: &GpuState, id: &str) -> Value {
    st.adapters[0].controls.iter().find(|c| c.id == id).unwrap().default.clone()
}

#[test]
fn the_value_from_before_ace_rig_is_offered_as_the_way_back() {
    let mut b = bench("before");
    assert_eq!(default_of(&b.engine.state(), "chill_max"), Value::Null);
    assert_eq!(default_of(&b.set("chill_max", json!(100)).unwrap(), "chill_max"), json!(140));
    // Still the first one after more changes and a restart.
    b.set("chill_max", json!(90)).unwrap();
    b.restart();
    assert_eq!(default_of(&b.engine.state(), "chill_max"), json!(140));
    // Once back there is nothing to put back, and a later change starts afresh.
    assert_eq!(default_of(&b.set("chill_max", json!(140)).unwrap(), "chill_max"), Value::Null);
    b.card.f().put("chill_max", json!(200));
    assert_eq!(default_of(&b.set("chill_max", json!(150)).unwrap(), "chill_max"), json!(200));
    // Power and fan keep the driver's own default.
    assert_eq!(default_of(&b.set("power_limit", json!(5)).unwrap(), "power_limit"), json!(0));
}

#[test]
fn features_that_exclude_each_other_say_so_and_can_both_go_back() {
    let mut b = bench("pair");
    let st = b.set("chill", json!(true)).unwrap();
    assert_eq!(st.adapters[0].note.as_deref(), Some("The driver also changed anti_lag to off."));
    assert_eq!(st.pending, None);
    assert_eq!((default_of(&st, "chill"), default_of(&st, "anti_lag")), (json!(false), json!(true)));
    b.answers([refused()]);
    let e = b.set("anti_lag", json!(true)).unwrap_err();
    assert!(e.contains("chill, which is on"), "{e}");
}

// ---------- the fan ----------

#[test]
fn a_fan_curve_cannot_cook_the_card() {
    let mut b = bench("curve");
    let mut set = |v: Value| b.set("fan_curve", v);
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

#[test]
fn a_blank_or_misread_driver_curve_does_not_lower_the_floor() {
    let low = [[50.0, 15.0], [60.0, 15.0], [70.0, 15.0], [80.0, 15.0], [90.0, 20.0]];
    let falling = [[50.0, 90.0], [100.0, 60.0]];
    let gentle = [[50.0, 20.0], [70.0, 20.0], [80.0, 30.0], [90.0, 50.0], [100.0, 70.0]];
    for (normal, ok) in [(&low[..], false), (&[[0.0, 0.0]; 5][..], false), (&falling[..], false), (&[][..], false), (&gentle[..], true)] {
        assert_eq!(believable(normal, 110.0), ok, "{normal:?}");
        assert_eq!(check_curve(&gentle, Some(normal), 110.0, 100.0).is_ok(), ok, "{normal:?}");
    }
    // Not even when it is asked for as it stands.
    assert!(check_curve(&low, Some(&low), 110.0, 100.0).is_err());
}
