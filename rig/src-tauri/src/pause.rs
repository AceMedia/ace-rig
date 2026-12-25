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
//! frozen, and hears from Ace Rig every few seconds. When it is told to, when the pipe closes, or
//! when it has heard nothing for a while, it thaws everything. So it does not matter whether a
//! crash of Ace Rig, or only of wsl.exe, closes the pipe inside Linux. What it froze is in its own
//! memory; a note in /run is for `sweep`, which ends a script that does not answer, waits until it
//! is really gone, and then thaws what it noted.

use std::time::{Duration, Instant};

/// Whether pausing is offered at all. Off until it has been watched working on a real WSL. Letting
/// go of what an earlier version may have paused always works.
pub const OFFERED: bool = false;

/// Distros that belong to another program, which would take them for crashed.
pub fn not_ours(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["docker-desktop", "rancher-desktop", "podman-machine"].iter().any(|p| n.starts_with(p))
}

/// The running distros that can be paused, and those that are left out.
pub fn split(distros: &[crate::wsl::Distro]) -> (Vec<String>, Vec<String>) {
    let running = distros.iter().filter(|d| d.state.eq_ignore_ascii_case("running"));
    let (yes, no): (Vec<_>, Vec<_>) = running.partition(|d| d.version == "2" && !not_ours(&d.name) && crate::wsl::valid_name(&d.name));
    (yes.into_iter().map(|d| d.name.clone()).collect(), no.into_iter().map(|d| d.name.clone()).collect())
}

/// What both scripts start with. `c` is where control groups are, `p` processes, `r` our notes.
const COMMON: &str = r#"
c=${ACE_CG:-/sys/fs/cgroup} p=${ACE_PROC:-/proc} r=${ACE_RUN:-/run}
me=ace-rig-pause
home=$(sed -n 's/^0:://p' $p/self/cgroup)
[ "$home" = / ] && home=
exe_of() { readlink $p/$1/exe 2>/dev/null; }
move() { echo $1 > "$2/cgroup.procs"; }
chill() { echo 1 > "$1/cgroup.freeze"; }
ours() { tr '\0' ' ' < $p/$1/cmdline 2>/dev/null | grep -q '/ace-rig-pause\.sh'; }
put_back() {
  [ -d "$1" ] || return 0
  n=0
  while [ $n -lt 50 ] && [ -n "$(cat "$1/cgroup.procs" 2>/dev/null)" ]; do
    for i in $(cat "$1/cgroup.procs"); do move $i "$c$home"; done 2>/dev/null
    n=$((n+1))
  done
  echo 0 > "$1/cgroup.freeze"
  rmdir "$1" 2>/dev/null
  [ ! -d "$1" ]
}
warm() {
  bad=0
  while IFS= read -r u; do
    [ -n "$u" ] && [ -d "$u" ] || continue
    echo 0 > "$u/cgroup.freeze"
    [ "$(cat "$u/cgroup.freeze")" = 0 ] || bad=1
  done <<END
$1
END
  return $bad
}
"#;

/// Freezes, says `paused <programs> <services>`, and thaws on `go`, on the end of the pipe or
/// after a silence.
const HOLD: &str = r#"
fail() { echo "failed $1"; exit 1; }
[ -f $c/cgroup.controllers ] || fail old
case "$home" in ""|/init.scope) ;; *) fail place;; esac
g=$c/$me-$$-$(cut -c1-8 /proc/sys/kernel/random/uuid 2>/dev/null)
note=$r/$me-$$ beat=$r/ace-rig-beat-$$ gone=$r/ace-rig-gone-$$
own=" 1 $$ "
q=$$
while q=$(sed -n 's/^PPid:[^0-9]*//p' $p/$q/status 2>/dev/null) && [ -n "$q" ] && [ "$q" -gt 1 ]; do own="$own$q "; done
rm -f $gone
echo 0 > $beat || fail notes
exec 3<&0
(
  exec <&3 3<&-
  n=0
  while IFS= read -r l; do
    [ "$l" = go ] && break
    n=$((n+1)); echo $n > $beat
  done
  : > $gone
) >/dev/null 2>&1 &
reader=$!
exec 3<&- </dev/null
own="$own$reader "
keep() {
  case "$own" in *" $1 "*) return 0;; esac
  e=$(exe_of $1) || return 0
  case "$e" in ""|/init|*/systemd|*/systemd-*) return 0;; esac
  return 1
}
unit_ok() {
  case "${1##*/}" in
    systemd-*|dbus*|polkit*|user@*|*getty*|snapd*|NetworkManager*|wsl*|ace-*|init.scope) return 1;;
    *.service) [ -n "$(find "$1" -maxdepth 0 -mmin +2 2>/dev/null)" ] || return 1;;
    *.scope) case "$1" in */user.slice/*|*/docker-*|*/libpod-*) ;; *) return 1;; esac;;
    *) return 1;;
  esac
  [ "$(cat "$1/cgroup.freeze" 2>/dev/null)" = 0 ] || return 1
  grep -q 'frozen 1' "$1/cgroup.events" 2>/dev/null && return 1
  mine=
  for i in $(find "$1" -name cgroup.procs -exec cat {} + 2>/dev/null); do
    [ "$i" = 0 ] && continue
    mine=1
    keep $i && return 1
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
if [ -n "$ACE_DRY" ]; then echo "programs $(loose | wc -l)"; units; kill $reader; rm -f $beat $gone; exit 0; fi
list=
thaw() {
  trap '' HUP INT TERM PIPE
  ok=1
  warm "$list" || ok=
  put_back "$g" || ok=
  kill $reader 2>/dev/null
  rm -f $beat $gone
  [ -n "$ok" ] && rm -f $note
}
trap thaw EXIT
trap 'exit 1' HUP INT TERM PIPE
list=$(units)
printf '%s\n' "$g" "$list" > $note || fail notes
mkdir $g && chill $g || fail group
n=0 moved=0
while [ $n -lt 20 ]; do
  now=0
  for i in $(loose); do move $i $g 2>/dev/null && now=$((now+1)); done
  moved=$((moved+now)); n=$((n+1))
  [ $now = 0 ] && break
  [ -f $gone ] && exit 1
done
count=0
while IFS= read -r u; do
  [ -n "$u" ] || continue
  [ -f $gone ] && exit 1
  chill "$u" && count=$((count+1))
done <<END
$list
END
n=0
until grep -q 'frozen 1' $g/cgroup.events; do n=$((n+1)); [ $n -gt 25 ] && fail busy; sleep 0.2; done
echo "paused $moved $count"
last= quiet=0
while [ ! -f $gone ] && [ $quiet -lt ${ACE_QUIET:-40} ]; do
  sleep 0.5 2>/dev/null || sleep 1
  now=$(cat $beat 2>/dev/null)
  if [ "$now" = "$last" ]; then quiet=$((quiet+1)); else quiet=0; fi
  last=$now
done
if thaw; then echo resumed; else echo "failed stuck"; fi
trap - EXIT
"#;

/// Ends a script that did not answer and thaws what it noted. Only what a note names is touched:
/// the groups of other distros are in the same tree.
const SWEEP: &str = r#"
stuck=
for f in $r/$me-[0-9]*; do
  [ -f "$f" ] || continue
  q=${f##*-}
  if ours $q; then
    kill $q 2>/dev/null
    k=0
    while ours $q && [ $k -lt 9 ]; do
      sleep 1; k=$((k+1))
      [ $k = 7 ] && kill -9 $q 2>/dev/null
    done
    ours $q && { stuck=1; continue; }
  fi
  [ -f "$f" ] || continue
  ok=1
  warm "$(sed 1d "$f")" || ok=
  g=$(sed -n 1p "$f")
  case "$g" in $c/$me-*) put_back "$g" || ok=;; esac
  rm -f $r/ace-rig-beat-$q $r/ace-rig-gone-$q
  if [ -n "$ok" ]; then rm -f "$f"; else stuck=1; fi
done
if [ -z "$stuck" ]; then echo swept; else echo "failed stuck"; fi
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
        (Some("failed"), Some("stuck"), _) => Err("something in it could not be let go".into()),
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
    /// None once its script has been asked in vain, so that only a sweep can let it go.
    held: Vec<(String, Option<Box<dyn Hold>>)>,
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

    /// The distros that did not go on when they were asked to.
    pub fn stuck(&self) -> Vec<String> {
        self.held.iter().filter(|(_, h)| h.is_none()).map(|(n, _)| n.clone()).collect()
    }

    /// What an earlier Ace Rig paused and could not be let go.
    pub fn adopt(&mut self, distro: &str) {
        if !self.held.iter().any(|(n, _)| n == distro) {
            self.held.push((distro.into(), None));
        }
    }

    /// This distro, or all of WSL, has been stopped: nothing in it is held any more.
    pub fn ended(&mut self, distro: Option<&str>) {
        self.held.retain(|(n, _)| distro.is_some_and(|d| d != n));
        if !self.on() {
            self.since = None;
        }
    }

    /// Pauses all of them or none.
    pub fn pause(&mut self, linux: &dyn Linux, distros: &[String]) -> Result<(), String> {
        if self.on() {
            return if self.stuck().is_empty() { Ok(()) } else { Err(still(&self.stuck())) };
        }
        if distros.is_empty() {
            return Err("No distro is running.".into());
        }
        (self.programs, self.services) = (0, 0);
        for d in distros {
            match linux.hold(d) {
                Ok((hold, programs, services)) => {
                    self.held.push((d.clone(), Some(hold)));
                    self.programs += programs;
                    self.services += services;
                }
                Err(e) => {
                    // It may have got part of the way before it stopped answering.
                    self.held.push((d.clone(), None));
                    let after = self.resume(linux).err().unwrap_or_else(|| "Nothing is paused.".into());
                    return Err(format!("{d} could not be paused: {e}. {after}"));
                }
            }
        }
        self.since = Some(Instant::now());
        Ok(())
    }

    /// Lets everything go on. What does not say that it has is still held, for the next try.
    pub fn resume(&mut self, linux: &dyn Linux) -> Result<(), String> {
        for (name, hold) in std::mem::take(&mut self.held) {
            let released = hold.is_some_and(|mut h| h.release());
            if !released && linux.sweep(&name).is_err() {
                self.held.push((name, None));
            }
        }
        if self.on() {
            return Err(still(&self.stuck()));
        }
        self.since = None;
        Ok(())
    }

    pub fn held_alive(&mut self) -> bool {
        self.held.iter_mut().all(|(_, h)| h.as_mut().is_none_or(|h| h.alive()))
    }

    /// If a script has gone without being asked, what it froze is let go by another. True when
    /// that ended the pause.
    pub fn check(&mut self, linux: &dyn Linux) -> bool {
        !self.held_alive() && self.resume(linux).is_ok()
    }
}

/// What to do about distros that did not go on. A restart costs whatever runs in WSL, so it is last.
pub fn still(names: &[String]) -> String {
    format!("{} did not say that it is running again. Press Resume again. If that does not help either, restart WSL: that ends everything running in it.", names.join(" and "))
}

pub use live::Live;

mod live {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Child, ChildStdin, Stdio};
    use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};

    /// The real WSL. It must only be used on distros that are running: this would start others.
    pub struct Live;

    /// How often the script hears from us. It gives up after about 20 seconds of silence.
    const BEAT: Duration = Duration::from_secs(3);

    struct Held {
        child: Child,
        /// Sending tells the script to let go, and so does dropping it.
        go: Option<Sender<()>>,
        lines: Receiver<String>,
    }

    impl Held {
        fn line(&self, wait: Duration) -> Option<String> {
            self.lines.recv_timeout(wait).ok()
        }
    }

    /// Has the pipe to itself, so that a write that waits holds up nobody else.
    fn keep_talking(mut input: ChildStdin) -> Sender<()> {
        let (go, told) = channel();
        std::thread::spawn(move || loop {
            match told.recv_timeout(BEAT) {
                Err(RecvTimeoutError::Timeout) => {
                    if input.write_all(b"beat\n").is_err() {
                        return;
                    }
                }
                _ => {
                    let _ = input.write_all(b"go\n");
                    return;
                }
            }
        });
        go
    }

    impl Hold for Held {
        fn release(&mut self) -> bool {
            if let Some(go) = self.go.take() {
                let _ = go.send(());
            }
            let ok = self.line(Duration::from_secs(12)).is_some_and(|l| l == "resumed");
            if !ok {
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
            let input = child.stdin.take().ok_or("no way to talk to it")?;
            let mut held = Held { go: Some(keep_talking(input)), child, lines };
            match held.line(Duration::from_secs(20)).as_deref().map(answer) {
                Some(Ok((a, b))) => Ok((Box::new(held), a, b)),
                other => {
                    // Closing the pipe thaws whatever it had frozen by then.
                    held.go = None;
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
            let out = crate::wsl::run_within(&["-d", distro, "-u", "root", "-e", "sh", "-c", &command("sweep", SWEEP)], Duration::from_secs(30))?;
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
        assert_eq!(*l.did.lock().unwrap(), ["hold a", "release a", "sweep b"]);
        assert!(p.pause(&l, &[]).is_err());
    }

    #[test]
    fn a_silent_or_dead_script_is_swept_up_after() {
        let (l, mut p) = (Fake { silent: true, ..Fake::default() }, Pause::default());
        p.pause(&l, &names(&["a"])).unwrap();
        p.resume(&l).unwrap();
        assert_eq!(l.did.lock().unwrap().last().unwrap(), "sweep a");
        // A script that went by itself is noticed and tidied up after.
        let (l, mut p) = (Fake::default(), Pause::default());
        p.pause(&l, &names(&["a"])).unwrap();
        assert!(!p.check(&l) && p.on());
        *l.dead.lock().unwrap() = true;
        assert!(p.check(&l) && !p.on());
    }

    #[test]
    fn what_does_not_go_on_stays_paused_and_can_be_tried_again() {
        let (mut l, mut p) = (Fake { silent: true, sweep_fails: true, ..Fake::default() }, Pause::default());
        p.pause(&l, &names(&["a", "b"])).unwrap();
        let e = p.resume(&l).unwrap_err();
        assert!(e.find("Press Resume again").unwrap() < e.find("restart WSL: that ends everything").unwrap());
        assert!(p.on() && p.since.is_some() && p.stuck() == names(&["a", "b"]));
        // It is not asked for over and over by itself, and pausing says what is the matter.
        assert!(p.held_alive() && !p.check(&l));
        assert!(p.pause(&l, &names(&["a"])).unwrap_err().contains("Press Resume again"));
        l.sweep_fails = false;
        p.resume(&l).unwrap();
        assert!(!p.on() && p.stuck().is_empty() && p.since.is_none());
        assert_eq!(l.did.lock().unwrap().iter().rev().take(2).collect::<Vec<_>>(), ["sweep b", "sweep a"]);
    }

    #[test]
    fn a_pause_that_fails_half_way_and_cannot_be_undone_says_so() {
        let (l, mut p) = (Fake { sweep_fails: true, ..Fake::default() }, Pause::default());
        l.refuses.borrow_mut().push("b".into());
        let e = p.pause(&l, &names(&["a", "b"])).unwrap_err();
        assert!(!e.contains("Nothing is paused") && e.contains("Press Resume again"));
        assert_eq!(p.stuck(), ["b"]);
    }

    #[test]
    fn a_stop_ends_what_was_held() {
        let (l, mut p) = (Fake::default(), Pause::default());
        p.pause(&l, &names(&["a", "b"])).unwrap();
        p.ended(Some("a"));
        assert!(p.on());
        p.ended(None);
        assert!(!p.on());
        p.adopt("a");
        p.adopt("a");
        assert_eq!(p.stuck(), ["a"]);
    }

    #[test]
    fn leaves_out_what_other_programs_run_and_version_1() {
        let d = |name: &str, state: &str, version: &str| crate::wsl::Distro { name: name.into(), state: state.into(), version: version.into(), ..Default::default() };
        let all = [d("Ubuntu", "Running", "2"), d("docker-desktop-data", "Running", "2"), d("Rancher-Desktop", "Running", "2"), d("podman-machine-default", "Running", "2"), d("old", "Running", "1"), d("off", "Stopped", "2")];
        assert_eq!(split(&all), (names(&["Ubuntu"]), names(&["docker-desktop-data", "Rancher-Desktop", "podman-machine-default", "old"])));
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
        assert!(HOLD.find("trap thaw EXIT").unwrap() < HOLD.find("mkdir $g &&").unwrap());
        assert!(HOLD.contains("/init|*/systemd|") && HOLD.contains("WATCHDOG_USEC"));
    }
}

#[cfg(all(test, windows))]
mod scripts;
