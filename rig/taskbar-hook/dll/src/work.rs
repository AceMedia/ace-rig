//! The space other windows keep clear of the taskbar.
//!
//! Only a value that Explorer or this library put there is ever replaced. When Ace Rig has
//! given the whole screen to windows, because the taskbar is hidden, that stays as it is.

use crate::Core;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering::*};
use taskbar_hook::geom::{self, Edge, Rect};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// How often in a row the space is corrected at once. After that, whoever keeps changing it gets
/// more and more time, but it is not left wrong for good.
const TRIES: u32 = 10;
/// The first such pause (ms). It doubles up to sixteen times this.
const PAUSE: u64 = 4_000;
/// A correction that held this long (ms) starts the count again.
const HELD: u64 = 10_000;

/// Written on the taskbar's thread, read by the worker.
#[derive(Default)]
pub struct Wanted {
    edge: AtomicU32,
    px: AtomicI32,
    native: AtomicI32,
    /// The taskbar is shown and in its place.
    shown: AtomicBool,
    /// The last value set here, 0 for none.
    set: AtomicI32,
    announced: AtomicI32,
    /// Corrections in a row, and when the last one was.
    tries: AtomicU32,
    tried: AtomicU64,
    said: AtomicBool,
    /// During this load the taskbar had space of its own, so it is not one that hides itself.
    strip: AtomicBool,
    /// The last thickness of ours that Explorer may believe in.
    pub ours: AtomicI32,
    /// How often Explorer asked for its own thickness, and for ours, since last asked.
    pub asked_own: AtomicU32,
    pub asked_ours: AtomicU32,
    /// It may still believe in ours although the bar is to have its own again.
    pub unlearned: AtomicBool,
}

/// What Explorer takes the thickness of its taskbar to be, judging by what it did.
#[derive(Clone, Copy, PartialEq)]
pub enum Belief {
    Own,
    Ours,
    /// It did nothing.
    Silent,
    /// There was no time to find out.
    Stopped,
}

fn edge_of(w: &Wanted) -> Edge {
    match w.edge.load(SeqCst) {
        0 => Edge::Left,
        1 => Edge::Top,
        2 => Edge::Right,
        _ => Edge::Bottom,
    }
}

/// Takes the space beside the taskbar away, as Ace Rig's hiding does, and watches what Explorer
/// makes of it: the size it asks for and the strip it takes back. Then the space is put right.
pub fn probe(c: &Core, told: bool, mut stopped: impl FnMut() -> bool) -> Belief {
    let w = &c.work;
    let (edge, screen, native, ours) = (edge_of(w), c.bar.screen(), w.native.load(SeqCst), w.ours.load(SeqCst));
    let before = geom::inset(current(c), screen, edge);
    // Someone else's strip is not touched.
    let known = [0, native, ours].contains(&before);
    // The real one was seen to take up to two seconds.
    let (silence, rest) = if c.block.live() { (2500, 400) } else { (300, 200) };
    w.asked_own.store(0, SeqCst);
    w.asked_ours.store(0, SeqCst);
    if known {
        set(c, geom::with_inset(current(c), screen, edge, 0), false);
    }
    if told {
        // Windows does not deliver this message without waiting for the answer.
        let mut answer = 0;
        unsafe { SendMessageTimeoutW(c.tray as HWND, WM_SETTINGCHANGE, SPI_SETWORKAREA as WPARAM, 0, SMTO_ABORTIFHUNG, 500, &mut answer) };
    }
    let begun = unsafe { GetTickCount64() };
    let (mut own_at, mut strip) = (None, false);
    let belief = loop {
        if stopped() {
            break Belief::Stopped;
        }
        let (now, at) = (unsafe { GetTickCount64() }, geom::inset(current(c), screen, edge));
        strip |= at != 0 && [native, ours].contains(&at);
        if (ours != 0 && at == ours) || w.asked_ours.load(SeqCst) > 0 {
            break Belief::Ours;
        }
        if at == native || w.asked_own.load(SeqCst) > 0 {
            own_at.get_or_insert(now);
        }
        // What it asks for first need not be the last word.
        if own_at.is_some_and(|t| now - t > rest) {
            break Belief::Own;
        }
        if own_at.is_none() && now - begun > silence {
            break Belief::Silent;
        }
        unsafe { windows_sys::Win32::System::Threading::Sleep(10) };
    };
    if known {
        let rescued = c.rescue.load(Acquire) && (strip || w.strip.load(SeqCst));
        let want = if before != 0 || rescued { native } else { 0 };
        if geom::inset(current(c), screen, edge) != want {
            set(c, geom::with_inset(current(c), screen, edge, want), w.announced.swap(want, SeqCst) != want);
        }
        w.set.store(want, SeqCst);
    }
    belief
}

impl Wanted {
    /// True when something is different from last time.
    pub fn publish(&self, edge: Edge, px: i32, native: i32, shown: bool) -> bool {
        let e = edge as u32;
        let mut new = self.edge.swap(e, SeqCst) != e;
        new |= self.px.swap(px, SeqCst) != px;
        new |= self.shown.swap(shown, SeqCst) != shown;
        new |= self.native.swap(native, SeqCst) != native;
        if new {
            self.tries.store(0, SeqCst);
        }
        new
    }
}

fn current(c: &Core) -> Rect {
    if !c.block.live() {
        return c.block.work();
    }
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut r as *mut RECT).cast(), 0) };
    Rect::new(r.left, r.top, r.right, r.bottom)
}

fn set(c: &Core, r: Rect, announce: bool) {
    if !c.block.live() {
        return c.block.set_work(r);
    }
    let mut r = RECT { left: r.l, top: r.t, right: r.r, bottom: r.b };
    unsafe {
        SystemParametersInfoW(SPI_SETWORKAREA, 0, (&mut r as *mut RECT).cast(), 0);
        if announce {
            // Told without waiting: a window that hangs must not hold up the kill switch.
            SendNotifyMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, SPI_SETWORKAREA as WPARAM, 0);
        }
    }
}

pub fn settle(c: &Core, leaving: bool) {
    let w = &c.work;
    let edge = edge_of(w);
    let (native, mine) = (w.native.load(SeqCst), w.set.load(SeqCst));
    if native <= 0 || !(w.shown.load(SeqCst) || leaving) {
        return;
    }
    let px = w.px.load(SeqCst);
    let want = if leaving { native } else { px };
    let (work, screen) = (current(c), c.bar.screen());
    let now = geom::inset(work, screen, edge);
    let known = now == native || (mine != 0 && now == mine);
    if known {
        w.strip.store(true, SeqCst);
    }
    // On the way out, Ace Rig's guard may have been first and kept free what the taskbar
    // measured then, which was our size. And when nobody else is there to do it, the space
    // that a hidden taskbar gave away is taken back. Both come to the same in either order.
    let late = leaving && (now == px || (now == 0 && c.rescue.load(Acquire) && w.strip.load(SeqCst)));
    let tick = unsafe { GetTickCount64() };
    if now == want {
        if tick.wrapping_sub(w.tried.load(SeqCst)) > HELD {
            w.tries.store(0, SeqCst);
        }
        return;
    }
    if !work.is_sane() || !(known || late) {
        return;
    }
    if !leaving {
        let n = w.tries.load(SeqCst);
        if n >= TRIES {
            if !w.said.swap(true, SeqCst) {
                c.block.remark("Something keeps taking the space beside the taskbar back. It is corrected less often now.");
            }
            if tick.wrapping_sub(w.tried.load(SeqCst)) < PAUSE << (n - TRIES).min(4) {
                return;
            }
        }
        w.tries.store((n + 1).min(TRIES + 4), SeqCst);
        w.tried.store(tick, SeqCst);
    }
    // Explorer answers the announcement by taking its own strip back. Then it is corrected
    // quietly, so the two do not go round in circles.
    let announce = w.announced.swap(want, SeqCst) != want;
    set(c, geom::with_inset(work, screen, edge, want), announce);
    w.set.store(want, SeqCst);
}
