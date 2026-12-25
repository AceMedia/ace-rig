//! Everything that talks to WSL: wsl.exe, the Lxss registry key and .wslconfig.

use serde::Serialize;
use std::path::PathBuf;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

#[derive(Serialize, Clone, Default, Debug)]
pub struct Distro {
    pub name: String,
    pub state: String,
    pub version: String,
    pub is_default: bool,
    pub disk_bytes: u64,
    pub path: String,
}

fn wsl_exe() -> PathBuf {
    let root = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    PathBuf::from(root).join("System32").join("wsl.exe")
}

pub fn hidden(args: &[&str]) -> Command {
    let mut c = Command::new(wsl_exe());
    c.args(args);
    #[cfg(windows)]
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

/// wsl.exe prints UTF-16LE for its own messages.
fn decode(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes.iter().skip(1).step_by(2).take(8).all(|b| *b == 0) {
        let units: Vec<u16> = bytes.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

pub fn run(args: &[&str]) -> Result<String, String> {
    let out = hidden(args).output().map_err(|e| format!("could not run wsl.exe: {e}"))?;
    let text = decode(&out.stdout);
    if out.status.success() {
        Ok(text)
    } else {
        let err = decode(&out.stderr);
        Err(if err.trim().is_empty() { text.trim().to_string() } else { err.trim().to_string() })
    }
}

/// The same, given up on after a while.
pub fn run_within(args: &[&str], wait: std::time::Duration) -> Result<String, String> {
    within(hidden(args), wait)
}

fn within(mut command: Command, wait: std::time::Duration) -> Result<String, String> {
    use std::io::Read;
    use std::process::Stdio;
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| format!("could not run wsl.exe: {e}"))?;
    let mut out = child.stdout.take().ok_or("no answer from wsl.exe")?;
    let (send, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = out.read_to_end(&mut bytes);
        let _ = send.send(decode(&bytes));
    });
    let text = answer.recv_timeout(wait);
    if text.is_err() {
        let _ = child.kill();
    }
    let status = child.wait();
    let text = text.map_err(|_| "WSL did not answer in time.".to_string())?;
    if status.is_ok_and(|s| s.success()) {
        Ok(text)
    } else {
        Err(if text.trim().is_empty() { "WSL reported an error.".into() } else { text.trim().to_string() })
    }
}

pub fn spawn(args: &[&str]) -> Result<(), String> {
    hidden(args).spawn().map(|_| ()).map_err(|e| format!("could not run wsl.exe: {e}"))
}

/// Open an interactive shell for a distro in its own console window.
pub fn open_shell(name: &str) -> Result<(), String> {
    let mut c = Command::new(wsl_exe());
    c.args(["-d", name, "--cd", "~"]);
    #[cfg(windows)]
    c.creation_flags(CREATE_NEW_CONSOLE);
    c.spawn().map(|_| ()).map_err(|e| format!("could not open a shell: {e}"))
}

#[cfg(windows)]
fn registry_distros() -> Vec<(String, String)> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let mut out = Vec::new();
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(lxss) = hkcu.open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Lxss") {
        for id in lxss.enum_keys().flatten() {
            if let Ok(k) = lxss.open_subkey(&id) {
                let name: String = k.get_value("DistributionName").unwrap_or_default();
                let base: String = k.get_value("BasePath").unwrap_or_default();
                if !name.is_empty() {
                    out.push((name, base.trim_start_matches("\\\\?\\").to_string()));
                }
            }
        }
    }
    out
}
#[cfg(not(windows))]
fn registry_distros() -> Vec<(String, String)> {
    Vec::new()
}

/// Is WSL set up here? wsl.exe itself proves nothing: Windows ships it as a stub that offers to
/// install the rest. One of WSL's services, or a registered distro, does. Starts nothing.
#[cfg(windows)]
pub fn installed() -> bool {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    ["WSLService", "LxssManager"].iter().any(|s| hklm.open_subkey(format!("SYSTEM\\CurrentControlSet\\Services\\{s}")).is_ok()) || !registry_distros().is_empty()
}
#[cfg(not(windows))]
pub fn installed() -> bool {
    false
}

/// Listing distros does not start the WSL virtual machine.
pub fn list_distros() -> Vec<Distro> {
    let reg = registry_distros();
    let text = match run_within(&["--list", "--verbose"], std::time::Duration::from_secs(15)) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for line in text.lines().skip(1) {
        let line = line.trim_end();
        if line.trim().is_empty() {
            continue;
        }
        let is_default = line.trim_start().starts_with('*');
        let rest = line.trim_start().trim_start_matches('*').trim();
        let parts: Vec<&str> = rest.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        let version = parts[parts.len() - 1].to_string();
        let state = parts[parts.len() - 2].to_string();
        let name = parts[..parts.len() - 2].join(" ");
        let path = reg.iter().find(|(n, _)| n.eq_ignore_ascii_case(&name)).map(|(_, p)| p.clone()).unwrap_or_default();
        let disk_bytes = if path.is_empty() {
            0
        } else {
            std::fs::metadata(PathBuf::from(&path).join("ext4.vhdx")).map(|m| m.len()).unwrap_or(0)
        };
        out.push(Distro { name, state, version, is_default, disk_bytes, path });
    }
    out
}

// ---------- distro tools ----------

/// A name WSL accepts for a distro, and that is safe to pass on a command line.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// A full Windows path on a drive (C:\...), with nothing that could be read as an option.
pub fn valid_path(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') && !path.contains('"') && !path.chars().any(|c| c.is_control())
}

/// A backup file: a tar archive, or a copy of the virtual disk.
pub fn backup_kind(file: &str) -> Option<&'static str> {
    let lower = file.to_ascii_lowercase();
    if lower.ends_with(".tar") {
        Some("tar")
    } else if lower.ends_with(".vhdx") {
        Some("vhd")
    } else {
        None
    }
}

/// Arguments for `wsl --export`.
pub fn export_args<'a>(name: &'a str, file: &'a str) -> Vec<&'a str> {
    let mut a = vec!["--export", name, file];
    if backup_kind(file) == Some("vhd") {
        a.push("--vhd");
    }
    a
}

/// Arguments for `wsl --import`.
pub fn import_args<'a>(name: &'a str, folder: &'a str, file: &'a str) -> Vec<&'a str> {
    let mut a = vec!["--import", name, folder, file, "--version", "2"];
    if backup_kind(file) == Some("vhd") {
        a.push("--vhd");
    }
    a
}

// ---------- .wslconfig ----------

pub fn wslconfig_path() -> PathBuf {
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".wslconfig")
}

fn section_of(line: &str) -> Option<String> {
    let t = line.trim();
    if t.starts_with('[') {
        t.find(']').map(|e| t[1..e].trim().to_lowercase())
    } else {
        None
    }
}

fn key_of(line: &str) -> Option<(String, String)> {
    let t = line.trim();
    if t.is_empty() || t.starts_with('#') || t.starts_with(';') || t.starts_with('[') {
        return None;
    }
    let eq = t.find('=')?;
    Some((t[..eq].trim().to_string(), t[eq + 1..].trim().to_string()))
}

/// Every key in the file as (section, key, value). Section and key names keep their case.
pub fn parse_ini(text: &str) -> Vec<(String, String, String)> {
    let mut section = String::new();
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some(s) = section_of(line) {
            section = s;
        } else if let Some((k, v)) = key_of(line) {
            out.push((section.clone(), k, v));
        }
    }
    out
}

/// Set (Some) or remove (None) keys, leaving every other line and comment as it was.
pub fn apply_ini(text: &str, changes: &[(String, String, Option<String>)]) -> String {
    let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
    for (section, key, value) in changes {
        let section_l = section.to_lowercase();
        let mut start = None;
        for (i, l) in lines.iter().enumerate() {
            if section_of(l).as_deref() == Some(section_l.as_str()) {
                start = Some(i);
                break;
            }
        }
        let start = match (start, value) {
            (Some(s), _) => s,
            (None, None) => continue,
            (None, Some(_)) => {
                if lines.last().map(|l| !l.trim().is_empty()).unwrap_or(false) {
                    lines.push(String::new());
                }
                lines.push(format!("[{section}]"));
                lines.len() - 1
            }
        };
        let mut end = lines.len();
        for i in start + 1..lines.len() {
            if section_of(&lines[i]).is_some() {
                end = i;
                break;
            }
        }
        let found = (start + 1..end).find(|i| key_of(&lines[*i]).map(|(k, _)| k.eq_ignore_ascii_case(key)).unwrap_or(false));
        match (found, value) {
            (Some(i), Some(v)) => lines[i] = format!("{key}={v}"),
            (Some(i), None) => {
                lines.remove(i);
            }
            (None, Some(v)) => {
                let mut at = end;
                while at > start + 1 && lines[at - 1].trim().is_empty() {
                    at -= 1;
                }
                lines.insert(at, format!("{key}={v}"));
            }
            (None, None) => {}
        }
    }
    let mut out = lines.join("\r\n");
    out.push_str("\r\n");
    out
}

pub fn read_config_text() -> String {
    std::fs::read_to_string(wslconfig_path()).unwrap_or_default()
}

pub fn write_changes(changes: &[(String, String, Option<String>)]) -> Result<(), String> {
    let text = read_config_text();
    let next = apply_ini(&text, changes);
    std::fs::write(wslconfig_path(), next).map_err(|e| format!("could not write .wslconfig: {e}"))
}

/// (memory in GB, processors) as configured, or None where WSL's default applies.
pub fn limits(text: &str) -> (Option<f64>, Option<u32>) {
    let mut mem = None;
    let mut cpu = None;
    for (s, k, v) in parse_ini(text) {
        if s != "wsl2" {
            continue;
        }
        if k.eq_ignore_ascii_case("memory") {
            let up = v.to_uppercase();
            let digits: String = up.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
            if let Ok(n) = digits.parse::<f64>() {
                mem = Some(if up.ends_with("MB") { n / 1024.0 } else { n });
            }
        } else if k.eq_ignore_ascii_case("processors") {
            cpu = v.parse::<u32>().ok();
        }
    }
    (mem, cpu)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On other programs, so that no distro is woken.
    #[cfg(windows)]
    #[test]
    fn a_command_is_given_up_on_and_a_failure_is_one() {
        use std::time::{Duration, Instant};
        let cmd = |what: &str| {
            let mut c = Command::new("cmd.exe");
            c.args(["/d", "/c", what]).creation_flags(CREATE_NO_WINDOW);
            c
        };
        assert_eq!(within(cmd("echo yes"), Duration::from_secs(30)).unwrap().trim(), "yes");
        assert_eq!(within(cmd("echo no& exit 3"), Duration::from_secs(30)).unwrap_err(), "no");
        assert!(within(cmd("exit 3"), Duration::from_secs(30)).is_err());
        let mut slow = Command::new("ping.exe");
        slow.args(["-n", "30", "127.0.0.1"]).creation_flags(CREATE_NO_WINDOW);
        let at = Instant::now();
        assert!(within(slow, Duration::from_millis(300)).unwrap_err().contains("in time"));
        assert!(at.elapsed() < Duration::from_secs(15));
    }
    #[test]
    fn distro_names_and_paths() {
        assert!(valid_name("Ubuntu-24.04") && valid_name("ace_dev"));
        assert!(!valid_name("") && !valid_name("--unregister") && !valid_name("a b") && !valid_name("a;b"));
        assert!(valid_path(r"D:\WSL\ace") && valid_path("C:/x/y.tar"));
        assert!(!valid_path("--vhd") && !valid_path(r"\\server\share") && !valid_path("C:\\a\"b") && !valid_path("relative\\x"));
    }

    #[test]
    fn backup_arguments() {
        assert_eq!(export_args("ace", r"D:\b\ace.tar"), ["--export", "ace", r"D:\b\ace.tar"]);
        assert_eq!(export_args("ace", r"D:\b\ace.VHDX"), ["--export", "ace", r"D:\b\ace.VHDX", "--vhd"]);
        assert_eq!(import_args("new", r"D:\d\new", r"D:\b\ace.tar"), ["--import", "new", r"D:\d\new", r"D:\b\ace.tar", "--version", "2"]);
        assert_eq!(backup_kind("x.zip"), None);
    }

    #[test]
    fn keeps_other_lines_and_comments() {
        let src = "# mine\r\n[wsl2]\r\nmemory=8GB\r\n# keep\r\nswap=0\r\n\r\n[experimental]\r\nsparseVhd=true\r\n";
        let out = apply_ini(src, &[("wsl2".into(), "memory".into(), Some("12GB".into())), ("wsl2".into(), "processors".into(), Some("6".into()))]);
        assert!(out.contains("# mine"));
        assert!(out.contains("# keep"));
        assert!(out.contains("memory=12GB"));
        assert!(out.contains("swap=0"));
        assert!(out.contains("sparseVhd=true"));
        let pos_proc = out.find("processors=6").unwrap();
        assert!(pos_proc < out.find("[experimental]").unwrap());
    }

    #[test]
    fn creates_section_and_removes_keys() {
        let out = apply_ini("", &[("wsl2".into(), "memory".into(), Some("4GB".into()))]);
        assert_eq!(out, "[wsl2]\r\nmemory=4GB\r\n");
        let out = apply_ini(&out, &[("wsl2".into(), "MEMORY".into(), None)]);
        assert_eq!(out, "[wsl2]\r\n");
    }

    #[test]
    fn reads_limits() {
        assert_eq!(limits("[wsl2]\nmemory=2048MB\nprocessors=4\n"), (Some(2.0), Some(4)));
        assert_eq!(limits("[other]\nmemory=8GB\n"), (None, None));
    }
}
