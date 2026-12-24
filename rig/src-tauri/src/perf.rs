//! Processor time of the WSL virtual machine.
//!
//! The VM shows up as the protected process "vmmemWSL" (older builds: "vmmem"), whose CPU time
//! cannot be read through a process handle, so this asks the Windows performance counters.

#[cfg(windows)]
mod imp {
    use std::iter::once;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::System::Performance::{
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhGetFormattedCounterValue, PdhOpenQueryW, PDH_FMT_COUNTERVALUE,
        PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    };
    #[allow(non_camel_case_types)]
    type PDH_HQUERY = isize;
    #[allow(non_camel_case_types)]
    type PDH_HCOUNTER = isize;
    const PDH_FMT_NOCAP100: u32 = 0x0000_8000;

    pub struct VmCpu {
        query: PDH_HQUERY,
        counters: Vec<PDH_HCOUNTER>,
    }

    impl VmCpu {
        pub fn new() -> Option<Self> {
            unsafe {
                let mut query: PDH_HQUERY = std::mem::zeroed();
                if PdhOpenQueryW(null(), 0, &mut query) != 0 {
                    return None;
                }
                let mut counters = Vec::new();
                for name in ["vmmemWSL", "vmmem"] {
                    let path: Vec<u16> = format!("\\Process({name})\\% Processor Time").encode_utf16().chain(once(0)).collect();
                    let mut c: PDH_HCOUNTER = std::mem::zeroed();
                    if PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut c) == 0 {
                        counters.push(c);
                    }
                }
                if counters.is_empty() {
                    PdhCloseQuery(query);
                    return None;
                }
                PdhCollectQueryData(query);
                Some(VmCpu { query, counters })
            }
        }

        /// Percent of one logical processor since the last call (16 busy threads = 1600).
        pub fn sample(&self) -> Option<f32> {
            unsafe {
                if PdhCollectQueryData(self.query) != 0 {
                    return None;
                }
                let mut total = 0.0f64;
                let mut any = false;
                for c in &self.counters {
                    let mut v: PDH_FMT_COUNTERVALUE = std::mem::zeroed();
                    if PdhGetFormattedCounterValue(*c, PDH_FMT_DOUBLE | PDH_FMT_NOCAP100, null_mut(), &mut v) == 0 && v.CStatus == 0 {
                        total += v.Anonymous.doubleValue;
                        any = true;
                    }
                }
                any.then_some(total as f32)
            }
        }
    }

    impl Drop for VmCpu {
        fn drop(&mut self) {
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }
    const PDH_MORE_DATA: u32 = 0x8000_07D2;

    /// Graphics card load and dedicated memory in use, for any vendor, from the counters
    /// Task Manager uses. No driver and no admin.
    pub struct Gpu {
        query: PDH_HQUERY,
        usage: PDH_HCOUNTER,
        memory: PDH_HCOUNTER,
    }

    unsafe fn items(counter: PDH_HCOUNTER) -> Vec<(String, f64)> {
        let (mut size, mut count) = (0u32, 0u32);
        let r = PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, null_mut());
        if r as u32 != PDH_MORE_DATA || size == 0 {
            return Vec::new();
        }
        let mut buf = vec![0u64; size as usize / 8 + 2];
        if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W) != 0 {
            return Vec::new();
        }
        let list = std::slice::from_raw_parts(buf.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W, count as usize);
        list.iter()
            .filter(|i| i.FmtValue.CStatus == 0 && !i.szName.is_null())
            .map(|i| {
                let mut len = 0;
                while *i.szName.add(len) != 0 {
                    len += 1;
                }
                (String::from_utf16_lossy(std::slice::from_raw_parts(i.szName, len)), i.FmtValue.Anonymous.doubleValue)
            })
            .collect()
    }

    impl Gpu {
        pub fn new() -> Option<Self> {
            unsafe {
                let mut query: PDH_HQUERY = std::mem::zeroed();
                if PdhOpenQueryW(null(), 0, &mut query) != 0 {
                    return None;
                }
                let add = |path: &str| {
                    let wide: Vec<u16> = path.encode_utf16().chain(once(0)).collect();
                    let mut c: PDH_HCOUNTER = std::mem::zeroed();
                    (PdhAddEnglishCounterW(query, wide.as_ptr(), 0, &mut c) == 0).then_some(c)
                };
                match (add("\\GPU Engine(*)\\Utilization Percentage"), add("\\GPU Adapter Memory(*)\\Dedicated Usage")) {
                    (Some(usage), Some(memory)) => {
                        PdhCollectQueryData(query);
                        Some(Gpu { query, usage, memory })
                    }
                    _ => {
                        PdhCloseQuery(query);
                        None
                    }
                }
            }
        }

        /// (busiest 3D engine as 0..1, dedicated memory in use in bytes) since the last call.
        pub fn sample(&self) -> Option<(f32, u64)> {
            unsafe {
                if PdhCollectQueryData(self.query) != 0 {
                    return None;
                }
                Some((super::busiest_engine(&items(self.usage)), items(self.memory).iter().map(|(_, v)| *v).sum::<f64>() as u64))
            }
        }
    }

    impl Drop for Gpu {
        fn drop(&mut self) {
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }
}

/// Instances are named `pid_N_luid_A_B_phys_P_eng_E_engtype_3D`. Every process using an engine
/// has its own instance, so one engine's load is their sum; the card is as busy as its
/// busiest 3D engine.
#[cfg_attr(not(windows), allow(dead_code))]
fn busiest_engine(items: &[(String, f64)]) -> f32 {
    let mut engines: std::collections::HashMap<&str, f64> = std::collections::HashMap::new();
    for (name, value) in items {
        if !name.ends_with("engtype_3D") {
            continue;
        }
        if let Some(at) = name.find("luid_") {
            *engines.entry(&name[at..]).or_default() += *value;
        }
    }
    (engines.values().cloned().fold(0.0, f64::max) / 100.0).clamp(0.0, 1.0) as f32
}

#[cfg(not(windows))]
mod imp {
    pub struct Gpu;
    impl Gpu {
        pub fn new() -> Option<Self> {
            None
        }
        pub fn sample(&self) -> Option<(f32, u64)> {
            None
        }
    }
    pub struct VmCpu;
    impl VmCpu {
        pub fn new() -> Option<Self> {
            None
        }
        pub fn sample(&self) -> Option<f32> {
            None
        }
    }
}

pub use imp::{Gpu, VmCpu};

#[cfg(test)]
mod tests {
    #[test]
    fn card_load_is_its_busiest_3d_engine() {
        let items = vec![
            ("pid_1_luid_0x0_0xA_phys_0_eng_0_engtype_3D".to_string(), 30.0),
            ("pid_2_luid_0x0_0xA_phys_0_eng_0_engtype_3D".to_string(), 25.0),
            ("pid_2_luid_0x0_0xA_phys_0_eng_1_engtype_VideoDecode".to_string(), 90.0),
            ("pid_3_luid_0x0_0xB_phys_0_eng_0_engtype_3D".to_string(), 10.0),
        ];
        assert!((super::busiest_engine(&items) - 0.55).abs() < 1e-6);
    }
}
