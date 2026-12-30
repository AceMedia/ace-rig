//! The volumes of the other programs, as Windows' mixer has them. All of it is used on one
//! thread, the one of `duck`.

use super::duck::{Found, Sessions};
use std::collections::{HashMap, HashSet};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use windows::core::{Interface, HSTRING, PWSTR};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

type Win<T> = windows::core::Result<T>;

#[derive(Default)]
pub struct Mixer {
    output: String,
    /// Kept while a stream is there, so that its volume can be put back without a search.
    volumes: HashMap<String, (IAudioSessionControl2, ISimpleAudioVolume)>,
    /// Only ever read: how loud that output is set, which is part of how loud the room gets.
    main: Option<IAudioEndpointVolume>,
    /// The others on the output that is meant, to hear how loud they are.
    meters: HashMap<String, IAudioMeterInformation>,
    /// Whether a stream is Ace Rig's own, asked once for each.
    ours: HashMap<String, bool>,
}

fn taken(p: Win<PWSTR>) -> Win<String> {
    let p = p?;
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        Ok(s)
    }
}

/// Ace Rig itself, or its pages, which make their sounds in processes of WebView2. Any other
/// program that was started from the dock or the dashboard is not.
fn is_ours(pid: u32) -> bool {
    let me = std::process::id();
    let mut at = pid;
    let mut all = System::new();
    for _ in 0..6 {
        if at == me {
            return true;
        }
        if at == 0 {
            return false;
        }
        let p = Pid::from_u32(at);
        all.refresh_processes_specifics(ProcessesToUpdate::Some(&[p]), false, ProcessRefreshKind::nothing());
        match all.process(p).filter(|p| p.name().eq_ignore_ascii_case("msedgewebview2.exe")).and_then(|p| p.parent()) {
            Some(up) => at = up.as_u32(),
            None => return false,
        }
    }
    false
}

impl Mixer {
    fn on(&mut self, d: &IMMDevice, out: &mut Vec<Found>) -> Win<()> {
        unsafe {
            let all = d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)?.GetSessionEnumerator()?;
            for i in 0..all.GetCount()? {
                let Ok(c) = all.GetSession(i).and_then(|c| c.cast::<IAudioSessionControl2>()) else { continue };
                let state = c.GetState().unwrap_or(AudioSessionStateExpired);
                let (Ok(key), Ok(id)) = (taken(c.GetSessionInstanceIdentifier()), taken(c.GetSessionIdentifier())) else { continue };
                if state == AudioSessionStateExpired || key.is_empty() || id.is_empty() {
                    continue;
                }
                // Windows' own sounds have no process of theirs.
                let system = c.IsSystemSoundsSession().0 == 0;
                let ours = *self.ours.entry(key.clone()).or_insert_with(|| !system && c.GetProcessId().map_or(true, is_ours));
                // One that ended leaves what was kept of it deaf, even if it began again under
                // the same name.
                let ended = self.volumes.get(&key).map(|(c, _)| c.GetState().map_or(true, |s| s == AudioSessionStateExpired));
                if ended != Some(false) {
                    let Ok(v) = c.cast::<ISimpleAudioVolume>() else { continue };
                    self.volumes.insert(key.clone(), (c.clone(), v));
                    self.meters.remove(&key);
                }
                if !ours && !self.meters.contains_key(&key) {
                    if let Ok(m) = c.cast::<IAudioMeterInformation>() {
                        self.meters.insert(key.clone(), m);
                    }
                }
                out.push(Found { key, id, sounding: state == AudioSessionStateActive, ours, again: ended == Some(true) });
            }
        }
        Ok(())
    }
}

impl Sessions for Mixer {
    fn aim(&mut self, output: &str) {
        self.output = output.into();
        self.meters.clear();
        self.main = None;
    }

    fn look(&mut self, everywhere: bool) -> Option<Vec<Found>> {
        let mut out = Vec::new();
        unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            if everywhere {
                let every = all.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE).ok()?;
                let heard: HashSet<String> = self.meters.keys().cloned().collect();
                for i in 0..every.GetCount().ok()? {
                    if let Ok(d) = every.Item(i) {
                        // One that will not answer does not hide the others.
                        let _ = self.on(&d, &mut out);
                    }
                }
                self.meters.retain(|k, _| heard.contains(k));
                let there: HashSet<&String> = out.iter().map(|f| &f.key).chain(&heard).collect();
                self.volumes.retain(|k, _| there.contains(k));
                return Some(out);
            }
            let d = all.GetDevice(&HSTRING::from(&self.output)).ok()?;
            self.on(&d, &mut out).ok()?;
            if self.main.is_none() {
                self.main = d.Activate(CLSCTX_ALL, None).ok();
            }
        }
        let there: HashSet<&String> = out.iter().map(|f| &f.key).collect();
        self.volumes.retain(|k, _| there.contains(k));
        self.meters.retain(|k, _| there.contains(k));
        self.ours.retain(|k, _| there.contains(k));
        Some(out)
    }

    fn get(&self, key: &str) -> Option<f32> {
        unsafe { self.volumes.get(key)?.1.GetMasterVolume().ok() }
    }

    fn set(&self, key: &str, to: f32) -> bool {
        self.volumes.get(key).is_some_and(|(_, v)| unsafe { v.SetMasterVolume(to, std::ptr::null()) }.is_ok())
    }

    fn peak(&self) -> Option<f32> {
        let all: Vec<f32> = self.meters.values().filter_map(|m| unsafe { m.GetPeakValue() }.ok()).collect();
        let main = self.main.as_ref().map_or(1.0, |m| unsafe {
            let muted = m.GetMute().is_ok_and(|m| m.as_bool());
            if muted { 0.0 } else { m.GetMasterVolumeLevel().map_or(1.0, super::dsp::from_db) }
        });
        // Nobody there is silence. Nobody who answers is not.
        (self.meters.is_empty() || !all.is_empty()).then(|| all.into_iter().fold(0.0, f32::max) * main)
    }
}
