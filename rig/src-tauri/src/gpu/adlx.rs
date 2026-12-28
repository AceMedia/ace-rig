//! AMD cards, through ADLX: the control library AMD documents and ships with its driver.
//!
//! These bindings are written from the published interface definitions of the ADLX SDK 2.0
//! (github.com/GPUOpen-LibrariesAndSDKs/ADLX, `SDK/Include`), whose licence is MIT and so
//! fits this program's GPL-3.0-or-later. No SDK source is included. Its notice:
//! "MIT License. Copyright Advanced Micro Devices, Inc. All rights reserved."
//!
//! An ADLX object is a pointer to a table of functions, always starting Acquire, Release,
//! QueryInterface. Nearly every other function has one of a few shapes (read a flag, read a
//! number, set a number), so instead of declaring each table this names the position of each
//! function used and calls it by shape.
//!
//! Everything here belongs to the one thread that made it; `Obj` is not `Send`.

use super::{control, curve_help, Adapter, Fault, Metrics, POWER_FAN};
use crate::controls::{Control, Kind};
use serde_json::{json, Value};
use std::ffi::{c_char, c_void, CStr};
use std::ptr::{null, null_mut, NonNull};
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

type Raw = *mut c_void;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct IntRange {
    min: i32,
    max: i32,
    step: i32,
}

/// Positions in the function tables.
pub(super) mod slot {
    pub const RELEASE: usize = 1;
    pub const QUERY: usize = 2;
    // IADLXSystem has no Acquire or Release: it lives until ADLXTerminate.
    pub const SYS_GPUS: usize = 1;
    pub const SYS_DISPLAYS: usize = 3;
    pub const SYS_3D: usize = 7;
    pub const SYS_TUNING: usize = 8;
    pub const SYS_PERF: usize = 9;
    pub const LIST_SIZE: usize = 3;
    pub const LIST_AT: usize = 11;
    pub const GPU_TYPE: usize = 5;
    pub const GPU_PNP: usize = 9;
    pub const GPU_VRAM: usize = 11;
    pub const GPU_UNIQUE: usize = 18;
    pub const DISPLAYS_LIST: usize = 4;
    pub const DISPLAY_NAME: usize = 6;
    pub const DISPLAY_GPU: usize = 12;
    pub const DISPLAY_UNIQUE: usize = 13;
    pub const PERF_CURRENT: usize = 18;
    pub const PERF_FPS: usize = 20;
    pub const PERF_SUPPORT: usize = 21;
    pub const FPS_VALUE: usize = 4;
    pub const TUNE_FACTORY: usize = 4;
    pub const TUNE_RESET: usize = 5;
    pub const TUNE_HAS_AUTO: usize = 6;
    pub const TUNE_HAS_PRESET: usize = 7;
    pub const TUNE_HAS_FAN: usize = 10;
    pub const TUNE_HAS_POWER: usize = 11;
    pub const TUNE_AUTO: usize = 12;
    pub const TUNE_PRESET: usize = 13;
    pub const TUNE_FAN: usize = 16;
    pub const TUNE_POWER: usize = 17;
    /// (offered, on now) for each kind of automatic tuning.
    pub const AUTO: [(usize, usize); 3] = [(3, 6), (4, 7), (5, 8)];
    /// (offered, on now, name). Balanced (5, 10) is how a card arrives.
    pub const PRESET: [(usize, usize, &str); 4] = [(3, 8, "Power Saver"), (4, 9, "Quiet"), (6, 11, "Turbo"), (7, 12, "Rage")];
    pub const POWER_RANGE: usize = 3;
    pub const POWER_GET: usize = 4;
    pub const POWER_SET: usize = 5;
    pub const POWER_DEFAULT: usize = 10;
    pub const FAN_RANGES: usize = 3;
    pub const FAN_STATES: usize = 4;
    pub const FAN_EMPTY: usize = 5;
    pub const FAN_VALID: usize = 6;
    pub const FAN_SET: usize = 7;
    pub const FAN_ZERO_HAS: usize = 8;
    pub const FAN_ZERO_GET: usize = 9;
    pub const FAN_ZERO_SET: usize = 10;
    pub const FAN_DEFAULT: usize = 23;
    pub const FAN_ZERO_DEFAULT: usize = 27;
    pub const POINT_GET_SPEED: usize = 3;
    pub const POINT_SET_SPEED: usize = 4;
    pub const POINT_GET_TEMP: usize = 5;
    pub const POINT_SET_TEMP: usize = 6;
}

/// One setting of a Radeon feature: which object holds it and where its functions are.
pub(super) struct Feature {
    pub id: &'static str,
    label: &'static str,
    help: &'static str,
    /// Position of the function that gives the object, in the 3D or display services.
    pub object: usize,
    /// The object is shared by all cards, so it is asked for without one.
    pub shared: bool,
    pub has: usize,
    pub get: usize,
    pub set: usize,
    /// None for an on/off setting.
    pub range: Option<usize>,
    unit: &'static str,
}

const fn switch(id: &'static str, label: &'static str, help: &'static str, object: usize, set: usize) -> Feature {
    Feature { id, label, help, object, shared: false, has: 3, get: 4, set, range: None, unit: "" }
}
const fn number(id: &'static str, label: &'static str, help: &'static str, object: usize, range: usize, get: usize, set: usize, unit: &'static str) -> Feature {
    Feature { id, label, help, object, shared: false, has: 3, get, set, range: Some(range), unit }
}
const fn shared(f: Feature) -> Feature {
    Feature { shared: true, ..f }
}

/// AMD's own rules on which of these exclude each other are in the help texts: the driver
/// turns the other one off by itself.
pub(super) const GAME: [Feature; 15] = [
    switch("anti_lag", "Anti-Lag", "Cuts the delay between your input and the picture when the graphics card is the limit. Turns Chill off.", 3, 5),
    switch("chill", "Chill", "Lowers the frame rate when little is moving, for less heat and noise. Turns Anti-Lag and Boost off.", 4, 8),
    number("chill_min", "Chill: lowest frame rate", "The frame rate Chill aims for when you are still.", 4, 5, 6, 9, "fps"),
    number("chill_max", "Chill: highest frame rate", "The frame rate Chill aims for in fast action.", 4, 5, 7, 10, "fps"),
    switch("boost", "Boost", "Lowers the resolution during fast movement, in games that support it. Turns Chill off, and on some cards Super Resolution.", 5, 7),
    number("boost_resolution", "Boost: lowest resolution", "How far Boost may lower the resolution.", 5, 5, 6, 8, "%"),
    shared(switch("rsr", "Radeon Super Resolution", "Runs a full-screen game at a lower resolution and scales it up. Turns GPU scaling on. On some cards it turns off Boost, Image Sharpening and integer scaling.", 14, 5)),
    shared(number("rsr_sharpness", "Super Resolution: sharpness", "How sharp the scaled-up picture is.", 14, 6, 7, 8, "%")),
    switch("sharpening", "Image Sharpening", "Brings back detail that other effects soften. On some cards it turns off Super Resolution.", 6, 7),
    number("sharpening_amount", "Image Sharpening: amount", "How strong the sharpening is.", 6, 5, 6, 8, "%"),
    switch("enhanced_sync", "Enhanced Sync", "Reduces tearing without holding the frame rate to the screen's. Replaces VSync.", 7, 5),
    switch("frame_limit", "Frame rate limit", "Caps the frame rate of full-screen games, for less power and noise.", 9, 7),
    number("frame_limit_fps", "Frame rate limit: highest", "The most frames a second a full-screen game may draw.", 9, 5, 6, 8, "fps"),
    shared(switch("fluid_motion", "Fluid Motion Frames", "Adds made-up frames between real ones for smoother motion, with a little more input delay.", 17, 5)),
    switch("sharpen_desktop", "Sharpen the desktop", "Applies Image Sharpening to windows as well as full-screen games. Needs Image Sharpening on.", 18, 5),
];

pub(super) const DISPLAY: [Feature; 7] = [
    switch("freesync", "FreeSync", "Matches the screen's refresh rate to the frame rate, against tearing and stutter.", 9, 5),
    switch("vsr", "Virtual Super Resolution", "Offers resolutions above the screen's own and scales them down, for a finer picture at a cost in speed.", 10, 5),
    switch("gpu_scaling", "GPU scaling", "The graphics card, not the screen, stretches lower resolutions. Turning it off also turns off Super Resolution and integer scaling.", 11, 5),
    switch("integer_scaling", "Integer scaling", "Scales by whole numbers for crisp pixels in old games. Needs GPU scaling. On some cards it turns off Super Resolution.", 13, 5),
    Feature { has: 7, ..number("saturation", "Saturation", "How strong colours are.", 16, 8, 9, 10, "") },
    Feature { has: 11, ..number("brightness", "Brightness", "Brightness added by the graphics card, not the screen's own.", 16, 12, 13, 14, "") },
    Feature { has: 15, ..number("contrast", "Contrast", "Contrast added by the graphics card, not the screen's own.", 16, 16, 17, 18, "") },
];

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn check(code: i32) -> Result<(), Fault> {
    let refused = |s: &str| Err(Fault::Refused(s.into()));
    match code {
        0..=2 => Ok(()),
        4 => refused("The AMD driver did not accept that value."),
        9 => refused("The AMD driver no longer has that card or screen."),
        17 => refused("That is not active, so the AMD driver cannot change it now."),
        6 | 12 => refused("This card or driver does not offer that."),
        13 => refused("The AMD driver is still busy with another change."),
        15 => refused("The card is in use, so the AMD driver cannot change this now."),
        16 => refused("The AMD driver took too long."),
        // Terminated, not started, stale object, card gone, reset needed: start again.
        7 | 8 | 10 | 11 | 14 | 18 => Err(Fault::Gone(format!("The AMD driver restarted or is not ready (ADLX code {code})."))),
        _ => refused(&format!("The AMD driver refused (ADLX code {code}).")),
    }
}

/// A reference to an ADLX object, released when dropped.
struct Obj(NonNull<c_void>);

impl Drop for Obj {
    fn drop(&mut self) {
        // SAFETY: a live object of ours; every one starts Acquire, Release.
        unsafe {
            let f: extern "system" fn(Raw) -> i32 = func(self.raw(), slot::RELEASE);
            f(self.raw());
        }
    }
}

/// SAFETY: `this` is a live ADLX object, `at` a position its table has, and F the function's type.
unsafe fn func<F: Copy>(this: Raw, at: usize) -> F {
    let table = *(this as *const *const *const c_void);
    let f = *table.add(at);
    std::mem::transmute_copy::<*const c_void, F>(&f)
}

impl Obj {
    fn raw(&self) -> Raw {
        self.0.as_ptr()
    }

    /// Calls a function whose only argument is where to put its answer.
    fn read<T: Default>(&self, at: usize) -> Result<T, Fault> {
        let mut out = T::default();
        // SAFETY: the callers pair each position with the type its declaration has.
        let code = unsafe {
            let f: extern "system" fn(Raw, *mut T) -> i32 = func(self.raw(), at);
            f(self.raw(), &mut out)
        };
        check(code).map(|_| out)
    }
    fn flag(&self, at: usize) -> Result<bool, Fault> {
        self.read::<u8>(at).map(|v| v != 0)
    }
    fn int(&self, at: usize) -> Result<i32, Fault> {
        self.read(at)
    }
    fn text(&self, at: usize) -> Result<String, Fault> {
        let mut out: *const c_char = null();
        // SAFETY: as in `read`; the text lives as long as the object and is copied here.
        unsafe {
            let f: extern "system" fn(Raw, *mut *const c_char) -> i32 = func(self.raw(), at);
            check(f(self.raw(), &mut out))?;
            Ok(if out.is_null() { String::new() } else { CStr::from_ptr(out).to_string_lossy().trim().to_string() })
        }
    }
    fn set_flag(&self, at: usize, on: bool) -> Result<(), Fault> {
        // SAFETY: as in `read`.
        unsafe {
            let f: extern "system" fn(Raw, u8) -> i32 = func(self.raw(), at);
            check(f(self.raw(), on as u8))
        }
    }
    fn set_int(&self, at: usize, v: i32) -> Result<(), Fault> {
        // SAFETY: as in `read`.
        unsafe {
            let f: extern "system" fn(Raw, i32) -> i32 = func(self.raw(), at);
            check(f(self.raw(), v))
        }
    }
    /// Asks this object for another one.
    fn child(&self, at: usize) -> Result<Obj, Fault> {
        // SAFETY: as in `read`.
        unsafe { child_of(self.raw(), at) }
    }
    /// The same, about one card or display.
    fn child_for(&self, at: usize, of: &Obj) -> Result<Obj, Fault> {
        let mut out: Raw = null_mut();
        // SAFETY: as in `read`.
        unsafe {
            let f: extern "system" fn(Raw, Raw, *mut Raw) -> i32 = func(self.raw(), at);
            check(f(self.raw(), of.raw(), &mut out))?;
        }
        owned(out)
    }
    fn flag_for(&self, at: usize, of: &Obj) -> Result<bool, Fault> {
        let mut out = 0u8;
        // SAFETY: as in `read`.
        unsafe {
            let f: extern "system" fn(Raw, Raw, *mut u8) -> i32 = func(self.raw(), at);
            check(f(self.raw(), of.raw(), &mut out))?;
        }
        Ok(out != 0)
    }
    fn query(&self, name: &str) -> Result<Obj, Fault> {
        let name = wide(name);
        let mut out: Raw = null_mut();
        // SAFETY: QueryInterface(const wchar_t*, void**); its answer is ours to release.
        unsafe {
            let f: extern "system" fn(Raw, *const u16, *mut Raw) -> i32 = func(self.raw(), slot::QUERY);
            check(f(self.raw(), name.as_ptr(), &mut out))?;
        }
        owned(out)
    }
    fn items(&self) -> Result<Vec<Obj>, Fault> {
        // SAFETY: Size() returns the count; At(index, out) gives a reference to release.
        unsafe {
            let size: extern "system" fn(Raw) -> u32 = func(self.raw(), slot::LIST_SIZE);
            let at: extern "system" fn(Raw, u32, *mut Raw) -> i32 = func(self.raw(), slot::LIST_AT);
            (0..size(self.raw()))
                .map(|i| {
                    let mut out: Raw = null_mut();
                    check(at(self.raw(), i, &mut out))?;
                    owned(out)
                })
                .collect()
        }
    }
}

fn owned(p: Raw) -> Result<Obj, Fault> {
    NonNull::new(p).map(Obj).ok_or_else(|| Fault::Refused("The AMD driver gave no answer.".into()))
}

/// SAFETY: as `func`, for a function that only gives back an object.
unsafe fn child_of(this: Raw, at: usize) -> Result<Obj, Fault> {
    let mut out: Raw = null_mut();
    let f: extern "system" fn(Raw, *mut Raw) -> i32 = func(this, at);
    check(f(this, &mut out))?;
    owned(out)
}

/// The loaded library and its root object.
struct Library {
    module: HMODULE,
    system: Raw,
    terminate: extern "C" fn() -> i32,
}

impl Library {
    fn open() -> Result<Self, Fault> {
        if cfg!(not(target_arch = "x86_64")) {
            return Err(Fault::Refused("AMD's control library is only used on 64-bit x86 Windows.".into()));
        }
        let missing = || Fault::Refused("AMD's control library is not installed. It comes with AMD Software.".into());
        // SAFETY: the signatures are the documented ones, and System32 is the only place searched.
        unsafe {
            let module = LoadLibraryExW(wide("amdadlx64.dll").as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if module.is_null() {
                return Err(missing());
            }
            let (Some(version), Some(init), Some(end)) = (
                GetProcAddress(module, c"ADLXQueryFullVersion".as_ptr().cast()),
                GetProcAddress(module, c"ADLXInitialize".as_ptr().cast()),
                GetProcAddress(module, c"ADLXTerminate".as_ptr().cast()),
            ) else {
                FreeLibrary(module);
                return Err(missing());
            };
            let version: extern "C" fn(*mut u64) -> i32 = std::mem::transmute(version);
            let init: extern "C" fn(u64, *mut Raw) -> i32 = std::mem::transmute(init);
            let terminate: extern "C" fn() -> i32 = std::mem::transmute(end);
            let (mut v, mut system) = (0u64, null_mut());
            let done = check(version(&mut v)).and_then(|_| check(init(v, &mut system)));
            if done.is_err() || system.is_null() {
                FreeLibrary(module);
                return Err(done.err().unwrap_or_else(missing));
            }
            Ok(Library { module, system, terminate })
        }
    }
    fn child(&self, at: usize) -> Result<Obj, Fault> {
        // SAFETY: the system object lives until `drop`.
        unsafe { child_of(self.system, at) }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // A library that says objects are still out must stay loaded: unloading it under
        // them would crash. Leaking it once is the lesser harm.
        if check((self.terminate)()).is_ok() {
            // SAFETY: loaded by `open`, and nothing from it is left.
            unsafe { FreeLibrary(self.module) };
        }
    }
}

struct Card {
    obj: Obj,
    support: Option<Obj>,
    unique: i32,
    pnp: String,
    vram_mb: Option<u32>,
    /// Holds the settings that are shared by all cards.
    main: bool,
}

/// Fields drop in this order: every object before the library.
pub struct Radeon {
    cards: Vec<Card>,
    perf: Obj,
    lib: Library,
}

impl Radeon {
    pub fn open() -> Result<Self, Fault> {
        let lib = Library::open()?;
        let perf = lib.child(slot::SYS_PERF)?;
        let mut cards = Vec::new();
        for obj in lib.child(slot::SYS_GPUS)?.items()? {
            cards.push(Card {
                support: perf.child_for(slot::PERF_SUPPORT, &obj).ok(),
                unique: obj.int(slot::GPU_UNIQUE)?,
                pnp: obj.text(slot::GPU_PNP)?,
                vram_mb: obj.read::<u32>(slot::GPU_VRAM).ok().filter(|v| *v > 0),
                main: false,
                obj,
            });
        }
        // 2 is a separate card, 1 one built into the processor.
        let main = cards.iter().position(|c| c.obj.int(slot::GPU_TYPE).ok() == Some(2)).unwrap_or(0);
        if let Some(c) = cards.get_mut(main) {
            c.main = true;
        }
        Ok(Radeon { cards, perf, lib })
    }

    /// Windows' device id of each card, in the order the other functions count them.
    pub fn device_ids(&self) -> impl Iterator<Item = &str> {
        self.cards.iter().map(|c| c.pnp.as_str())
    }

    pub fn metrics(&self, card: usize) -> Result<Metrics, Fault> {
        let c = &self.cards[card];
        let mut out = Metrics { vram_total_mb: c.vram_mb.map(f64::from), ..Metrics::default() };
        let Some(s) = &c.support else { return Ok(out) };
        let m = self.perf.child_for(slot::PERF_CURRENT, &c.obj)?;
        let has = |at: usize| s.flag(at).unwrap_or(false);
        let real = |has_at: usize, at: usize| has(has_at).then(|| m.read::<f64>(at).ok()).flatten().filter(|v| v.is_finite());
        let whole = |has_at: usize, at: usize| has(has_at).then(|| m.int(at).ok()).flatten().filter(|v| *v >= 0).map(f64::from);
        // A still fan or an idle clock is a true 0. Heat, power and voltage are never 0 on a
        // running card, so there 0 means the sensor gave nothing.
        let some = |v: Option<f64>| v.filter(|v| *v > 0.0);
        out.load = real(3, 4).filter(|v| *v >= 0.0);
        out.core_mhz = whole(4, 5);
        out.mem_mhz = whole(5, 6);
        out.temp_c = some(real(6, 7));
        out.hotspot_c = some(real(7, 8));
        out.power_w = some(real(9, 10)).or_else(|| some(real(8, 9)));
        out.fan_rpm = whole(10, 11);
        out.vram_used_mb = whole(11, 12);
        out.voltage_mv = some(whole(12, 13));
        // The driver counts frames only for a game in exclusive full screen, and the call is not
        // a quick one, so it is made only while a listed game runs. Anything else is no reading.
        if crate::game::running().is_some() {
            out.fps = self.perf.child(slot::PERF_FPS).ok().and_then(|f| f.int(slot::FPS_VALUE).ok()).filter(|v| *v > 0).map(f64::from);
        }
        // Added in a later version of the interfaces.
        if let (Ok(s1), Ok(m1)) = (s.query("IADLXGPUMetricsSupport1"), m.query("IADLXGPUMetrics1")) {
            if s1.flag(25).unwrap_or(false) {
                out.mem_temp_c = some(m1.read::<f64>(15).ok());
            }
        }
        Ok(out)
    }

    /// Fills in what this card offers and a note, if one is needed.
    pub fn describe(&self, card: usize, into: &mut Adapter) -> Result<(), Fault> {
        let c = &self.cards[card];
        into.metrics = self.metrics(card)?;
        let tuning = self.lib.child(slot::SYS_TUNING)?;
        // Not knowing is not the same as knowing there is none.
        let mode = soft(self.tuning_mode(&tuning, c))?.unwrap_or_else(|| {
            Some("The AMD driver did not say whether automatic tuning or a preset is on. Changing the power limit or fan could end one for good, so those are locked.".into())
        });
        into.controls = self.tuning(&tuning, c, mode.as_deref())?;
        into.note = mode;

        for f in &GAME {
            if let Some(obj) = soft(self.game_object(f, c))?.flatten() {
                into.controls.extend(setting(&obj, f, f.id.to_string(), "Games")?);
            }
        }
        let services = self.lib.child(slot::SYS_DISPLAYS)?;
        for (id, name, display) in self.displays(&services, c)? {
            for f in &DISPLAY {
                if let Some(obj) = soft(services.child_for(f.object, &display))? {
                    into.controls.extend(setting(&obj, f, format!("display.{id}.{}", f.id), &format!("Display: {name}"))?);
                }
            }
        }
        Ok(())
    }

    fn game_object(&self, f: &Feature, c: &Card) -> Result<Option<Obj>, Fault> {
        if f.shared && !c.main {
            return Ok(None);
        }
        let mut s = self.lib.child(slot::SYS_3D)?;
        // These came in later versions of the services, which older drivers do not have.
        match f.object {
            17 => s = s.query("IADLX3DSettingsServices1")?,
            18 => s = s.query("IADLX3DSettingsServices2")?,
            _ => {}
        }
        if f.shared { s.child(f.object) } else { s.child_for(f.object, &c.obj) }.map(Some)
    }

    fn displays(&self, services: &Obj, c: &Card) -> Result<Vec<(usize, String, Obj)>, Fault> {
        let mut out = Vec::new();
        for d in services.child(slot::DISPLAYS_LIST)?.items()? {
            if d.child(slot::DISPLAY_GPU)?.int(slot::GPU_UNIQUE)? != c.unique {
                continue;
            }
            let name = d.text(slot::DISPLAY_NAME).ok().filter(|n| !n.is_empty()).unwrap_or_else(|| "Screen".into());
            out.push((d.read::<usize>(slot::DISPLAY_UNIQUE)?, name, d));
        }
        Ok(out)
    }

    /// Says when AMD Software's own tuning mode is on, which a change here would end for good.
    fn tuning_mode(&self, tuning: &Obj, c: &Card) -> Result<Option<String>, Fault> {
        let say = |what: &str| {
            Some(format!(
                "AMD Software has {what} on. Changing the power limit or fan here would end that, and Ace Rig could not put it back, so those are locked. Turn it off in AMD Software first."
            ))
        };
        // If this is refused, the two questions below still settle it.
        if soft(tuning.flag_for(slot::TUNE_FACTORY, &c.obj))? == Some(true) {
            return Ok(None);
        }
        if tuning.flag_for(slot::TUNE_HAS_AUTO, &c.obj)? {
            let auto = tuning.child_for(slot::TUNE_AUTO, &c.obj)?.query("IADLXGPUAutoTuning")?;
            for (has, on) in slot::AUTO {
                if auto.flag(has)? && auto.flag(on)? {
                    return Ok(say("automatic tuning"));
                }
            }
        }
        if tuning.flag_for(slot::TUNE_HAS_PRESET, &c.obj)? {
            let preset = tuning.child_for(slot::TUNE_PRESET, &c.obj)?.query("IADLXGPUPresetTuning")?;
            for (has, on, name) in slot::PRESET {
                if preset.flag(has)? && preset.flag(on)? {
                    return Ok(say(&format!("the {name} preset")));
                }
            }
        }
        Ok(None)
    }

    fn power(&self, tuning: &Obj, c: &Card) -> Result<Option<Obj>, Fault> {
        if !tuning.flag_for(slot::TUNE_HAS_POWER, &c.obj)? {
            return Ok(None);
        }
        tuning.child_for(slot::TUNE_POWER, &c.obj)?.query("IADLXManualPowerTuning").map(Some)
    }

    fn fan(&self, tuning: &Obj, c: &Card) -> Result<Option<Obj>, Fault> {
        if !tuning.flag_for(slot::TUNE_HAS_FAN, &c.obj)? {
            return Ok(None);
        }
        tuning.child_for(slot::TUNE_FAN, &c.obj)?.query("IADLXManualFanTuning").map(Some)
    }

    fn tuning(&self, tuning: &Obj, c: &Card, mode: Option<&str>) -> Result<Vec<Control>, Fault> {
        let mut out = Vec::new();
        if let Some(p) = soft(self.power(tuning, c))?.flatten() {
            if let Some(r) = soft(p.read::<IntRange>(slot::POWER_RANGE))? {
                let default = p.query("IADLXManualPowerTuning1").and_then(|p| p.int(slot::POWER_DEFAULT));
                out.push(Control {
                    confirm: true,
                    ..control(
                        "power_limit",
                        "Power limit",
                        "How much more or less power than standard the card may draw. Lower is cooler and quieter; higher is faster and hotter.",
                        POWER_FAN,
                        range(r, "%"),
                        soft(p.int(slot::POWER_GET))?.map(Value::from),
                        soft(default)?.map(Value::from),
                    )
                });
            }
        }
        if let Some(f) = soft(self.fan(tuning, c))?.flatten() {
            let newer = f.query("IADLXManualFanTuning1").ok();
            let mut ranges = [IntRange::default(); 2];
            // SAFETY: GetFanTuningRanges(speed, temperature).
            let code = unsafe {
                let get: extern "system" fn(Raw, *mut IntRange, *mut IntRange) -> i32 = func(f.raw(), slot::FAN_RANGES);
                let [speed, temp] = &mut ranges;
                get(f.raw(), speed, temp)
            };
            let now = soft(f.child(slot::FAN_STATES).and_then(|l| points(&l)))?;
            let normal = newer.as_ref().and_then(|n| n.child(slot::FAN_DEFAULT).and_then(|l| points(&l)).ok()).filter(|p| !p.is_empty());
            let count = now.as_ref().or(normal.as_ref()).map_or(0, Vec::len);
            if soft(check(code))?.is_some() && count > 0 {
                let [speed, temp] = ranges;
                let kind = Kind::Curve {
                    x_min: temp.min.into(),
                    x_max: temp.max.into(),
                    x_unit: "°C".into(),
                    y_min: speed.min.into(),
                    y_max: speed.max.into(),
                    y_unit: "%".into(),
                    points: count,
                };
                out.push(Control {
                    confirm: true,
                    ..control("fan_curve", "Fan curve", &curve_help(), POWER_FAN, kind, now.map(|p| json!(p)), normal.map(|p| json!(p)))
                });
            }
            if soft(f.flag(slot::FAN_ZERO_HAS))? == Some(true) {
                out.push(Control {
                    confirm: true,
                    ..control(
                        "zero_rpm",
                        "Stop the fans when cool",
                        "The fans stand still under light load and start again as the card warms up.",
                        POWER_FAN,
                        Kind::Toggle,
                        soft(f.flag(slot::FAN_ZERO_GET))?.map(Value::from),
                        newer.and_then(|n| n.flag(slot::FAN_ZERO_DEFAULT).ok()).map(Value::from),
                    )
                });
            }
        }
        if let Some(why) = mode {
            out.iter_mut().for_each(|c| c.locked = Some(why.into()));
        }
        Ok(out)
    }

    /// Changes one setting. `value` has already been checked against the control.
    pub fn write(&self, card: usize, id: &str, value: &Value) -> Result<(), Fault> {
        // The tests run on the owner's own PC: they may read the card, never change it.
        if cfg!(test) {
            return Err(Fault::Refused("Changes are off in tests.".into()));
        }
        let c = &self.cards[card];
        let none = || Fault::Refused("This card or driver does not offer that.".into());
        let wrong = || Fault::Refused("That value does not fit this setting.".into());
        let whole = |v: &Value| v.as_f64().map(|v| v.round() as i32).ok_or_else(wrong);
        if matches!(id, "power_limit" | "fan_curve" | "zero_rpm") {
            let tuning = self.lib.child(slot::SYS_TUNING)?;
            if id == "power_limit" {
                return self.power(&tuning, c)?.ok_or_else(none)?.set_int(slot::POWER_SET, whole(value)?);
            }
            let fan = self.fan(&tuning, c)?.ok_or_else(none)?;
            return match id {
                "zero_rpm" => fan.set_flag(slot::FAN_ZERO_SET, value.as_bool().ok_or_else(wrong)?),
                _ => set_curve(&fan, &serde_json::from_value::<Vec<[f64; 2]>>(value.clone()).map_err(|_| wrong())?),
            };
        }
        let (f, obj) = if let Some((display, name)) = id.strip_prefix("display.").and_then(|r| r.split_once('.')) {
            let f = DISPLAY.iter().find(|f| f.id == name).ok_or_else(none)?;
            let services = self.lib.child(slot::SYS_DISPLAYS)?;
            let (_, _, d) = self.displays(&services, c)?.into_iter().find(|(id, ..)| id.to_string() == display).ok_or_else(none)?;
            (f, services.child_for(f.object, &d)?)
        } else {
            let f = GAME.iter().find(|f| f.id == id).ok_or_else(none)?;
            (f, self.game_object(f, c)?.ok_or_else(none)?)
        };
        match f.range {
            None => obj.set_flag(f.set, value.as_bool().ok_or_else(wrong)?),
            Some(_) => obj.set_int(f.set, whole(value)?),
        }
    }

    /// The driver's own reset of everything under tuning, clocks and voltage included.
    pub fn reset(&self, card: usize) -> Result<(), Fault> {
        if cfg!(test) {
            return Err(Fault::Refused("Changes are off in tests.".into()));
        }
        let tuning = self.lib.child(slot::SYS_TUNING)?;
        // SAFETY: ResetToFactory(IADLXGPU*).
        unsafe {
            let f: extern "system" fn(Raw, Raw) -> i32 = func(tuning.raw(), slot::TUNE_RESET);
            check(f(tuning.raw(), self.cards[card].obj.raw()))
        }
    }
}

/// Something this card does not offer, or would not say, is None. A driver that has gone
/// away is still an error, so the caller starts again.
fn soft<T>(r: Result<T, Fault>) -> Result<Option<T>, Fault> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(Fault::Refused(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

fn range(r: IntRange, unit: &str) -> Kind {
    Kind::Range { min: r.min.into(), max: r.max.into(), step: r.step.max(1).into(), unit: unit.into() }
}

/// ADLX tells no defaults for these, so none is claimed.
fn setting(obj: &Obj, f: &Feature, id: String, group: &str) -> Result<Option<Control>, Fault> {
    if soft(obj.flag(f.has))? != Some(true) {
        return Ok(None);
    }
    let (kind, value) = match f.range {
        None => (Kind::Toggle, soft(obj.flag(f.get))?.map(Value::from)),
        Some(at) => {
            let Some(r) = soft(obj.read::<IntRange>(at))? else { return Ok(None) };
            (range(r, f.unit), soft(obj.int(f.get))?.map(Value::from))
        }
    };
    Ok(Some(control(&id, f.label, f.help, group, kind, value, None)))
}

fn points(list: &Obj) -> Result<Vec<[f64; 2]>, Fault> {
    list.items()?.iter().map(|p| Ok([p.int(slot::POINT_GET_TEMP)?.into(), p.int(slot::POINT_GET_SPEED)?.into()])).collect()
}

fn set_curve(fan: &Obj, curve: &[[f64; 2]]) -> Result<(), Fault> {
    // A blank list from the driver, filled in here; nothing changes until it is handed back.
    let list = fan.child(slot::FAN_EMPTY)?;
    let blanks = list.items()?;
    if blanks.len() != curve.len() {
        return Err(Fault::Refused(format!("The AMD driver wants {} points in the fan curve.", blanks.len())));
    }
    for (p, [temp, speed]) in blanks.iter().zip(curve) {
        p.set_int(slot::POINT_SET_TEMP, temp.round() as i32)?;
        p.set_int(slot::POINT_SET_SPEED, speed.round() as i32)?;
    }
    let mut bad = -1i32;
    // SAFETY: IsValidFanTuningStates(list, int*) and SetFanTuningStates(list).
    unsafe {
        let valid: extern "system" fn(Raw, Raw, *mut i32) -> i32 = func(fan.raw(), slot::FAN_VALID);
        let code = valid(fan.raw(), list.raw(), &mut bad);
        if bad >= 0 {
            return Err(Fault::Refused(format!("The AMD driver does not accept point {} of the fan curve.", bad + 1)));
        }
        check(code)?;
        let set: extern "system" fn(Raw, Raw) -> i32 = func(fan.raw(), slot::FAN_SET);
        check(set(fan.raw(), list.raw()))
    }
}
