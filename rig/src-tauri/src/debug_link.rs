//! A way to look into a running Ace Rig from a coding tool on this PC: what state it is in, the
//! end of its log, its windows and pictures of them. Off unless the user turns it on.
//!
//! Two halves. The running app listens on this PC only (127.0.0.1, a port Windows picks) and
//! writes the port and a secret to `debug-link.json` in its data folder, which only programs
//! running as the user can read. `ace-rig.exe --mcp` is the other half: a Model Context Protocol
//! server on its standard input and output, which a tool such as Claude Code starts. It reads
//! that file and passes each question on. Nothing here changes a setting of Windows or of Ace
//! Rig: the tools read, take pictures of Ace Rig's own windows, and show or hide them.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Starts the half that a coding tool talks to.
pub const BRIDGE_ARG: &str = "--mcp";
/// Turns the link on for this run, whatever the setting says.
pub const ON_ARG: &str = "--debug-link";
const NOTE: &str = "debug-link.json";
/// The longest question taken, and the longest answer (a picture of a large window).
const LONGEST_ASK: u64 = 64 * 1024;
const LONGEST_ANSWER: u64 = 96 * 1024 * 1024;

pub const OFF: &str = "Ace Rig's debug link is not on. Turn on Options > Debug link in Ace Rig, or start Ace Rig with --debug-link, and make sure it is running.";

#[derive(Debug, PartialEq)]
pub enum Reply {
    Text(String),
    /// A PNG and what it shows.
    Picture(Vec<u8>, String),
    Fail(String),
}

// ---------- pictures and letters ----------

/// A PNG of pixels that are red, green, blue, alpha.
pub fn png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let row = width as usize * 4;
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for line in rgba.chunks_exact(row.max(1)).take(height as usize) {
        raw.push(0);
        raw.extend_from_slice(line);
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let _ = z.write_all(&raw);
    let packed = z.finish().unwrap_or_default();
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut chunk = |name: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let mut sum = flate2::Crc::new();
        sum.update(name);
        sum.update(data);
        out.extend_from_slice(name);
        out.extend_from_slice(data);
        out.extend(sum.sum().to_be_bytes());
    };
    let mut head = Vec::new();
    head.extend(width.to_be_bytes());
    head.extend(height.to_be_bytes());
    // Eight bits each, with alpha.
    head.extend([8, 6, 0, 0, 0]);
    chunk(b"IHDR", &head);
    chunk(b"IDAT", &packed);
    chunk(b"IEND", &[]);
    out
}

pub fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for three in data.chunks(3) {
        let n = (three[0] as u32) << 16 | (*three.get(1).unwrap_or(&0) as u32) << 8 | *three.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= three.len() {
                out.push(LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

// ---------- the half inside the app ----------

pub struct Link {
    stop: Arc<AtomicBool>,
    pub port: u16,
    note: PathBuf,
}

/// The same length always, so the time it takes says nothing about the secret.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

fn secret() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("No secret could be made for the debug link: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn on_the_wire(r: Reply) -> Value {
    match r {
        Reply::Text(t) => json!({ "ok": true, "text": t }),
        Reply::Picture(p, t) => json!({ "ok": true, "text": t, "png": base64(&p) }),
        Reply::Fail(e) => json!({ "ok": false, "error": e }),
    }
}

fn off_the_wire(v: &Value) -> Reply {
    let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    if v.get("ok").and_then(Value::as_bool) != Some(true) {
        return Reply::Fail(if text("error").is_empty() { "Ace Rig gave no answer that could be read.".into() } else { text("error") });
    }
    match v.get("png").and_then(Value::as_str) {
        Some(p) => unbase64(p).map_or_else(|| Reply::Fail("The picture from Ace Rig could not be read.".into()), |p| Reply::Picture(p, text("text"))),
        None => Reply::Text(text("text")),
    }
}

fn unbase64(text: &str) -> Option<Vec<u8>> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let bytes = text.trim_end_matches('=').as_bytes();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for four in bytes.chunks(4) {
        let mut n = 0u32;
        for (i, c) in four.iter().enumerate() {
            n |= (value(*c)? as u32) << (18 - 6 * i);
        }
        out.extend(n.to_be_bytes()[1..].iter().take(four.len().saturating_sub(1)));
    }
    Some(out)
}

fn one_visit(stream: TcpStream, token: &str, handle: &dyn Fn(&str, &Value) -> Reply) {
    // Only this PC, also if something ever makes the listener wider.
    if !stream.peer_addr().is_ok_and(|a| a.ip().is_loopback()) {
        return;
    }
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(20)));
    let mut line = String::new();
    let Ok(mut out) = stream.try_clone() else { return };
    if BufReader::new(stream).take(LONGEST_ASK).read_line(&mut line).is_err() {
        return;
    }
    let reply = match serde_json::from_str::<Value>(&line) {
        Ok(ask) if same(ask.get("token").and_then(Value::as_str).unwrap_or_default(), token) => {
            let tool = ask.get("tool").and_then(Value::as_str).unwrap_or_default();
            // A mistake in one tool must not end the link, let alone the app.
            let args = ask.get("args").cloned().unwrap_or(Value::Null);
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(tool, &args))).unwrap_or_else(|_| Reply::Fail(format!("Ace Rig's tool \"{tool}\" stopped because of a mistake in it.")))
        }
        // Nothing is said about why, to whoever does not have the secret.
        _ => return,
    };
    let _ = writeln!(out, "{}", on_the_wire(reply));
}

/// Listens on this PC only and answers with `handle` until the link is dropped.
pub fn serve(dir: &Path, handle: impl Fn(&str, &Value) -> Reply + Send + 'static) -> Result<Link, String> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| format!("The debug link could not listen: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let token = secret()?;
    let note = dir.join(NOTE);
    let _ = std::fs::create_dir_all(dir);
    // Whole or not at all: the other half may read it at any moment.
    let fresh = dir.join(format!("{NOTE}.new"));
    std::fs::write(&fresh, json!({ "port": port, "token": token, "pid": std::process::id() }).to_string()).and_then(|_| std::fs::rename(&fresh, &note)).map_err(|e| format!("The debug link could not write its note: {e}"))?;
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    std::thread::Builder::new()
        .name("debug-link".into())
        .spawn(move || {
            for stream in listener.incoming() {
                if stopped.load(Ordering::SeqCst) {
                    return;
                }
                if let Ok(s) = stream {
                    one_visit(s, &token, &handle);
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(Link { stop, port, note })
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Only our own note: another copy of Ace Rig may have written a newer one.
        let ours = std::fs::read_to_string(&self.note).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).is_some_and(|v| v["port"] == self.port && v["pid"] == std::process::id());
        if ours {
            let _ = std::fs::remove_file(&self.note);
        }
        // Wakes the thread, which is waiting for a visitor.
        let _ = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, self.port)), Duration::from_millis(300));
    }
}

// ---------- the half a coding tool starts ----------

/// Asks the running app. `dir` is its data folder.
pub fn ask(dir: &Path, tool: &str, args: &Value) -> Reply {
    let Some(note) = std::fs::read_to_string(dir.join(NOTE)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return Reply::Fail(OFF.into()) };
    let (Some(port), Some(token)) = (note["port"].as_u64().and_then(|p| u16::try_from(p).ok()), note["token"].as_str()) else { return Reply::Fail(OFF.into()) };
    let Ok(mut stream) = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_secs(2)) else { return Reply::Fail(OFF.into()) };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    if writeln!(stream, "{}", json!({ "token": token, "tool": tool, "args": args })).is_err() {
        return Reply::Fail("Ace Rig did not take the question.".into());
    }
    let mut line = String::new();
    match BufReader::new(stream).take(LONGEST_ANSWER).read_line(&mut line) {
        Ok(n) if n > 0 => serde_json::from_str::<Value>(&line).map_or_else(|_| Reply::Fail("Ace Rig's answer could not be read.".into()), |v| off_the_wire(&v)),
        _ => Reply::Fail("Ace Rig did not answer within 30 seconds.".into()),
    }
}

/// What a coding tool is told it can ask for.
pub fn tools() -> Value {
    let none = json!({ "type": "object", "properties": {}, "additionalProperties": false });
    json!([
        { "name": "status", "description": "What the running Ace Rig is: version, build, program path, how long it has run, its windows, whether its dock and taskbar hiding are on, and its latest readings of the PC.", "inputSchema": none },
        { "name": "log", "description": "The end of Ace Rig's log (rig.log). Each line starts with the time in seconds since 1970.", "inputSchema": { "type": "object", "properties": { "lines": { "type": "integer", "description": "How many lines, 1 to 500. 80 if left out." }, "contains": { "type": "string", "description": "Only lines with this text, such as \"dock\" or \"taskbar\"." } }, "additionalProperties": false } },
        { "name": "windows", "description": "Every window of the Ace Rig process, also the hidden ones: handle, class, title, place on the screen in real pixels, and whether it shows. The dock's strips have the class AceRigDock.", "inputSchema": none },
        { "name": "screenshot", "description": "A picture of one of Ace Rig's own windows, as a PNG. It is taken without bringing the window to the front. Only Ace Rig's windows can be asked for.", "inputSchema": { "type": "object", "properties": { "window": { "type": "string", "description": "\"main\", \"popup\" (the tray menu) or \"wallpaper\"; \"dock\" for the first dock strip in view; or a handle from the windows tool." }, "from_screen": { "type": "boolean", "description": "Copy the window's place from the screen instead of asking Windows for the window's own picture. Whatever lies over it there is in the picture too. Tried by itself when the window's own picture comes back empty." } }, "required": ["window"], "additionalProperties": false } },
        { "name": "show", "description": "Shows or hides Ace Rig's windows, for looking at them: opens the main window on a page, opens the tray menu in one of its modes, or hides both. Changes no setting.", "inputSchema": { "type": "object", "properties": { "page": { "type": "string", "description": "A page of the main window, such as overview, taskbar, dock, options or about." }, "popup": { "type": "string", "description": "A mode of the tray menu: menu, charts, switches, cpu or mem." }, "hide": { "type": "boolean", "description": "Hide the main window and the tray menu." } }, "additionalProperties": false } },
        { "name": "settings", "description": "Ace Rig's settings as the running app holds them. Read only.", "inputSchema": { "type": "object", "properties": { "key": { "type": "string", "description": "One part only, such as dock, taskbar or wallpaper." } }, "additionalProperties": false } }
    ])
}

/// Answers one message of the Model Context Protocol. None for one that wants no answer.
pub fn answer(msg: &Value, call: &dyn Fn(&str, &Value) -> Reply) -> Option<Value> {
    let id = msg.get("id").filter(|i| !i.is_null())?.clone();
    let result = match msg.get("method").and_then(Value::as_str).unwrap_or_default() {
        "initialize" => {
            let asked = msg.pointer("/params/protocolVersion").and_then(Value::as_str).unwrap_or("2025-06-18");
            Ok(json!({
                "protocolVersion": asked,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "ace-rig", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Looks into the copy of Ace Rig that is running on this PC. Start with status. The link has to be on in Ace Rig (Options > Debug link, or --debug-link)."
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => {
            let name = msg.pointer("/params/name").and_then(Value::as_str).unwrap_or_default();
            let args = msg.pointer("/params/arguments").cloned().unwrap_or_else(|| json!({}));
            if !tools().as_array().is_some_and(|all| all.iter().any(|t| t["name"] == name)) {
                Err((-32602, format!("Ace Rig has no tool named \"{name}\".")))
            } else {
                Ok(match call(name, &args) {
                    Reply::Text(t) => json!({ "content": [{ "type": "text", "text": t }], "isError": false }),
                    Reply::Picture(p, t) => json!({ "content": [{ "type": "text", "text": t }, { "type": "image", "data": base64(&p), "mimeType": "image/png" }], "isError": false }),
                    Reply::Fail(e) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
                })
            }
        }
        other => Err((-32601, format!("Ace Rig's debug link does not know \"{other}\"."))),
    };
    Some(match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
    })
}

/// Reads messages, one on each line, until the input ends.
pub fn bridge(input: impl BufRead, mut output: impl Write, call: &dyn Fn(&str, &Value) -> Reply) {
    for line in input.lines() {
        let Ok(line) = line else { return };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => answer(&msg, call),
            Err(_) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "That line is not JSON." } })),
        };
        if let Some(r) = reply {
            if writeln!(output, "{r}").and_then(|_| output.flush()).is_err() {
                return;
            }
        }
    }
}

/// True when this process was started as the half for a coding tool, which has then done its
/// work. Called before anything of the app starts, so it is not taken for a second copy.
pub fn ran_as_bridge() -> bool {
    if !std::env::args().skip(1).any(|a| a == BRIDGE_ARG) {
        return false;
    }
    let dir = crate::data_dir();
    bridge(std::io::stdin().lock(), std::io::stdout(), &|tool, args| ask(&dir, tool, args));
    true
}

// ---------- in the running app ----------

static LINK: Mutex<Option<Link>> = Mutex::new(None);

fn wanted_by_start() -> bool {
    std::env::args().skip(1).any(|a| a == ON_ARG)
}

/// Turns the link on or off to match the setting. `--debug-link` keeps it on.
pub fn set(app: &tauri::AppHandle, on: bool) {
    let mut link = LINK.lock().unwrap_or_else(|e| e.into_inner());
    let on = on || wanted_by_start();
    if on == link.is_some() {
        return;
    }
    *link = None;
    if on {
        let app = app.clone();
        match serve(&crate::data_dir(), move |tool, args| app_tools::run(&app, tool, args)) {
            Ok(l) => {
                crate::game::log(&crate::data_dir(), &format!("debug link: on, at 127.0.0.1:{}", l.port));
                *link = Some(l);
            }
            Err(e) => crate::game::log(&crate::data_dir(), &format!("debug link: {e}")),
        }
    } else {
        crate::game::log(&crate::data_dir(), "debug link: off");
    }
}

pub fn stop() {
    *LINK.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// What the link can do in the running app.
mod app_tools {
    use super::*;
    use tauri::{AppHandle, Manager};

    static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

    pub fn begun() {
        STARTED.get_or_init(std::time::Instant::now);
    }

    pub fn run(app: &AppHandle, tool: &str, args: &Value) -> Reply {
        match tool {
            "status" => status(app),
            "log" => log(args),
            "windows" => Reply::Text(serde_json::to_string_pretty(&os::windows()).unwrap_or_default()),
            "screenshot" => screenshot(app, args),
            "show" => show(app, args),
            "settings" => settings(app, args),
            other => Reply::Fail(format!("This copy of Ace Rig has no tool named \"{other}\".")),
        }
    }

    fn status(app: &AppHandle) -> Reply {
        let state = app.state::<crate::AppState>();
        let (dock, hides, link) = {
            let s = state.settings.lock().unwrap_or_else(|e| e.into_inner());
            (s.dock.on, s.taskbar.hide, s.debug_link)
        };
        let mut snap = serde_json::to_value(&*state.snap.lock().unwrap_or_else(|e| e.into_inner())).unwrap_or_default();
        if let Some(o) = snap.as_object_mut() {
            o.remove("distros");
        }
        let exe = std::env::current_exe().ok();
        let built = exe.as_ref().and_then(|e| e.metadata().ok()).and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
        let shown: Vec<Value> = app.webview_windows().iter().map(|(label, w)| json!({ "window": label, "shows": w.is_visible().unwrap_or(false) })).collect();
        let all = os::windows();
        let v = json!({
            "version": env!("CARGO_PKG_VERSION"),
            "build": if cfg!(debug_assertions) { "debug" } else { "release" },
            "for_the_installer": cfg!(feature = "installer"),
            "program": exe.map(|e| e.to_string_lossy().into_owned()),
            "program_written_at": built,
            "process": std::process::id(),
            "running_for_seconds": STARTED.get().map(|s| s.elapsed().as_secs()),
            "data_folder": crate::data_dir().to_string_lossy(),
            "dock_on": dock,
            "taskbar_hiding_on": hides,
            "taskbar_hidden_now": crate::taskbar::hidden(),
            "debug_link_setting": link,
            "pages_and_menus": shown,
            "dock_strips_in_view": all.iter().filter(|w| w["class"] == os::DOCK && w["shows"] == true).count(),
            "windows_in_all": all.len(),
            "readings": snap,
        });
        Reply::Text(serde_json::to_string_pretty(&v).unwrap_or_default())
    }

    fn log(args: &Value) -> Reply {
        let lines = args.get("lines").and_then(Value::as_u64).unwrap_or(80).clamp(1, 500) as usize;
        let contains = args.get("contains").and_then(Value::as_str).unwrap_or_default().to_lowercase();
        match std::fs::read(crate::data_dir().join("rig.log")) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                let kept: Vec<&str> = text.lines().filter(|l| contains.is_empty() || l.to_lowercase().contains(&contains)).collect();
                let from = kept.len().saturating_sub(lines);
                Reply::Text(if kept.is_empty() { "No such lines in the log.".into() } else { kept[from..].join("\n") })
            }
            Err(e) => Reply::Fail(format!("The log could not be read: {e}")),
        }
    }

    fn settings(app: &AppHandle, args: &Value) -> Reply {
        let all = serde_json::to_value(&*app.state::<crate::AppState>().settings.lock().unwrap_or_else(|e| e.into_inner())).unwrap_or_default();
        let part = match args.get("key").and_then(Value::as_str).filter(|k| !k.is_empty()) {
            Some(k) => match all.get(k) {
                Some(v) => v.clone(),
                None => return Reply::Fail(format!("There is no setting named \"{k}\". There are: {}", all.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>().join(", ")).unwrap_or_default())),
            },
            None => all,
        };
        Reply::Text(serde_json::to_string_pretty(&part).unwrap_or_default())
    }

    fn show(app: &AppHandle, args: &Value) -> Reply {
        let word = |k: &str| args.get(k).and_then(Value::as_str).filter(|v| !v.is_empty() && v.len() <= 40 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
        let mut done = Vec::new();
        if args.get("hide").and_then(Value::as_bool) == Some(true) {
            for label in ["popup", "main"] {
                if let Some(w) = app.get_webview_window(label) {
                    let _ = w.hide();
                }
            }
            done.push("hid the main window and the tray menu".to_string());
        }
        if let Some(page) = word("page") {
            crate::show_main(app.clone(), Some(page.to_string()));
            done.push(format!("opened the main window on \"{page}\""));
        }
        if let Some(mode) = word("popup") {
            crate::show_popup(app, mode, crate::tray_corner(app), true);
            done.push(format!("opened the tray menu as \"{mode}\""));
        }
        if done.is_empty() {
            return Reply::Fail("Say what to show: page, popup or hide.".into());
        }
        let wait = if args.get("page").is_some() || args.get("popup").is_some() { " It takes a moment to draw: wait a second before a screenshot." } else { "" };
        Reply::Text(format!("Ace Rig {}.{wait}", done.join(", and ")))
    }

    fn screenshot(app: &AppHandle, args: &Value) -> Reply {
        let which = args.get("window").and_then(Value::as_str).unwrap_or_default().trim().to_string();
        let found = match which.as_str() {
            "dock" => os::windows().iter().find(|w| w["class"] == os::DOCK && w["shows"] == true).and_then(|w| w["handle"].as_i64()).map(|h| h as isize).ok_or("No dock strip is in view right now. The windows tool lists them all.".to_string()),
            label if app.get_webview_window(label).is_some() => os::handle_of(app, label).ok_or(format!("The window \"{label}\" has no handle yet.")),
            number => number.parse::<isize>().ok().filter(|h| os::is_ours(*h)).ok_or(format!("\"{number}\" is no window of Ace Rig. Use main, popup, wallpaper, dock, or a handle from the windows tool.")),
        };
        let handle = match found {
            Ok(h) => h,
            Err(e) => return Reply::Fail(e),
        };
        let from_screen = args.get("from_screen").and_then(Value::as_bool).unwrap_or(false);
        match os::picture(handle, from_screen) {
            Ok((width, height, rgba, how)) => Reply::Picture(png(width, height, &rgba), format!("Window {handle} ({which}), {width} x {height} pixels, {how}.")),
            Err(e) => Reply::Fail(e),
        }
    }

    #[cfg(windows)]
    pub mod os {
        use serde_json::{json, Value};
        use std::ptr::null_mut;
        use tauri::Manager;
        use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
        use windows_sys::Win32::Graphics::Gdi::*;
        use windows_sys::Win32::Storage::Xps::PrintWindow;
        use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindow, IsWindowVisible};

        /// The class of a dock strip, as `dock/host.rs` names it.
        pub const DOCK: &str = "AceRigDock";
        /// More than this is no window of ours: four screens of 4K side by side.
        const MOST_PIXELS: i64 = 3840 * 2160 * 4;

        pub fn is_ours(handle: isize) -> bool {
            let mut pid = 0;
            unsafe { IsWindow(handle as HWND) != 0 && GetWindowThreadProcessId(handle as HWND, &mut pid) != 0 && pid == std::process::id() }
        }

        pub fn handle_of(app: &tauri::AppHandle, label: &str) -> Option<isize> {
            app.get_webview_window(label)?.hwnd().ok().map(|h| h.0 as isize)
        }

        unsafe extern "system" fn each(w: HWND, all: LPARAM) -> BOOL {
            (*(all as *mut Vec<isize>)).push(w as isize);
            1
        }

        fn text(w: HWND, read: unsafe extern "system" fn(HWND, *mut u16, i32) -> i32) -> String {
            let mut buffer = [0u16; 256];
            let n = unsafe { read(w, buffer.as_mut_ptr(), buffer.len() as i32) }.clamp(0, buffer.len() as i32) as usize;
            String::from_utf16_lossy(&buffer[..n])
        }

        fn rect(w: HWND) -> Option<RECT> {
            let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            (unsafe { GetWindowRect(w, &mut r) } != 0).then_some(r)
        }

        pub fn windows() -> Vec<Value> {
            let mut all: Vec<isize> = Vec::new();
            unsafe { EnumWindows(Some(each), &mut all as *mut Vec<isize> as LPARAM) };
            all.into_iter()
                .filter(|h| is_ours(*h))
                .map(|h| {
                    let w = h as HWND;
                    let r = rect(w).unwrap_or(RECT { left: 0, top: 0, right: 0, bottom: 0 });
                    json!({ "handle": h, "class": text(w, GetClassNameW), "title": text(w, GetWindowTextW), "shows": unsafe { IsWindowVisible(w) } != 0, "left": r.left, "top": r.top, "width": r.right - r.left, "height": r.bottom - r.top })
                })
                .collect()
        }

        /// Width, height, the pixels as red, green, blue, alpha, and how they were got.
        pub fn picture(handle: isize, from_screen: bool) -> Result<(u32, u32, Vec<u8>, &'static str), String> {
            let w = handle as HWND;
            if !is_ours(handle) {
                return Err("That window is gone.".into());
            }
            let r = rect(w).ok_or("Windows does not say where that window is.")?;
            let (width, height) = (r.right - r.left, r.bottom - r.top);
            if width <= 0 || height <= 0 || width as i64 * height as i64 > MOST_PIXELS {
                return Err(format!("That window is {width} x {height} pixels, which is nothing to take a picture of."));
            }
            let shows = unsafe { IsWindowVisible(w) } != 0;
            let take = |screen_copy: bool| -> Option<Vec<u8>> {
                unsafe {
                    let screen = GetDC(null_mut());
                    let dc = CreateCompatibleDC(screen);
                    let mut info: BITMAPINFO = std::mem::zeroed();
                    info.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: width, biHeight: -height, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
                    let mut bits = null_mut();
                    let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                    if bitmap.is_null() || bits.is_null() {
                        DeleteDC(dc);
                        ReleaseDC(null_mut(), screen);
                        return None;
                    }
                    let old = SelectObject(dc, bitmap);
                    // 2: the whole content, also what the graphics card draws.
                    let done = if screen_copy { BitBlt(dc, 0, 0, width, height, screen, r.left, r.top, SRCCOPY | CAPTUREBLT) != 0 } else { PrintWindow(w, dc, 2) != 0 };
                    GdiFlush();
                    let mut data = std::slice::from_raw_parts(bits as *const u8, (width * height * 4) as usize).to_vec();
                    SelectObject(dc, old);
                    DeleteObject(bitmap);
                    DeleteDC(dc);
                    ReleaseDC(null_mut(), screen);
                    // Blue, green, red comes back, and the alpha says nothing.
                    for p in data.chunks_exact_mut(4) {
                        p.swap(0, 2);
                        p[3] = 255;
                    }
                    done.then_some(data)
                }
            };
            let empty = |d: &[u8]| d.chunks_exact(4).all(|p| p[..3] == [0, 0, 0]);
            if !from_screen {
                match take(false) {
                    Some(d) if !empty(&d) => return Ok((width as u32, height as u32, d, "the window's own picture")),
                    // A hidden window has no place on the screen to copy.
                    Some(d) if !shows => return Ok((width as u32, height as u32, d, "the window's own picture, which is empty: the window is hidden")),
                    _ => {}
                }
            }
            if !shows {
                return Err("That window is hidden, so there is nothing of it on the screen.".into());
            }
            let how = if from_screen { "copied from the screen, with whatever lies over it" } else { "copied from the screen, as the window's own picture came back empty; whatever lies over it is in the picture" };
            take(true).map(|d| (width as u32, height as u32, d, how)).ok_or("Windows gave no picture of that part of the screen.".into())
        }
    }

    #[cfg(not(windows))]
    pub mod os {
        use serde_json::Value;
        pub const DOCK: &str = "AceRigDock";
        pub fn is_ours(_handle: isize) -> bool {
            false
        }
        pub fn handle_of(_app: &tauri::AppHandle, _label: &str) -> Option<isize> {
            None
        }
        pub fn windows() -> Vec<Value> {
            Vec::new()
        }
        pub fn picture(_handle: isize, _from_screen: bool) -> Result<(u32, u32, Vec<u8>, &'static str), String> {
            Err("Pictures of windows are only taken on Windows.".into())
        }
    }
}

/// Called once at the start of the app.
pub fn start(app: &tauri::AppHandle) {
    app_tools::begun();
    // Only one copy of Ace Rig runs, so a note that is here now is from one that was ended
    // without a chance to take it away.
    let _ = std::fs::remove_file(crate::data_dir().join(NOTE));
    let on = tauri::Manager::state::<crate::AppState>(app).settings.lock().unwrap_or_else(|e| e.into_inner()).debug_link;
    set(app, on);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ace-rig-link-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_picture_is_a_png_that_reads_back() {
        let rgba: Vec<u8> = (0..3 * 2).flat_map(|i| [i as u8 * 40, 255 - i as u8, 7, 255]).collect();
        let file = png(3, 2, &rgba);
        assert_eq!(&file[..8], &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
        let back = crate::dock::pixels::Pixels::from_png(&file).expect("our own reader opens it");
        assert_eq!((back.width, back.height), (3, 2));
    }

    #[test]
    fn letters_go_there_and_back() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        for n in 0..40usize {
            let data: Vec<u8> = (0..n).map(|i| (i * 37 + 200) as u8).collect();
            assert_eq!(unbase64(&base64(&data)).as_deref(), Some(&data[..]));
        }
        assert!(unbase64("a b").is_none());
    }

    #[test]
    fn the_protocol_is_answered() {
        let call = |tool: &str, args: &Value| match tool {
            "status" => Reply::Text("fine".into()),
            "screenshot" => Reply::Picture(vec![1, 2, 3], format!("of {}", args["window"])),
            _ => Reply::Fail("no".into()),
        };
        let ask = |v: Value| answer(&v, &call);
        let hello = ask(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } })).unwrap();
        assert_eq!(hello["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(hello["result"]["serverInfo"]["name"], "ace-rig");
        assert!(ask(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none(), "a notice wants no answer");
        let list = ask(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).unwrap();
        let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["status", "log", "windows", "screenshot", "show", "settings"]);
        assert!(list["result"]["tools"].as_array().unwrap().iter().all(|t| t["inputSchema"]["type"] == "object" && t["description"].as_str().is_some_and(|d| d.len() > 20)));
        let text = ask(json!({ "jsonrpc": "2.0", "id": "a", "method": "tools/call", "params": { "name": "status" } })).unwrap();
        assert_eq!((text["id"].as_str(), text["result"]["content"][0]["text"].as_str(), text["result"]["isError"].as_bool()), (Some("a"), Some("fine"), Some(false)));
        let shot = ask(json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "screenshot", "arguments": { "window": "main" } } })).unwrap();
        assert_eq!(shot["result"]["content"][1], json!({ "type": "image", "data": "AQID", "mimeType": "image/png" }));
        let failed = ask(json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "log" } })).unwrap();
        assert_eq!(failed["result"]["isError"], true);
        assert_eq!(ask(json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "format_disk" } })).unwrap()["error"]["code"], -32602);
        assert_eq!(ask(json!({ "jsonrpc": "2.0", "id": 6, "method": "resources/list" })).unwrap()["error"]["code"], -32601);
    }

    #[test]
    fn lines_in_and_lines_out() {
        let input = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n\nnot json\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n";
        let mut out = Vec::new();
        bridge(&input[..], &mut out, &|_, _| Reply::Text(String::new()));
        let lines: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], json!({ "jsonrpc": "2.0", "id": 1, "result": {} }));
        assert_eq!(lines[1]["error"]["code"], -32700);
    }

    #[test]
    fn the_two_halves_talk_and_only_with_the_secret() {
        let dir = folder("talk");
        assert_eq!(ask(&dir, "status", &Value::Null), Reply::Fail(OFF.into()), "nothing listens yet");
        let link = serve(&dir, |tool, args| match tool {
            "status" => Reply::Text(format!("asked with {args}")),
            "screenshot" => Reply::Picture(png(1, 1, &[9, 8, 7, 255]), "one pixel".into()),
            "broken" => panic!("a mistake"),
            _ => Reply::Fail("no such tool".into()),
        })
        .unwrap();
        assert_eq!(ask(&dir, "status", &json!({ "a": 1 })), Reply::Text("asked with {\"a\":1}".into()));
        assert_eq!(ask(&dir, "screenshot", &Value::Null), Reply::Picture(png(1, 1, &[9, 8, 7, 255]), "one pixel".into()));
        assert_eq!(ask(&dir, "nothing", &Value::Null), Reply::Fail("no such tool".into()));
        assert!(matches!(ask(&dir, "broken", &Value::Null), Reply::Fail(e) if e.contains("mistake")));
        assert_eq!(ask(&dir, "status", &Value::Null), Reply::Text("asked with null".into()), "it goes on after a mistake");

        // Somebody who knows the port but not the secret is told nothing.
        let note: Value = serde_json::from_str(&std::fs::read_to_string(dir.join(NOTE)).unwrap()).unwrap();
        assert_eq!(note["token"].as_str().unwrap().len(), 64);
        let mut stranger = TcpStream::connect((Ipv4Addr::LOCALHOST, link.port)).unwrap();
        writeln!(stranger, "{}", json!({ "token": "0".repeat(64), "tool": "status" })).unwrap();
        let mut got = String::new();
        let _ = stranger.read_to_string(&mut got);
        assert_eq!(got, "");
        // Nor a web page, which can only send what a browser sends.
        let mut page = TcpStream::connect((Ipv4Addr::LOCALHOST, link.port)).unwrap();
        write!(page, "POST / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let _ = page.read_to_string(&mut got);
        assert_eq!(got, "");

        let port = link.port;
        drop(link);
        assert!(!dir.join(NOTE).exists(), "the note goes with the link");
        assert_eq!(ask(&dir, "status", &Value::Null), Reply::Fail(OFF.into()));
        std::thread::sleep(Duration::from_millis(200));
        assert!(TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(300)).is_err(), "nothing listens any more");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn it_listens_on_this_pc_only() {
        let dir = folder("local");
        let link = serve(&dir, |_, _| Reply::Text(String::new())).unwrap();
        // The note has what the other half needs and nothing else.
        let note: Value = serde_json::from_str(&std::fs::read_to_string(dir.join(NOTE)).unwrap()).unwrap();
        assert_eq!(note["port"], link.port);
        assert_eq!(note["pid"], std::process::id());
        assert_eq!(note.as_object().unwrap().len(), 3);
        drop(link);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
