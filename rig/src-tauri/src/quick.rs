//! The quick panel: what its first tab shows and does. Everything shown is read back from
//! Windows or WSL each time.

use crate::{board, data_dir, game, modes, panel, power, switches, win, AppState};
use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewWindow};

#[derive(Serialize)]
pub struct Quick {
    power: power::PowerState,
    modes: modes::ModesState,
    switches: switches::Board,
    /// Whether all sound is off. None where there is nothing that plays sound.
    muted: Option<bool>,
    /// None while a pause or a resume is on its way.
    paused: Option<modes::Paused>,
}

async fn off_thread<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

fn state(app: &AppHandle) -> Quick {
    Quick { power: power::state(), modes: modes::state(app), switches: board(app), muted: os::muted(), paused: modes::paused() }
}

/// The wallpaper may play a video or a scene from elsewhere, and has no business here. The
/// dashboard is a page of our own, with the same keys as the tray menu.
pub(crate) fn from_our_controls(label: &str) -> Result<(), String> {
    if ["popup", "main", crate::dash::LABEL].contains(&label) {
        Ok(())
    } else {
        Err("Not from this window.".into())
    }
}

/// `poll` is for refreshing what is shown: it answers nothing while the panel is closed.
#[tauri::command]
pub async fn quick_state(app: AppHandle, poll: bool) -> Result<Option<Quick>, String> {
    off_thread(move || {
        let open = !poll || app.get_webview_window("popup").and_then(|w| w.is_visible().ok()).unwrap_or(false);
        Ok(open.then(|| state(&app)))
    })
    .await
}

/// The user chose this power mode, here or on the dock.
pub(crate) fn power_mode(app: AppHandle, mode: String) -> Result<(), String> {
    let now = power::state();
    if let Some(why) = now.mode_off {
        return Err(why);
    }
    power::set_mode(&mode, now.battery)?;
    modes::by_hand(&app, &[if now.battery { "mode@dc" } else { "mode@ac" }]);
    Ok(())
}

/// Louder or quieter by so many percent.
pub(crate) fn volume_by(percent: i32) -> Result<(), String> {
    os::volume_by(percent)
}

pub(crate) fn mute_other_way() -> Result<(), String> {
    os::mute(!os::muted().ok_or("There is nothing that plays sound.")?)
}

/// The user chose this power plan, here or with a key of the dashboard.
pub(crate) fn power_plan(app: &AppHandle, guid: &str) -> Result<(), String> {
    if !win::power_plans()?.iter().any(|p| p.guid == guid) {
        return Err("That power plan is not on this PC.".into());
    }
    power::set_plan(guid)?;
    modes::by_hand(app, &["plan"]);
    Ok(())
}

pub(crate) fn lock() -> Result<(), String> {
    os::lock()
}

#[tauri::command]
pub async fn quick_power_mode(app: AppHandle, mode: String) -> Result<Quick, String> {
    off_thread(move || {
        power_mode(app.clone(), mode)?;
        Ok(state(&app))
    })
    .await
}

#[tauri::command]
pub async fn quick_power_plan(app: AppHandle, guid: String) -> Result<Quick, String> {
    off_thread(move || {
        power_plan(&app, &guid)?;
        Ok(state(&app))
    })
    .await
}

#[tauri::command]
pub async fn quick_mode(app: AppHandle, window: WebviewWindow, id: String) -> Result<Quick, String> {
    from_our_controls(window.label())?;
    off_thread(move || {
        modes::choose(&app, &id, "")?;
        Ok(state(&app))
    })
    .await
}

/// The listed game that runs now, if any.
#[tauri::command]
pub fn game_now() -> Option<String> {
    crate::game::running()
}

/// A mode chosen for the game that runs: it goes off again when the game closes, as one that a
/// rule turned on does. Without a game it is a mode chosen by hand.
#[tauri::command]
pub async fn game_mode(app: AppHandle, window: WebviewWindow, id: String) -> Result<Quick, String> {
    from_our_controls(window.label())?;
    off_thread(move || {
        modes::choose(&app, &id, &crate::game::running().unwrap_or_default())?;
        Ok(state(&app))
    })
    .await
}

#[tauri::command]
pub async fn quick_mode_edit(app: AppHandle, window: WebviewWindow, mode: modes::Mode) -> Result<Quick, String> {
    from_our_controls(window.label())?;
    off_thread(move || {
        modes::edit(&app, mode)?;
        Ok(state(&app))
    })
    .await
}

#[tauri::command]
pub async fn quick_pause(app: AppHandle, window: WebviewWindow, on: bool) -> Result<Quick, String> {
    from_our_controls(window.label())?;
    off_thread(move || {
        if on && crate::wsl_known(&app.state::<AppState>()) == Some(false) {
            return Err("WSL is not running.".into());
        }
        modes::wsl_pause(&app, on)?;
        Ok(state(&app))
    })
    .await
}

#[tauri::command]
pub async fn quick_mute(app: AppHandle, on: bool) -> Result<Quick, String> {
    off_thread(move || {
        os::mute(on)?;
        Ok(state(&app))
    })
    .await
}

#[tauri::command(async)]
pub fn quick_lock() -> Result<(), String> {
    lock()
}

/// How the panel looks, and gives its window the matching corners and blur.
#[tauri::command]
pub fn panel_look(app: AppHandle) -> panel::PanelLook {
    let look = panel::current(&app);
    let Some(w) = app.get_webview_window("popup") else { return look };
    match panel::dress(&w, &look) {
        Ok(()) => look,
        // Without the blur the panel is drawn nearly solid instead.
        Err(e) => {
            game::log(&data_dir(), &format!("tray panel: {e}"));
            panel::PanelLook { blur: false, ..look }
        }
    }
}

#[cfg(windows)]
mod os {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};

    fn volume<T>(f: impl FnOnce(&IAudioEndpointVolume) -> windows::core::Result<T>) -> windows::core::Result<T> {
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let r = (|| unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            f(&all.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)?)
        })();
        if com {
            unsafe { CoUninitialize() };
        }
        r
    }

    pub fn muted() -> Option<bool> {
        volume(|v| unsafe { v.GetMute() }).ok().map(|m| m.as_bool())
    }

    pub fn mute(on: bool) -> Result<(), String> {
        volume(|v| unsafe { v.SetMute(on, std::ptr::null()) }).map_err(|e| format!("Windows did not change the sound: {}", e.message()))
    }

    /// As the keys on a keyboard do it: going up brings the sound back.
    pub fn volume_by(percent: i32) -> Result<(), String> {
        volume(|v| unsafe {
            let now = v.GetMasterVolumeLevelScalar()?;
            v.SetMasterVolumeLevelScalar((now + percent as f32 / 100.0).clamp(0.0, 1.0), std::ptr::null())?;
            if percent > 0 {
                v.SetMute(false, std::ptr::null())?;
            }
            Ok(())
        })
        .map_err(|e| format!("Windows did not change the sound: {}", e.message()))
    }

    pub fn lock() -> Result<(), String> {
        match unsafe { windows_sys::Win32::System::Shutdown::LockWorkStation() } {
            0 => Err(format!("Windows did not lock: {}", std::io::Error::last_os_error())),
            _ => Ok(()),
        }
    }
}

#[cfg(not(windows))]
mod os {
    pub fn muted() -> Option<bool> {
        None
    }
    pub fn mute(_on: bool) -> Result<(), String> {
        Err("Only on Windows so far.".into())
    }
    pub fn volume_by(_percent: i32) -> Result<(), String> {
        Err("Only on Windows so far.".into())
    }
    pub fn lock() -> Result<(), String> {
        Err("Only on Windows so far.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wallpaper_cannot_press_our_buttons() {
        assert!(from_our_controls("popup").is_ok() && from_our_controls("main").is_ok() && from_our_controls("dash").is_ok());
        for other in ["wallpaper", "", "popup2"] {
            assert!(from_our_controls(other).is_err());
        }
        let text = include_str!("quick.rs");
        for name in ["quick_mode", "quick_mode_edit", "quick_pause"] {
            let body = text.split_once(&format!("pub async fn {name}(")).unwrap().1;
            assert!(body[..body.find("off_thread").unwrap()].contains("from_our_controls(window.label())?;"), "{name}");
        }
    }

    /// A change that failed is not one the user made: the mode must still put things back.
    #[test]
    fn a_change_counts_as_made_by_hand_only_once_it_is_made() {
        let quick = include_str!("quick.rs");
        let lib = include_str!("lib.rs");
        for (text, does, notes) in [
            (quick, "power::set_mode(&mode, now.battery)?;", "modes::by_hand(&app, &[if"),
            (quick, "power::set_plan(guid)?;", "modes::by_hand(app, &[\"plan\"])"),
            (lib, "win::set_power_plan(&guid)?;", "modes::by_hand(&app, &[\"plan\"])"),
            (lib, "switches::set(&id, on)?;", "modes::by_hand(&app, &[&id])"),
            (lib, "let failed = !apply_live(", "modes::by_hand(&app, &[\"wsl_limits\"])"),
        ] {
            assert!(text.find(does).unwrap() < text.find(notes).unwrap(), "{does}");
        }
    }
}