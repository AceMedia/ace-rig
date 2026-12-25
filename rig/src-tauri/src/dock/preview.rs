//! The small window beside an icon: live pictures of an app's windows, or only its name. Windows
//! draws the live pictures itself (DWM thumbnails), so they cost Ace Rig nothing.

use crate::taskbar::Rect;

/// Around everything and between two pictures, the line of text above each, at 100%.
const PAD: f32 = 10.0;
const TITLE: f32 = 22.0;
/// The largest a picture gets.
const MOST: (f32, f32) = (240.0, 150.0);
const LEAST: (f32, f32) = (110.0, 60.0);

/// One window in it, relative to the preview's own corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    /// With its title. A click anywhere in it counts.
    pub whole: Rect,
    pub picture: Rect,
}

/// Places a picture of each window in a row, or in a column beside a dock on the side. `room` is
/// the most the preview may take. Windows that do not fit are left out: the menu has them all.
pub fn arrange(sizes: &[(i32, i32)], column: bool, room: (i32, i32), scale: f32) -> ((i32, i32), Vec<Tile>) {
    let px = |v: f32| (v * scale).round() as i32;
    let (pad, title) = (px(PAD), px(TITLE));
    let mut tiles: Vec<Tile> = Vec::new();
    let mut at = pad;
    let mut across = 0;
    for (w, h) in sizes {
        let (w, h) = ((*w).max(1) as f32, (*h).max(1) as f32);
        // The whole window, never stretched and never larger than it is.
        let by = (MOST.0 * scale / w).min(MOST.1 * scale / h).min(1.0);
        let (pw, ph) = ((w * by).round() as i32, (h * by).round() as i32);
        let (bw, bh) = (pw.max(px(LEAST.0)), ph.max(px(LEAST.1)));
        let (tw, th) = (bw, title + bh);
        let (x, y) = if column { (pad, at) } else { (at, pad) };
        let end = at + if column { th } else { tw } + pad;
        if end > if column { room.1 } else { room.0 } {
            break;
        }
        let (px0, py0) = (x + (bw - pw) / 2, y + title + (bh - ph) / 2);
        tiles.push(Tile { whole: (x, y, x + tw, y + th), picture: (px0, py0, px0 + pw, py0 + ph) });
        at = end;
        across = across.max(if column { tw } else { th });
    }
    if tiles.is_empty() {
        return ((0, 0), tiles);
    }
    let across = across + pad * 2;
    (if column { (across, at) } else { (at, across) }, tiles)
}

pub fn tile_at(tiles: &[Tile], at: (i32, i32)) -> Option<usize> {
    tiles.iter().position(|t| crate::taskbar::inside(at, t.whole))
}

#[cfg(windows)]
pub use os::Preview;

#[cfg(windows)]
mod os {
    use super::*;
    use crate::dock::shell::wide;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{HWND, RECT, SIZE};
    use windows_sys::Win32::Graphics::Dwm::*;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    /// Colours of the preview: quiet, dark, and the same for every dock.
    const BACK: u32 = 0x0024_201f;
    const INK: u32 = 0x00f2_f0ef;

    #[derive(Default)]
    pub struct Preview {
        window: isize,
        thumbs: Vec<isize>,
        pub tiles: Vec<Tile>,
        /// The windows in the tiles, in the same order.
        pub shows: Vec<isize>,
        texts: Vec<String>,
        pub rect: Option<Rect>,
        scale: f32,
    }

    fn shape(text: &str) -> DRAW_TEXT_FORMAT {
        DT_NOPREFIX | if text.contains('\n') { DT_EXPANDTABS } else { DT_SINGLELINE }
    }

    impl Preview {
        pub fn new(window: HWND) -> Preview {
            // Round corners, as Windows gives its own small windows.
            let round = 2i32;
            unsafe { DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE as u32, (&round as *const i32).cast(), 4) };
            let mut p = Preview::default();
            (p.window, p.scale) = (window as isize, 1.0);
            p
        }

        pub fn window(&self) -> isize {
            self.window
        }

        pub fn hide(&mut self) {
            if self.rect.take().is_none() {
                return;
            }
            self.drop_thumbs();
            unsafe { ShowWindow(self.window as HWND, SW_HIDE) };
        }

        fn drop_thumbs(&mut self) {
            for t in self.thumbs.drain(..) {
                unsafe { DwmUnregisterThumbnail(t) };
            }
            self.tiles.clear();
            self.shows.clear();
        }

        /// A name lets the pointer through to what it lies over. The pictures are there to be
        /// clicked.
        fn passes(&self, on: bool) {
            const BOTH: isize = (WS_EX_LAYERED | WS_EX_TRANSPARENT) as isize;
            let w = self.window as HWND;
            unsafe {
                let was = GetWindowLongPtrW(w, GWL_EXSTYLE);
                let now = if on { was | BOTH } else { was & !BOTH };
                if now != was {
                    SetWindowLongPtrW(w, GWL_EXSTYLE, now);
                    if on {
                        SetLayeredWindowAttributes(w, 0, 255, LWA_ALPHA);
                    }
                }
            }
        }

        /// Shows live pictures of these windows. `place` turns a size into a corner on the screen.
        pub fn show(&mut self, windows: &[(isize, String)], column: bool, room: (i32, i32), scale: f32, place: &dyn Fn((f32, f32)) -> (i32, i32)) {
            self.drop_thumbs();
            self.passes(false);
            self.scale = scale;
            let mut sizes = Vec::new();
            for (w, _) in windows {
                let (mut t, mut size) = (0, SIZE { cx: 0, cy: 0 });
                unsafe {
                    if DwmRegisterThumbnail(self.window as HWND, *w as HWND, &mut t) == 0 {
                        DwmQueryThumbnailSourceSize(t, &mut size);
                    }
                }
                self.thumbs.push(t);
                sizes.push((size.cx, size.cy));
            }
            let (whole, tiles) = arrange(&sizes, column, room, scale);
            for (t, tile) in self.thumbs.iter().zip(&tiles) {
                let r = tile.picture;
                let p = DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
                    rcDestination: RECT { left: r.0, top: r.1, right: r.2, bottom: r.3 },
                    rcSource: RECT { left: 0, top: 0, right: 0, bottom: 0 },
                    opacity: 255,
                    fVisible: 1,
                    fSourceClientAreaOnly: 0,
                };
                unsafe { DwmUpdateThumbnailProperties(*t, &p) };
            }
            self.shows = windows.iter().take(tiles.len()).map(|w| w.0).collect();
            self.texts = windows.iter().map(|w| w.1.clone()).collect();
            self.tiles = tiles;
            self.place(whole, place);
        }

        /// Only a name, or a few lines with tabs between their columns.
        pub fn label(&mut self, text: &str, scale: f32, place: &dyn Fn((f32, f32)) -> (i32, i32)) {
            self.drop_thumbs();
            self.passes(true);
            self.scale = scale;
            self.texts = vec![text.to_string()];
            let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            unsafe {
                let dc = GetDC(self.window as HWND);
                let font = self.font();
                let old = SelectObject(dc, font);
                DrawTextW(dc, wide(text).as_ptr(), -1, &mut r, DT_CALCRECT | shape(text));
                SelectObject(dc, old);
                DeleteObject(font);
                ReleaseDC(self.window as HWND, dc);
            }
            let widest = (360.0 * scale) as i32;
            self.place((r.right.min(widest) + (20.0 * scale) as i32, r.bottom + (10.0 * scale) as i32), place);
        }

        fn place(&mut self, size: (i32, i32), place: &dyn Fn((f32, f32)) -> (i32, i32)) {
            if size.0 <= 0 {
                return self.hide();
            }
            let (x, y) = place((size.0 as f32, size.1 as f32));
            self.rect = Some((x, y, x + size.0, y + size.1));
            unsafe {
                SetWindowPos(self.window as HWND, HWND_TOPMOST, x, y, size.0, size.1, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                InvalidateRect(self.window as HWND, null(), 1);
            }
        }

        unsafe fn font(&self) -> HFONT {
            CreateFontW(-(12.0 * self.scale) as i32, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, wide("Segoe UI").as_ptr())
        }

        /// Answers WM_PAINT.
        pub fn paint(&self) {
            unsafe {
                let w = self.window as HWND;
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(w, &mut ps);
                if dc == null_mut() {
                    return;
                }
                let brush = CreateSolidBrush(BACK);
                FillRect(dc, &ps.rcPaint, brush);
                DeleteObject(brush);
                let font = self.font();
                let old = SelectObject(dc, font);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, INK);
                let flags = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
                if self.tiles.is_empty() {
                    if let (Some(r), Some(t)) = (self.rect, self.texts.first()) {
                        let pad = (6.0 * self.scale) as i32;
                        let mut r = RECT { left: pad, top: 0, right: r.2 - r.0 - pad, bottom: r.3 - r.1 };
                        if t.contains('\n') {
                            let pad = (10.0 * self.scale) as i32;
                            (r.left, r.top) = (pad, (5.0 * self.scale) as i32);
                            DrawTextW(dc, wide(t).as_ptr(), -1, &mut r, shape(t));
                        } else {
                            DrawTextW(dc, wide(t).as_ptr(), -1, &mut r, flags | DT_CENTER);
                        }
                    }
                }
                for (tile, t) in self.tiles.iter().zip(&self.texts) {
                    let r = tile.whole;
                    let mut r = RECT { left: r.0, top: r.1, right: r.2, bottom: r.1 + (TITLE * self.scale) as i32 };
                    DrawTextW(dc, wide(t).as_ptr(), -1, &mut r, flags);
                }
                SelectObject(dc, old);
                DeleteObject(font);
                EndPaint(w, &ps);
            }
        }
    }

    impl Drop for Preview {
        fn drop(&mut self) {
            self.drop_thumbs();
            if self.window != 0 {
                unsafe { DestroyWindow(self.window as HWND) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_keep_their_shape_and_do_not_overlap() {
        let sizes = [(1920, 1080), (600, 1200), (100, 40)];
        for column in [false, true] {
            for scale in [1.0, 1.5] {
                let (whole, tiles) = arrange(&sizes, column, (2000, 2000), scale);
                assert_eq!(tiles.len(), 3);
                for (t, (w, h)) in tiles.iter().zip(sizes) {
                    let (pw, ph) = (t.picture.2 - t.picture.0, t.picture.3 - t.picture.1);
                    assert!((pw as f32 / ph as f32 - w as f32 / h as f32).abs() < 0.05 && pw <= w);
                    assert!(t.whole.0 <= t.picture.0 && t.whole.1 < t.picture.1 && t.whole.2 >= t.picture.2 && t.whole.3 >= t.picture.3);
                    assert!(t.whole.2 < whole.0 && t.whole.3 < whole.1);
                }
                assert!(tiles.windows(2).all(|p| crate::taskbar::overlap(p[0].whole, p[1].whole) == 0));
            }
        }
    }

    #[test]
    fn what_does_not_fit_is_left_out() {
        let (whole, tiles) = arrange(&[(1920, 1080); 10], false, (800, 400), 1.0);
        assert!(tiles.len() == 3 && whole.0 <= 800);
        assert_eq!(arrange(&[], false, (800, 400), 1.0), ((0, 0), vec![]));
        assert_eq!(tile_at(&tiles, (tiles[1].whole.0, tiles[1].whole.1)), Some(1));
        assert_eq!(tile_at(&tiles, (0, 0)), None);
    }
}
