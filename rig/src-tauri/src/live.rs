//! Limits that take effect while WSL keeps running.
//!
//! `.wslconfig` is only read when the virtual machine starts, so on its own a new limit needs
//! a restart. Inside the running machine, Linux control groups can cap the systemd slices
//! that hold the services, and `init.scope`, which holds what is started from a terminal: WSL
//! starts those programs next to systemd itself, outside the slices.
//!
//! Nothing is moved. `init.scope` gets the processor quota only. A soft memory cap there would
//! also slow systemd, WSL's own `/init` and the very command that lifts the cap, by up to two
//! seconds at a time, so terminal programs are held in memory only by the hard limit, at the
//! next start. Each group has the quota to itself.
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
    /// Whether programs started from a terminal are under the same processor cap.
    pub terminals: bool,
}

const GIB: u64 = 1 << 30;
const PERIOD: u64 = 100_000;

/// The shell script that reports the current state, one `key=value` per line.
pub fn state_script() -> &'static str {
    "echo vm_cpus=$(grep -c ^processor /proc/cpuinfo); echo mem_kb=$(awk '/MemTotal/{print $2}' /proc/meminfo); \
     echo high=$(cat /sys/fs/cgroup/user.slice/memory.high 2>/dev/null); echo cpu=$(cut -d' ' -f1 /sys/fs/cgroup/user.slice/cpu.max 2>/dev/null); \
     echo scope=$(cut -d' ' -f1 /sys/fs/cgroup/init.scope/cpu.max 2>/dev/null)"
}

pub fn parse_state(text: &str) -> LiveState {
    let get = |key: &str| text.lines().find_map(|l| l.trim().strip_prefix(key).and_then(|r| r.strip_prefix('='))).unwrap_or("").trim().to_string();
    LiveState {
        vm_cpus: get("vm_cpus").parse().unwrap_or(0),
        // MemTotal is a little under what the machine was given; round up to the next GB.
        vm_mem_gb: get("mem_kb").parse::<u64>().map(|kb| (kb * 1024).div_ceil(GIB) as u32).unwrap_or(0),
        cpu_cap: get("cpu").parse::<u64>().ok().map(|q| (q as f64 / PERIOD as f64).round().max(1.0) as u32),
        terminals: !get("scope").is_empty() && get("scope") == get("cpu"),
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
    // init.scope comes first, and its file before systemd is asked: these commands run in it
    // too, so lifting a cap frees them for the rest.
    format!(
        "c=${{ACE_CG:-/sys/fs/cgroup}}; n=0; \
         set_up() {{ command -v systemctl >/dev/null 2>&1 && systemctl set-property --runtime \"$@\" 2>/dev/null; }}; \
         echo '{cpu} {PERIOD}' > $c/init.scope/cpu.max || n=1; set_up init.scope CPUQuota={quota}; \
         echo '{cpu} {PERIOD}' > $c/init.scope/cpu.max || n=1; \
         for s in user.slice system.slice; do d=$c/$s; set_up $s CPUQuota={quota} MemoryHigh={high}; \
         echo '{cpu} {PERIOD}' > $d/cpu.max || n=1; echo {mem} > $d/memory.high || n=1; done; exit $n"
    )
}
/// One sentence on what happened, for the popup and the Limits page.
pub fn summary(memory_gb: u32, processors: u32, vm: &LiveState, cpu_cap: Option<u32>, cap: Option<u32>) -> String {
    let now = [
        match cpu_cap {
            Some(n) => format!("{n} threads of processor time each for terminal programs, user services and system services"),
            None => format!("all {} threads", vm.vm_cpus),
        },
        match cap {
            Some(g) => format!("{g} GB soft memory cap on services, not on terminal programs"),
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
    let mut out = format!("Applied now: {}.", now.join("; "));
    if !later.is_empty() {
        out.push_str(&format!(" A WSL restart is needed for {}.", later.join(" and ")));
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The shell that comes with Git for Windows, on the path or next to git.
    #[cfg(windows)]
    pub fn shell() -> Option<std::path::PathBuf> {
        let find = |name: &str| std::process::Command::new("where.exe").arg(name).output().map(|o| String::from_utf8_lossy(&o.stdout).lines().map(|l| std::path::PathBuf::from(l.trim())).collect::<Vec<_>>()).unwrap_or_default();
        let beside = find("git").into_iter().filter_map(|g| Some(g.parent()?.parent()?.join(r"bin\sh.exe")));
        find("sh").into_iter().chain(beside).find(|p| p.is_file())
    }

    fn vm() -> LiveState {
        LiveState { vm_cpus: 16, vm_mem_gb: 24, cpu_cap: None, cap_gb: None, terminals: false }
    }

    #[test]
    fn reads_the_state() {
        let st = parse_state("vm_cpus=16\nmem_kb=24591820\nhigh=8589934592\ncpu=400000\n");
        assert_eq!(st, LiveState { vm_cpus: 16, vm_mem_gb: 24, cpu_cap: Some(4), cap_gb: Some(8), terminals: false });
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
    fn terminal_programs_get_the_processor_cap_and_never_the_memory_cap() {
        let s = apply_script(Some(4), Some(8));
        assert!(s.contains("echo '400000 100000' > $c/init.scope/cpu.max"));
        assert!(s.contains("set_up init.scope CPUQuota=400%; "));
        assert!(!s.contains("init.scope/memory") && !s.contains("cgroup.procs"), "nothing is moved");
        assert!(s.contains("set_up $s CPUQuota=400% MemoryHigh=8589934592"));
        assert!(s.contains("echo 8589934592 > $d/memory.high"));
        let off = apply_script(None, None);
        assert!(off.contains("set_up init.scope CPUQuota=; ") && off.contains("CPUQuota= MemoryHigh=infinity"));
        // Lifting starts with the group these commands run in.
        assert!(off.find("init.scope/cpu.max").unwrap() < off.find("set_up init.scope").unwrap());
        assert!(off.find("init.scope").unwrap() < off.find("user.slice").unwrap());
    }

    #[test]
    fn the_state_says_whether_terminals_are_held() {
        let st = |scope: &str| parse_state(&format!("vm_cpus=16\nmem_kb=24591820\nhigh=max\ncpu=400000\nscope={scope}\n"));
        assert!(st("400000").terminals);
        assert!(!st("max").terminals && !st("").terminals && !st("800000").terminals);
    }

    /// The script itself, on a stand-in for the control groups and for systemctl.
    #[cfg(windows)]
    #[test]
    fn the_script_sets_changes_and_lifts_on_stand_ins() {
        let Some(sh) = shell() else { eprintln!("no sh here, so the script was not run"); return };
        let root = std::env::temp_dir().join(format!("ace-rig-live-{}", std::process::id()));
        for g in ["init.scope", "user.slice", "system.slice"] {
            std::fs::create_dir_all(root.join(g)).unwrap();
            std::fs::write(root.join(g).join("cpu.max"), "max 100000\n").unwrap();
            std::fs::write(root.join(g).join("memory.high"), "max\n").unwrap();
        }
        let run = |cpu, mem| {
            let script = format!("systemctl() {{ echo \"$*\" >> \"$ACE_CG/asked\"; }}; {}", apply_script(cpu, mem));
            std::process::Command::new(&sh).args(["-c", &script]).env("ACE_CG", root.to_string_lossy().replace('\\', "/")).status().unwrap().success()
        };
        let has = |g: &str, f: &str| std::fs::read_to_string(root.join(g).join(f)).unwrap().trim().to_string();
        for (cpu, mem, quota, high) in [(Some(4), Some(8), "400000 100000", "8589934592"), (Some(2), None, "200000 100000", "max"), (None, None, "max 100000", "max")] {
            assert!(run(cpu, mem));
            for g in ["init.scope", "user.slice", "system.slice"] {
                assert_eq!(has(g, "cpu.max"), quota, "{g}");
                assert_eq!(has(g, "memory.high"), if g == "init.scope" { "max" } else { high }, "{g}");
            }
        }
        let asked = std::fs::read_to_string(root.join("asked")).unwrap();
        assert!(asked.lines().next().unwrap().ends_with("init.scope CPUQuota=400%"), "{asked}");
        assert_eq!(asked.lines().count(), 9);
        assert!(!asked.lines().any(|l| l.contains("init.scope") && l.contains("Memory")));
        // A group that is not there is reported, and the others are still set.
        std::fs::remove_dir_all(root.join("init.scope")).unwrap();
        assert!(!run(Some(4), None));
        assert_eq!(has("user.slice", "cpu.max"), "400000 100000");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn says_what_still_needs_a_restart() {
        assert_eq!(summary(8, 4, &vm(), Some(4), Some(8)), "Applied now: 4 threads of processor time each for terminal programs, user services and system services; 8 GB soft memory cap on services, not on terminal programs. A WSL restart is needed for the 8 GB hard limit.");
        assert_eq!(summary(24, 16, &vm(), None, None), "Applied now: all 16 threads; no memory cap.");
    }
}