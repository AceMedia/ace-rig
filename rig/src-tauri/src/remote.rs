//! Other computers, watched over SSH: the processor, memory, disk and network of the hosts the
//! user chose, for the Computers page and the dashboard's Computer tile.
//!
//! Only hosts named in the user's own `~/.ssh/config` can be chosen, and each is reached with
//! the system's `ssh` in batch mode: it uses the keys and settings that file gives, and where
//! it would have asked for a password or about a host key it fails instead, with ssh's own
//! reason as the note. Nothing is installed on the host. One connection per host stays open and
//! runs a small loop that prints what `/proc` and `df` say every two seconds, so this reads
//! Linux hosts; another system answers with nothing and is shown as not readable.

use crate::AppState;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Remote {
    /// The hosts to watch, by their names in `~/.ssh/config`.
    pub hosts: Vec<String>,
}

const MOST_HOSTS: usize = 12;
/// Seconds between a host's readings.
const EVERY: u64 = 2;
/// How long a host that failed is left alone before the next try.
const AGAIN: Duration = Duration::from_secs(30);

/// What one host last said.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Reading {
    pub host: String,
    /// It answers now.
    pub up: bool,
    /// Why not, in ssh's own words, or that it is being reached.
    pub note: Option<String>,
    /// Share of all its threads in use, 0 to 1.
    pub cpu: f64,
    pub cores: u32,
    pub load: f64,
    pub mem_total: u64,
    pub mem_used: u64,
    /// Of the filesystem at `/`.
    pub disk_total: u64,
    pub disk_used: u64,
    /// Bytes a second, all interfaces but the loopback.
    pub net_rx: f64,
    pub net_tx: f64,
    pub uptime_s: u64,
}

/// A name that can be handed to ssh as a host and nothing else: never an option, a command or
/// a pattern.
fn plain(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// The hosts an ssh config names outright. Patterns, such as `*` or `web-?`, are not hosts.
fn named(config: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for line in config.lines() {
        let line = line.trim();
        let Some((word, rest)) = line.split_once(|c: char| c.is_whitespace() || c == '=') else { continue };
        if !word.eq_ignore_ascii_case("host") {
            continue;
        }
        for name in rest.trim_start_matches('=').split_whitespace() {
            let name = name.trim_matches('"');
            if plain(name) && !found.iter().any(|f| f == name) {
                found.push(name.to_string());
            }
        }
    }
    found
}

/// The hosts in the user's own ssh config.
pub fn known() -> Vec<String> {
    let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) else { return Vec::new() };
    std::fs::read_to_string(std::path::Path::new(&home).join(".ssh").join("config")).map(|t| named(&t)).unwrap_or_default()
}

/// The chosen hosts that can be watched: named in the config, each once, and not too many.
fn wanted(chosen: &[String], known: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for h in chosen {
        if known.contains(h) && !out.contains(h) && out.len() < MOST_HOSTS {
            out.push(h.clone());
        }
    }
    out
}

/// What the host runs: one block every two seconds, between `@@` and `..`. Plain `sh`, and
/// nothing that is not on every Linux.
const LOOP: &str = "while :; do echo @@; grep '^cpu' /proc/stat; grep -E '^(MemTotal|MemAvailable):' /proc/meminfo; echo load $(cut -d' ' -f1 /proc/loadavg); echo up $(cut -d. -f1 /proc/uptime); df -Pk / | tail -1 | awk '{print \"disk\",$2,$3}'; sed 's/:/ /' /proc/net/dev | awk 'NR>2 && $1!=\"lo\" {rx+=$2; tx+=$10} END {printf \"net %.0f %.0f\\n\",rx,tx}'; echo ..; sleep 2; done";

/// The counters of one block. Rates come from two of them.
#[derive(Clone, Debug, Default, PartialEq)]
struct Raw {
    busy: u64,
    all: u64,
    cores: u32,
    mem_total: u64,
    mem_free: u64,
    load: f64,
    uptime_s: u64,
    disk_total: u64,
    disk_used: u64,
    rx: u64,
    tx: u64,
}

/// One block of the loop's output. None when it is not what a Linux says.
fn parse(block: &[String]) -> Option<Raw> {
    let mut r = Raw::default();
    let mut seen = 0;
    for line in block {
        let mut w = line.split_whitespace();
        let Some(first) = w.next() else { continue };
        let n: Vec<u64> = w.clone().filter_map(|x| x.parse().ok()).collect();
        match first {
            "cpu" if n.len() >= 4 => {
                // user nice system idle iowait irq softirq steal: idle and iowait are not work.
                r.all = n.iter().take(8).sum();
                r.busy = r.all - n[3] - n.get(4).copied().unwrap_or(0);
                seen |= 1;
            }
            c if c.len() > 3 && c.starts_with("cpu") && c[3..].chars().all(|d| d.is_ascii_digit()) => r.cores += 1,
            "MemTotal:" => (r.mem_total, seen) = (n.first()? * 1024, seen | 2),
            "MemAvailable:" => r.mem_free = n.first()? * 1024,
            "load" => r.load = w.next().and_then(|x| x.parse().ok()).unwrap_or(0.0),
            "up" => r.uptime_s = n.first().copied().unwrap_or(0),
            "disk" if n.len() >= 2 => (r.disk_total, r.disk_used) = (n[0] * 1024, n[1] * 1024),
            "net" if n.len() >= 2 => (r.rx, r.tx) = (n[0], n[1]),
            _ => {}
        }
    }
    (seen == 3).then_some(r)
}

/// A reading from two blocks, `secs` apart. A counter that went backwards, as after a restart
/// of the host, counts as nothing rather than as a great deal.
fn reading(host: &str, before: &Raw, now: &Raw, secs: f64) -> Reading {
    let all = now.all.saturating_sub(before.all);
    let rate = |a: u64, b: u64| if secs > 0.0 { b.saturating_sub(a) as f64 / secs } else { 0.0 };
    Reading {
        host: host.into(),
        up: true,
        note: None,
        cpu: if all > 0 { (now.busy.saturating_sub(before.busy) as f64 / all as f64).clamp(0.0, 1.0) } else { 0.0 },
        cores: now.cores,
        load: now.load,
        mem_total: now.mem_total,
        mem_used: now.mem_total.saturating_sub(now.mem_free),
        disk_total: now.disk_total,
        disk_used: now.disk_used,
        net_rx: rate(before.rx, now.rx),
        net_tx: rate(before.tx, now.tx),
        uptime_s: now.uptime_s,
    }
}

/// ssh's last word on why it stopped, without what only its author needs.
fn reason(said: &str) -> String {
    let line = said.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("Warning: Permanently added")).last().unwrap_or("The connection ended.");
    line.chars().filter(|c| !c.is_control()).take(160).collect()
}

type Readings = Arc<Mutex<HashMap<String, Reading>>>;

fn readings() -> &'static Readings {
    static ALL: std::sync::OnceLock<Readings> = std::sync::OnceLock::new();
    ALL.get_or_init(Default::default)
}

/// The hosts being watched. A follower whose host is no longer among them ends.
fn watched() -> &'static Mutex<Vec<String>> {
    static NOW: Mutex<Vec<String>> = Mutex::new(Vec::new());
    &NOW
}

fn still(host: &str) -> bool {
    watched().lock().unwrap_or_else(|e| e.into_inner()).iter().any(|h| h == host)
}

fn set(host: &str, r: Reading) {
    readings().lock().unwrap_or_else(|e| e.into_inner()).insert(host.into(), r);
}

fn down(host: &str, note: &str) -> Reading {
    Reading { host: host.into(), note: Some(note.into()), ..Reading::default() }
}

fn ssh(host: &str) -> std::io::Result<Child> {
    let mut c = Command::new("ssh");
    // Batch mode: where it would ask for a password or about a host key, it fails instead.
    c.args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=6", "-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=2", "--", host, LOOP]);
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c.spawn()
}

/// Reads one host until its connection ends, then says why.
fn follow(host: String, mut child: Child) {
    let out = child.stdout.take();
    let err = child.stderr.take();
    let said = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = err {
            let _ = e.by_ref().take(8192).read_to_string(&mut s);
        }
        s
    });
    let (mut block, mut before): (Vec<String>, Option<(Raw, Instant)>) = (Vec::new(), None);
    let mut strange = 0;
    if let Some(out) = out {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if !still(&host) {
                break;
            }
            match line.trim() {
                "@@" => block.clear(),
                ".." => match parse(&block) {
                    Some(now) => {
                        let at = Instant::now();
                        // The first block has nothing to be compared with: it comes as it is.
                        let (was, secs) = before.as_ref().map_or((now.clone(), 0.0), |(r, t)| (r.clone(), at.duration_since(*t).as_secs_f64()));
                        set(&host, reading(&host, &was, &now, secs));
                        before = Some((now, at));
                    }
                    None => {
                        strange += 1;
                        if strange >= 2 {
                            set(&host, down(&host, "It answers, but not as a Linux does, so there is nothing to read."));
                        }
                    }
                },
                _ if block.len() < 400 => block.push(line),
                _ => {}
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    let said = said.join().unwrap_or_default();
    if still(&host) {
        set(&host, down(&host, &reason(&said)));
    }
}

fn chosen(app: &AppHandle) -> Vec<String> {
    app.state::<AppState>().settings.lock().unwrap().remote.hosts.clone()
}

/// What the pages show: every host that could be chosen, those that are, and what they say.
#[derive(Serialize, Clone)]
pub struct State {
    known: Vec<String>,
    hosts: Vec<String>,
    readings: Vec<Reading>,
}

fn now(hosts: &[String]) -> Vec<Reading> {
    let all = readings().lock().unwrap_or_else(|e| e.into_inner());
    hosts.iter().map(|h| all.get(h).cloned().unwrap_or_else(|| down(h, "Reaching it..."))).collect()
}

fn state(app: &AppHandle) -> State {
    let known = known();
    let hosts = wanted(&chosen(app), &known);
    State { readings: now(&hosts), known, hosts }
}

#[tauri::command(async)]
pub fn remote_state(app: AppHandle) -> State {
    state(&app)
}

/// Chooses the hosts to watch. Only names from the user's ssh config are taken.
#[tauri::command(async)]
pub fn remote_set(app: AppHandle, window: WebviewWindow, hosts: Vec<String>) -> Result<State, String> {
    crate::only_main(&window)?;
    let hosts = wanted(&hosts, &known());
    {
        let st = app.state::<AppState>();
        let mut s = st.settings.lock().unwrap();
        let before = std::mem::replace(&mut s.remote, Remote { hosts });
        if let Err(e) = crate::store_settings(&s) {
            s.remote = before;
            return Err(e);
        }
    }
    Ok(state(&app))
}

/// Keeps one connection to each chosen host, and tells the pages what they say.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    // `--watch ace` watches that host for this run without saving it, for testing. It has to be
    // one the ssh config names, like any other.
    if let Some(host) = std::env::args().skip_while(|a| a != "--watch").nth(1) {
        let hosts = wanted(&[host], &known());
        if !hosts.is_empty() {
            app.state::<AppState>().settings.lock().unwrap().remote.hosts = hosts;
        }
    }
    std::thread::spawn(move || {
        // Host to: its follower, and when it was last started.
        let mut running: HashMap<String, (std::thread::JoinHandle<()>, Instant)> = HashMap::new();
        let mut last: Vec<String> = Vec::new();
        std::thread::sleep(Duration::from_secs(4));
        loop {
            let hosts = if chosen(&app).is_empty() { Vec::new() } else { wanted(&chosen(&app), &known()) };
            // A host no longer chosen: its reading goes, and its follower ends at its next line.
            *watched().lock().unwrap_or_else(|e| e.into_inner()) = hosts.clone();
            readings().lock().unwrap_or_else(|e| e.into_inner()).retain(|h, _| hosts.contains(h));
            for h in &hosts {
                let free = running.get(h).is_none_or(|(t, at)| t.is_finished() && at.elapsed() >= AGAIN);
                if !free {
                    continue;
                }
                if !running.contains_key(h) {
                    set(h, down(h, "Reaching it..."));
                }
                let host = h.clone();
                let thread = match ssh(h) {
                    Ok(child) => std::thread::spawn(move || follow(host, child)),
                    Err(e) => {
                        set(h, down(h, &format!("ssh could not be started: {e}")));
                        std::thread::spawn(|| {})
                    }
                };
                running.insert(h.clone(), (thread, Instant::now()));
            }
            running.retain(|h, (t, _)| hosts.contains(h) || !t.is_finished());
            if !hosts.is_empty() || !last.is_empty() {
                let _ = app.emit("remote", now(&hosts));
            }
            last = hosts;
            std::thread::sleep(Duration::from_secs(EVERY));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> Vec<String> {
        s.lines().map(|l| l.trim().to_string()).collect()
    }

    #[test]
    fn only_hosts_named_outright_can_be_chosen() {
        let config = "# mine\nHost ace pi-2\n  HostName 10.0.0.5\nhost=web.example\nHost *\n  User me\nHost web-? !bad\nHost \"quoted\"\nMatch host x\nHost -oProxyCommand=calc\nHost ace\n";
        assert_eq!(named(config), ["ace", "pi-2", "web.example", "quoted"]);
        assert!(!plain("-oProxyCommand=calc") && !plain("a b") && !plain("a;b") && !plain("") && !plain("$(x)") && !plain(&"a".repeat(65)));
        // What is chosen is kept only while the config still names it.
        let known = named(config);
        assert_eq!(wanted(&["pi-2".into(), "gone".into(), "ace".into(), "pi-2".into()], &known), ["pi-2", "ace"]);
        let many: Vec<String> = (0..20).map(|i| format!("h{i}")).collect();
        assert_eq!(wanted(&many, &many).len(), MOST_HOSTS);
    }

    const ONE: &str = "cpu  1000 0 500 8000 500 0 0 0 0 0\ncpu0 500 0 250 4000 250 0 0 0 0 0\ncpu1 500 0 250 4000 250 0 0 0 0 0\nMemTotal:        8000000 kB\nMemAvailable:    6000000 kB\nload 0.42\nup 86400\ndisk 100000 25000\nnet 1000 2000";
    const TWO: &str = "cpu  1300 0 600 8500 600 0 0 0 0 0\ncpu0 650 0 300 4250 300 0 0 0 0 0\ncpu1 650 0 300 4250 300 0 0 0 0 0\nMemTotal:        8000000 kB\nMemAvailable:    5000000 kB\nload 1.5\nup 86402\ndisk 100000 26000\nnet 5000 2400";

    #[test]
    fn two_blocks_make_a_reading() {
        let (a, b) = (parse(&lines(ONE)).unwrap(), parse(&lines(TWO)).unwrap());
        assert_eq!((a.cores, a.all, a.busy), (2, 10000, 1500));
        let r = reading("ace", &a, &b, 2.0);
        // 1000 more in all, 400 of them work.
        assert!((r.cpu - 0.4).abs() < 1e-9, "{}", r.cpu);
        assert_eq!((r.cores, r.load, r.uptime_s, r.up), (2, 1.5, 86402, true));
        assert_eq!((r.mem_total, r.mem_used), (8_000_000 * 1024, 3_000_000 * 1024));
        assert_eq!((r.disk_total, r.disk_used), (100_000 * 1024, 26_000 * 1024));
        assert_eq!((r.net_rx, r.net_tx), (2000.0, 200.0));
        // The first block alone, and counters that went back: nothing, not nonsense.
        let first = reading("ace", &a, &a, 0.0);
        assert_eq!((first.cpu, first.net_rx, first.mem_total), (0.0, 0.0, 8_000_000 * 1024));
        let back = reading("ace", &b, &a, 2.0);
        assert_eq!((back.cpu, back.net_rx, back.net_tx), (0.0, 0.0, 0.0));
    }

    #[test]
    fn what_is_not_a_linux_gives_no_reading() {
        assert_eq!(parse(&lines("'grep' is not recognized as an internal or external command")), None);
        assert_eq!(parse(&lines("load 0.1\nup 5")), None);
        assert_eq!(parse(&[]), None);
        // Without the lines that are not everywhere, it is still a reading.
        assert!(parse(&lines("cpu 1 2 3 4\nMemTotal: 5 kB")).is_some());
    }

    #[test]
    fn the_reason_is_sshs_last_word() {
        assert_eq!(reason("Warning: Permanently added 'x' to the list of known hosts.\r\nme@ace: Permission denied (publickey).\r\n"), "me@ace: Permission denied (publickey).");
        assert_eq!(reason(""), "The connection ended.");
        assert_eq!(reason(&"x".repeat(500)).len(), 160);
    }

    #[test]
    fn the_loop_asks_only_to_read() {
        // Nothing in what the host is given writes, removes or fetches.
        for word in ["rm ", "mv ", " > ", ">>", "curl", "wget", "sudo", "tee ", "chmod"] {
            assert!(!LOOP.contains(word), "{word}");
        }
    }
}
