//! The pause scripts themselves, run by the shell that comes with Git on plain folders that look
//! like control groups. Where files cannot do what the kernel does, a few functions stand in.

use super::{COMMON, HOLD, SWEEP};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const SHIM: &str = r#"
PATH=/usr/bin:/bin:$PATH
exe_of() { cat $p/$1/exe 2>/dev/null; }
ours() { tr '\0' ' ' < /proc/$1/cmdline 2>/dev/null | grep -q ace-rig-pause; }
move() {
  for x in "$c" "$c"/ace-rig-pause-*; do
    [ -f "$x/cgroup.procs" ] || continue
    left=$(grep -vx "$1" "$x/cgroup.procs"); printf '%s\n' $left > "$x/cgroup.procs"
  done
  echo $1 >> "$2/cgroup.procs"
}
chill() { sleep ${ACE_SLOW:-0}; echo 1 > "$1/cgroup.freeze"; }
systemctl() { echo ActiveState=active; echo WatchdogUSec=0; }
mkdir() { command mkdir "$1" && : > "$1/cgroup.procs" && echo 0 > "$1/cgroup.freeze" && echo 'frozen 1' > "$1/cgroup.events"; }
rmdir() { [ -n "$(cat "$1/cgroup.procs")" ] || rm -r "$1"; }
"#;

struct World {
    root: PathBuf,
    sh: PathBuf,
}

impl World {
    /// Two loose programs, WSL's own, and units. None where there is no shell to run them with.
    fn new(name: &str) -> Option<World> {
        let Some(sh) = crate::live::tests::shell() else {
            eprintln!("no sh here, so the scripts were not run");
            return None;
        };
        let w = World { root: std::env::temp_dir().join(format!("ace-rig-scripts-{name}-{}", std::process::id())), sh };
        let _ = std::fs::remove_dir_all(&w.root);
        w.put("cg/cgroup.controllers", "cpu");
        w.put("cg/cgroup.procs", "1\n2\n500\n501\n");
        w.put("proc/self/cgroup", "0::/\n");
        for (pid, exe) in [(1, "/usr/lib/systemd/systemd"), (2, "/init"), (500, "/usr/bin/bash"), (501, "/usr/bin/sleep"), (600, "/usr/sbin/cron"), (601, "/usr/bin/dockerd"), (602, "/usr/bin/tmux"), (603, "/init"), (604, "/usr/lib/systemd/systemd-journald")] {
            w.put(&format!("proc/{pid}/exe"), exe);
        }
        for (unit, pid, frozen) in [
            ("system.slice/cron.service", 600, false),
            ("system.slice/docker-1.scope", 601, true),
            ("system.slice/systemd-journald.service", 604, false),
            ("user.slice/tmux.scope", 602, false),
            ("user.slice/session-9.scope", 603, false),
        ] {
            w.put(&format!("cg/{unit}/cgroup.procs"), &format!("{pid}\n"));
            w.put(&format!("cg/{unit}/cgroup.freeze"), if frozen { "1\n" } else { "0\n" });
            w.put(&format!("cg/{unit}/cgroup.events"), if frozen { "frozen 1\n" } else { "frozen 0\n" });
        }
        std::fs::create_dir_all(w.root.join("run")).unwrap();
        // Services that have only just started are left alone.
        let aged = w.command("age", "touch -d '1 hour ago' $c/system.slice/*").status().unwrap();
        assert!(aged.success());
        Some(w)
    }
    fn put(&self, path: &str, text: &str) {
        let p = self.root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    fn command(&self, name: &str, script: &str) -> Command {
        let file = self.root.join(format!("ace-rig-{name}.sh"));
        std::fs::write(&file, format!("{COMMON}{SHIM}{script}").replace('\r', "")).unwrap();
        let slashes = |p: PathBuf| p.to_string_lossy().replace('\\', "/");
        let mut c = Command::new(&self.sh);
        c.arg(slashes(file));
        for (var, dir) in [("ACE_CG", "cg"), ("ACE_PROC", "proc"), ("ACE_RUN", "run")] {
            c.env(var, slashes(self.root.join(dir)));
        }
        c
    }
    fn frozen(&self, unit: &str) -> bool {
        std::fs::read_to_string(self.root.join("cg").join(unit).join("cgroup.freeze")).unwrap().trim() == "1"
    }
    fn in_run(&self, start: &str) -> Vec<PathBuf> {
        std::fs::read_dir(self.root.join("run")).unwrap().flatten().map(|e| e.path()).filter(|p| p.file_name().unwrap().to_string_lossy().starts_with(start)).collect()
    }
    /// Everything as it was, what someone else had frozen included.
    fn as_before(&self) {
        assert!(!self.frozen("system.slice/cron.service") && !self.frozen("user.slice/tmux.scope"));
        assert!(self.frozen("system.slice/docker-1.scope"), "frozen by the user, so not ours to thaw");
        let mut home: Vec<String> = std::fs::read_to_string(self.root.join("cg/cgroup.procs")).unwrap().split_whitespace().map(Into::into).collect();
        home.sort();
        assert_eq!(home, ["1", "2", "500", "501"]);
        assert!(std::fs::read_dir(self.root.join("cg")).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with("ace-rig")));
        assert!(self.in_run("ace-rig-pause-").is_empty(), "a note is left");
    }
    fn paused(&self) {
        assert!(self.frozen("system.slice/cron.service") && self.frozen("user.slice/tmux.scope"));
        assert!(!self.frozen("system.slice/systemd-journald.service") && !self.frozen("user.slice/session-9.scope"));
        let home = std::fs::read_to_string(self.root.join("cg/cgroup.procs")).unwrap();
        assert_eq!(home.split_whitespace().collect::<Vec<_>>(), ["1", "2"]);
    }
}
impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn start(mut c: Command) -> (Child, BufReader<std::process::ChildStdout>) {
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let out = BufReader::new(child.stdout.take().unwrap());
    (child, out)
}
fn line(out: &mut impl BufRead) -> String {
    let mut l = String::new();
    out.read_line(&mut l).unwrap();
    l.trim().into()
}
fn until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !f() {
        assert!(Instant::now() < end, "never came: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn pauses_and_goes_on_when_told() {
    let Some(w) = World::new("go") else { return };
    let (mut child, mut out) = start(w.command("pause", HOLD));
    assert_eq!(line(&mut out), "paused 2 2");
    w.paused();
    child.stdin.as_mut().unwrap().write_all(b"beat\ngo\n").unwrap();
    assert_eq!(line(&mut out), "resumed");
    child.wait().unwrap();
    w.as_before();
}

#[test]
fn goes_on_when_the_pipe_closes() {
    let Some(w) = World::new("eof") else { return };
    let (mut child, mut out) = start(w.command("pause", HOLD));
    assert!(line(&mut out).starts_with("paused"));
    drop(child.stdin.take());
    assert_eq!(line(&mut out), "resumed");
    child.wait().unwrap();
    w.as_before();
}

/// The pipe stays open, as it might if only wsl.exe were ended.
#[test]
fn goes_on_by_itself_after_a_silence() {
    let Some(w) = World::new("silence") else { return };
    let mut c = w.command("pause", HOLD);
    c.env("ACE_QUIET", "6");
    let (mut child, mut out) = start(c);
    assert!(line(&mut out).starts_with("paused"));
    assert_eq!(line(&mut out), "resumed");
    child.wait().unwrap();
    w.as_before();
}

/// The fault the review found: a sweep while the script is still freezing.
#[test]
fn a_sweep_waits_for_a_slow_script_to_be_gone() {
    let Some(w) = World::new("slow") else { return };
    let mut c = w.command("pause", HOLD);
    c.env("ACE_SLOW", "2");
    let (mut child, _out) = start(c);
    until("the first frozen service", || w.frozen("system.slice/cron.service") || w.frozen("user.slice/tmux.scope"));
    let said = w.command("sweep", SWEEP).stderr(Stdio::inherit()).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&said.stdout).trim(), "swept");
    // Had it still been at work, it would freeze the other one after this.
    std::thread::sleep(Duration::from_secs(5));
    let _ = child.kill();
    let _ = child.wait();
    w.as_before();
}

#[test]
fn thaws_from_memory_when_its_note_is_gone() {
    let Some(w) = World::new("note") else { return };
    let (mut child, mut out) = start(w.command("pause", HOLD));
    assert!(line(&mut out).starts_with("paused"));
    for f in w.in_run("ace-rig-pause-") {
        std::fs::remove_file(f).unwrap();
    }
    child.stdin.as_mut().unwrap().write_all(b"go\n").unwrap();
    assert_eq!(line(&mut out), "resumed");
    child.wait().unwrap();
    w.as_before();
}

#[test]
fn a_sweep_leaves_the_groups_of_other_distros_alone() {
    let Some(w) = World::new("other") else { return };
    w.put("cg/ace-rig-pause-77-abcd/cgroup.procs", "900\n");
    w.put("cg/ace-rig-pause-77-abcd/cgroup.freeze", "1\n");
    let said = w.command("sweep", SWEEP).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&said.stdout).trim(), "swept");
    assert!(w.frozen("ace-rig-pause-77-abcd"));
}