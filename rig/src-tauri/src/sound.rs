//! How loud this PC is, and each app on it: the volume of what Windows plays through by
//! default, and the mixer's list of apps that make sound there, each with its own volume and
//! mute. The dashboard's Volume and Mixer tiles show it and send changes back. An app's volume
//! is a share of the main one, as in Windows' own mixer.

use serde::Serialize;
use tauri::{AppHandle, Emitter, WebviewWindow};

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Level {
    pub percent: u8,
    pub muted: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct AppSound {
    /// The program's path in small letters, or `system` for Windows' own sounds. A change is
    /// sent back with it.
    pub id: String,
    pub name: String,
    pub percent: u8,
    pub muted: bool,
    /// Whether it makes sound now.
    pub active: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Sound {
    /// None where there is nothing that plays sound.
    pub main: Option<Level>,
    pub apps: Vec<AppSound>,
}

pub const SYSTEM: &str = "system";

pub fn percent(scalar: f32) -> u8 {
    (scalar.clamp(0.0, 1.0) * 100.0).round() as u8
}

/// One stream of sound as Windows has it. A browser has several.
pub struct Stream {
    pub id: String,
    pub percent: u8,
    pub muted: bool,
    pub active: bool,
}

/// The streams as one line for each app: the loudest of its streams, muted only when all of
/// them are. Windows' own sounds first and the rest by name, so that no line moves under a
/// finger when an app starts or stops playing.
pub fn by_app(streams: Vec<Stream>) -> Vec<AppSound> {
    let mut out: Vec<AppSound> = Vec::new();
    for s in streams {
        match out.iter_mut().find(|a| a.id == s.id) {
            Some(a) => {
                a.percent = a.percent.max(s.percent);
                a.muted &= s.muted;
                a.active |= s.active;
            }
            None => out.push(AppSound { name: if s.id == SYSTEM { "System sounds".into() } else { crate::media::name_from_id(&s.id) }, id: s.id, percent: s.percent, muted: s.muted, active: s.active }),
        }
    }
    out.sort_by_key(|a| (a.id != SYSTEM, a.name.to_lowercase(), a.id.clone()));
    out
}

#[cfg(windows)]
mod os {
    use super::*;
    use windows::core::Interface;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{eMultimedia, eRender, AudioSessionStateActive, AudioSessionStateExpired, IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};

    fn with_com<T>(f: impl FnOnce() -> windows::core::Result<T>) -> windows::core::Result<T> {
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let r = f();
        if com {
            unsafe { CoUninitialize() };
        }
        r
    }

    /// What Windows plays through by default.
    fn device() -> windows::core::Result<IMMDevice> {
        unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            all.GetDefaultAudioEndpoint(eRender, eMultimedia)
        }
    }

    fn exe(pid: u32) -> Option<String> {
        unsafe {
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if p.is_null() {
                return None;
            }
            let (mut buf, mut len) = ([0u16; 1024], 1024u32);
            let ok = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut len) != 0;
            CloseHandle(p);
            ok.then(|| String::from_utf16_lossy(&buf[..len as usize]).to_lowercase())
        }
    }

    /// Runs `f` on each stream of the device: whose it is, whether it sounds now, and its
    /// volume. One whose program has gone, or cannot be told, is passed over.
    fn each(d: &IMMDevice, mut f: impl FnMut(String, bool, &ISimpleAudioVolume)) -> windows::core::Result<()> {
        unsafe {
            let sessions = d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)?.GetSessionEnumerator()?;
            for i in 0..sessions.GetCount()? {
                let Ok(c) = sessions.GetSession(i).and_then(|c| c.cast::<IAudioSessionControl2>()) else { continue };
                let state = c.GetState().unwrap_or(AudioSessionStateExpired);
                if state == AudioSessionStateExpired {
                    continue;
                }
                let id = if c.IsSystemSoundsSession().0 == 0 {
                    SYSTEM.to_string()
                } else {
                    let Some(e) = c.GetProcessId().ok().and_then(exe) else { continue };
                    e
                };
                let Ok(v) = c.cast::<ISimpleAudioVolume>() else { continue };
                f(id, state == AudioSessionStateActive, &v);
            }
            Ok(())
        }
    }

    pub fn state() -> Sound {
        with_com(|| unsafe {
            let d = device()?;
            let main = d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).and_then(|v| Ok(Level { percent: percent(v.GetMasterVolumeLevelScalar()?), muted: v.GetMute()?.as_bool() })).ok();
            let mut streams = Vec::new();
            let _ = each(&d, |id, active, v| {
                if let (Ok(p), Ok(m)) = (v.GetMasterVolume(), v.GetMute()) {
                    streams.push(Stream { id, active, percent: percent(p), muted: m.as_bool() });
                }
            });
            Ok(Sound { main, apps: by_app(streams) })
        })
        .unwrap_or_default()
    }

    /// `id` None is the main volume. A volume above nothing brings the sound back, as the keys
    /// on a keyboard do.
    pub fn set(id: Option<&str>, to: Option<u8>, muted: Option<bool>) -> Result<(), String> {
        let scalar = to.map(|p| p.min(100) as f32 / 100.0);
        let mute = muted.or(to.filter(|p| *p > 0).map(|_| false));
        let found = with_com(|| unsafe {
            let d = device()?;
            let Some(id) = id else {
                let v = d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)?;
                if let Some(s) = scalar {
                    v.SetMasterVolumeLevelScalar(s, std::ptr::null())?;
                }
                if let Some(m) = mute {
                    v.SetMute(m, std::ptr::null())?;
                }
                return Ok(true);
            };
            let (mut n, mut failed) = (0, None);
            each(&d, |app, _, v| {
                if app != id {
                    return;
                }
                n += 1;
                let did = scalar.map_or(Ok(()), |s| v.SetMasterVolume(s, std::ptr::null())).and_then(|_| mute.map_or(Ok(()), |m| v.SetMute(m, std::ptr::null())));
                if let Err(e) = did {
                    failed = Some(e);
                }
            })?;
            failed.map_or(Ok(n > 0), Err)
        })
        .map_err(|e| format!("Windows did not change the sound: {}", e.message()))?;
        if found {
            Ok(())
        } else {
            Err("That app is no longer making sound.".into())
        }
    }
}

#[cfg(not(windows))]
mod os {
    use super::*;
    pub fn state() -> Sound {
        Sound::default()
    }
    pub fn set(_id: Option<&str>, _to: Option<u8>, _muted: Option<bool>) -> Result<(), String> {
        Err("Only on Windows.".into())
    }
}

#[tauri::command(async)]
pub fn sound_state() -> Sound {
    os::state()
}

/// Sets the main volume, or with `id` that of one app: how loud in percent, muted or not, or
/// both.
#[tauri::command(async)]
pub fn sound_set(app: AppHandle, window: WebviewWindow, id: Option<String>, percent: Option<u8>, muted: Option<bool>) -> Result<Sound, String> {
    crate::quick::from_our_controls(window.label())?;
    if percent.is_none() && muted.is_none() {
        return Err("Nothing to change.".into());
    }
    os::set(id.as_deref(), percent, muted)?;
    let now = os::state();
    let _ = app.emit("sound", &now);
    Ok(now)
}

/// Looks each second and tells the windows when the sound has changed, whoever changed it.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    let _ = std::thread::Builder::new().name("sound".into()).spawn(move || {
        let mut last = Sound::default();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let now = os::state();
            if now != last {
                let _ = app.emit("sound", &now);
                last = now;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(id: &str, percent: u8, muted: bool, active: bool) -> Stream {
        Stream { id: id.into(), percent, muted, active }
    }

    #[test]
    fn a_volume_is_a_whole_percent_within_bounds() {
        assert_eq!([percent(0.0), percent(0.004), percent(0.005), percent(0.5), percent(1.0), percent(1.7), percent(-1.0)], [0, 0, 1, 50, 100, 100, 0]);
    }

    #[test]
    fn an_app_with_several_streams_is_one_line() {
        let all = by_app(vec![s(r"c:\apps\firefox.exe", 40, true, false), s(r"c:\apps\firefox.exe", 80, false, true), s(r"c:\apps\vlc.exe", 100, true, false)]);
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].name.as_str(), all[0].percent, all[0].muted, all[0].active), ("Firefox", 80, false, true));
        assert_eq!((all[1].name.as_str(), all[1].muted, all[1].active), ("VLC", true, false));
    }

    #[test]
    fn the_order_does_not_follow_who_plays() {
        let ids = |v: Vec<Stream>| by_app(v).into_iter().map(|a| a.name).collect::<Vec<_>>();
        let quiet = ids(vec![s(r"c:\b\zed.exe", 50, false, false), s(SYSTEM, 50, false, false), s(r"c:\a\Alpha.exe", 50, false, false)]);
        let loud = ids(vec![s(r"c:\b\zed.exe", 50, false, true), s(r"c:\a\Alpha.exe", 50, false, false), s(SYSTEM, 50, false, false)]);
        assert_eq!(quiet, ["System sounds", "Alpha", "Zed"]);
        assert_eq!(quiet, loud);
    }

    /// By hand: `cargo test --lib sound -- --ignored --nocapture`. Changes nothing.
    #[test]
    #[ignore]
    fn shows_the_sound_here() {
        println!("{:#?}", os::state());
    }

    /// By hand as well. Sets every volume and mute to what it already is, so nothing is heard
    /// to change, and looks that Windows took each and that nothing moved.
    #[test]
    #[ignore]
    fn sets_each_volume_to_what_it_is() {
        let before = os::state();
        let main = before.main.clone().expect("something that plays sound");
        os::set(None, Some(main.percent), Some(main.muted)).unwrap();
        for a in &before.apps {
            os::set(Some(&a.id), Some(a.percent), Some(a.muted)).unwrap();
        }
        assert!(os::set(Some(r"c:\no\such\app.exe"), Some(50), None).is_err());
        let after = os::state();
        assert_eq!(before.main, after.main);
        assert_eq!(before.apps.iter().map(|a| (&a.id, a.percent, a.muted)).collect::<Vec<_>>(), after.apps.iter().map(|a| (&a.id, a.percent, a.muted)).collect::<Vec<_>>());
    }
}
