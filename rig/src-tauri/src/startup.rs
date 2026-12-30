//! What starts with Windows, and turning an entry off the way Task Manager does.
//!
//! Task Manager never removes an entry. It writes a small record under StartupApproved whose
//! first byte says whether the entry may run, followed by the time it was turned off. Using
//! the same record keeps the two in agreement and makes every change reversible.

use crate::reg::{Data, Reg, Root};
use serde::Serialize;
use std::path::{Path, PathBuf};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const ADMIN: &str = "This starts for everyone who uses this PC, so changing it needs an administrator. Task Manager can do it.";

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct StartupItem {
    /// Stays the same between calls: where the entry lives, then its name there.
    pub id: String,
    pub name: String,
    /// Empty when the program's file does not say.
    pub publisher: String,
    pub command: String,
    /// Where the entry is kept, in words.
    pub source: String,
    pub enabled: bool,
    pub locked: Option<String>,
}

/// One place Windows starts programs from.
struct Place {
    id: &'static str,
    source: &'static str,
    root: Root,
    /// The Run key, or None for a Startup folder.
    run: Option<&'static str>,
    /// The key under StartupApproved.
    approved: &'static str,
}

const PLACES: [Place; 5] = [
    Place { id: "run", source: "Registry, just you", root: Root::User, run: Some(RUN), approved: "Run" },
    Place { id: "folder", source: "Startup folder, just you", root: Root::User, run: None, approved: "StartupFolder" },
    Place { id: "machine", source: "Registry, everyone", root: Root::Machine, run: Some(RUN), approved: "Run" },
    Place { id: "machine32", source: "Registry, everyone (32-bit)", root: Root::Machine, run: Some(RUN32), approved: "Run32" },
    Place { id: "machine_folder", source: "Startup folder, everyone", root: Root::Machine, run: None, approved: "StartupFolder" },
];

/// The two Startup folders: the user's and everyone's.
#[derive(Default)]
pub struct Folders {
    pub user: Option<PathBuf>,
    pub machine: Option<PathBuf>,
}

/// An even first byte lets the entry run, an odd one does not. No record means it runs.
fn allowed(record: Option<&Data>) -> bool {
    !matches!(record, Some(Data::Bytes(b)) if b.first().is_some_and(|f| f & 1 == 1))
}

/// The record Task Manager would leave: the flag, and when it was turned off (zero when on).
fn record(old: Option<&Data>, enabled: bool, now: u64) -> Data {
    let flag = match old {
        Some(Data::Bytes(b)) if !b.is_empty() => b[0],
        _ => 2,
    };
    let mut bytes = vec![if enabled { flag & !1 } else { flag | 1 }, 0, 0, 0];
    bytes.extend_from_slice(&(if enabled { 0 } else { now }).to_le_bytes());
    Data::Bytes(bytes)
}

fn approved_key(place: &Place) -> String {
    format!(r"{APPROVED}\{}", place.approved)
}

/// The names Windows would start from a Startup folder.
fn folder_entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.eq_ignore_ascii_case("desktop.ini"))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

/// The entries of every place, as (place, name there, command). For a folder the command is
/// the full path of the file in it.
fn entries(reg: &dyn Reg, folders: &Folders) -> Vec<(&'static Place, String, String)> {
    let mut out = Vec::new();
    for place in &PLACES {
        match place.run {
            Some(key) => {
                let mut values = reg.values(place.root, key);
                values.sort_by_key(|v| v.0.to_lowercase());
                out.extend(values.into_iter().filter(|(n, _)| !n.is_empty()).filter_map(|(n, d)| Some((place, n, d.text()?.to_string()))));
            }
            None => {
                let dir = if place.root == Root::User { &folders.user } else { &folders.machine };
                if let Some(dir) = dir {
                    out.extend(folder_entries(dir).into_iter().map(|n| (place, n.clone(), dir.join(n).to_string_lossy().into_owned())));
                }
            }
        }
    }
    out
}

/// `look` turns a command, or a file in a Startup folder, into (command to show, publisher).
fn list_with(reg: &dyn Reg, folders: &Folders, look: impl Fn(&str, bool) -> (String, String)) -> Vec<StartupItem> {
    entries(reg, folders)
        .into_iter()
        .map(|(place, name, command)| {
            let enabled = allowed(reg.get(place.root, &approved_key(place), &name).as_ref());
            let (command, publisher) = look(&command, place.run.is_none());
            let shown = match place.run {
                None => Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| name.clone()),
                Some(_) => name.clone(),
            };
            StartupItem {
                id: format!("{}:{name}", place.id),
                name: shown,
                publisher,
                command,
                source: place.source.into(),
                enabled,
                locked: (place.root == Root::Machine).then(|| ADMIN.into()),
            }
        })
        .collect()
}

/// Only an entry that is there now can be changed, so a window cannot name anything else.
fn set_with(reg: &dyn Reg, folders: &Folders, id: &str, enabled: bool, now: u64) -> Result<(), String> {
    let (place, name, _) = entries(reg, folders)
        .into_iter()
        .find(|(p, n, _)| id.strip_prefix(p.id).and_then(|r| r.strip_prefix(':')) == Some(n.as_str()))
        .ok_or("That startup entry is no longer there.")?;
    if place.root == Root::Machine {
        return Err(ADMIN.into());
    }
    let key = approved_key(place);
    let old = reg.get(Root::User, &key, &name);
    if old.as_ref().is_some_and(|d| !matches!(d, Data::Bytes(b) if !b.is_empty())) {
        return Err("Windows keeps this entry's state in a way Ace Rig does not know.".into());
    }
    if allowed(old.as_ref()) == enabled {
        return Ok(());
    }
    reg.set(&key, &name, &record(old.as_ref(), enabled, now))?;
    if allowed(reg.get(Root::User, &key, &name).as_ref()) != enabled {
        return Err("Windows did not keep the change.".into());
    }
    Ok(())
}

/// The program a command line starts. Without quotes the path may hold spaces, so the longest
/// reading is not assumed: the first one that is a real file wins, as Windows does it.
fn program(command: &str, is_file: impl Fn(&str) -> bool) -> Option<String> {
    let c = command.trim();
    if let Some(rest) = c.strip_prefix('"') {
        return rest.split('"').next().filter(|p| !p.is_empty()).map(str::to_string);
    }
    let ends = c.char_indices().filter(|(_, ch)| ch.is_whitespace()).map(|(i, _)| i).chain([c.len()]);
    for end in ends {
        let p = &c[..end];
        if is_file(p) {
            return Some(p.to_string());
        }
        let exe = format!("{p}.exe");
        if is_file(&exe) {
            return Some(exe);
        }
    }
    None
}

/// Fills in %NAME% parts. Unknown ones stay as they are.
pub(crate) fn expand(s: &str, var: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find('%') {
        out.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        match after.find('%').and_then(|b| Some((b, var(&after[..b])?))) {
            Some((b, v)) => {
                out.push_str(&v);
                rest = &after[b + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out + rest
}

pub fn list() -> Vec<StartupItem> {
    os::list()
}

pub fn set(id: &str, enabled: bool) -> Result<(), String> {
    os::set(id, enabled)
}

#[tauri::command]
pub async fn startup_list() -> Result<Vec<StartupItem>, String> {
    tauri::async_runtime::spawn_blocking(list).await.map_err(|e| e.to_string())
}

/// Answers with the fresh list, so the page shows what Windows now has.
#[tauri::command]
pub async fn startup_set(id: String, enabled: bool) -> Result<Vec<StartupItem>, String> {
    tauri::async_runtime::spawn_blocking(move || set(&id, enabled).map(|_| list())).await.map_err(|e| e.to_string())?
}

#[cfg(windows)]
mod os {
    use super::*;
    use std::ffi::c_void;
    use windows::core::{Interface, GUID, HSTRING, PWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ};
    use windows::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup, IShellLinkW, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT};
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn known(id: &GUID) -> Option<PathBuf> {
        unsafe {
            let p: PWSTR = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
            let path = p.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(p.0 as *const c_void));
            path
        }
    }

    fn folders() -> Folders {
        Folders { user: known(&FOLDERID_Startup), machine: known(&FOLDERID_CommonStartup) }
    }

    /// The company named in a program's version details.
    fn publisher(file: &str) -> Option<String> {
        let name = wide(file);
        unsafe {
            let size = GetFileVersionInfoSizeW(name.as_ptr(), std::ptr::null_mut());
            if size == 0 {
                return None;
            }
            let mut buf = vec![0u8; size as usize];
            if GetFileVersionInfoW(name.as_ptr(), 0, size, buf.as_mut_ptr().cast()) == 0 {
                return None;
            }
            let read = |path: &str| -> Option<(*const u16, u32)> {
                let (mut at, mut len) = (std::ptr::null_mut::<c_void>(), 0u32);
                (VerQueryValueW(buf.as_ptr().cast(), wide(path).as_ptr(), &mut at, &mut len) != 0 && !at.is_null() && len > 0).then_some((at as *const u16, len))
            };
            // The first language listed; its length is in bytes here, in characters below.
            let (lang, bytes) = read(r"\VarFileInfo\Translation")?;
            if bytes < 4 {
                return None;
            }
            let (l, c) = (lang.read_unaligned(), lang.add(1).read_unaligned());
            let (text, len) = read(&format!(r"\StringFileInfo\{l:04x}{c:04x}\CompanyName"))?;
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(text, len as usize));
            Some(text.trim_end_matches('\0').trim().to_string()).filter(|t| !t.is_empty())
        }
    }

    /// What a shortcut starts: its program, then its arguments. Reads the file only.
    fn shortcut(path: &str) -> Option<(String, String)> {
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(path), STGM_READ).ok()?;
            let text = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]);
            let mut target = [0u16; 1024];
            link.GetPath(&mut target, std::ptr::null_mut(), 0).ok()?;
            let mut args = [0u16; 2048];
            let _ = link.GetArguments(&mut args);
            Some((text(&target), text(&args))).filter(|t| !t.0.is_empty())
        }
    }

    fn look(command: &str, in_folder: bool) -> (String, String) {
        if in_folder {
            if command.to_ascii_lowercase().ends_with(".lnk") {
                if let Some((target, args)) = shortcut(command) {
                    let by = publisher(&target).unwrap_or_default();
                    return (if args.is_empty() { target } else { format!("\"{target}\" {args}") }, by);
                }
            }
            return (command.to_string(), publisher(command).unwrap_or_default());
        }
        let full = expand(command, |n| std::env::var(n).ok());
        let by = program(&full, |p| Path::new(p).is_file()).and_then(|p| publisher(&p)).unwrap_or_default();
        (command.to_string(), by)
    }

    pub fn list() -> Vec<StartupItem> {
        // Shortcuts are read through COM. Balance only a start that worked.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let items = list_with(&crate::reg::Windows, &folders(), look);
        if com {
            unsafe { CoUninitialize() };
        }
        items
    }

    pub fn set(id: &str, enabled: bool) -> Result<(), String> {
        // Windows counts in tenths of a microsecond from 1601.
        let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let now = (unix.as_nanos() / 100) as u64 + 116_444_736_000_000_000;
        set_with(&crate::reg::Windows, &folders(), id, enabled, now)
    }
}

#[cfg(not(windows))]
mod os {
    use super::*;
    pub fn list() -> Vec<StartupItem> {
        Vec::new()
    }
    pub fn set(_id: &str, _enabled: bool) -> Result<(), String> {
        Err("Startup programs are only available on Windows so far.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reg::fake::Fake;

    const NOW: u64 = 0x01dc_47ef_1d70_6289;

    fn sample() -> Fake {
        let r = Fake::default();
        r.put(Root::User, RUN, "Steam", Data::Text(r#""C:\Steam\steam.exe" -silent"#.into()));
        r.put(Root::User, RUN, "AMD", Data::Text(r"C:\amd.exe".into()));
        r.put(Root::User, &format!(r"{APPROVED}\Run"), "AMD", Data::Bytes(vec![3, 0, 0, 0, 0x89, 0x62, 0x70, 0x1d, 0xef, 0x47, 0xdc, 1]));
        // A record left over from a program that is gone must not become an entry.
        r.put(Root::User, &format!(r"{APPROVED}\Run"), "Gone", Data::Bytes(vec![3; 12]));
        r.put(Root::Machine, RUN, "SecurityHealth", Data::Expand(r"%windir%\x.exe".into()));
        r.put(Root::Machine, &format!(r"{APPROVED}\Run"), "SecurityHealth", Data::Bytes(vec![6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        r.put(Root::Machine, RUN32, "Adobe", Data::Text(r"C:\a.exe".into()));
        r
    }

    fn items(r: &Fake, f: &Folders) -> Vec<StartupItem> {
        list_with(r, f, |c, _| (c.into(), String::new()))
    }

    #[test]
    fn lists_what_task_manager_lists() {
        let r = sample();
        let got: Vec<_> = items(&r, &Folders::default()).into_iter().map(|i| (i.id, i.enabled, i.locked.is_some())).collect();
        assert_eq!(got, [("run:AMD".into(), false, false), ("run:Steam".into(), true, false), ("machine:SecurityHealth".into(), true, true), ("machine32:Adobe".into(), true, true)]);
    }

    #[test]
    fn turning_off_and_on_never_touches_the_entry() {
        let r = sample();
        let f = Folders::default();
        set_with(&r, &f, "run:Steam", false, NOW).unwrap();
        let key = format!(r"{APPROVED}\Run");
        assert_eq!(r.get(Root::User, &key, "Steam"), Some(Data::Bytes(vec![3, 0, 0, 0, 0x89, 0x62, 0x70, 0x1d, 0xef, 0x47, 0xdc, 1])));
        assert!(!items(&r, &f)[1].enabled);
        set_with(&r, &f, "run:Steam", true, NOW).unwrap();
        assert_eq!(r.get(Root::User, &key, "Steam"), Some(Data::Bytes(vec![2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])));
        assert!(r.get(Root::User, RUN, "Steam").is_some());
    }

    #[test]
    fn asking_for_what_is_already_so_changes_nothing() {
        let r = sample();
        let before = r.all();
        set_with(&r, &Folders::default(), "run:Steam", true, NOW).unwrap();
        set_with(&r, &Folders::default(), "run:AMD", false, NOW).unwrap();
        assert_eq!(r.all(), before);
    }

    #[test]
    fn only_the_users_own_entries_that_exist() {
        let r = sample();
        let before = r.all();
        for id in ["machine:SecurityHealth", "machine32:Adobe", "run:Gone", "run:", "Steam", "folder:..\\x.lnk", "nope:Steam", ""] {
            assert!(set_with(&r, &Folders::default(), id, false, NOW).is_err(), "{id}");
        }
        assert_eq!(r.all(), before);
    }

    #[test]
    fn a_record_we_cannot_read_is_left_alone() {
        let r = sample();
        r.put(Root::User, &format!(r"{APPROVED}\Run"), "Steam", Data::Other);
        let before = r.all();
        assert!(set_with(&r, &Folders::default(), "run:Steam", false, NOW).is_err());
        assert_eq!(r.all(), before);
    }

    #[test]
    fn the_startup_folder() {
        let dir = std::env::temp_dir().join(format!("acerig-startup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("My tunnel.lnk"), "x").unwrap();
        std::fs::write(dir.join("desktop.ini"), "x").unwrap();
        let (r, f) = (Fake::default(), Folders { user: Some(dir.clone()), machine: None });
        let got = items(&r, &f);
        assert_eq!((got.len(), got[0].id.as_str(), got[0].name.as_str(), got[0].enabled), (1, "folder:My tunnel.lnk", "My tunnel", true));
        set_with(&r, &f, "folder:My tunnel.lnk", false, NOW).unwrap();
        assert!(!items(&r, &f)[0].enabled);
        assert!(r.get(Root::User, &format!(r"{APPROVED}\StartupFolder"), "My tunnel.lnk").is_some());
        assert!(dir.join("My tunnel.lnk").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn finds_the_program_in_a_command() {
        let real = |p: &str| p == r"C:\Program Files\A B\a.exe";
        assert_eq!(program(r"C:\Program Files\A B\a.exe --x y", real).as_deref(), Some(r"C:\Program Files\A B\a.exe"));
        assert_eq!(program(r"C:\Program Files\A B\a --x", real).as_deref(), Some(r"C:\Program Files\A B\a.exe"));
        assert_eq!(program(r#""D:\q z.exe" -s"#, |_| false).as_deref(), Some(r"D:\q z.exe"));
        assert_eq!(program("nothing here", |_| false), None);
        let var = |n: &str| (n == "windir").then(|| r"C:\Windows".to_string());
        assert_eq!(expand(r"%windir%\x 5% %no%", var), r"C:\Windows\x 5% %no%");
    }

    /// Reads this PC's real list. Changes nothing.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn read_this_pc() {
        for i in list() {
            println!("{i:?}");
        }
    }
}
