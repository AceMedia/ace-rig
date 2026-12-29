//! Terminals for the dashboard: a shell behind a pseudo-console of Windows', shown and typed
//! into by a Terminal tile.
//!
//! A terminal belongs to its tile, by the tile's own key, and lives on while the dashboard is
//! drawn anew or closed: what it last wrote is kept, so the tile can show it again. Only the
//! dashboard's own window may start, read or write one, and it chooses among three shells by
//! name; no page can say what program to run.

use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, WebviewWindow};

/// The shells a tile can have: its name here, and what is tried, in order.
const SHELLS: [(&str, &[&str]); 3] = [("powershell", &["pwsh.exe -NoLogo", "powershell.exe -NoLogo"]), ("cmd", &["cmd.exe"]), ("wsl", &["wsl.exe ~"])];
pub const MOST: usize = 6;
/// How much of what a terminal wrote is kept for a tile that is drawn anew.
const KEPT: usize = 256 * 1024;

fn size(cols: u16, rows: u16) -> (i16, i16) {
    (cols.clamp(10, 400) as i16, rows.clamp(2, 200) as i16)
}

/// The text that is whole in these bytes, and how many bytes it took. A character cut in two
/// at the end waits for its rest; bytes that are no text at all become the usual mark.
fn whole(bytes: &[u8]) -> (String, usize) {
    match std::str::from_utf8(bytes) {
        Ok(s) => (s.to_string(), bytes.len()),
        Err(e) if e.error_len().is_none() => (String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned(), e.valid_up_to()),
        Err(_) => (String::from_utf8_lossy(bytes).into_owned(), bytes.len()),
    }
}

/// Adds to what is kept and drops the oldest over the limit, at a character's edge.
fn keep(kept: &mut String, more: &str) {
    kept.push_str(more);
    if kept.len() > KEPT {
        let mut cut = kept.len() - KEPT;
        while !kept.is_char_boundary(cut) {
            cut += 1;
        }
        kept.drain(..cut);
    }
}

struct Term {
    /// Which start of this key's terminal it is, so that an old one's end is not taken for it.
    run: u64,
    shell: String,
    pty: os::Pty,
    kept: String,
}

static TERMS: Mutex<Option<HashMap<String, Term>>> = Mutex::new(None);
static RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn terms<T>(f: impl FnOnce(&mut HashMap<String, Term>) -> T) -> T {
    f(TERMS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new))
}

fn ours(window: &WebviewWindow) -> Result<(), String> {
    if window.label() == crate::dash::LABEL {
        Ok(())
    } else {
        Err("Only the dashboard has terminals.".into())
    }
}

fn key_fine(key: &str) -> bool {
    !key.is_empty() && key.len() <= 16 && key.chars().all(|c| c.is_ascii_alphanumeric())
}

#[derive(Serialize, Clone)]
struct Wrote<'a> {
    key: &'a str,
    data: &'a str,
    /// The shell has ended.
    end: bool,
}

/// What a tile gets when it asks for its terminal.
#[derive(Serialize)]
pub struct Got {
    /// It was started just now.
    fresh: bool,
    shell: String,
    /// What it wrote before, to show again.
    kept: String,
}

/// The tile's terminal, if it runs, at the tile's size; with `start`, one is started if none
/// does. None when there is none and none was asked for.
#[tauri::command(async)]
pub fn term_attach(app: AppHandle, window: WebviewWindow, key: String, shell: String, cols: u16, rows: u16, start: bool) -> Result<Option<Got>, String> {
    ours(&window)?;
    if !key_fine(&key) {
        return Err("That is not a terminal tile.".into());
    }
    let (cols, rows) = size(cols, rows);
    let had = terms(|t| {
        t.get(&key).map(|term| {
            term.pty.resize(cols, rows);
            Got { fresh: false, shell: term.shell.clone(), kept: term.kept.clone() }
        })
    });
    if had.is_some() || !start {
        return Ok(had);
    }
    let tries = SHELLS.iter().find(|s| s.0 == shell).ok_or("That is not a shell the dashboard starts.")?.1;
    if terms(|t| t.len()) >= MOST {
        return Err(format!("The dashboard runs {MOST} terminals at most. Close one first."));
    }
    let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut last = String::new();
    for cmd in tries {
        let (to, k) = (app.clone(), key.clone());
        let wrote = Arc::new(move |bytes: &[u8], rest: &mut Vec<u8>| {
            rest.extend_from_slice(bytes);
            let (text, took) = whole(rest);
            rest.drain(..took);
            if text.is_empty() {
                return;
            }
            let mine = terms(|t| match t.get_mut(&k) {
                Some(term) if term.run == run => {
                    keep(&mut term.kept, &text);
                    true
                }
                _ => false,
            });
            if mine {
                let _ = to.emit_to(crate::dash::LABEL, "term", Wrote { key: &k, data: &text, end: false });
            }
        });
        let (app, k) = (app.clone(), key.clone());
        let ended = Box::new(move || {
            let mine = terms(|t| {
                let mine = t.get(&k).is_some_and(|term| term.run == run);
                if mine {
                    t.remove(&k);
                }
                mine
            });
            if mine {
                let _ = app.emit_to(crate::dash::LABEL, "term", Wrote { key: &k, data: "", end: true });
            }
        });
        match os::Pty::start(cmd, cols, rows, wrote, ended) {
            Ok(pty) => {
                terms(|t| t.insert(key.clone(), Term { run, shell: shell.clone(), pty, kept: String::new() }));
                return Ok(Some(Got { fresh: true, shell, kept: String::new() }));
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// What was typed, as the terminal is to get it.
#[tauri::command(async)]
pub fn term_write(window: WebviewWindow, key: String, data: String) -> Result<(), String> {
    ours(&window)?;
    if data.len() > 64 * 1024 {
        return Err("That is too much to type at once.".into());
    }
    terms(|t| t.get(&key).map(|term| term.pty.write(data.as_bytes()))).ok_or("That terminal has ended.")?
}

#[tauri::command(async)]
pub fn term_size(window: WebviewWindow, key: String, cols: u16, rows: u16) -> Result<(), String> {
    ours(&window)?;
    let (cols, rows) = size(cols, rows);
    terms(|t| t.get(&key).map(|term| term.pty.resize(cols, rows)));
    Ok(())
}

/// Ends the tile's terminal and whatever runs in it.
#[tauri::command(async)]
pub fn term_close(window: WebviewWindow, key: String) -> Result<(), String> {
    ours(&window)?;
    // Taken out first: closing waits for the shell, and its end must find nothing to remove.
    if let Some(term) = terms(|t| t.remove(&key)) {
        term.pty.close();
    }
    Ok(())
}


/// Ends every terminal whose tile is no longer on any page.
pub fn only(keys: &[&str]) {
    let gone: Vec<Term> = terms(|t| {
        let lost: Vec<String> = t.keys().filter(|k| !keys.contains(&k.as_str())).cloned().collect();
        lost.iter().filter_map(|k| t.remove(k)).collect()
    });
    for term in gone {
        term.pty.close();
    }
}

#[cfg(windows)]
mod os {
    use std::ptr::{null, null_mut};
    use std::sync::Arc;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
    use windows_sys::Win32::System::Console::{ClosePseudoConsole, CreatePseudoConsole, ResizePseudoConsole, COORD, HPCON};
    use windows_sys::Win32::System::Pipes::CreatePipe;
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, InitializeProcThreadAttributeList, UpdateProcThreadAttribute, WaitForSingleObject, CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT, INFINITE,
        PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW,
    };

    const PSEUDOCONSOLE: usize = 0x0002_0016;

    pub type Wrote = Arc<dyn Fn(&[u8], &mut Vec<u8>) + Send + Sync>;

    /// A shell behind a pseudo-console. Its handles are kept as numbers so that it can be held
    /// by any thread; each is closed once, by `close` or when the shell ends by itself.
    pub struct Pty {
        shared: Arc<Shared>,
    }

    struct Shared {
        hpc: HPCON,
        input: isize,
        /// The pseudo-console has been closed, or is being.
        closed: std::sync::Mutex<bool>,
    }

    impl Shared {
        fn shut(&self) {
            let mut closed = self.closed.lock().unwrap_or_else(|e| e.into_inner());
            if !*closed {
                *closed = true;
                unsafe {
                    ClosePseudoConsole(self.hpc);
                    CloseHandle(self.input as HANDLE);
                }
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    impl Pty {
        pub fn start(cmd: &str, cols: i16, rows: i16, wrote: Wrote, ended: Box<dyn FnOnce() + Send>) -> Result<Pty, String> {
            unsafe {
                let (mut in_read, mut in_write, mut out_read, mut out_write): (HANDLE, HANDLE, HANDLE, HANDLE) = (null_mut(), null_mut(), null_mut(), null_mut());
                if CreatePipe(&mut in_read, &mut in_write, null(), 0) == 0 || CreatePipe(&mut out_read, &mut out_write, null(), 0) == 0 {
                    return Err("Windows gave no pipe for a terminal.".into());
                }
                let mut hpc: HPCON = 0;
                let made = CreatePseudoConsole(COORD { X: cols, Y: rows }, in_read, out_write, 0, &mut hpc);
                // The pseudo-console has its own hold on these two ends.
                CloseHandle(in_read);
                CloseHandle(out_write);
                if made < 0 {
                    CloseHandle(in_write);
                    CloseHandle(out_read);
                    return Err("This Windows has no pseudo-console for a terminal.".into());
                }
                let mut need = 0usize;
                InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut need);
                let mut room = vec![0u8; need];
                let list = room.as_mut_ptr() as *mut core::ffi::c_void;
                let mut si: STARTUPINFOEXW = std::mem::zeroed();
                si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
                si.lpAttributeList = list;
                // Without this a shell started by a program whose own output is piped away
                // writes there, past the pseudo-console.
                si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
                si.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
                si.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
                si.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
                let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
                let home = std::env::var("USERPROFILE").ok().map(|h| wide(&h));
                let mut line = wide(cmd);
                let ok = InitializeProcThreadAttributeList(list, 1, 0, &mut need) != 0
                    && UpdateProcThreadAttribute(list, 0, PSEUDOCONSOLE, hpc as *const core::ffi::c_void, std::mem::size_of::<HPCON>(), null_mut(), null()) != 0
                    && CreateProcessW(null(), line.as_mut_ptr(), null(), null(), 0, EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT, null(), home.as_ref().map_or(null(), |h| h.as_ptr()), &si.StartupInfo, &mut pi) != 0;
                DeleteProcThreadAttributeList(list);
                if !ok {
                    ClosePseudoConsole(hpc);
                    CloseHandle(in_write);
                    CloseHandle(out_read);
                    return Err(format!("Windows could not start {}.", cmd.split(' ').next().unwrap_or(cmd)));
                }
                CloseHandle(pi.hThread);
                let shared = Arc::new(Shared { hpc, input: in_write as isize, closed: std::sync::Mutex::new(false) });
                // When the shell ends by itself the pseudo-console is closed, which ends the reading.
                let (process, waits) = (pi.hProcess as isize, shared.clone());
                std::thread::spawn(move || {
                    WaitForSingleObject(process as HANDLE, INFINITE);
                    CloseHandle(process as HANDLE);
                    waits.shut();
                });
                let out = out_read as isize;
                std::thread::spawn(move || {
                    let (mut buf, mut rest) = (vec![0u8; 16 * 1024], Vec::new());
                    loop {
                        let mut n = 0u32;
                        if ReadFile(out as HANDLE, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) == 0 || n == 0 {
                            break;
                        }
                        wrote(&buf[..n as usize], &mut rest);
                    }
                    CloseHandle(out as HANDLE);
                    ended();
                });
                Ok(Pty { shared })
            }
        }

        pub fn write(&self, bytes: &[u8]) -> Result<(), String> {
            let closed = self.shared.closed.lock().unwrap_or_else(|e| e.into_inner());
            if *closed {
                return Err("That terminal has ended.".into());
            }
            let mut at = 0;
            while at < bytes.len() {
                let mut n = 0u32;
                if unsafe { WriteFile(self.shared.input as HANDLE, bytes[at..].as_ptr(), (bytes.len() - at) as u32, &mut n, null_mut()) } == 0 || n == 0 {
                    return Err("The terminal did not take that.".into());
                }
                at += n as usize;
            }
            Ok(())
        }

        pub fn resize(&self, cols: i16, rows: i16) {
            let closed = self.shared.closed.lock().unwrap_or_else(|e| e.into_inner());
            if !*closed {
                unsafe { ResizePseudoConsole(self.shared.hpc, COORD { X: cols, Y: rows }) };
            }
        }

        /// Ends the shell and what runs in it.
        pub fn close(&self) {
            self.shared.shut();
        }
    }
}

#[cfg(not(windows))]
mod os {
    use std::sync::Arc;
    pub type Wrote = Arc<dyn Fn(&[u8], &mut Vec<u8>) + Send + Sync>;
    pub struct Pty;
    impl Pty {
        pub fn start(_cmd: &str, _cols: i16, _rows: i16, _wrote: Wrote, _ended: Box<dyn FnOnce() + Send>) -> Result<Pty, String> {
            Err("Only on Windows.".into())
        }
        pub fn write(&self, _bytes: &[u8]) -> Result<(), String> {
            Err("Only on Windows.".into())
        }
        pub fn resize(&self, _cols: i16, _rows: i16) {}
        pub fn close(&self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_character_cut_in_two_waits_for_its_rest() {
        let text = "caf\u{e9} \u{2603}";
        let bytes = text.as_bytes();
        assert_eq!(whole(bytes), (text.to_string(), bytes.len()));
        // Cut inside the snowman: what is whole comes now, the rest with the next bytes.
        let (first, took) = whole(&bytes[..bytes.len() - 1]);
        assert_eq!((first.as_str(), took), ("caf\u{e9} ", 6));
        let mut rest = bytes[took..bytes.len() - 1].to_vec();
        rest.push(bytes[bytes.len() - 1]);
        assert_eq!(whole(&rest).0, "\u{2603}");
        // Bytes that are no text never hold the rest back.
        let (bad, took) = whole(&[b'a', 0xFF, b'b']);
        assert_eq!((bad.as_str(), took), ("a\u{fffd}b", 3));
        assert_eq!(whole(&[]), (String::new(), 0));
    }

    #[test]
    fn what_is_kept_loses_its_oldest_at_a_characters_edge() {
        let mut kept = String::new();
        keep(&mut kept, &"a".repeat(KEPT - 1));
        keep(&mut kept, "\u{e9}\u{e9}");
        assert!(kept.len() <= KEPT && kept.ends_with("\u{e9}\u{e9}") && kept.starts_with('a'));
        keep(&mut kept, &"\u{2603}".repeat(KEPT));
        assert!(kept.len() <= KEPT && kept.chars().all(|c| c == '\u{2603}'));
    }

    #[test]
    fn a_size_is_one_a_console_can_have() {
        assert_eq!((size(0, 0), size(80, 24), size(9999, 9999)), ((10, 2), (80, 24), (400, 200)));
    }

    #[test]
    fn only_the_dashboard_has_terminals_and_no_page_names_a_program() {
        let text = include_str!("term.rs");
        for name in ["term_attach", "term_write", "term_size", "term_close"] {
            let f = text.split_once(&format!("pub fn {name}(")).unwrap().1;
            let body = &f[f.find('{').unwrap()..];
            assert!(body.trim_start_matches('{').trim_start().starts_with("ours(&window)?;"), "{name}");
        }
        // The shell is one of three by name, and a key is letters and digits only.
        assert!(SHELLS.iter().all(|s| s.1.iter().all(|c| c.split(' ').next().unwrap().ends_with(".exe"))));
        assert!(key_fine("k1a2b3c4") && !key_fine("") && !key_fine("a b") && !key_fine("../x") && !key_fine(&"k".repeat(17)));
    }

    /// By hand: `cargo test --lib term -- --ignored`. Starts a real shell, has it say a word,
    /// and sees the word come back and the shell end.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn a_real_shell_answers_and_ends() {
        use std::sync::mpsc;
        let (said, hears) = mpsc::channel::<String>();
        let (done, ends) = mpsc::channel::<()>();
        let wrote: os::Wrote = Arc::new(move |bytes: &[u8], _rest: &mut Vec<u8>| {
            let _ = said.send(String::from_utf8_lossy(bytes).into_owned());
        });
        let pty = os::Pty::start("cmd.exe", 80, 24, wrote, Box::new(move || { let _ = done.send(()); })).unwrap();
        pty.write(b"echo ace-rig-term\r\nexit\r\n").unwrap();
        let mut all = String::new();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while std::time::Instant::now() < until && ends.try_recv().is_err() {
            if let Ok(s) = hears.recv_timeout(std::time::Duration::from_millis(200)) {
                all.push_str(&s);
            }
        }
        while let Ok(s) = hears.try_recv() {
            all.push_str(&s);
        }
        assert!(all.matches("ace-rig-term").count() >= 2, "{all}");
        assert!(pty.write(b"x").is_err());
    }
}
