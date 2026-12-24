//! Limits that take effect while WSL keeps running.
//!
//! `.wslconfig` is only read when the virtual machine starts, so on its own a new limit needs
//! a restart. Two things can be changed inside the running machine instead:
//!
//! * processors: Linux can take a processor offline and bring it back (all but the first);
//! * memory: a soft cap (`memory.high`) on the systemd slices that hold every service and
//!   login session. Linux reclaims down to the cap and slows what pushes past it, without
//!   killing anything.
//!
//! Neither can go above what the machine was started with; that still needs a restart.

use serde::Serialize;

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct LiveState {
    /// Processors the running machine was started with.
    pub vm_cpus: u32,
    /// Processors online now.
    pub online_cpus: u32,
    /// Memory the running machine was started with, in GB (rounded).
    pub vm_mem_gb: u32,
    /// Soft memory cap in force now, in GB; None when there is none.
    pub cap_gb: Option<u32>,
}

const GIB: u64 = 1 << 30;

/// The shell script that reports the current state, one `key=value` per line.
pub fn state_script() -> &'static str {
    "echo vm_cpus=$(ls -d /sys/devices/system/cpu/cpu[0-9]* | wc -l); echo online=$(grep -c ^processor /proc/cpuinfo); \
     echo mem_kb=$(awk '/MemTotal/{print $2}' /proc/meminfo); echo high=$(cat /sys/fs/cgroup/user.slice/memory.high 2>/dev/null)"
}

pub fn parse_state(text: &str) -> LiveState {
    let get = |key: &str| text.lines().find_map(|l| l.trim().strip_prefix(key).and_then(|r| r.strip_prefix('='))).unwrap_or("").trim().to_string();
    let high = get("high");
    LiveState {
        vm_cpus: get("vm_cpus").parse().unwrap_or(0),
        online_cpus: get("online").parse().unwrap_or(0),
        // MemTotal is a little under what the machine was given; round up to the next GB.
        vm_mem_gb: get("mem_kb").parse::<u64>().map(|kb| (kb * 1024).div_ceil(GIB) as u32).unwrap_or(0),
        cap_gb: high.parse::<u64>().ok().map(|b| (b as f64 / GIB as f64).round() as u32),
    }
}

/// What can be applied now, given what the running machine has: (processors, memory cap).
/// A cap of None means "no cap", used when the request is at or above the machine's memory.
pub fn clamp(memory_gb: u32, processors: u32, vm: &LiveState) -> (u32, Option<u32>) {
    let cpus = processors.clamp(1, vm.vm_cpus.max(1));
    let cap = if vm.vm_mem_gb == 0 || memory_gb >= vm.vm_mem_gb { None } else { Some(memory_gb.max(1)) };
    (cpus, cap)
}

/// The shell script that applies them. Runs as root inside the distro.
pub fn apply_script(cpus: u32, cap_gb: Option<u32>, with_memory: bool) -> String {
    let mut s = format!(
        "n=0; for c in /sys/devices/system/cpu/cpu[0-9]*; do i=${{c##*cpu}}; [ \"$i\" = 0 ] && continue; \
         if [ \"$i\" -lt {cpus} ]; then v=1; else v=0; fi; [ \"$(cat $c/online)\" = $v ] || echo $v > $c/online || n=1; done; "
    );
    if with_memory {
        let value = cap_gb.map(|g| (g as u64 * GIB).to_string()).unwrap_or_else(|| "max".into());
        s.push_str(&format!("for s in user.slice system.slice; do [ -w /sys/fs/cgroup/$s/memory.high ] && echo {value} > /sys/fs/cgroup/$s/memory.high || n=1; done; "));
    }
    s.push_str("exit $n");
    s
}

/// One sentence on what happened, for the popup and the Limits page.
pub fn summary(memory_gb: u32, processors: u32, vm: &LiveState, cpus: u32, cap: Option<u32>) -> String {
    let mut now = vec![format!("{cpus} threads")];
    now.push(match cap {
        Some(g) => format!("{g} GB soft cap"),
        None => "no memory cap".into(),
    });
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
        LiveState { vm_cpus: 16, online_cpus: 16, vm_mem_gb: 24, cap_gb: None }
    }

    #[test]
    fn reads_the_state() {
        let st = parse_state("vm_cpus=16\nonline=12\nmem_kb=24591820\nhigh=8589934592\n");
        assert_eq!(st, LiveState { vm_cpus: 16, online_cpus: 12, vm_mem_gb: 24, cap_gb: Some(8) });
        assert_eq!(parse_state("vm_cpus=16\nonline=16\nmem_kb=24591820\nhigh=max\n").cap_gb, None);
        assert_eq!(parse_state("garbage"), LiveState::default());
    }

    #[test]
    fn never_goes_above_the_running_machine() {
        assert_eq!(clamp(8, 4, &vm()), (4, Some(8)));
        assert_eq!(clamp(32, 32, &vm()), (16, None));
        assert_eq!(clamp(24, 0, &vm()), (1, None));
    }

    #[test]
    fn script_keeps_the_first_processor_and_sets_both_slices() {
        let s = apply_script(4, Some(8), true);
        assert!(s.contains("[ \"$i\" = 0 ] && continue"));
        assert!(s.contains("-lt 4"));
        assert!(s.contains("echo 8589934592 > /sys/fs/cgroup/$s/memory.high"));
        assert!(apply_script(16, None, true).contains("echo max >"));
        assert!(!apply_script(16, None, false).contains("memory.high"));
    }

    #[test]
    fn says_what_still_needs_a_restart() {
        assert_eq!(summary(8, 4, &vm(), 4, Some(8)), "Applied now: 4 threads, 8 GB soft cap. A WSL restart is needed for the 8 GB hard limit.");
        assert_eq!(summary(24, 16, &vm(), 16, None), "Applied now: 16 threads, no memory cap.");
    }
}
