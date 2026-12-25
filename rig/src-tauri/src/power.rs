//! Windows' power mode (best power efficiency, balanced, best performance) and power plans.
//!
//! Both are the signed-in user's own choice and need no administrator rights. Windows only uses
//! its power mode with a plan of the balanced kind, so with another plan in force the mode is
//! shown as not available rather than changed without effect.

use crate::win::{self, PowerPlan};
use serde::Serialize;

pub const BALANCED_PLAN: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
/// The power modes: what we call them and what Windows does.
pub const MODES: [(&str, &str); 3] = [
    ("efficiency", "961cc777-2547-4f9d-8174-7d86181b8a7a"),
    ("balanced", "00000000-0000-0000-0000-000000000000"),
    ("performance", "ded574b5-45a0-4f42-8737-46345c09c238"),
];

/// The kind a plan is of, as Windows records it.
#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Saver,
    Performance,
    Balanced,
    Unknown,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PowerState {
    pub plans: Vec<PowerPlan>,
    pub kind: Kind,
    /// The mode the user chose for the power source in use: one of `MODES`, or the raw name of
    /// one that is not ours. None where Windows does not say.
    pub mode: Option<String>,
    /// The mode Windows is really working in, which battery saver or heat can change.
    pub working: Option<String>,
    /// Why the mode cannot be chosen now.
    pub mode_off: Option<String>,
    /// Why the plan cannot be chosen now.
    pub plan_off: Option<String>,
    pub battery: bool,
}

pub fn mode_name(guid: &str) -> String {
    MODES.iter().find(|m| m.1 == guid).map_or(guid, |m| m.0).to_string()
}

pub fn mode_guid(name: &str) -> Option<&str> {
    MODES.iter().find(|m| m.0 == name).map(|m| m.1).or_else(|| win::is_guid(name).then_some(name))
}

/// Why the power mode cannot be used with a plan of this kind.
pub fn mode_blocked(kind: Kind, plan: &str) -> Option<String> {
    match kind {
        Kind::Saver | Kind::Performance => Some(format!("Windows uses its power mode only with a balanced plan. The plan in force is {plan}.")),
        Kind::Balanced | Kind::Unknown => None,
    }
}

/// What a gaming mode asks of the power settings: (what to change, to what) in order, or why
/// nothing can be done.
pub fn steps(want: &str, s: &PowerState) -> Result<Vec<(String, String)>, String> {
    let mode = |plan: Option<&str>| {
        let mut v: Vec<(String, String)> = plan.map(|p| ("plan".to_string(), p.to_string())).into_iter().collect();
        v.extend(["mode@ac", "mode@dc"].map(|i| (i.to_string(), want.to_string())));
        v
    };
    if mode_guid(want).is_none() {
        return Err(format!("unknown power mode: {want}"));
    }
    if s.mode.is_some() && s.mode_off.is_none() {
        return Ok(mode(None));
    }
    // A plan made for performance is already as fast as Windows goes.
    if (want, s.kind) == ("performance", Kind::Performance) || (want, s.kind) == ("efficiency", Kind::Saver) {
        return Ok(Vec::new());
    }
    if let Some(why) = &s.plan_off {
        return Err(why.clone());
    }
    // Only a mode that exists is worth a change of plan.
    if s.mode.is_some() && s.plans.iter().any(|p| p.guid == BALANCED_PLAN) {
        return Ok(mode(Some(BALANCED_PLAN)));
    }
    Err(s.mode_off.clone().unwrap_or_else(|| "This Windows has no power mode to change.".into()))
}

pub fn state() -> PowerState {
    let plans = win::power_plans().unwrap_or_default();
    let name = plans.iter().find(|p| p.active).map(|p| p.name.clone()).unwrap_or_else(|| "another one".into());
    let kind = os::kind();
    let mode = os::mode(os::battery()).ok().map(|g| mode_name(&g));
    PowerState {
        mode_off: match &mode {
            None => Some("This Windows does not offer a power mode.".into()),
            Some(_) => os::denied().or_else(|| mode_blocked(kind, &name)),
        },
        working: os::working().map(|g| mode_name(&g)),
        plan_off: os::denied(),
        battery: os::battery(),
        kind,
        mode,
        plans,
    }
}

/// The plan in force, asked of Windows directly.
pub fn plan() -> Option<String> {
    os::plan()
}

/// The chosen mode for one power source, or why it cannot be told now.
pub fn read_mode(battery: bool) -> Result<String, String> {
    os::mode(battery).map(|g| mode_name(&g))
}

/// Chooses the mode for one power source and checks that Windows took it.
pub fn set_mode(name: &str, battery: bool) -> Result<(), String> {
    let guid = mode_guid(name).ok_or_else(|| format!("unknown power mode: {name}"))?;
    if let Some(why) = os::denied() {
        return Err(why);
    }
    os::set_mode(guid, battery)?;
    match os::mode(battery)? {
        now if now == guid => Ok(()),
        _ => Err("Windows kept its power mode as it was.".into()),
    }
}

pub fn set_plan(guid: &str) -> Result<(), String> {
    if let Some(why) = os::denied() {
        return Err(why);
    }
    win::set_power_plan(guid)?;
    match plan() {
        Some(now) if now == guid.to_lowercase() => Ok(()),
        _ => Err("Windows kept the power plan as it was.".into()),
    }
}

#[cfg(windows)]
mod os {
    use super::Kind;
    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{LocalFree, ERROR_SUCCESS};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, PowerGetActiveScheme, PowerReadACValueIndex, PowerSettingAccessCheck, ACCESS_ACTIVE_SCHEME, SYSTEM_POWER_STATUS};

    const NO_SUBGROUP: GUID = GUID::from_u128(0xfea3413e_7e05_4911_9a71_700331f1c294);
    const PERSONALITY: GUID = GUID::from_u128(0x245d8541_3943_4422_b025_13a784f679b7);

    pub fn text(g: &GUID) -> String {
        let d = g.data4;
        format!("{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}", g.data1, g.data2, g.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7])
    }

    pub fn parse(s: &str) -> Option<GUID> {
        if !crate::win::is_guid(s) {
            return None;
        }
        u128::from_str_radix(&s.replace('-', ""), 16).ok().map(GUID::from_u128)
    }

    /// A function of powrprof.dll that older versions of Windows do not have.
    fn find(name: &[u8]) -> Option<unsafe extern "system" fn() -> isize> {
        let dll: Vec<u16> = "powrprof.dll\0".encode_utf16().collect();
        debug_assert_eq!(name.last(), Some(&0));
        unsafe {
            let h = LoadLibraryExW(dll.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if h.is_null() {
                None
            } else {
                GetProcAddress(h, name.as_ptr())
            }
        }
    }

    fn get(name: &[u8]) -> Option<String> {
        let f = find(name)?;
        let mut g = GUID::from_u128(0);
        // Every getter here takes a place for one GUID and answers with an error number.
        let f: unsafe extern "system" fn(*mut GUID) -> u32 = unsafe { std::mem::transmute(f) };
        (unsafe { f(&mut g) } == ERROR_SUCCESS).then(|| text(&g))
    }

    pub fn battery() -> bool {
        let mut s: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
        unsafe { GetSystemPowerStatus(&mut s) != 0 && s.ACLineStatus == 0 }
    }

    const LATER: &str = "This Windows tells its power mode only for the power source in use, so this waits until the PC is on that one again.";

    pub fn mode(on_battery: bool) -> Result<String, String> {
        let exact: &[u8] = if on_battery { b"PowerGetUserConfiguredDCPowerMode\0" } else { b"PowerGetUserConfiguredACPowerMode\0" };
        if let Some(g) = get(exact) {
            return Ok(g);
        }
        if on_battery != battery() {
            return Err(LATER.into());
        }
        get(b"PowerGetActualOverlayScheme\0").ok_or_else(|| "This Windows does not offer a power mode.".into())
    }

    pub fn working() -> Option<String> {
        get(b"PowerGetEffectiveOverlayScheme\0")
    }

    pub fn set_mode(guid: &str, on_battery: bool) -> Result<(), String> {
        let g = parse(guid).ok_or("that is not a power mode")?;
        let exact: &[u8] = if on_battery { b"PowerSetUserConfiguredDCPowerMode\0" } else { b"PowerSetUserConfiguredACPowerMode\0" };
        let code = if let Some(f) = find(exact) {
            let f: unsafe extern "system" fn(*const GUID) -> u32 = unsafe { std::mem::transmute(f) };
            unsafe { f(&g) }
        } else if on_battery != battery() {
            return Err(LATER.into());
        } else {
            let f = find(b"PowerSetActiveOverlayScheme\0").ok_or("This Windows does not offer a power mode.")?;
            let f: unsafe extern "system" fn(GUID) -> u32 = unsafe { std::mem::transmute(f) };
            unsafe { f(g) }
        };
        if code == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("Windows did not change the power mode (error {code})."))
        }
    }

    fn active() -> Option<GUID> {
        let mut p: *mut GUID = std::ptr::null_mut();
        if unsafe { PowerGetActiveScheme(std::ptr::null_mut(), &mut p) } != ERROR_SUCCESS || p.is_null() {
            return None;
        }
        let g = unsafe { *p };
        unsafe { LocalFree(p as *mut _) };
        Some(g)
    }

    pub fn plan() -> Option<String> {
        active().map(|g| text(&g))
    }

    pub fn kind() -> Kind {
        let Some(g) = active() else { return Kind::Unknown };
        let mut v = u32::MAX;
        match unsafe { PowerReadACValueIndex(std::ptr::null_mut(), &g, &NO_SUBGROUP, &PERSONALITY, &mut v) } {
            ERROR_SUCCESS => match v {
                0 => Kind::Saver,
                1 => Kind::Performance,
                2 => Kind::Balanced,
                _ => Kind::Unknown,
            },
            _ => Kind::Unknown,
        }
    }

    /// Why this user may not choose, when a policy or missing rights forbid it.
    pub fn denied() -> Option<String> {
        match unsafe { PowerSettingAccessCheck(ACCESS_ACTIVE_SCHEME, std::ptr::null()) } {
            ERROR_SUCCESS => None,
            5 => Some("Changing this needs administrator rights on this PC.".into()),
            _ => Some("Your organisation or a policy on this PC decides the power settings.".into()),
        }
    }
}

#[cfg(not(windows))]
mod os {
    use super::Kind;
    const NO: &str = "Only Windows has these power settings.";
    pub fn battery() -> bool {
        false
    }
    pub fn mode(_battery: bool) -> Result<String, String> {
        Err(NO.into())
    }
    pub fn working() -> Option<String> {
        None
    }
    pub fn set_mode(_guid: &str, _battery: bool) -> Result<(), String> {
        Err(NO.into())
    }
    pub fn plan() -> Option<String> {
        None
    }
    pub fn kind() -> Kind {
        Kind::Unknown
    }
    pub fn denied() -> Option<String> {
        Some(NO.into())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn sample(kind: Kind) -> PowerState {
        let plan = |guid: &str, name: &str, active| PowerPlan { guid: guid.into(), name: name.into(), active };
        PowerState {
            plans: vec![plan(BALANCED_PLAN, "Balanced", kind == Kind::Balanced), plan("8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c", "High performance", kind == Kind::Performance)],
            kind,
            mode: Some("balanced".into()),
            working: Some("balanced".into()),
            mode_off: mode_blocked(kind, "High performance"),
            plan_off: None,
            battery: false,
        }
    }

    fn step(v: &[(&str, &str)]) -> Result<Vec<(String, String)>, String> {
        Ok(v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect())
    }

    #[test]
    fn a_balanced_plan_only_needs_the_mode() {
        assert_eq!(steps("performance", &sample(Kind::Balanced)), step(&[("mode@ac", "performance"), ("mode@dc", "performance")]));
    }

    #[test]
    fn a_performance_plan_is_fast_enough_and_gives_way_to_be_quiet() {
        let s = sample(Kind::Performance);
        assert_eq!(steps("performance", &s), step(&[]));
        assert_eq!(steps("efficiency", &s), step(&[("plan", BALANCED_PLAN), ("mode@ac", "efficiency"), ("mode@dc", "efficiency")]));
    }

    #[test]
    fn it_says_why_when_nothing_can_be_done() {
        let mut s = sample(Kind::Performance);
        s.plan_off = Some("needs administrator rights".into());
        assert_eq!(steps("efficiency", &s), Err("needs administrator rights".into()));
        s.plan_off = None;
        s.plans.remove(0);
        assert!(steps("efficiency", &s).unwrap_err().contains("only with a balanced plan"));
        s = PowerState { mode: None, mode_off: None, ..sample(Kind::Balanced) };
        assert!(steps("performance", &s).is_err());
        assert!(steps("turbo", &sample(Kind::Balanced)).is_err());
    }

    #[test]
    fn names_and_guids() {
        for (name, guid) in MODES {
            assert_eq!((mode_name(guid).as_str(), mode_guid(name)), (name, Some(guid)));
        }
        let own = "11111111-2222-3333-4444-555555555555";
        assert_eq!((mode_name(own).as_str(), mode_guid(own)), (own, Some(own)));
        assert_eq!(mode_guid("fast; calc"), None);
    }

    /// Reads only. What is in force here is a plan that powercfg lists as active.
    #[cfg(windows)]
    #[test]
    fn windows_says_the_same_both_ways() {
        let s = state();
        assert_eq!(s.plans.iter().find(|p| p.active).map(|p| p.guid.clone()), plan());
        assert_eq!(os::text(&os::parse(BALANCED_PLAN).unwrap()), BALANCED_PLAN);
        eprintln!("power here: {:?} mode {:?} working {:?} ac {:?} dc {:?} {:?}", s.kind, s.mode, s.working, read_mode(false), read_mode(true), s.mode_off);
    }
}
