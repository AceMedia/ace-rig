//! Processor time of the WSL virtual machine.
//!
//! The VM shows up as the protected process "vmmemWSL" (older builds: "vmmem"), whose CPU time
//! cannot be read through a process handle, so this asks the Windows performance counters.

#[cfg(windows)]
mod imp {
    use std::iter::once;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::System::Performance::{
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterValue, PdhOpenQueryW, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE,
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
}

#[cfg(not(windows))]
mod imp {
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

pub use imp::VmCpu;
