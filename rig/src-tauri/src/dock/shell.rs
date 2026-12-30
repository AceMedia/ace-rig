//! Windows as the dock sees it: which app windows there are, whose they are, their pictures, and
//! doing what the user asked for. Runs on the dock's worker thread, never on the drawing one:
//! some of these questions wait for other programs.

use super::apps::Window;
use super::model::Pin;
use super::pixels::Pixels;
use super::sharp::{self, LARGEST};
use crate::taskbar::Rect;
use std::collections::HashMap;
use windows::core::{BSTR, HSTRING};
use windows::Win32::Foundation::{HWND as ComWindow, SIZE};
use windows::Win32::Graphics::Gdi::{DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, SYSTEMTIME};
use windows_sys::Win32::Globalization::{GetDateFormatEx, GetTimeFormatEx, DATE_SHORTDATE, TIME_NOSECONDS};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows_sys::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// The desktop and Explorer's own bars. They are windows, but not of an app.
const SHELL: [&str; 6] = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "XamlExplorerHostIslandWindow", "Windows.UI.Core.CoreWindow"];

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Keeps COM up until Ace Rig ends. To be called before anything of `windows::UI` or
/// `windows::Media` is made: the windows crate keeps the factory of each such class for ever, but
/// Windows unloads the library it lies in when the last thread that used COM ends. The next use
/// would then read memory that is gone.
pub fn keep_com() -> windows::core::Result<()> {
    static KEPT: std::sync::OnceLock<windows::core::Result<()>> = std::sync::OnceLock::new();
    // Never given back, so what it returns is not needed.
    KEPT.get_or_init(|| unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() }.map(|_| ())).clone()
}

fn tuple(r: RECT) -> Rect {
    (r.left, r.top, r.right, r.bottom)
}

/// Every screen: where it is, whether it is the main one, and its scaling.
pub fn screens() -> Vec<(Rect, bool, f32)> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> i32 {
        let mut i: MONITORINFO = std::mem::zeroed();
        i.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        let (mut x, mut y) = (96, 96);
        GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        if GetMonitorInfoW(m, &mut i) != 0 {
            (*(out as *mut Vec<(Rect, bool, f32)>)).push((tuple(i.rcMonitor), i.dwFlags & MONITORINFOF_PRIMARY != 0, x.max(96) as f32 / 96.0));
        }
        1
    }
    let mut all: Vec<(Rect, bool, f32)> = Vec::new();
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut all as *mut _ as LPARAM) };
    all
}

fn class_of(w: HWND) -> String {
    let mut b = [0u16; 96];
    let n = unsafe { GetClassNameW(w, b.as_mut_ptr(), b.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&b[..n])
}

fn title_of(w: HWND) -> String {
    // The text Windows keeps itself. Asking the program (WM_GETTEXT) could wait for ever.
    let mut b = [0u16; 256];
    let n = unsafe { InternalGetWindowText(w, b.as_mut_ptr(), b.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&b[..n])
}

/// The window as it is seen, without the invisible edges Windows adds for resizing.
fn frame_of(w: HWND) -> Rect {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let seen = unsafe { DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&mut r as *mut RECT).cast(), std::mem::size_of::<RECT>() as u32) } == 0;
    if !seen || r.right <= r.left {
        unsafe { GetWindowRect(w, &mut r) };
    }
    tuple(r)
}

fn program_of(pid: u32) -> (String, Option<String>) {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return (String::new(), None);
    }
    let mut b = vec![0u16; 1024];
    let mut n = b.len() as u32;
    let path = if unsafe { QueryFullProcessImageNameW(h, 0, b.as_mut_ptr(), &mut n) } != 0 { String::from_utf16_lossy(&b[..n as usize]) } else { String::new() };
    let mut id = [0u16; 256];
    let mut n = id.len() as u32;
    // Only packaged apps have one here.
    let own = unsafe { GetApplicationUserModelId(h, &mut n, id.as_mut_ptr()) } == 0;
    unsafe { CloseHandle(h) };
    (path, own.then(|| String::from_utf16_lossy(&id[..(n as usize).saturating_sub(1)])))
}

/// The id a window was given by its program. It comes before that of the process: one program can
/// be several apps, as a browser's web apps are.
fn own_id(w: HWND) -> Option<String> {
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(ComWindow(w)) }.ok()?;
    let value = unsafe { store.GetValue(&PKEY_AppUserModel_ID) }.ok()?;
    let text = BSTR::try_from(&value).ok()?.to_string();
    (!text.is_empty()).then_some(text)
}

#[derive(Default)]
pub struct Shell {
    /// What was found out about a window. Its process is in the key, as window numbers come again.
    known: HashMap<(isize, u32), (String, String)>,
}

/// What a rule needs to know about a window, so the rule can be tested.
#[derive(Clone, Copy)]
struct Traits {
    visible: bool,
    tool: bool,
    app: bool,
    owned: bool,
    /// Never to be activated, as an on-screen keyboard is.
    passive: bool,
}

/// Whether a window gets a button, by the rules Windows gives for its taskbar.
fn has_button(t: Traits) -> bool {
    t.visible && (t.app || (!t.tool && !t.owned && !t.passive))
}

impl Shell {
    /// The app windows, from the top down.
    pub fn windows(&mut self) -> Vec<Window> {
        unsafe extern "system" fn each(w: HWND, out: LPARAM) -> i32 {
            (*(out as *mut Vec<HWND>)).push(w);
            1
        }
        let mut all: Vec<HWND> = Vec::new();
        unsafe { EnumWindows(Some(each), &mut all as *mut _ as LPARAM) };
        let own = std::process::id();
        let mut found = Vec::new();
        let mut keys = Vec::new();
        for w in all {
            let (style, ex) = unsafe { (GetWindowLongPtrW(w, GWL_STYLE) as u32, GetWindowLongPtrW(w, GWL_EXSTYLE) as u32) };
            let t = Traits {
                visible: style & WS_VISIBLE != 0,
                tool: ex & WS_EX_TOOLWINDOW != 0,
                app: ex & WS_EX_APPWINDOW != 0,
                owned: !unsafe { GetWindow(w, GW_OWNER) }.is_null(),
                passive: ex & WS_EX_NOACTIVATE != 0,
            };
            if !has_button(t) {
                continue;
            }
            let mut cloaked = 0u32;
            unsafe { DwmGetWindowAttribute(w, DWMWA_CLOAKED as u32, (&mut cloaked as *mut u32).cast(), 4) };
            // 2 is the shell's: another virtual desktop. A suspended store app has that too, but
            // it also keeps an empty place.
            const BY_SHELL: u32 = 2;
            if cloaked & !BY_SHELL != 0 {
                continue;
            }
            let title = title_of(w);
            let class = class_of(w);
            if title.is_empty() || SHELL.contains(&class.as_str()) || (cloaked != 0 && class == "ApplicationFrameWindow" && title_only(w)) {
                continue;
            }
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(w, &mut pid) };
            let key = (w as isize, pid);
            let (app, path) = self
                .known
                .entry(key)
                .or_insert_with(|| {
                    let (path, packaged) = program_of(pid);
                    (own_id(w).or(packaged).unwrap_or_else(|| path.to_lowercase()), path)
                })
                .clone();
            keys.push(key);
            if app.is_empty() || (pid == own && class.starts_with("AceRig") && !class.starts_with("AceRigStandIn")) {
                continue;
            }
            let rect = frame_of(w);
            found.push(Window {
                id: w as isize,
                app,
                path,
                title,
                rect,
                minimised: style & WS_MINIMIZE != 0,
                full: false,
                elsewhere: cloaked != 0,
            });
        }
        self.known.retain(|k, _| keys.contains(k));
        // The hidden taskbar's own rules: with it away a maximised window covers the screen as well.
        let filling = crate::taskbar::filling(&found.iter().filter(|w| !w.minimised).map(|w| w.id).collect::<Vec<_>>());
        found.iter_mut().for_each(|w| w.full = filling.iter().any(|f| f.0 == w.id));
        found
    }
}

/// A frame Windows keeps for a store app that is not running: it has no app window inside.
fn title_only(w: HWND) -> bool {
    unsafe { FindWindowExW(w, std::ptr::null_mut(), wide("Windows.UI.Core.CoreWindow").as_ptr(), std::ptr::null()) }.is_null()
}

pub fn front() -> isize {
    unsafe { GetForegroundWindow() as isize }
}

pub fn minimised(w: isize) -> bool {
    unsafe { IsIconic(w as HWND) != 0 }
}

/// Whether an id is an AppUserModelID and not a program's path.
fn is_app_id(id: &str) -> bool {
    !id.is_empty() && !id.contains('\\') && !id.contains(':')
}

/// The largest icon there is. It is made smaller here and not by Windows, which for a size
/// between two that a program has takes the smaller one and stretches it.
fn picture_of(name: &str) -> Option<Pixels> {
    image_of(name, LARGEST, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).map(sharp::unframed)
}

/// What is in a picture file, as Windows shows it: every kind it has a preview for. side is the
/// longest side it may have. None for a file that is no picture.
pub fn photo(path: &str, side: u32) -> Option<Pixels> {
    use windows::Win32::UI::Shell::{SIIGBF_RESIZETOFIT, SIIGBF_THUMBNAILONLY};
    if too_large(path) {
        return None;
    }
    image_of(path, side, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY)
}

/// A PNG that would take more memory than any picture on a dock is worth.
fn too_large(path: &str) -> bool {
    use std::io::Read;
    let mut start = [0u8; 24];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut start)).is_ok() && super::pixels::png_size(&start).is_some_and(|s| !super::pixels::fits_in_memory(s))
}

/// Whether looking at a file may take long: it is not on a drive in this PC. Quick itself.
pub fn far(path: &str) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    const FIXED: u32 = 3;
    const IN_MEMORY: u32 = 6;
    if path.starts_with(r"\\") || path.starts_with("//") {
        return true;
    }
    super::model::local_path(path) && !matches!(unsafe { GetDriveTypeW(wide(&format!("{}:\\", &path[..1])).as_ptr()) }, FIXED | IN_MEMORY)
}

/// The colour of Windows' wallpaper, looked for again only when that has changed.
#[derive(Default)]
pub struct Wall {
    key: Option<(String, Option<std::time::SystemTime>)>,
    looked: u64,
    pub colour: Option<[u8; 3]>,
}

impl Wall {
    pub fn look(&mut self, now: u64) {
        const EACH_MS: u64 = 5000;
        if self.key.is_some() && now < self.looked + EACH_MS {
            return;
        }
        self.looked = now;
        let mut b = [0u16; 1024];
        unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, b.len() as u32, b.as_mut_ptr().cast(), 0) };
        let path = String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]);
        // A slideshow keeps the path and writes this copy anew.
        let copy = std::env::var_os("APPDATA").map(|d| std::path::PathBuf::from(d).join(r"Microsoft\Windows\Themes\TranscodedWallpaper"));
        let written = copy.and_then(|f| f.metadata().ok()).and_then(|m| m.modified().ok());
        let key = Some((path.clone(), written));
        if key == self.key {
            return;
        }
        self.key = key;
        let plain = || {
            let c = unsafe { windows_sys::Win32::Graphics::Gdi::GetSysColor(windows_sys::Win32::Graphics::Gdi::COLOR_DESKTOP) };
            [c as u8, (c >> 8) as u8, (c >> 16) as u8]
        };
        self.colour = (!path.is_empty()).then(|| photo(&path, 96)).flatten().and_then(|p| super::pixels::main_colour(&p)).or_else(|| path.is_empty().then(plain));
    }
}

fn image_of(name: &str, side: u32, how: windows::Win32::UI::Shell::SIIGBF) -> Option<Pixels> {
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(name), None).ok()?;
        let bitmap = item.GetImage(SIZE { cx: side as i32, cy: side as i32 }, how).ok()?;
        let pixels = read_bitmap(bitmap);
        let _ = DeleteObject(bitmap.into());
        pixels
    }
}

unsafe fn read_bitmap(bitmap: HBITMAP) -> Option<Pixels> {
    let mut about = BITMAP::default();
    if GetObjectW(bitmap.into(), std::mem::size_of::<BITMAP>() as i32, Some((&mut about as *mut BITMAP).cast())) == 0 {
        return None;
    }
    let (w, h) = (about.bmWidth, about.bmHeight.abs());
    let most = super::pixels::WIDEST as i32;
    if !(1..=most).contains(&w) || !(1..=most).contains(&h) {
        return None;
    }
    let mut info = BITMAPINFO {
        // A height below zero: the first line is the top one.
        bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
        ..Default::default()
    };
    let mut data = vec![0u8; (w * h * 4) as usize];
    let dc = GetDC(None);
    let lines = GetDIBits(dc, bitmap, 0, h as u32, Some(data.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
    ReleaseDC(None, dc);
    (lines == h).then(|| Pixels::from_windows(w as u32, h as u32, data)).flatten()
}

/// An app's picture: the user's own, then what Windows shows for the app, then its program's.
/// Always from the largest there is, and kept no larger than `keep`.
pub fn picture(id: &str, path: &str, own: &str, keep: u32) -> Option<Pixels> {
    let from_file = || {
        const HEAVIEST: u64 = 8 * 1024 * 1024;
        std::fs::metadata(own).ok().filter(|m| m.is_file() && m.len() <= HEAVIEST)?;
        // Other kinds, and very large ones, by way of Windows.
        Pixels::from_png(&std::fs::read(own).ok()?).or_else(|| photo(own, LARGEST)).or_else(|| own.to_lowercase().ends_with(".ico").then(|| picture_of(own)).flatten())
    };
    let of_app = || {
        let shown = picture_of(&format!(r"shell:AppsFolder\{id}"));
        better(shown, super::webapp::picture(id))
    };
    (!own.is_empty())
        .then(from_file)
        .flatten()
        .or_else(|| is_app_id(id).then(of_app).flatten())
        .or_else(|| (!path.is_empty()).then(|| picture_of(path)).flatten())
        .map(|p| sharp::within(p, keep))
}

/// Of what Windows shows and what the site itself has, the one with more to see in it.
fn better(shown: Option<Pixels>, site: Option<Pixels>) -> Option<Pixels> {
    match (shown, site) {
        (Some(shown), Some(site)) => Some(if sharp::detail(&site) > sharp::detail(&shown) { site } else { shown }),
        (shown, site) => shown.or(site),
    }
}

/// Asks for a picture file with Windows' own dialog, over the window `owner`. None if the user
/// chose nothing. For a thread of its own.
pub fn choose_picture(owner: isize) -> Result<Option<String>, String> {
    choose(owner, false)
}

/// The same for a folder.
pub fn choose_folder(owner: isize) -> Result<Option<String>, String> {
    choose(owner, true)
}

fn choose(owner: isize, folder: bool) -> Result<Option<String>, String> {
    use windows::core::w;
    use windows::Win32::Foundation::ERROR_CANCELLED;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH};
    let ask = || unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_DONTADDTORECENT;
        if folder {
            dialog.SetOptions(options | FOS_PICKFOLDERS)?;
        } else {
            dialog.SetOptions(options)?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Pictures"), pszSpec: w!("*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.webp;*.ico") }])?;
        }
        dialog.Show(Some(ComWindow(owner as *mut _)))?;
        let text = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = text.to_string();
        CoTaskMemFree(Some(text.0 as *const _));
        windows::core::Result::Ok(path.unwrap_or_default())
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let chosen = ask();
        CoUninitialize();
        match chosen {
            Ok(path) => Ok(Some(path)),
            Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(None),
            Err(e) => Err(format!("Windows' file dialog did not open: {}", e.message())),
        }
    }
}

/// The name Windows shows for an app, such as "Calculator".
pub fn name(id: &str) -> Option<String> {
    use windows::Win32::UI::Shell::{IShellItem, SIGDN_NORMALDISPLAY};
    if !is_app_id(id) {
        return None;
    }
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(format!(r"shell:AppsFolder\{id}")), None).ok()?;
        let text = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let name = text.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(text.0 as *const _));
        name.filter(|n| !n.is_empty())
    }
}

/// What to try to start an app with, in this order: what to open, and with what arguments.
fn ways(pin: &Pin) -> Vec<(String, String)> {
    let by_path = (!pin.path.is_empty()).then(|| (pin.path.clone(), pin.args.clone()));
    if !is_app_id(&pin.id) {
        return by_path.into_iter().collect();
    }
    // By its id an app is started without arguments, so one that was pinned with some goes by its
    // program. An id a program made up for its windows is not in Windows' list of apps.
    let by_id = (format!(r"shell:AppsFolder\{}", pin.id), String::new());
    if pin.args.trim().is_empty() {
        std::iter::once(by_id).chain(by_path).collect()
    } else {
        by_path.into_iter().chain([by_id]).collect()
    }
}

/// Starts an app, or another window of it. May wait, so not on the worker thread.
pub fn start(pin: &Pin) -> Result<(), String> {
    let ways = ways(pin);
    if ways.is_empty() {
        return Err("Ace Rig does not know how to start this app.".into());
    }
    let name = if pin.name.is_empty() { "The app" } else { &pin.name };
    if elevated() {
        // Nothing the user clicks on a dock may run as administrator only because Ace Rig does.
        // Explorer does not, and starts it. It says itself if that fails.
        let way = if ways[0].0.starts_with("shell:") || std::path::Path::new(&ways[0].0).is_file() { &ways[0] } else { ways.last().unwrap_or(&ways[0]) };
        return open_through_explorer(&way.0, &way.1).map_err(|e| format!("{name} was not started: Ace Rig runs as administrator, and Windows Explorer did not start the app without those rights ({e})."));
    }
    if ways.iter().any(|(file, args)| open(file, args)) {
        return Ok(());
    }
    Err(format!("{name} did not start."))
}

/// File names as one argument each. Windows takes a backslash before a quote as a part of the
/// name, which the root of a drive ends with.
fn quoted(files: &[String]) -> String {
    let one = |f: &String| {
        let more = f.len() - f.trim_end_matches('\\').len();
        format!("\"{f}{}\"", "\\".repeat(more))
    };
    files.iter().map(one).collect::<Vec<_>>().join(" ")
}

/// Opens files with an app, as when they are dropped on it. May wait.
pub fn open_with(pin: &Pin, files: &[String]) -> Result<(), String> {
    let name = if pin.name.is_empty() { "The app" } else { &pin.name };
    // An app from the Store takes files only by its id, and has no program one may start.
    if is_app_id(&pin.id) && pin.id.contains('!') {
        return activate_for(&pin.id, files).map_err(|e| format!("{name} did not take that: {}", e.message()));
    }
    if pin.path.is_empty() {
        return Err(format!("Ace Rig does not know the program of {name}, so nothing can be dropped on it."));
    }
    let args = format!("{} {}", pin.args.trim(), quoted(files)).trim_start().to_string();
    if elevated() {
        return open_through_explorer(&pin.path, &args).map_err(|e| format!("{name} was not started: {e}"));
    }
    if open(&pin.path, &args) { Ok(()) } else { Err(format!("{name} did not start.")) }
}

fn activate_for(id: &str, files: &[String]) -> windows::core::Result<()> {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_LOCAL_SERVER};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{ApplicationActivationManager, IApplicationActivationManager, ILCreateFromPathW, ILFree, SHCreateShellItemArrayFromIDLists};
    unsafe {
        let starts: IApplicationActivationManager = CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)?;
        let all: Vec<*const ITEMIDLIST> = files.iter().map(|f| ILCreateFromPathW(&HSTRING::from(f.as_str())).cast_const()).filter(|p| !p.is_null()).collect();
        let done = SHCreateShellItemArrayFromIDLists(&all).and_then(|items| starts.ActivateForFile(&HSTRING::from(id), &items, windows::core::w!("open")));
        all.into_iter().for_each(|p| ILFree(Some(p)));
        done.map(|_| ())
    }
}

/// What was dropped on a window, and where on the screen. Lets go of the message's own copy.
pub fn dropped(drop: usize, w: HWND) -> (Vec<String>, (i32, i32)) {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::Shell::{DragFinish, DragQueryFileW, DragQueryPoint};
    const MOST: u32 = 100;
    let drop = drop as *mut core::ffi::c_void;
    unsafe {
        let count = DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0).min(MOST);
        let files = (0..count)
            .map(|n| {
                let mut b = vec![0u16; DragQueryFileW(drop, n, std::ptr::null_mut(), 0) as usize + 1];
                let len = DragQueryFileW(drop, n, b.as_mut_ptr(), b.len() as u32) as usize;
                String::from_utf16_lossy(&b[..len])
            })
            .filter(|f| !f.is_empty())
            .collect();
        let mut p = POINT { x: 0, y: 0 };
        DragQueryPoint(drop, &mut p);
        windows_sys::Win32::Graphics::Gdi::ClientToScreen(w, &mut p);
        DragFinish(drop);
        (files, (p.x, p.y))
    }
}

/// Whether Ace Rig runs with more rights than the user's other programs. Not so where Windows
/// does not tell the two apart, as with User Account Control off.
fn elevated() -> bool {
    use windows_sys::Win32::Security::{GetTokenInformation, TokenElevationType, TokenElevationTypeFull, TOKEN_QUERY};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let (mut token, mut kind, mut n) = (std::ptr::null_mut(), 0i32, 0u32);
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            // Not known. The careful way works for everyone.
            return true;
        }
        let known = GetTokenInformation(token, TokenElevationType, (&mut kind as *mut i32).cast(), 4, &mut n) != 0;
        CloseHandle(token);
        !known || kind == TokenElevationTypeFull
    }
}

/// Opens one of the pages that Ace Rig links to in the user's browser.
pub fn visit(name: &str) -> Result<(), String> {
    let url = super::weather::LINKS.iter().find(|l| l.0 == name).ok_or("There is no such page.")?.1;
    let done = if elevated() { open_through_explorer(url, "").is_ok() } else { open(url, "") };
    done.then_some(()).ok_or("Windows did not open the page.".into())
}

/// Opens a page of the web in the user's own browser. Only https, and never as administrator.
pub fn browse(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") || url.chars().any(|c| c.is_control() || c == '"' || c == ' ') {
        return Err("That is not a page Ace Rig opens.".into());
    }
    let done = if elevated() { open_through_explorer(url, "").is_ok() } else { open(url, "") };
    done.then_some(()).ok_or("Windows did not open your browser.".into())
}

/// Asks the desktop's own window in Explorer to open something. That is Microsoft's documented way
/// to start a program without one's own rights as administrator.

fn open_through_explorer(file: &str, args: &str) -> windows::core::Result<()> {
    use windows::core::Interface;
    use windows::Win32::System::Com::{CoAllowSetForegroundWindow, CoCreateInstance, IDispatch, IServiceProvider, CLSCTX_LOCAL_SERVER};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Shell::{IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows, SID_STopLevelBrowser, ShellWindows, CSIDL_DESKTOP, SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH};
    unsafe {
        let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let mut window = 0;
        let desktop = all.FindWindowSW(&VARIANT::from(CSIDL_DESKTOP as i32), &VARIANT::default(), SWC_DESKTOP, &mut window, SWFO_NEEDDISPATCH)?;
        let browser: IShellBrowser = desktop.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
        let view: IDispatch = browser.QueryActiveShellView()?.GetItemObject(SVGIO_BACKGROUND)?;
        let shell: IShellDispatch2 = view.cast::<IShellFolderViewDual>()?.Application()?.cast()?;
        // So that the app may come to the front. It starts without this too.
        let _ = CoAllowSetForegroundWindow(&shell, None);
        let folder = std::path::Path::new(file).parent().filter(|_| !file.starts_with("shell:") && !file.starts_with("https:")).map(|p| p.display().to_string()).unwrap_or_default();
        shell.ShellExecute(&BSTR::from(file), &VARIANT::from(args), &VARIANT::from(folder.as_str()), &VARIANT::from("open"), &VARIANT::from(SW_SHOWNORMAL))
    }
}

fn open(file: &str, args: &str) -> bool {
    let args = wide(args);
    let none = std::ptr::null();
    let given = if args.len() > 1 { args.as_ptr() } else { none };
    // Anything over 32 means it worked.
    (unsafe { ShellExecuteW(std::ptr::null_mut(), wide("open").as_ptr(), wide(file).as_ptr(), given, none, SW_SHOWNORMAL) }) as isize > 32
}
/// Brings a window to the front. Allowed because the user has just clicked on a window of ours.
pub fn switch(w: isize) {
    let w = w as HWND;
    unsafe {
        if IsIconic(w) != 0 {
            // Posted, so a stuck program does not hold the dock up.
            ShowWindowAsync(w, SW_RESTORE);
        }
        if SetForegroundWindow(w) == 0 {
            // Works for programs run as administrator too, which refuse the first way.
            SwitchToThisWindow(w, 1);
        }
    }
}

pub fn minimise(w: isize) {
    unsafe { ShowWindowAsync(w as HWND, SW_MINIMIZE) };
}

/// Asks windows to close, as their own X does. They may ask about unsaved work.
pub fn close(all: &[isize]) {
    for w in all {
        unsafe { PostMessageW(*w as HWND, WM_SYSCOMMAND, SC_CLOSE as usize, 0) };
    }
}

/// Opens Start with the key that is there for it. It works with the taskbar tucked away, and
/// needs no look inside Explorer.
pub fn open_start() -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, VK_LWIN};
    let key = |flags: u32| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_LWIN, wScan: 0, dwFlags: KEYEVENTF_EXTENDEDKEY | flags, time: 0, dwExtraInfo: 0 } } };
    let tapped = tap(&mut |up: &[bool]| {
        let keys: Vec<INPUT> = up.iter().map(|up| key(if *up { KEYEVENTF_KEYUP } else { 0 })).collect();
        unsafe { SendInput(keys.len() as u32, keys.as_ptr(), std::mem::size_of::<INPUT>() as i32) }
    });
    if tapped {
        Ok(())
    } else {
        Err("Windows did not let Ace Rig open Start.".into())
    }
}

/// One of Windows' published shortcuts: the Windows key, perhaps with Ctrl, and another.
pub fn chord(ctrl: bool, key: u16) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, VK_CONTROL, VK_LEFT, VK_LWIN, VK_MENU, VK_RIGHT, VK_RWIN, VK_SHIFT};
    // Held with another key it would be a different shortcut.
    if [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].iter().any(|k| (unsafe { GetAsyncKeyState(*k as i32) }) < 0) {
        return Err("Let go of the keyboard first.".into());
    }
    let held: Vec<u16> = std::iter::once(VK_LWIN).chain(ctrl.then_some(VK_CONTROL)).chain([key]).collect();
    let one = |k: u16, up: bool| {
        let more = if [VK_LWIN, VK_LEFT, VK_RIGHT].contains(&k) { KEYEVENTF_EXTENDEDKEY } else { 0 };
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, wScan: 0, dwFlags: more | if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 } } }
    };
    let send = |keys: &[INPUT]| unsafe { SendInput(keys.len() as u32, keys.as_ptr(), std::mem::size_of::<INPUT>() as i32) } as usize;
    let up: Vec<INPUT> = held.iter().rev().map(|k| one(*k, true)).collect();
    let all: Vec<INPUT> = held.iter().map(|k| one(*k, false)).chain(held.iter().rev().map(|k| one(*k, true))).collect();
    if send(&all) == all.len() {
        return Ok(());
    }
    // None of them may stay down.
    send(&up);
    Err("Windows did not take the shortcut.".into())
}

/// Presses a key and lets go of it. `send` takes what to do in order, true for letting go, and says
/// how much of that Windows took. If it took only the press, letting go is sent again: the Windows
/// key held down would turn every key after it into a shortcut.
fn tap(send: &mut dyn FnMut(&[bool]) -> u32) -> bool {
    const TRIES: u32 = 5;
    match send(&[false, true]) {
        2 => true,
        0 => false,
        _ => {
            for _ in 0..TRIES {
                if send(&[true]) == 1 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            true
        }
    }
}
/// Frames a second of the fastest screen.
pub fn refresh_rate() -> u32 {
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS, MONITORINFOEXW};
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> i32 {
        let mut i: MONITORINFOEXW = std::mem::zeroed();
        i.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let mut mode: DEVMODEW = std::mem::zeroed();
        mode.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        if GetMonitorInfoW(m, (&mut i as *mut MONITORINFOEXW).cast()) != 0 && EnumDisplaySettingsW(i.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0 {
            let best = &mut *(out as *mut u32);
            *best = (*best).max(mode.dmDisplayFrequency);
        }
        1
    }
    let mut best = 0u32;
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut best as *mut _ as LPARAM) };
    // 0 and 1 stand for "whatever the screen does".
    if best < 24 { 60 } else { best.min(500) }
}

/// Whether the user wants things to move ("Animation effects" in Windows).
pub fn animations() -> bool {
    let mut on = 1i32;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&mut on as *mut i32).cast(), 0) };
    on != 0
}

/// Whether Windows' language is read from right to left.
pub fn right_to_left() -> bool {
    use windows_sys::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IREADINGLAYOUT};
    let mut b = [0u16; 4];
    let n = unsafe { GetLocaleInfoEx(std::ptr::null(), LOCALE_IREADINGLAYOUT, b.as_mut_ptr(), b.len() as i32) };
    n > 0 && b[0] == b'1' as u16
}

/// The time, and the date below it, as the user's region writes them.
pub fn clock(date: bool) -> Vec<String> {
    let now: SYSTEMTIME = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    let mut b = [0u16; 80];
    let none = std::ptr::null();
    let text = |b: &[u16; 80], n: i32| String::from_utf16_lossy(&b[..(n.max(1) - 1) as usize]);
    let n = unsafe { GetTimeFormatEx(none, TIME_NOSECONDS, &now, none, b.as_mut_ptr(), b.len() as i32) };
    let mut lines = vec![text(&b, n)];
    if date {
        let n = unsafe { GetDateFormatEx(none, DATE_SHORTDATE, &now, none, b.as_mut_ptr(), b.len() as i32, none) };
        lines.push(text(&b, n));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_which_files_may_be_away() {
        assert!(!far(r"C:\Windows\explorer.exe") && !far("") && !far(r"shell:AppsFolder\x") && far(r"\\server\share\a.png"));
        let free = (b'D'..=b'Z').rev().map(char::from).find(|c| unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(wide(&format!("{c}:\\")).as_ptr()) } == 1);
        assert!(free.is_none_or(|c| far(&format!("{c}:\\a.png"))));
    }

    #[test]
    fn the_same_windows_get_a_button_as_on_the_taskbar() {
        let plain = Traits { visible: true, tool: false, app: false, owned: false, passive: false };
        assert!(has_button(plain));
        assert!(!has_button(Traits { visible: false, ..plain }) && !has_button(Traits { tool: true, ..plain }) && !has_button(Traits { owned: true, ..plain }) && !has_button(Traits { passive: true, ..plain }));
        // A dialog that asks for one gets one.
        assert!(has_button(Traits { owned: true, app: true, ..plain }));
    }

    #[test]
    fn tells_app_ids_from_paths() {
        assert!(is_app_id("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App") && is_app_id("Chrome"));
        assert!(!is_app_id(r"c:\tools\a.exe") && !is_app_id("") && !is_app_id("http://x"));
    }

    #[test]
    fn a_stretched_icon_gives_way_to_a_real_one_and_no_other_does() {
        use super::sharp::{resized, tests::key};
        let stretched = resized(&key(16), 256, 256);
        let width = |a: &Pixels, b: &Pixels| better(Some(a.clone()), Some(b.clone())).unwrap().width;
        assert_eq!(width(&stretched, &key(144)), 144);
        assert_eq!(width(&key(256), &key(144)), 256, "a good one of Windows' stays");
        assert_eq!(width(&stretched, &resized(&key(16), 144, 144)), 256, "nothing is won with another stretched one");
        assert_eq!(better(None, Some(key(48))).unwrap().width, 48);
        assert_eq!(better(Some(key(48)), None).unwrap().width, 48);
    }

    #[test]
    fn a_program_gives_its_large_icon_and_it_is_kept_as_large_as_needed() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        let of = |keep| picture("", r"C:\Windows\explorer.exe", "", keep).unwrap();
        let (large, small) = (of(LARGEST), of(100));
        assert_eq!((large.width, small.width), (256, 100));
        assert_eq!(sharp::detail(&large), 256, "not a small one made larger");
        assert!(large.data.chunks_exact(4).all(|p| p[..3].iter().all(|v| *v <= p[3].saturating_add(2))), "multiplied by its alpha");
    }

    #[test]
    fn the_clock_has_a_time_and_a_date() {
        let c = clock(true);
        assert_eq!(c.len(), 2);
        assert!(c.iter().all(|l| l.chars().any(char::is_numeric)), "{c:?}");
        assert_eq!(clock(false).len(), 1);
    }

    #[test]
    fn a_pressed_key_is_always_let_go() {
        let run = |takes: &[u32]| {
            let (mut asked, mut takes) = (Vec::new(), takes.iter().copied());
            let done = tap(&mut |k| {
                asked.push(k.to_vec());
                takes.next().unwrap()
            });
            (done, asked)
        };
        assert_eq!(run(&[2]), (true, vec![vec![false, true]]));
        assert_eq!(run(&[0]), (false, vec![vec![false, true]]));
        assert_eq!(run(&[1, 0, 1]), (true, vec![vec![false, true], vec![true], vec![true]]));
    }

    #[test]
    fn dropped_files_are_one_argument_each() {
        let all = [r"C:\My files\a b.txt", r"D:\"].map(String::from);
        assert_eq!(quoted(&all), r#""C:\My files\a b.txt" "D:\\""#);
    }

    #[test]
    fn a_pinned_app_keeps_its_arguments() {
        let pin = |id: &str, path: &str, args: &str| Pin { id: id.into(), path: path.into(), args: args.into(), ..Pin::default() };
        let way = |f: &str, a: &str| (f.to_string(), a.to_string());
        assert_eq!(ways(&pin(r"c:\a.exe", r"C:\a.exe", "--x 1")), [way(r"C:\a.exe", "--x 1")]);
        assert_eq!(ways(&pin("Some.App", r"C:\a.exe", "--x 1")), [way(r"C:\a.exe", "--x 1"), way(r"shell:AppsFolder\Some.App", "")]);
        assert_eq!(ways(&pin("Some.App", r"C:\a.exe", "")), [way(r"shell:AppsFolder\Some.App", ""), way(r"C:\a.exe", "")]);
        assert_eq!(ways(&pin("Some.App", "", ""))[0].0, r"shell:AppsFolder\Some.App");
        assert!(ways(&pin(r"c:\gone.exe", "", "")).is_empty());
    }
}