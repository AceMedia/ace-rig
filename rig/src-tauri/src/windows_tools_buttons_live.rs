//! Ace Rig's buttons on windows of another program, on a private desktop the user never sees.
//! That desktop is never put together on a screen, so what a user would see is made here from
//! two pictures: the window's and, over it, the overlay's own.
//!
//! The pointer is a pair of numbers. No real input is sent, and none could reach these windows.

use super::super::live::*;
use super::super::style::live::{again, keep, picture as whole, Other};
use super::*;
use crate::buttons_art::{Inactive, Kind};
use crate::style::{Dress, Paint};
use std::sync::atomic::{AtomicI32, Ordering};

static POINTER: [AtomicI32; 3] = [AtomicI32::new(-1), AtomicI32::new(-1), AtomicI32::new(0)];

fn point(x: i32, y: i32, down: bool) {
    [x, y, down as i32].iter().zip(&POINTER).for_each(|(v, p)| p.store(*v, Ordering::SeqCst));
}

fn stand_in() -> (i32, i32, bool) {
    let p = |i: usize| POINTER[i].load(Ordering::SeqCst);
    (p(0), p(1), p(2) != 0)
}

fn look(kind: Kind) -> Buttons {
    Buttons { kind, size: 90, on_hover: false, colours: [Paint::Windows; 3], inactive: Inactive::Same }
}

fn dress(kind: Kind) -> Dress {
    Dress { buttons: Some(look(kind)), ..Dress::default() }
}

fn rig() -> Engine {
    point(-1, -1, false);
    let mut e = engine_with(&[]);
    e.style.covers.pointer = stand_in;
    e.style.covers.theme = || (None, None, 0);
    e
}

/// The engine's own round, for a while: messages, and a beat as its timer would give.
fn live_on(e: &mut Engine, ms: u64, front: Win) {
    let until = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < until {
        pump(12, || e.sync(front));
        e.style.beat([0, 0x78, 0xd4]);
    }
}

/// Starts to dress the windows there are, and waits for the answers about them.
fn put_on(e: &mut Engine, d: Dress, front: Win) {
    e.style.dress(d);
    ALL.set(true);
    e.sync(front);
    live_on(e, 900, front);
}

fn cover(e: &Engine, w: Win) -> &Cover {
    &e.style.covers.all[&w]
}

fn covered(e: &Engine, w: Win) -> bool {
    e.style.covers.all.get(&w).is_some_and(|c| shown(c.overlay.0) && c.alpha > 0.0)
}

/// The window with its overlay on it, as it would be seen.
fn seen(e: &Engine, w: Win) -> (i32, i32, Vec<u32>) {
    let (wide, tall, mut px) = whole(w);
    if covered(e, w) {
        let (b, o) = (bounds(w).unwrap(), bounds(cover(e, w).overlay.0).unwrap());
        let p = cover(e, w).painted.as_ref().unwrap();
        assert_eq!((o.2 - o.0, o.3 - o.1), p.scene.size, "the overlay has the size of its picture");
        for (i, art) in draw(&p.look, &p.scene).iter().enumerate() {
            let (x, y) = (i as i32 % p.scene.size.0 + o.0 - b.0, i as i32 / p.scene.size.0 + o.1 - b.1);
            let c = on_colour(*art, p.scene.behind);
            if x < wide && y < tall {
                px[(y * wide + x) as usize] = 0xff00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
            }
        }
    }
    (wide, tall, px)
}

#[test]
fn covers_what_it_is_sure_of_and_leaves_the_rest() {
    private(|| {
        let mut other = Other::new();
        let [plain, own_frame, dialog, popup, tool, stuck] = ["plain", "own-frame", "dialog", "popup", "tool", "stuck-until-told"].map(|k| other.open(k));
        let no_max = Own::new(0, WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, (900, 200, 1400, 500), true);
        let grey = Own::new(0, WS_OVERLAPPEDWINDOW, (900, 520, 1400, 800), true);
        unsafe { EnableMenuItem(GetSystemMenu(grey.w as HWND, 0), SC_CLOSE, MF_BYCOMMAND | MF_GRAYED) };
        let mut e = rig();
        let before = whole(plain);
        let t = Instant::now();
        put_on(&mut e, dress(Kind::Cassette), plain);
        assert!(t.elapsed() < Duration::from_millis(1500), "a stuck program holds nothing up: {:?}", t.elapsed());

        // One thread asks about one window at a time, in no order, and the stuck one holds it for
        // most of a second. So every answer that counts below is waited for, however late a slow
        // PC makes it: the stuck one stays stuck, and no answer about it can change. A program
        // that was too slow for both looks is left for a minute, so it is looked at again.
        let sure = [("plain", plain), ("dialog", dialog), ("no maximise", no_max.w), ("grey close", grey.w)];
        let answered = |e: &Engine, w: Win| e.style.covers.all.get(&w).is_some_and(|c| c.looks > 0 && !c.asked);
        let until = Instant::now() + Duration::from_secs(20);
        while Instant::now() < until && !(sure.iter().all(|s| covered(&e, s.1)) && cover(&e, own_frame).left.is_some() && answered(&e, stuck)) {
            let unsure = |c: &Cover| c.left == Some(NOT_SURE) && !c.asked && c.soon == 0;
            if sure.iter().any(|s| unsure(cover(&e, s.1))) && e.style.covers.all.values().all(|c| !c.asked) {
                e.style.covers.look_again();
            }
            live_on(&mut e, 100, plain);
        }
        println!("all covered {:?} after the look began", t.elapsed());
        for (name, w) in sure {
            let c = cover(&e, w);
            assert!(covered(&e, w), "{name} at {:?}: left {:?}, found {:?}, colours {:?}, asked {}, looks {}, alpha {}, overlay shown {}", bounds(w), c.left, c.found, c.colours, c.asked, c.looks, c.alpha, shown(c.overlay.0));
            let o = &cover(&e, w).overlay;
            harmless(o);
            assert!(below(o.0, w));
            assert!(!on_top(o.0));
        }
        for w in [own_frame, stuck] {
            assert!(!covered(&e, w));
        }
        assert!(!e.style.covers.has(popup) && !e.style.covers.has(tool));
        assert_eq!(cover(&e, own_frame).left, Some(OWN_BAR));
        assert!(e.style.covers.left().iter().any(|l| l.1 == OWN_BAR));

        let found = |w: Win| cover(&e, w).found.unwrap();
        assert_eq!(found(plain).places.map(|p| p.is_some()), [true; 3]);
        assert_eq!(found(dialog).places.map(|p| p.is_some()), [false, false, true]);
        assert_eq!((found(no_max.w).disabled, found(grey.w).disabled), ([false, true, false], [false, false, true]));

        // Nothing outside the buttons changes, and nothing of the old symbols is left.
        let after = seen(&e, plain);
        let (b, o) = (bounds(plain).unwrap(), bounds(cover(&e, plain).overlay.0).unwrap());
        let inside = |i: usize| {
            let (x, y) = (i as i32 % before.0 + b.0, i as i32 / before.0 + b.1);
            (o.0..o.2).contains(&x) && (o.1..o.3).contains(&y)
        };
        assert!((0..before.2.len()).all(|i| inside(i) || before.2[i] == after.2[i]));
        let behind = cover(&e, plain).colours[1].unwrap();
        let edge = ((o.1 + 4 - b.1) * before.0 + o.0 - 3 - b.0) as usize;
        assert_eq!(before.2[edge] & 0xff_ffff, (behind[0] as u32) << 16 | (behind[1] as u32) << 8 | behind[2] as u32, "the exact colour beside it");

        // The real window is not touched at all.
        assert!(e.style.touched_nothing());
        assert_eq!(whole(plain).2, before.2);
        let overlays: Vec<Win> = e.style.covers.all.values().map(|c| c.overlay.0).collect();
        e.undo_all();
        assert!(overlays.iter().all(|o| !alive(*o)) && e.hooks.is_empty() && e.timer == 0 && e.style.covers.timer == 0);
        assert!(e.style.covers.left().is_empty());
        // The question to the stuck one still holds a thread, and that counts for the next test
        // too. Ended while stuck, its program can keep the thread waiting for a long time, so it
        // answers first.
        other.open("wake");
        let until = Instant::now() + Duration::from_secs(10);
        while !OPEN.lock().unwrap().is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    });
}

/// Programs that never answer: each holds one thread at most, and all together no more than a few.
#[test]
fn stuck_programs_do_not_pile_up_threads() {
    private(|| {
        let none_open = || OPEN.lock().unwrap().is_empty();
        // A question of the test before may still be held: its stand-in program was ended with
        // the test, and Windows takes a moment to tell the thread that waits for it.
        let begun = Instant::now();
        while !none_open() && begun.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(none_open());
        let mut other = Other::new();
        let stuck: Vec<Win> = (0..MOST_OPEN + 2).map(|_| other.open("stuck")).collect();
        let job = |w: Win| Job { window: w, key: key(w), active: false, touched: false, recipe: None };
        let count = |w: Win| OPEN.lock().unwrap().iter().filter(|o| **o == w).count();
        for w in stuck.iter().cycle().take(stuck.len() * 3) {
            // Held for good by a program that does not answer, as its picture or its buttons would be.
            question(*w, 5, || {
                std::thread::sleep(Duration::from_millis(3000));
                Ok(())
            });
            assert!(count(*w) <= 1);
            assert!(OPEN.lock().unwrap().len() <= MOST_OPEN);
        }
        assert_eq!(OPEN.lock().unwrap().len(), MOST_OPEN);
        assert!(!may_ask(stuck[0]) && !may_ask(stuck[MOST_OPEN]));
        assert!(look_at(&job(stuck[0])).found.is_none(), "nothing is asked, and nothing new is known");

        // Meanwhile what is known about other windows stays, and nothing waits.
        let own = Own::plain();
        let mut e = rig();
        put_on(&mut e, dress(Kind::Cassette), own.w);
        assert!(!cover(&e, own.w).asked && !covered(&e, own.w));
        std::thread::sleep(Duration::from_millis(2500));
        assert!(soon(none_open), "each lets go once it is answered");
        e.style.covers.look_again();
        live_on(&mut e, 900, own.w);
        assert!(covered(&e, own.w));
        e.undo_all();
        // Even a question that breaks down lets go.
        assert_eq!(question::<()>(own.w, 500, || panic!("as meant")), None);
        assert!(soon(|| may_ask(own.w)));
    });
}

#[test]
fn the_pointer_is_seen_on_the_right_button() {
    private(|| {
        let own = Own::plain();
        let mut e = rig();
        put_on(&mut e, dress(Kind::Traffic), own.w);
        let c = cover(&e, own.w);
        let places = c.found.unwrap().places.map(|p| p.unwrap());
        let (right, top) = (c.at.2, c.at.1);
        let middle = |i: usize| ((places[i].0 + places[i].2) / 2 + right, (places[i].1 + places[i].3) / 2 + top);
        let states = |e: &mut Engine, x: i32, y: i32, down: bool| {
            point(x, y, down);
            e.style.beat([0; 3]);
            cover(e, own.w).states
        };
        let only = |i: usize, s: State| std::array::from_fn(|n| if n == i { s } else { State::Rest });
        for i in 0..3 {
            let (x, y) = middle(i);
            assert_eq!(states(&mut e, x, y, false), only(i, State::Hover));
            assert_eq!(states(&mut e, x, y, true), only(i, State::Down));
            let next = middle((i + 1) % 3);
            assert_eq!(states(&mut e, next.0, next.1, true), [State::Rest; 3], "pressed on another");
            assert_eq!(states(&mut e, x, y, true), only(i, State::Down), "and back");
            assert_eq!(states(&mut e, 5, 5, false), [State::Rest; 3]);
            assert_eq!(states(&mut e, 5, 5, true), [State::Rest; 3]);
            assert_eq!(states(&mut e, x, y, true), [State::Rest; 3], "a press that began elsewhere");
            states(&mut e, 5, 5, false);
        }
        // Under another window the pointer is that window's.
        let (x, y) = middle(2);
        let over = Own::new(WS_EX_TOPMOST, WS_POPUP, (x - 60, y - 60, x + 60, y + 60), true);
        assert_eq!(states(&mut e, x, y, false), [State::Rest; 3]);
        drop(over);
        assert_eq!(states(&mut e, x, y, false), only(2, State::Hover));
        e.undo_all();
    });
}

#[test]
fn keeps_step_and_steps_aside() {
    private(|| {
        let a = monitors()[0].2;
        let own = Own::plain();
        let mut e = rig();
        put_on(&mut e, dress(Kind::Linux), own.w);
        let right_place = |e: &Engine| {
            let (c, f) = (cover(e, own.w), frame(own.w).unwrap());
            Some(bounds(c.overlay.0).unwrap()) == c.strip(&c.found.unwrap(), f)
        };
        assert!(covered(&e, own.w) && right_place(&e));

        // Slowly: it stays on, in its place. Then wider, and narrower from the left.
        for _ in 0..5 {
            place(own.w, None, bounds(own.w).map(|r| (r.0 + 6, r.1 + 4, r.2 + 6, r.3 + 4))).unwrap();
            live_on(&mut e, 60, own.w);
            assert!(covered(&e, own.w) && right_place(&e));
        }
        for by in [(0, 60), (40, 0)] {
            place(own.w, None, bounds(own.w).map(|r| (r.0 + by.0, r.1, r.2 + by.1, r.3))).unwrap();
            live_on(&mut e, 400, own.w);
            assert!(covered(&e, own.w) && right_place(&e));
        }
        // Fast: it is gone while the window moves, and back soon after.
        let mut gone = 0;
        for i in 0..12 {
            let x = if i % 2 == 0 { 120 } else { -120 };
            place(own.w, None, bounds(own.w).map(|r| (r.0 + x, r.1, r.2 + x, r.3))).unwrap();
            live_on(&mut e, 30, own.w);
            gone += !covered(&e, own.w) as u32;
        }
        assert!(gone >= 8, "seen in {} of 12 fast steps", 12 - gone);
        live_on(&mut e, 500, own.w);
        assert!(covered(&e, own.w) && right_place(&e));

        unsafe { ShowWindowAsync(own.w as HWND, SW_MAXIMIZE) };
        live_on(&mut e, 900, own.w);
        assert!(maximised(own.w) && covered(&e, own.w) && right_place(&e));
        assert!(cover(&e, own.w).painted.as_ref().unwrap().scene.restore);
        unsafe { ShowWindowAsync(own.w as HWND, SW_SHOWMINNOACTIVE) };
        live_on(&mut e, 500, 0);
        assert!(!covered(&e, own.w));
        unsafe { ShowWindowAsync(own.w as HWND, SW_SHOWNOACTIVATE) };
        live_on(&mut e, 900, own.w);
        assert!(covered(&e, own.w) && right_place(&e));

        // Another window over it covers the buttons as well.
        let over = Own::new(0, WS_OVERLAPPEDWINDOW, (a.0 + 300, a.1 + 100, a.0 + 1300, a.1 + 700), true);
        ALL.set(true);
        e.sync(over.w);
        live_on(&mut e, 900, over.w);
        assert!(covered(&e, over.w) && below(over.w, cover(&e, own.w).overlay.0) && below(cover(&e, own.w).overlay.0, own.w));
        // With nothing moving, one round must not lead to the next.
        let mut rounds = 0;
        pump(400, || {
            rounds += 1;
            e.sync(over.w)
        });
        assert!(rounds <= 2, "{rounds} rounds while nothing moved");

        let game = Own::new(WS_EX_LAYERED | WS_EX_TRANSPARENT, WS_POPUP, monitors()[0].1, true);
        assert!(is_game(game.w));
        ALL.set(true);
        e.sync(game.w);
        assert!(!covered(&e, own.w) && !covered(&e, over.w), "nothing over a game");
        drop(game);
        let (w, overlay) = (own.w, cover_or_none(&e, own.w));
        drop(own);
        ALL.set(true);
        e.sync(over.w);
        assert!(!e.style.covers.has(w) && overlay.is_none_or(|o| !alive(o)));
        e.undo_all();
    });
}

fn cover_or_none(e: &Engine, w: Win) -> Option<Win> {
    e.style.covers.all.get(&w).map(|c| c.overlay.0)
}

/// A look makes the program draw its whole window, so there has to be a reason for one.
#[test]
fn a_title_bar_is_looked_at_again_only_after_a_change() {
    static DARK: AtomicI32 = AtomicI32::new(0);
    private(|| {
        let own = Own::plain();
        let mut e = rig();
        e.style.covers.theme = || (Some(DARK.load(Ordering::SeqCst) as u32), None, 0);
        put_on(&mut e, dress(Kind::Cassette), own.w);
        live_on(&mut e, 600, own.w);
        assert!(covered(&e, own.w));
        // Rounds as the engine has them every second, and nothing to look for.
        let looks = |e: &mut Engine, what: &str, ms: u64, front: Win| {
            let before = cover(e, own.w).looks;
            for _ in 0..3 {
                ALL.set(true);
                e.sync(front);
                live_on(e, ms / 3, front);
            }
            let n = cover(e, own.w).looks - before;
            println!("{what}: {n} looks");
            n
        };
        assert_eq!(looks(&mut e, "nothing", 5000, own.w), 0);
        // One move of many steps is one look, at its end.
        for _ in 0..20 {
            place(own.w, None, bounds(own.w).map(|r| (r.0 + 3, r.1, r.2 + 3, r.3))).unwrap();
            live_on(&mut e, 30, own.w);
        }
        assert_eq!(looks(&mut e, "a move", 900, own.w), 1);
        place(own.w, None, bounds(own.w).map(|r| (r.0, r.1, r.2 + 50, r.3))).unwrap();
        assert_eq!(looks(&mut e, "another size", 900, own.w), 1);
        assert!((1..=2).contains(&looks(&mut e, "not in front any more", 900, 0)));
        assert!((1..=2).contains(&looks(&mut e, "in front again", 900, own.w)));
        DARK.store(1, Ordering::SeqCst);
        assert_eq!(looks(&mut e, "another theme", 1200, own.w), 3);
        // A title that changes all the time does not count each time.
        for n in 0..10 {
            unsafe { SetWindowTextW(own.w as HWND, wide(&format!("Title {n}")).as_ptr()) };
            live_on(&mut e, 50, own.w);
        }
        assert_eq!(looks(&mut e, "titles, soon after a look", 900, own.w), 0);
        let c = e.style.covers.all.get_mut(&own.w).unwrap();
        assert!(c.ask_at < Instant::now() + TITLES, "but it will be");
        c.looked = Some(Instant::now() - TITLES);
        c.ask_at = Instant::now() + AGAIN;
        unsafe { SetWindowTextW(own.w as HWND, wide("Another title").as_ptr()) };
        assert_eq!(looks(&mut e, "a title after a while", 900, own.w), 1);
        // The slow look, once a minute.
        assert_eq!(AGAIN, Duration::from_secs(60));
        e.style.covers.all.get_mut(&own.w).unwrap().ask_at = Instant::now();
        assert_eq!(looks(&mut e, "a minute later", 900, own.w), 1);
        assert!(covered(&e, own.w));
        e.undo_all();
    });
}

#[test]
fn matches_the_title_bar_or_stays_away() {
    private(|| {
        let mut other = Other::new();
        let w = other.open("plain");
        let mut e = rig();
        let green = [0x20, 0x80, 0x40];
        put_on(&mut e, Dress { title: Paint::Rgb(green), ..dress(Kind::Cassette) }, w);
        assert!(covered(&e, w));
        assert_eq!(cover(&e, w).painted.as_ref().unwrap().scene.behind, green, "the colour the look gave it");
        // Glass, and then the same glass under a colour.
        put_on(&mut e, Dress { backdrop: Some(2), ..dress(Kind::Cassette) }, w);
        assert!(!covered(&e, w) && cover(&e, w).left == Some(GLASS));
        put_on(&mut e, Dress { backdrop: Some(2), title: Paint::Rgb(green), ..dress(Kind::Cassette) }, w);
        assert!(covered(&e, w));
        // See-through windows would show the old symbols through the new.
        put_on(&mut e, dress(Kind::Cassette), w);
        assert!(covered(&e, w));
        fade(w, 60, None).unwrap();
        put_on(&mut e, dress(Kind::Cassette), w);
        assert!(!covered(&e, w) && cover(&e, w).left == Some(SEE_THROUGH));
        e.undo_all();

        // A title bar that changes by itself, as when the window comes to the front.
        let own = Own::plain();
        let mut e = rig();
        put_on(&mut e, dress(Kind::Cassette), 0);
        let quiet = cover(&e, own.w).colours[0].unwrap();
        unsafe { SendMessageW(own.w as HWND, WM_NCACTIVATE, 1, 0) };
        ALL.set(true);
        e.sync(own.w);
        live_on(&mut e, 900, own.w);
        let now = cover(&e, own.w).colours[1].unwrap();
        println!("title bar not in use {quiet:?}, in use {now:?}");
        assert!(covered(&e, own.w));
        let (b, px) = (bounds(own.w).unwrap(), whole(own.w));
        let o = bounds(cover(&e, own.w).overlay.0).unwrap();
        assert_eq!(px.2[((o.1 + 4 - b.1) * px.0 + o.0 - 3 - b.0) as usize] & 0xff_ffff, (now[0] as u32) << 16 | (now[1] as u32) << 8 | now[2] as u32);
        e.undo_all();
    });
}

/// A picture, a gradient or a tab behind the buttons, and a long title that reaches in.
#[test]
fn only_one_plain_colour_will_do() {
    let (wide, tall) = (300, 30);
    let places = [(160, 0, 207, 30), (207, 0, 253, 30), (253, 0, 300, 30)];
    let of = |f: &dyn Fn(i32, i32) -> u32| {
        let px: Vec<u32> = (0..tall * wide).map(|i| f(i % wide, i / wide)).collect();
        plain_colour(&px, wide, &places, 1.0, false)
    };
    assert_eq!(of(&|_, _| 0xff20_3040), Some([0x20, 0x30, 0x40]));
    assert_eq!(of(&|x, y| if (180..190).contains(&x) && y == 15 { 0xffff_ffff } else { 0xff20_3040 }), Some([0x20, 0x30, 0x40]), "the symbols do not count");
    assert_eq!(of(&|x, y| if x < 153 && y == 12 { 0xffff_ffff } else { 0xff20_3040 }), Some([0x20, 0x30, 0x40]), "nor the end of a title");
    assert_eq!(of(&|x, _| 0xff00_0000 | x as u32), None, "a gradient");
    assert_eq!(of(&|_, y| 0xff00_0000 | (y as u32 * 4) << 8), None);
    assert_eq!(of(&|x, y| 0xff00_0000 | ((x * 7919 + y * 104729) as u32 & 0xff_ffff)), None, "a picture");
    assert_eq!(of(&|x, _| if x < 253 { 0xff20_3040 } else { 0xffc0_2020 }), None, "a button of another colour");
    assert_eq!(of(&|_, _| 0), None, "no picture at all");
    let hovered = (0..tall * wide).map(|i| if i % wide >= 253 { 0xffc4_2b1c } else { 0xff20_3040 }).collect::<Vec<u32>>();
    assert_eq!(plain_colour(&hovered, wide, &places, 1.0, true), Some([0x20, 0x30, 0x40]), "the pointer is on one");
}

#[test]
fn the_ways_to_find_them_agree() {
    private(|| {
        let mut other = Other::new();
        for kind in ["plain", "dialog"] {
            let w = other.open(kind);
            std::thread::sleep(Duration::from_millis(200));
            let (f, s) = (frame(w).unwrap(), scale(w));
            let asked = title_info(w, f).unwrap();
            assert!(asked.sensible(s) && agree(&asked, caption_bounds(w, f).unwrap(), s), "{kind}");
            let t = Instant::now();
            let uia = automation(w, f, s, ORDINARY);
            println!("{kind}: title bar {:?}\n  UI Automation in {:?} {:?}", asked.places, t.elapsed(), uia.map(|u| u.places));
            let uia = uia.unwrap();
            assert!(agree(&uia, caption_bounds(w, f).unwrap(), s));
            for (a, b) in asked.places.iter().zip(uia.places) {
                assert_eq!(a.is_some(), b.is_some());
                if let (Some(a), Some(b)) = (a, b) {
                    assert!((a.0 - b.0).abs() <= 3 && (a.2 - b.2).abs() <= 3, "{a:?} {b:?}");
                }
            }
        }
        // One that draws its own is answered with places where there is nothing.
        let w = other.open("own-frame");
        std::thread::sleep(Duration::from_millis(200));
        let f = frame(w).unwrap();
        assert!(title_info(w, f).is_some() && draws_its_own(w, f, scale(w)));
        assert_eq!(find(w, None), Err(OWN_BAR));
        assert_eq!(find(w, Some(ORDINARY)).is_ok(), automation(w, f, scale(w), ORDINARY).is_some_and(|a| a.sensible(scale(w))));
    });
}

#[test]
fn no_program_is_covered_untested() {
    assert!(RECIPES.iter().all(|r| r.ids.is_none() && r.exes.iter().all(|e| *e == e.to_lowercase() && e.ends_with(".exe"))));
}

/// Not a test: an Ace Rig that ends without a word.
#[test]
#[ignore]
fn be_an_ace_rig_with_buttons() {
    let Ok(desktop) = std::env::var("ACE_RIG_TEST_DESKTOP") else { return };
    join_named(&desktop);
    let mut e = rig();
    put_on(&mut e, dress(Kind::Cassette), 0);
    // The window is the test's own, and in a full run that program has much else to do before it
    // answers. So the buttons are waited for, however long they take on a busy PC. After two
    // looks that came to nothing Ace Rig leaves a window be for a minute, so it is looked at again.
    let on = |e: &Engine| e.style.covers.all.values().find(|c| shown(c.overlay.0) && c.alpha > 0.0).map(|c| c.overlay.0);
    let until = Instant::now() + Duration::from_secs(20);
    while on(&e).is_none() && Instant::now() < until {
        if e.style.covers.all.values().all(|c| !c.asked && c.soon == 0) {
            e.style.covers.look_again();
        }
        live_on(&mut e, 100, 0);
    }
    // A look makes the window draw itself anew. None is under way when the test hears of the
    // overlay, or the picture it takes of the window next could catch it half drawn.
    while e.style.covers.all.values().any(|c| c.asked) && Instant::now() < until {
        live_on(&mut e, 50, 0);
    }
    let overlay = on(&e).unwrap_or(0);
    println!("\nwindow {overlay}");
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
fn a_crash_takes_the_overlays_along() {
    private(|| {
        let own = Own::plain();
        let before = whole(own.w);
        let mut rig = Other::run(again("buttons::live::be_an_ace_rig_with_buttons"));
        let overlay = rig.number();
        assert!(overlay != 0 && shown(overlay) && below(overlay, own.w), "overlay {overlay}, shown {}, above its window {}", shown(overlay), below(overlay, own.w));
        let t = Instant::now();
        drop(rig);
        assert!(soon(|| !alive(overlay)), "the real buttons are there again");
        println!("gone within {:?}", t.elapsed());
        let after = whole(own.w);
        let other: Vec<usize> = (0..before.2.len().min(after.2.len())).filter(|i| before.2[*i] != after.2[*i]).collect();
        let at = |i: &usize| (*i as i32 % before.0, *i as i32 / before.0);
        assert!(after.2 == before.2, "{} pixels of {:?} are not as before, from {:?} to {:?}", other.len(), (before.0, before.1), other.first().map(at), other.last().map(at));
    });
}

/// Pictures of real and covered title bars side by side, and what it costs. Run by name with
/// --nocapture, and ACE_RIG_TEST_PICTURES set to a folder.
#[test]
#[ignore]
fn pictures_and_cost() {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetProcessTimes, GetCurrentProcess};
    let spent = || unsafe {
        let (mut a, mut b, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) = std::mem::zeroed();
        assert!(GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u) != 0);
        ((k.dwHighDateTime as u64 + u.dwHighDateTime as u64) << 32) as f64 / 10_000.0 + (k.dwLowDateTime as u64 + u.dwLowDateTime as u64) as f64 / 10_000.0
    };
    private(move || {
        let mut other = Other::new();
        let w = other.open("plain");
        std::thread::sleep(Duration::from_millis(300));
        let kinds = [("cassette", Kind::Cassette), ("traffic", Kind::Traffic), ("linux", Kind::Linux), ("linux-plain", Kind::LinuxPlain)];
        for (tone, title, dark) in [("light", Paint::Windows, None), ("dark", Paint::Rgb([0x1a, 0x1b, 0x1e]), Some(true))] {
            let mut e = rig();
            put_on(&mut e, Dress { title, dark, ..Dress::default() }, w);
            keep(&format!("real-100-{tone}"), &whole(w));
            for (name, kind) in kinds {
                put_on(&mut e, Dress { title, dark, ..dress(kind) }, w);
                assert!(covered(&e, w));
                keep(&format!("{name}-100-{tone}"), &seen(&e, w));
                // This PC has one screen, at 100%. The other scalings are the same drawing for a
                // title bar of that size, without a real window under it.
                for s in [1.25f32, 1.5] {
                    let p = |v: f32| (v * s).round() as i32;
                    let at = |a: f32, b: f32| Some((p(a), 0, p(b), p(30.0)));
                    let behind = cover(&e, w).colours[1].unwrap();
                    let scene = Scene { size: (p(140.0), p(30.0)), scale: s, places: [at(0.0, 47.0), at(47.0, 93.0), at(93.0, 140.0)], states: [State::Rest; 3], restore: false, active: true, behind, accent: [0, 0x78, 0xd4] };
                    let px = draw(&look(kind), &scene).into_iter().map(|a| on_colour(a, behind)).map(|c| 0xff00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).collect();
                    keep(&format!("{name}-{}-{tone}-drawn", (s * 100.0) as u32), &(scene.size.0, scene.size.1, px));
                }
            }
            e.undo_all();
        }
        for i in 0..19 {
            other.open(if i % 4 == 3 { "own-frame" } else { "plain" });
        }
        let mut e = rig();
        put_on(&mut e, dress(Kind::Cassette), w);
        let t = Instant::now();
        (0..200).for_each(|_| e.style.beat([0; 3]));
        println!("a beat with 20 windows and nothing to do: {:?}", t.elapsed() / 200);
        let t = Instant::now();
        for _ in 0..50 {
            ALL.set(true);
            e.sync(w);
        }
        println!("a full round: {:?}", t.elapsed() / 50);
        let start = bounds(w).unwrap();
        let (mut worst, mut all) = (Duration::ZERO, Duration::ZERO);
        for i in 0..200 {
            place(w, None, Some((start.0 + i, start.1, start.2 + i, start.3))).unwrap();
            soon(|| bounds(w).is_some_and(|b| b.0 == start.0 + i));
            let t = Instant::now();
            e.style.covers.follow(&look(Kind::Cassette), w, [0; 3]);
            (worst, all) = (worst.max(t.elapsed()), all + t.elapsed());
        }
        println!("keeping up with one step of a drag: {:?}, at worst {worst:?}", all / 200);
        let c = cover(&e, w);
        let (scene, places) = (c.painted.clone().unwrap().scene, c.found.unwrap());
        for (name, kind) in kinds {
            let t = Instant::now();
            (0..200).for_each(|_| assert!(!draw(&look(kind), &scene).is_empty()));
            println!("drawing {name}: {:?}", t.elapsed() / 200);
        }
        let t = Instant::now();
        (0..20).for_each(|_| assert!(super::picture(w, 40).is_some()));
        println!("a picture of a title bar: {:?} ({places:?})", t.elapsed() / 20);
        e.undo_all();

        // The whole engine, on its own thread and timers.
        start_with(Config::default(), muted_file(), |_, _| {});
        for (name, d) in [("off", Dress::default()), ("buttons on 20 windows", dress(Kind::Cassette))] {
            super::super::dress(d, Dress::default()).unwrap();
            std::thread::sleep(Duration::from_secs(3));
            let from = spent();
            std::thread::sleep(Duration::from_secs(30));
            println!("{name}, at rest: {:.1} ms of processor time in 30 s, all threads", spent() - from);
        }
        let from = spent();
        for i in 0..300 {
            place(w, None, Some((start.0 + i, start.1, start.2 + i, start.3))).unwrap();
            std::thread::sleep(Duration::from_millis(16));
        }
        println!("a drag of 5 s: {:.1} ms of processor time", spent() - from);
        super::super::stop();
    });
}