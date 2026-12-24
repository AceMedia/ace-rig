//! Putting a window behind the desktop icons, as a live wallpaper.
//!
//! Explorer keeps the desktop in a window called Progman. On current Windows 11 the icons
//! (SHELLDLL_DefView) and the picture layer (a WorkerW) are both children of Progman, so a
//! wallpaper window becomes a third child, placed just under the icons. Older builds keep
//! the icons in a separate top-level WorkerW with an empty WorkerW behind it, and the
//! wallpaper goes inside that empty one.

use serde::{Deserialize, Serialize};

/// What the wallpaper shows. `kind` is "none", "scene" or "video".
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Wallpaper {
    pub kind: String,
    /// A scene name from the app's backgrounds, used when `kind` is "scene".
    pub scene: String,
    /// The full path of a video file, used when `kind` is "video".
    pub video: String,
}

impl Wallpaper {
    pub fn active(&self) -> bool {
        (self.kind == "scene" && !self.scene.is_empty()) || (self.kind == "video" && !self.video.is_empty())
    }
}

/// A video the webview can play, by its file extension.
pub fn playable(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".mp4", ".webm", ".mkv", ".mov", ".m4v"].iter().any(|ext| lower.ends_with(ext))
}

pub use os::attach;

#[cfg(windows)]
mod os {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, FindWindowW, GetWindowLongPtrW, SendMessageTimeoutW, SetParent, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, HWND_BOTTOM, SMTO_NORMAL, SWP_NOACTIVATE,
        SWP_SHOWWINDOW, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn child(parent: HWND, after: HWND, class: &str) -> HWND {
        unsafe { FindWindowExW(parent, after, wide(class).as_ptr(), std::ptr::null()) }
    }

    /// Moves `window` behind the desktop icons and sizes it to `size` physical pixels.
    pub fn attach(window: *mut c_void, size: (i32, i32)) -> Result<(), String> {
        let window = window as HWND;
        let progman = unsafe { FindWindowW(wide("Progman").as_ptr(), std::ptr::null()) };
        if progman.is_null() {
            return Err("The Windows desktop was not found.".into());
        }
        // Asks Explorer to split the desktop into layers. Harmless when it already has.
        let mut reply = 0usize;
        unsafe { SendMessageTimeoutW(progman, 0x052C, 0xD, 1, SMTO_NORMAL, 1000, &mut reply) };

        let icons = child(progman, std::ptr::null_mut(), "SHELLDLL_DefView");
        let (parent, under) = if !icons.is_null() {
            // Current layout: go inside Progman, directly under the icons.
            (progman, icons)
        } else {
            // Older layout: find the top-level WorkerW that holds the icons; the next
            // WorkerW after it is the empty layer meant for this.
            let mut holder: HWND = std::ptr::null_mut();
            loop {
                holder = child(std::ptr::null_mut(), holder, "WorkerW");
                if holder.is_null() || !child(holder, std::ptr::null_mut(), "SHELLDLL_DefView").is_null() {
                    break;
                }
            }
            let layer = if holder.is_null() { std::ptr::null_mut() } else { child(std::ptr::null_mut(), holder, "WorkerW") };
            if layer.is_null() {
                return Err("This Windows build lays the desktop out in a way Ace Rig does not know yet.".into());
            }
            (layer, HWND_BOTTOM)
        };

        unsafe {
            let style = GetWindowLongPtrW(window, GWL_STYLE) as u32;
            SetWindowLongPtrW(window, GWL_STYLE, ((style & !WS_POPUP) | WS_CHILD) as isize);
            let ex = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
            SetWindowLongPtrW(window, GWL_EXSTYLE, (ex | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize);
            if SetParent(window, parent).is_null() {
                return Err("Windows would not let the wallpaper sit behind the desktop icons.".into());
            }
            SetWindowPos(window, under, 0, 0, size.0, size.1, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod os {
    pub fn attach(_window: *mut std::ffi::c_void, _size: (i32, i32)) -> Result<(), String> {
        Err("Live wallpapers are only available on Windows so far.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_needs_a_kind_and_its_value() {
        assert!(!Wallpaper::default().active());
        assert!(!Wallpaper { kind: "scene".into(), ..Default::default() }.active());
        assert!(Wallpaper { kind: "scene".into(), scene: "grid".into(), ..Default::default() }.active());
        assert!(Wallpaper { kind: "video".into(), video: r"D:\v\loop.mp4".into(), ..Default::default() }.active());
        assert!(!Wallpaper { kind: "none".into(), scene: "grid".into(), ..Default::default() }.active());
    }

    #[test]
    fn playable_videos() {
        assert!(playable(r"D:\v\Loop.MP4") && playable("a.webm"));
        assert!(!playable("a.exe") && !playable("a.mp4.txt") && !playable(""));
    }
}
