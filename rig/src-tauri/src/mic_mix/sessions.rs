//! The volumes of the other programs, as Windows' mixer has them. All of it is used on one
//! thread, the one of `duck`.

use super::duck::{Found, Sessions};
use std::collections::HashMap;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use windows::core::{Interface, HSTRING, PWSTR};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

type Win<T> = windows::core::Result<T>;

#[derive(Default)]
pub struct Mixer {
    output: Option<String>,
    /// Kept while a stream is there, so that its volume can be put back without a search.
    volumes: HashMap<String, ISimpleAudioVolume>,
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

/// Ace Rig itself, or something it started: its pages make their sounds in a process of their
/// own.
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
        match all.process(p).and_then(|p| p.parent()) {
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
                if *self.ours.entry(key.clone()).or_insert_with(|| !system && c.GetProcessId().map_or(true, is_ours)) {
                    continue;
                }
                if !self.volumes.contains_key(&key) {
                    let Ok(v) = c.cast::<ISimpleAudioVolume>() else { continue };
                    self.volumes.insert(key.clone(), v);
                }
                out.push(Found { key, id, sounding: state == AudioSessionStateActive });
            }
        }
        Ok(())
    }
}

impl Sessions for Mixer {
    fn aim(&mut self, output: Option<&str>) {
        self.output = output.map(Into::into);
    }

    fn look(&mut self) -> Option<Vec<Found>> {
        let mut out = Vec::new();
        unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            match self.output.clone() {
                Some(id) => {
                    let d = all.GetDevice(&HSTRING::from(id)).ok()?;
                    self.on(&d, &mut out).ok()?;
                }
                None => {
                    let every = all.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE).ok()?;
                    for i in 0..every.GetCount().ok()? {
                        if let Ok(d) = every.Item(i) {
                            // One that will not answer does not hide the others.
                            let _ = self.on(&d, &mut out);
                        }
                    }
                }
            }
        }
        self.volumes.retain(|k, _| out.iter().any(|f| f.key == *k));
        self.ours.retain(|k, ours| *ours || out.iter().any(|f| f.key == *k));
        Some(out)
    }

    fn get(&self, key: &str) -> Option<f32> {
        unsafe { self.volumes.get(key)?.GetMasterVolume().ok() }
    }

    fn set(&self, key: &str, to: f32) -> bool {
        self.volumes.get(key).is_some_and(|v| unsafe { v.SetMasterVolume(to, std::ptr::null()) }.is_ok())
    }
}
