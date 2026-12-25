//! Quick switches: the Windows settings people flip often, and shortcuts to the pages for
//! the ones Windows gives no dependable way to flip from outside.
//!
//! Each switch reads its real state from Windows every time, so the panel never shows a
//! guess, and a change made in Windows Settings shows up here too.

use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Switch {
    pub id: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub group: &'static str,
    pub on: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Link {
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Board {
    pub switches: Vec<Switch>,
    pub links: Vec<Link>,
}

/// id, label, help, group.
const SWITCHES: &[(&str, &str, &str, &str)] = &[
    ("dark", "Dark mode", "Windows and apps use the dark theme.", "Appearance"),
    ("transparency", "Transparency effects", "See-through taskbar, Start and menus.", "Appearance"),
    ("taskbar_hide", "Hide the taskbar", "Your windows can use the whole screen, and touching the taskbar's edge brings it back over them. Works on every edge. The taskbar returns when Ace Rig quits and hides again when it starts.", "Appearance"),
    ("notify_place", "Keep notifications clear of the taskbar", "Notifications move aside when the taskbar comes into view, and go where you pick on the Taskbar page.", "Appearance"),
    ("taskbar_autohide", "Windows auto-hide", "Windows' own taskbar auto-hide. Some Windows builds ignore it for a taskbar docked at the side.", "Appearance"),
    ("game_mode", "Game Mode", "Windows gives a running game priority and holds back updates.", "Power and performance"),
    ("keep_awake", "Keep awake", "Stops the PC and screen sleeping while Ace Rig runs. Off again when Ace Rig quits.", "Power and performance"),
];

/// id, label, group, settings page. Only these pages can be opened.
const LINKS: &[(&str, &str, &str, &str)] = &[
    ("taskbar", "Windows taskbar settings", "Appearance", "ms-settings:taskbar"),
    ("hdr", "HDR", "Display", "ms-settings:display-hdr"),
    ("display", "Resolution and refresh rate", "Display", "ms-settings:display-advanced"),
    ("nightlight", "Night light", "Display", "ms-settings:nightlight"),
    ("sound", "Sound devices and volume", "Sound and devices", "ms-settings:sound"),
    ("bluetooth", "Bluetooth", "Sound and devices", "ms-settings:bluetooth"),
    ("wifi", "Wi-Fi", "Sound and devices", "ms-settings:network-wifi"),
    ("focus", "Do not disturb", "Focus and privacy", "ms-settings:notifications"),
    ("microphone", "Microphone access", "Focus and privacy", "ms-settings:privacy-microphone"),
    ("camera", "Camera access", "Focus and privacy", "ms-settings:privacy-webcam"),
    ("clipboard", "Clipboard history", "Focus and privacy", "ms-settings:clipboard"),
    ("location", "Location", "Focus and privacy", "ms-settings:privacy-location"),
];

/// Keep awake is held by Ace Rig itself, not stored in Windows.
static KEEP_AWAKE: AtomicBool = AtomicBool::new(false);

/// `hides` and `clear`: whether the taskbar is to hide and notifications keep clear of it, which
/// are settings of ours.
pub fn board(hides: bool, clear: bool) -> Board {
    Board {
        switches: SWITCHES.iter().map(|&(id, label, help, group)| Switch { id, label, help, group, on: match id { "taskbar_hide" => hides, "notify_place" => clear, _ => state(id) } }).collect(),
        links: LINKS.iter().map(|&(id, label, group, _)| Link { id, label, group }).collect(),
    }
}

/// The settings page a link opens, if the id is one of ours.
pub fn page(id: &str) -> Option<&'static str> {
    LINKS.iter().find(|l| l.0 == id).map(|l| l.3)
}

pub fn open(id: &str) -> Result<(), String> {
    let uri = page(id).ok_or_else(|| format!("unknown settings page: {id}"))?;
    std::process::Command::new("explorer.exe").arg(uri).spawn().map(|_| ()).map_err(|e| format!("could not open Windows Settings: {e}"))
}

/// Opens Task Manager. It goes through the shell because it may ask Windows to run elevated,
/// which starting the program directly cannot do.
pub fn task_manager() -> Result<(), String> {
    os::task_manager()
}

pub fn state(id: &str) -> bool {
    match id {
        "keep_awake" => KEEP_AWAKE.load(Ordering::SeqCst),
        _ => os::state(id),
    }
}

pub fn set(id: &str, on: bool) -> Result<(), String> {
    if !SWITCHES.iter().any(|s| s.0 == id) {
        return Err(format!("unknown switch: {id}"));
    }
    os::set(id, on)
}

#[cfg(windows)]
mod os {
    use super::KEEP_AWAKE;
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{LPARAM, RECT};
    use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED};
    use windows_sys::Win32::UI::Shell::{SHAppBarMessage, ShellExecuteW, ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, SW_SHOWNORMAL, WM_SETTINGCHANGE};
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
    use winreg::RegKey;

    const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    const GAME_BAR: &str = r"Software\Microsoft\GameBar";

    fn read(path: &str, name: &str) -> Option<u32> {
        RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(path, KEY_READ).ok()?.get_value::<u32, _>(name).ok()
    }

    fn write(path: &str, name: &str, value: u32) -> Result<(), String> {
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey_with_flags(path, KEY_SET_VALUE).map_err(|e| format!("could not open the setting: {e}"))?;
        key.set_value(name, &value).map_err(|e| format!("could not change the setting: {e}"))
    }

    /// Tells running programs that a setting changed, so they repaint without a sign-out.
    fn announce(what: &str) {
        let wide: Vec<u16> = what.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, wide.as_ptr() as LPARAM, SMTO_ABORTIFHUNG, 200, std::ptr::null_mut());
        }
    }

    pub fn task_manager() -> Result<(), String> {
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let (verb, file) = (wide("open"), wide(&format!(r"{root}\System32\Taskmgr.exe")));
        let done = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
        // Windows answers with a number above 32 when it worked.
        if done as usize > 32 {
            Ok(())
        } else {
            Err("Windows did not open Task Manager.".into())
        }
    }

    fn appbar() -> APPBARDATA {
        APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: std::ptr::null_mut(),
            uCallbackMessage: 0,
            uEdge: 0,
            rc: RECT { left: 0, top: 0, right: 0, bottom: 0 },
            lParam: 0,
        }
    }

    pub fn state(id: &str) -> bool {
        match id {
            "dark" => read(PERSONALIZE, "AppsUseLightTheme") == Some(0) && read(PERSONALIZE, "SystemUsesLightTheme") == Some(0),
            "transparency" => read(PERSONALIZE, "EnableTransparency") != Some(0),
            // Windows treats a missing value as on.
            "game_mode" => read(GAME_BAR, "AutoGameModeEnabled") != Some(0),
            "taskbar_autohide" => {
                let mut data = appbar();
                (unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) } as u32) & ABS_AUTOHIDE != 0
            }
            _ => false,
        }
    }

    pub fn set(id: &str, on: bool) -> Result<(), String> {
        match id {
            "dark" => {
                let light = u32::from(!on);
                write(PERSONALIZE, "AppsUseLightTheme", light)?;
                write(PERSONALIZE, "SystemUsesLightTheme", light)?;
                announce("ImmersiveColorSet");
            }
            "transparency" => {
                write(PERSONALIZE, "EnableTransparency", u32::from(on))?;
                announce("ImmersiveColorSet");
            }
            "game_mode" => write(GAME_BAR, "AutoGameModeEnabled", u32::from(on))?,
            "taskbar_autohide" => {
                let mut data = appbar();
                let now = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) } as u32;
                // Keep whatever other state the taskbar has; change only auto-hide.
                data.lParam = (if on { now | ABS_AUTOHIDE } else { now & !ABS_AUTOHIDE }) as LPARAM;
                unsafe { SHAppBarMessage(ABM_SETSTATE, &mut data) };
            }
            "keep_awake" => {
                let was = KEEP_AWAKE.swap(on, Ordering::SeqCst);
                if on && !was {
                    // Windows ties the request to the thread that made it, so one thread holds
                    // it for as long as the switch is on and lets go when it is turned off.
                    std::thread::spawn(|| {
                        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED) };
                        while KEEP_AWAKE.load(Ordering::SeqCst) {
                            std::thread::sleep(Duration::from_millis(500));
                        }
                        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
                    });
                }
            }
            _ => return Err(format!("unknown switch: {id}")),
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod os {
    pub fn task_manager() -> Result<(), String> {
        Err("Task Manager is only available on Windows.".into())
    }
    pub fn state(_id: &str) -> bool {
        false
    }
    pub fn set(_id: &str, _on: bool) -> Result<(), String> {
        Err("Quick switches are only available on Windows so far.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_pages_are_settings_pages() {
        let ids: HashSet<_> = SWITCHES.iter().map(|s| s.0).chain(LINKS.iter().map(|l| l.0)).collect();
        assert_eq!(ids.len(), SWITCHES.len() + LINKS.len());
        assert!(LINKS.iter().all(|l| l.3.starts_with("ms-settings:")));
    }

    #[test]
    fn only_known_pages_and_switches() {
        assert_eq!(page("hdr"), Some("ms-settings:display-hdr"));
        assert_eq!(page("taskbar"), Some("ms-settings:taskbar"));
        assert_eq!(page("cmd.exe"), None);
        assert!(open("../evil").is_err());
        assert!(set("nope", true).is_err());
    }

    #[test]
    fn the_board_lists_everything() {
        let b = board(false, true);
        assert_eq!(b.switches.len(), SWITCHES.len());
        assert_eq!(b.links.len(), LINKS.len());
    }
}
