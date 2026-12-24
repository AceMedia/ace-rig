//! Limits that take effect while WSL keeps running.
//!
//! `.wslconfig` is only read when the virtual machine starts, so on its own a new limit needs
//! a restart. Inside the running machine, Linux control groups can cap the systemd slices
//! that hold every service and login session:
//!
//! * processors: a quota (`cpu.max`) worth that many threads of processor time;
//! * memory: a soft cap (`memory.high`). Linux reclaims down to the cap and slows what
//!   pushes past it, without killing anything.
//!
//! Taking processors offline was tried and dropped: under Hyper-V only a few of them agree.
//! The caps are handed to systemd as well as written to the files, because systemd rewrites
//! the files from its own settings each time it reloads.
//! Neither cap can go above what the machine was started with; that still needs a restart.

use serde::Serialize;

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct LiveState {
    /// Processors the running machine was started with.
    pub vm_cpus: u32,
    /// Memory the running machine was started with, in GB (rounded up).
    pub vm_mem_gb: u32,
    /// Processor cap in force now, in threads; None when there is none.
    pub cpu_cap: Option<u32>,
    /// Soft memory cap in force now, in GB; None when there is none.
    pub cap_gb: Option<u32>,
}

const GIB: u64 = 1 << 30;
const PERIOD: u64 = 100_000;

/// The shell script that reports the current state, one `key=value` per line.
pub fn state_script() -> &'static str {
    "echo vm_cpus=$(grep -c ^processor /proc/cpuinfo); echo mem_kb=$(awk '/MemTotal/{print $2}' /proc/meminfo); \
     echo high=$(cat /sys/fs/cgroup/user.slice/memory.high 2>/dev/null); echo cpu=$(cut -d' ' -f1 /sys/fs/cgroup/user.slice/cpu.max 2>/dev/null)"
}

pub fn parse_state(text: &str) -> LiveState {
    let get = |key: &str| text.lines().find_map(|l| l.trim().strip_prefix(key).and_then(|r| r.strip_prefix('='))).unwrap_or("").trim().to_string();
    LiveState {
        vm_cpus: get("vm_cpus").parse().unwrap_or(0),
        // MemTotal is a little under what the machine was given; round up to the next GB.
        vm_mem_gb: get("mem_kb").parse::<u64>().map(|kb| (kb * 1024).div_ceil(GIB) as u32).unwrap_or(0),
        cpu_cap: get("cpu").parse::<u64>().ok().map(|q| (q as f64 / PERIOD as f64).round().max(1.0) as u32),
        cap_gb: get("high").parse::<u64>().ok().map(|b| (b as f64 / GIB as f64).round() as u32),
    }
}

/// What can be applied now, given what the running machine has: (processor cap, memory cap).
/// None means "no cap", used when the request is at or above what the machine has.
pub fn clamp(memory_gb: u32, processors: u32, vm: &LiveState) -> (Option<u32>, Option<u32>) {
    let cpu = if vm.vm_cpus == 0 || processors >= vm.vm_cpus { None } else { Some(processors.max(1)) };
    let mem = if vm.vm_mem_gb == 0 || memory_gb >= vm.vm_mem_gb { None } else { Some(memory_gb.max(1)) };
    (cpu, mem)
}

/// The shell script that applies them. Runs as root inside each running distro.
pub fn apply_script(cpu_cap: Option<u32>, cap_gb: Option<u32>) -> String {
    let cpu = cpu_cap.map(|n| (n as u64 * PERIOD).to_string()).unwrap_or_else(|| "max".into());
    let mem = cap_gb.map(|g| (g as u64 * GIB).to_string()).unwrap_or_else(|| "max".into());
    // systemd owns these slices and rewrites their files from its own settings whenever it
    // reloads, so a cap written straight to the file is lost at the next reload. Give systemd
    // the cap first (until the machine stops), then write the files as well so it also takes
    // hold where there is no systemd.
    let quota = cpu_cap.map(|n| format!("{}%", n * 100)).unwrap_or_default();
    let high = cap_gb.map(|g| (g as u64 * GIB).to_string()).unwrap_or_else(|| "infinity".into());
    format!(
        "n=0; for s in user.slice system.slice; do d=/sys/fs/cgroup/$s; \
         command -v systemctl >/dev/null 2>&1 && systemctl set-property --runtime $s CPUQuota={quota} MemoryHigh={high} 2>/dev/null; \
         echo '{cpu} {PERIOD}' > $d/cpu.max || n=1; echo {mem} > $d/memory.high || n=1; done; exit $n"
    )
}
/// One sentence on what happened, for the popup and the Limits page.
pub fn summary(memory_gb: u32, processors: u32, vm: &LiveState, cpu_cap: Option<u32>, cap: Option<u32>) -> String {
    let now = [
        match cpu_cap {
            Some(n) => format!("{n} threads of processor time"),
            None => format!("all {} threads", vm.vm_cpus),
        },
        match cap {
            Some(g) => format!("{g} GB soft memory cap"),
            None => "no memory cap".into(),
        },
    ];
    let mut later = Vec::new();
    if processors > vm.vm_cpus {
        later.push(format!("{processors} threads"));
    }
    if memory_gb != vm.vm_mem_gb {
        later.push(format!("the {memory_gb} GB hard limit"));
    }
    let mut out = format!("Applied now: {}.", now.join(", "));
    if !later.is_empty() {
        out.push_str(&format!(" A WSL restart is needed for {}.", later.join(" and ")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vm() -> LiveState {
        LiveState { vm_cpus: 16, vm_mem_gb: 24, cpu_cap: None, cap_gb: None }
    }

    #[test]
    fn reads_the_state() {
        let st = parse_state("vm_cpus=16\nmem_kb=24591820\nhigh=8589934592\ncpu=400000\n");
        assert_eq!(st, LiveState { vm_cpus: 16, vm_mem_gb: 24, cpu_cap: Some(4), cap_gb: Some(8) });
        assert_eq!(parse_state("vm_cpus=16\nmem_kb=24591820\nhigh=max\ncpu=max\n"), vm());
        assert_eq!(parse_state("garbage"), LiveState::default());
    }

    #[test]
    fn never_goes_above_the_running_machine() {
        assert_eq!(clamp(8, 4, &vm()), (Some(4), Some(8)));
        assert_eq!(clamp(32, 32, &vm()), (None, None));
        assert_eq!(clamp(24, 0, &vm()), (Some(1), None));
    }

    #[test]
    fn script_caps_both_slices() {
        let s = apply_script(Some(4), Some(8));
        assert!(s.contains("for s in user.slice system.slice"));
        assert!(s.contains("echo '400000 100000' > $d/cpu.max"));
        assert!(s.contains("echo 8589934592 > $d/memory.high"));
        assert!(s.contains("set-property --runtime $s CPUQuota=400% MemoryHigh=8589934592"));
        let off = apply_script(None, None);
        assert!(off.contains("CPUQuota= MemoryHigh=infinity"));
        assert!(off.contains("echo 'max 100000' > $d/cpu.max") && off.contains("echo max > $d/memory.high"));
    }

    #[test]
    fn says_what_still_needs_a_restart() {
        assert_eq!(summary(8, 4, &vm(), Some(4), Some(8)), "Applied now: 4 threads of processor time, 8 GB soft memory cap. A WSL restart is needed for the 8 GB hard limit.");
        assert_eq!(summary(24, 16, &vm(), None, None), "Applied now: all 16 threads, no memory cap.");
    }
}
