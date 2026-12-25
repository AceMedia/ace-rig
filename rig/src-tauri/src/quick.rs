//! The quick panel: what its first tab shows and does. Everything shown is read back from
//! Windows or WSL each time.

use crate::{board, data_dir, game, modes, panel, power, switches, win, AppState};
use serde::Serialize;
use tauri::{AppHandle, Manager};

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

/// `poll` is for refreshing what is shown: it answers nothing while the panel is closed.
#[tauri::command]
pub async fn quick_state(app: AppHandle, poll: bool) -> Result<Option<Quick>, String> {
    off_thread(move || {
        let open = !poll || app.get_webview_window("popup").and_then(|w| w.is_visible().ok()).unwrap_or(false);
        Ok(open.then(|| state(&app)))
    })
    .await
}

#[tauri::command]
pub async fn quick_power_mode(app: AppHandle, mode: String) -> Result<Quick, String> {
    off_thread(move || {
        let now = power::state();
        if let Some(why) = now.mode_off {
            return Err(why);
        }
        modes::by_hand(&app, &[if now.battery { "mode@dc" } else { "mode@ac" }]);
        power::set_mode(&mode, now.battery)?;
        Ok(state(&app))
    })
    .await
}

#[tauri::command]
pub async fn quick_power_plan(app: AppHandle, guid: String) -> Result<Quick, String> {
    off_thread(move || {
        if !win::power_plans()?.iter().any(|p| p.guid == guid) {
            return Err("That power plan is not on this PC.".into());
        }
        modes::by_hand(&app, &["plan"]);
        power::set_plan(&guid)?;
        Ok(state(&app))
    })
    .await
}

#[tauri::command]
pub async fn quick_mode(app: AppHandle, id: String) -> Result<Quick, String> {
    off_thread(move || {
        modes::choose(&app, &id, "")?;
        Ok(state(&app))
    })
    .await
}

#[tauri::command]
pub async fn quick_mode_edit(app: AppHandle, mode: modes::Mode) -> Result<Quick, String> {
    off_thread(move || {
        modes::edit(&app, mode)?;
        Ok(state(&app))
    })
    .await
}

#[tauri::command]
pub async fn quick_pause(app: AppHandle, on: bool) -> Result<Quick, String> {
    off_thread(move || {
        if on && !crate::wsl_up(&app.state::<AppState>()) {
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
    os::lock()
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
    pub fn lock() -> Result<(), String> {
        Err("Only on Windows so far.".into())
    }
}
