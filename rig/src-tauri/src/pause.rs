//! Pausing WSL: its programs are frozen where they are and later go on as if nothing happened.
//!
//! Linux can freeze a control group: no program in it gets processor time until it is thawed,
//! and none of them can tell. Root in the distro may do that, and starting something as root in
//! one's own distro needs no administrator rights in Windows. Memory stays in use.
//!
//! In WSL the programs started from a terminal share one group with systemd itself and with
//! WSL's own helpers, so that group cannot be frozen. The script gathers those programs in a
//! group of ours, frozen from the start, and puts them back afterwards. Services are frozen
//! where they are, apart from the ones Linux needs to answer at all, and the ones that must
//! report to systemd now and then, because systemd would end them for being silent.
//!
//! Nothing can be left frozen by accident. The script keeps running, in a group that is not
//! frozen, and waits on a pipe that Ace Rig holds. When Ace Rig lets go of it, quits or crashes,
//! the pipe closes and the script thaws everything. `sweep` is for when the script was killed.

use std::time::{Duration, Instant};

/// What both scripts start with. `c` is where control groups are, `p` processes, `r` our notes.
const COMMON: &str = r#"
c=${ACE_CG:-/sys/fs/cgroup} p=${ACE_PROC:-/proc} r=${ACE_RUN:-/run}
home=$(sed -n 's/^0:://p' $p/self/cgroup)
[ "$home" = / ] && home=
put_back() {
  n=0
  while [ $n -lt 50 ] && [ -n "$(cat "$1/cgroup.procs" 2>/dev/null)" ]; do
    for i in $(cat "$1/cgroup.procs"); do echo $i > "$c$home/cgroup.procs"; done 2>/dev/null
    n=$((n+1))
  done
  echo 0 > "$1/cgroup.freeze"
  rmdir "$1"
}
thaw_list() {
  while IFS= read -r u; do [ -d "$u" ] && echo 0 > "$u/cgroup.freeze"; done < "$1"
  rm -f "$1"
}
"#;

/// Freezes, says `paused <programs> <services>`, waits for a line or the end of the pipe, thaws.
const HOLD: &str = r#"
fail() { echo "failed $1"; exit 1; }
[ -f $c/cgroup.controllers ] || fail old
case "$home" in ""|/init.scope) ;; *) fail place;; esac
g=$c/ace-rig-pause-$$
list=$r/ace-rig-pause-$$
own=" 1 $$ "
q=$$
while q=$(sed -n 's/^PPid:[^0-9]*//p' $p/$q/status 2>/dev/null) && [ -n "$q" ] && [ "$q" -gt 1 ]; do own="$own$q "; done
keep() {
  case "$own" in *" $1 "*) return 0;; esac
  e=$(readlink $p/$1/exe 2>/dev/null) || return 0
  case "$e" in ""|/init|*/systemd|*/systemd-*) return 0;; esac
  return 1
}
unit_ok() {
  case "${1##*/}" in
    systemd-*|dbus*|polkit*|user@*|*getty*|snapd*|NetworkManager*|wsl*|ace-*) return 1;;
    *.service|docker-*.scope|libpod-*.scope) ;;
    *) return 1;;
  esac
  [ -n "$(find "$1" -maxdepth 0 -mmin +2 2>/dev/null)" ] || return 1
  mine=
  for i in $(find "$1" -name cgroup.procs -exec cat {} + 2>/dev/null); do
    [ "$i" = 0 ] && continue
    mine=1
    tr '\0' '\n' < $p/$i/environ 2>/dev/null | grep -q '^WATCHDOG_USEC=' && return 1
  done
  [ -n "$mine" ] || return 1
  case "$1" in
    */system.slice/*.service)
      s=$(systemctl show -p ActiveState -p WatchdogUSec -- "${1##*/}" 2>/dev/null)
      case "$s" in *ActiveState=active*) ;; *) return 1;; esac
      case "$s" in *WatchdogUSec=0*|*WatchdogUSec=infinity*) ;; *) return 1;; esac;;
  esac
  return 0
}
units() {
  find $c/system.slice $c/user.slice -maxdepth 6 -type d \( -name '*.service' -o -name '*.scope' \) 2>/dev/null | while IFS= read -r u; do
    unit_ok "$u" && printf '%s\n' "$u"
  done
}
loose() { for i in $(cat $c$home/cgroup.procs); do [ "$i" = 0 ] || keep $i || echo $i; done; }
if [ -n "$ACE_DRY" ]; then echo "programs $(loose | wc -l)"; units; exit 0; fi
thaw() { trap '' HUP INT TERM PIPE; [ -f $list ] && thaw_list $list; [ -d $g ] && put_back $g; }
trap thaw EXIT
trap 'exit 1' HUP INT TERM PIPE
units > $list || fail notes
mkdir $g && echo 1 > $g/cgroup.freeze || fail group
n=0 moved=0
while [ $n -lt 20 ]; do
  now=0
  for i in $(loose); do echo $i > $g/cgroup.procs 2>/dev/null && now=$((now+1)); done
  moved=$((moved+now)); n=$((n+1))
  [ $now = 0 ] && break
done
while IFS= read -r u; do echo 1 > "$u/cgroup.freeze"; done < $list
n=0
until grep -q 'frozen 1' $g/cgroup.events; do n=$((n+1)); [ $n -gt 25 ] && fail busy; sleep 0.2; done
echo "paused $moved $(wc -l < $list)"
read -r _
thaw
trap - EXIT
echo resumed
"#;

/// Thaws whatever a script that was killed has left behind.
const SWEEP: &str = r#"
for l in $r/ace-rig-pause-*; do [ -f "$l" ] && thaw_list "$l"; done
for d in $c/ace-rig-pause-*; do [ -d "$d" ] && put_back "$d"; done
echo swept
"#;

fn base64(data: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { A[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// The scripts have quotes that would not survive wsl.exe's command line, so they go across
/// encoded. /run is in memory and gone when WSL stops. Standard input stays free for the wait.
fn command(name: &str, script: &str) -> String {
    let text = format!("{COMMON}{script}").replace('\r', "");
    format!("umask 077; echo {} | base64 -d > /run/ace-rig-{name}.sh && exec sh /run/ace-rig-{name}.sh", base64(text.as_bytes()))
}

/// The answer of the script: how many programs and services it froze, or why it did not.
fn answer(line: &str) -> Result<(u32, u32), String> {
    let mut w = line.split_whitespace();
    match (w.next(), w.next(), w.next()) {
        (Some("paused"), Some(a), Some(b)) => Ok((a.parse().unwrap_or(0), b.parse().unwrap_or(0))),
        (Some("failed"), Some("old"), _) => Err("it uses an older kind of control groups".into()),
        (Some("failed"), Some("place"), _) => Err("its programs are arranged in a way Ace Rig does not know".into()),
        (Some("failed"), Some("busy"), _) => Err("a program was waiting for a disk or drive and could not be stopped, so everything was let go again".into()),
        _ => Err("it did not answer as expected".into()),
    }
}

/// One distro held still.
pub trait Hold: Send {
    /// Lets it go on. True when the distro said that everything is running again.
    fn release(&mut self) -> bool;
    /// Whether the script that will let it go on is still there.
    fn alive(&mut self) -> bool;
}

/// What pausing needs from WSL. A stand-in takes its place in the tests.
pub trait Linux {
    fn hold(&self, distro: &str) -> Result<(Box<dyn Hold>, u32, u32), String>;
    /// Thaws what a killed script left behind.
    fn sweep(&self, distro: &str) -> Result<(), String>;
}

#[derive(Default)]
pub struct Pause {
    held: Vec<(String, Box<dyn Hold>)>,
    pub programs: u32,
    pub services: u32,
    pub since: Option<Instant>,
}

impl Pause {
    pub const fn new() -> Pause {
        Pause { held: Vec::new(), programs: 0, services: 0, since: None }
    }

    pub fn on(&self) -> bool {
        !self.held.is_empty()
    }

    /// Pauses all of them or none.
    pub fn pause(&mut self, linux: &dyn Linux, distros: &[String]) -> Result<(), String> {
        if self.on() {
            return Ok(());
        }
        if distros.is_empty() {
            return Err("No distro is running.".into());
        }
        (self.programs, self.services) = (0, 0);
        for d in distros {
            match linux.hold(d) {
                Ok((hold, programs, services)) => {
                    self.held.push((d.clone(), hold));
                    self.programs += programs;
                    self.services += services;
                }
                Err(e) => {
                    // It may have got part of the way before it stopped answering.
                    let swept = linux.sweep(d).is_ok();
                    let back = self.resume(linux);
                    let after = if swept && back.is_ok() { "Nothing is paused." } else { "Restart WSL if something in it does not answer." };
                    return Err(format!("{d} could not be paused: {e}. {after}"));
                }
            }
        }
        self.since = Some(Instant::now());
        Ok(())
    }

    pub fn resume(&mut self, linux: &dyn Linux) -> Result<(), String> {
        self.since = None;
        let mut stuck = Vec::new();
        for (name, mut hold) in std::mem::take(&mut self.held) {
            if !hold.release() && linux.sweep(&name).is_err() {
                stuck.push(name);
            }
        }
        if stuck.is_empty() {
            Ok(())
        } else {
            Err(format!("{} did not say that it is running again. Restart WSL if it does not answer.", stuck.join(" and ")))
        }
    }

    pub fn held_alive(&mut self) -> bool {
        self.held.iter_mut().all(|(_, h)| h.alive())
    }

    /// If a script has gone without being asked, what it froze is let go by another. True when
    /// that ended the pause.
    pub fn check(&mut self, linux: &dyn Linux) -> bool {
        if self.held_alive() {
            return false;
        }
        let _ = self.resume(linux);
        true
    }
}

pub use live::Live;

mod live {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Child, ChildStdin, Stdio};
    use std::sync::mpsc::{channel, Receiver};

    /// The real WSL. It must only be used on distros that are running: this would start others.
    pub struct Live;

    struct Held {
        child: Child,
        input: Option<ChildStdin>,
        lines: Receiver<String>,
    }

    impl Held {
        fn line(&self, wait: Duration) -> Option<String> {
            self.lines.recv_timeout(wait).ok()
        }
    }

    impl Hold for Held {
        fn release(&mut self) -> bool {
            if let Some(mut i) = self.input.take() {
                let _ = i.write_all(b"\n");
            }
            let ok = self.line(Duration::from_secs(8)).is_some_and(|l| l == "resumed");
            if !ok {
                // Its pipe is closed, so it thaws as soon as it can. This only ends the wait.
                let _ = self.child.kill();
            }
            let _ = self.child.wait();
            ok
        }
        fn alive(&mut self) -> bool {
            matches!(self.child.try_wait(), Ok(None))
        }
    }

    fn runs(distro: &str) -> bool {
        crate::wsl::list_distros().iter().any(|d| d.name == distro && d.state == "Running")
    }

    impl Linux for Live {
        fn hold(&self, distro: &str) -> Result<(Box<dyn Hold>, u32, u32), String> {
            if !runs(distro) {
                return Err("it is not running".into());
            }
            let mut child = crate::wsl::hidden(&["-d", distro, "-u", "root", "-e", "sh", "-c", &command("pause", HOLD)])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("could not run wsl.exe: {e}"))?;
            let (send, lines) = channel();
            let out = child.stdout.take().ok_or("no answer")?;
            std::thread::spawn(move || {
                for l in BufReader::new(out).lines().map_while(Result::ok) {
                    if send.send(l.trim().to_string()).is_err() {
                        return;
                    }
                }
            });
            let mut held = Held { input: child.stdin.take(), child, lines };
            match held.line(Duration::from_secs(20)).as_deref().map(answer) {
                Some(Ok((a, b))) => Ok((Box::new(held), a, b)),
                other => {
                    // Closing the pipe thaws whatever it had frozen by then.
                    held.input = None;
                    let ended = held.line(Duration::from_secs(8)).is_some();
                    if !ended {
                        let _ = held.child.kill();
                    }
                    let _ = held.child.wait();
                    Err(other.and_then(Result::err).unwrap_or_else(|| "it did not answer in time".into()))
                }
            }
        }

        fn sweep(&self, distro: &str) -> Result<(), String> {
            // A distro that has stopped has nothing frozen, and asking it would start it.
            if !runs(distro) {
                return Ok(());
            }
            let out = crate::wsl::run_within(&["-d", distro, "-u", "root", "-e", "sh", "-c", &command("sweep", SWEEP)], Duration::from_secs(10))?;
            if out.contains("swept") {
                Ok(())
            } else {
                Err("it did not answer as expected".into())
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    /// WSL as a list of what happened to it.
    #[derive(Default)]
    pub struct Fake {
        pub did: Arc<Mutex<Vec<String>>>,
        pub refuses: RefCell<Vec<String>>,
        pub silent: bool,
        pub dead: Arc<Mutex<bool>>,
        pub sweep_fails: bool,
    }
    struct Held {
        name: String,
        did: Arc<Mutex<Vec<String>>>,
        silent: bool,
        dead: Arc<Mutex<bool>>,
    }
    impl Hold for Held {
        fn release(&mut self) -> bool {
            self.did.lock().unwrap().push(format!("release {}", self.name));
            !self.silent && !*self.dead.lock().unwrap()
        }
        fn alive(&mut self) -> bool {
            !*self.dead.lock().unwrap()
        }
    }
    impl Linux for Fake {
        fn hold(&self, distro: &str) -> Result<(Box<dyn Hold>, u32, u32), String> {
            if self.refuses.borrow().iter().any(|d| d == distro) {
                return Err("busy".into());
            }
            self.did.lock().unwrap().push(format!("hold {distro}"));
            Ok((Box::new(Held { name: distro.into(), did: self.did.clone(), silent: self.silent, dead: self.dead.clone() }), 5, 2))
        }
        fn sweep(&self, distro: &str) -> Result<(), String> {
            self.did.lock().unwrap().push(format!("sweep {distro}"));
            if self.sweep_fails {
                Err("no".into())
            } else {
                Ok(())
            }
        }
    }
    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn pauses_every_distro_and_lets_each_go_on() {
        let (l, mut p) = (Fake::default(), Pause::default());
        p.pause(&l, &names(&["a", "b"])).unwrap();
        assert!(p.on() && (p.programs, p.services) == (10, 4));
        p.pause(&l, &names(&["a"])).unwrap();
        p.resume(&l).unwrap();
        p.resume(&l).unwrap();
        assert!(!p.on() && p.since.is_none());
        assert_eq!(*l.did.lock().unwrap(), ["hold a", "hold b", "release a", "release b"]);
    }

    #[test]
    fn all_or_none() {
        let (l, mut p) = (Fake::default(), Pause::default());
        l.refuses.borrow_mut().push("b".into());
        let e = p.pause(&l, &names(&["a", "b"])).unwrap_err();
        assert!(e.contains("b could not be paused: busy") && e.ends_with("Nothing is paused."));
        assert!(!p.on());
        assert_eq!(*l.did.lock().unwrap(), ["hold a", "sweep b", "release a"]);
        assert!(p.pause(&l, &[]).is_err());
    }

    #[test]
    fn a_silent_or_dead_script_is_swept_up_after() {
        let (l, mut p) = (Fake { silent: true, ..Fake::default() }, Pause::default());
        p.pause(&l, &names(&["a"])).unwrap();
        p.resume(&l).unwrap();
        assert_eq!(l.did.lock().unwrap().last().unwrap(), "sweep a");
        let (l, mut p) = (Fake { sweep_fails: true, ..Fake::default() }, Pause::default());
        p.pause(&l, &names(&["a"])).unwrap();
        assert!(!p.check(&l) && p.on());
        *l.dead.lock().unwrap() = true;
        assert!(p.check(&l) && !p.on());
        p.pause(&l, &names(&["a"])).unwrap();
        assert!(p.resume(&l).unwrap_err().contains("Restart WSL"));
    }

    #[test]
    fn reads_the_answer() {
        assert_eq!(answer("paused 34 6"), Ok((34, 6)));
        assert!(answer("failed busy").unwrap_err().contains("let go again"));
        assert!(answer("sh: not found").is_err() && answer("").is_err());
    }

    #[test]
    fn the_scripts_cross_the_command_line() {
        assert_eq!((base64(b"M"), base64(b"Ma"), base64(b"Man")), ("TQ==".into(), "TWE=".into(), "TWFu".into()));
        for (n, s) in [("pause", HOLD), ("sweep", SWEEP)] {
            let c = command(n, s);
            assert!(!c.contains('"') && !c.contains('\\') && !c.contains('\n') && !c.contains('$'));
            assert!(c.len() < 16_000, "{}", c.len());
        }
        // What must never be frozen is named, and the way out is set before the first change.
        assert!(HOLD.find("trap thaw EXIT").unwrap() < HOLD.find("mkdir $g").unwrap());
        assert!(HOLD.contains("/init|*/systemd|") && HOLD.contains("WATCHDOG_USEC"));
    }
}
