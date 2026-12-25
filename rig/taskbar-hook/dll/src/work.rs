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
    /// Where the taskbar was before it last changed its edge (its number + 1, 0 for nowhere),
    /// and the two thicknesses its strip there may have.
    old: AtomicU32,
    old_px: [AtomicI32; 2],
    /// During this load the taskbar had space of its own, so it is not one that hides itself.
    strip: AtomicBool,
    /// The last thickness of ours. Explorer may take the space for it at any time.
    pub ours: AtomicI32,
}

fn edge_of(number: u32) -> Edge {
    match number {
        0 => Edge::Left,
        1 => Edge::Top,
        2 => Edge::Right,
        _ => Edge::Bottom,
    }
}

impl Wanted {
    /// True when something is different from last time.
    pub fn publish(&self, edge: Edge, px: i32, native: i32, shown: bool) -> bool {
        let e = edge as u32;
        let was = self.edge.swap(e, SeqCst);
        let mut new = was != e;
        if new && self.native.load(SeqCst) > 0 {
            self.old_px[0].store(self.px.load(SeqCst), SeqCst);
            self.old_px[1].store(self.set.load(SeqCst), SeqCst);
            self.old.store(was + 1, SeqCst);
        }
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
    let edge = edge_of(w.edge.load(SeqCst));
    let (native, mine) = (w.native.load(SeqCst), w.set.load(SeqCst));
    if native <= 0 || !(w.shown.load(SeqCst) || leaving) {
        return;
    }
    let px = w.px.load(SeqCst);
    let want = if leaving { native } else { px };
    let (mut work, screen) = (current(c), c.bar.screen());
    // A strip of ours on the edge that the taskbar has left. Explorer knows only its own.
    if let Some(old) = w.old.load(SeqCst).checked_sub(1).map(edge_of).filter(|o| *o != edge) {
        let left = geom::inset(work, screen, old);
        if work.is_sane() && left > 0 && w.old_px.iter().any(|px| px.load(SeqCst) == left) {
            work = geom::with_inset(work, screen, old, 0);
            set(c, work, true);
            w.old.store(0, SeqCst);
        }
    }
    let now = geom::inset(work, screen, edge);
    let known = now == native || (now != 0 && (now == mine || now == w.ours.load(SeqCst)));
    if known {
        w.strip.store(true, SeqCst);
    }
    // On the way out, when nobody else is there to do it, the space that a hidden taskbar gave
    // away is taken back.
    let late = leaving && now == 0 && c.rescue.load(Acquire) && w.strip.load(SeqCst);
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
    if !leaving || c.stays.load(Acquire) {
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
