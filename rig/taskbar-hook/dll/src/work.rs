//! The space other windows keep clear of the taskbar.
//!
//! Only a value that Explorer or this library put there is ever replaced. When Ace Rig has
//! given the whole screen to windows, because the taskbar is hidden, that stays as it is.

use crate::Core;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::*};
use taskbar_hook::geom::{self, Edge, Rect};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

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
}

impl Wanted {
    /// True when something is different from last time.
    pub fn publish(&self, edge: Edge, px: i32, native: i32, shown: bool) -> bool {
        let e = edge as u32;
        let mut new = self.edge.swap(e, SeqCst) != e;
        new |= self.px.swap(px, SeqCst) != px;
        new |= self.shown.swap(shown, SeqCst) != shown;
        new |= self.native.swap(native, SeqCst) != native;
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
    let edge = match w.edge.load(SeqCst) {
        0 => Edge::Left,
        1 => Edge::Top,
        2 => Edge::Right,
        _ => Edge::Bottom,
    };
    let (native, mine) = (w.native.load(SeqCst), w.set.load(SeqCst));
    if native <= 0 || !(w.shown.load(SeqCst) || leaving) {
        return;
    }
    let want = if leaving { native } else { w.px.load(SeqCst) };
    let (work, screen) = (current(c), c.bar.screen());
    let now = geom::inset(work, screen, edge);
    if now == want || !work.is_sane() || !(now == native || (mine != 0 && now == mine)) {
        return;
    }
    // Explorer answers the announcement by taking its own strip back. Then it is corrected
    // quietly, so the two do not go round in circles.
    let announce = w.announced.swap(want, SeqCst) != want;
    set(c, geom::with_inset(work, screen, edge, want), announce);
    w.set.store(want, SeqCst);
}
