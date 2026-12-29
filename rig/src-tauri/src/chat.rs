//! Chat in the dashboard's Assistant tile, through what the person has on this PC. Ace Rig
//! holds no key and no account, and sends nothing to anybody of its own accord. There are
//! three ways, and each is there only if its tool is:
//!
//! - Claude: Claude Code's `claude`, asked to print and to have no tools at all.
//! - ChatGPT: OpenAI's `codex exec`, in its read-only sandbox and without the user's config,
//!   so that no connector of theirs is started. Codex has no way to run without its tools, so
//!   it can still read files on the PC when asked to, and the tile says so.
//! - A local model: Ollama or LM Studio at 127.0.0.1 and at no other address.
//!
//! A tool is started with one fixed command line, in an empty folder of Ace Rig's own, and is
//! handed the words on standard input. Only the dashboard's window may ask, and what it sends
//! is the words and which chat, never a command.
//!
//! The chats begun here are kept in `chats.json` beside the settings. Claude Code's own chats
//! on this PC are listed too, a page at a time: of each only a title, its time and the name of
//! its project's folder are read, they are held by the page that asked and written nowhere.
//! One of them can be carried on from the tile, where Claude still has no tools.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, WebviewWindow};

/// The ways to chat: its id, its name, and the files its tool may be called on the PATH.
const WAYS: [(&str, &str, &[&str]); 3] = [("claude", "Claude", &["claude.exe", "claude.cmd"]), ("gpt", "ChatGPT", &["codex.exe", "codex.cmd"]), ("local", "Local model", &[])];
/// The programs that serve a model on this PC, and the port each listens on.
const LOCAL: [(&str, u16); 2] = [("Ollama", 11434), ("LM Studio", 1234)];
/// How many of Claude Code's chats are looked at for one page, and how much of each file.
pub const PAGE: usize = 30;
const HEAD: u64 = 256 * 1024;
pub const MOST_CHATS: usize = 40;
pub const MOST_TURNS: usize = 80;
/// Characters of one message, and of one reply that is kept.
pub const LONGEST: usize = 8000;
const REPLY: usize = 60_000;
const TITLE: usize = 48;
const EVENT: &str = "chat";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Turn {
    /// The person's words; otherwise the reply.
    pub you: bool,
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Chat {
    pub id: String,
    /// One of `WAYS`.
    pub way: String,
    pub title: String,
    /// Seconds since 1970 of the last word in it.
    pub at: i64,
    pub turns: Vec<Turn>,
    /// The tool's own name for this chat, and whether the tool has heard of it yet.
    pub session: String,
    pub begun: bool,
    /// The project a chat of Claude Code's own belongs to. Empty for one begun here.
    pub project: String,
}

/// What a line of the tool's output is.
#[derive(Debug, PartialEq)]
pub enum Piece {
    /// More of the reply.
    More(String),
    /// The reply so far, whole. Used where no pieces came.
    Whole(String),
    /// The end, with what went wrong if anything did.
    End(Option<String>),
    /// The name the tool gave the chat.
    Session(String),
    Other,
}

/// One line of `claude --output-format stream-json`.
pub fn read_line(line: &str) -> Piece {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { return Piece::Other };
    match v["type"].as_str() {
        Some("stream_event") if v["event"]["type"] == "content_block_delta" && v["event"]["delta"]["type"] == "text_delta" => v["event"]["delta"]["text"].as_str().map_or(Piece::Other, |t| Piece::More(t.into())),
        Some("assistant") => {
            let text: String = v["message"]["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect();
            if text.is_empty() { Piece::Other } else { Piece::Whole(text) }
        }
        Some("result") => Piece::End(v["is_error"].as_bool().unwrap_or(false).then(|| v["result"].as_str().filter(|t| !t.is_empty()).unwrap_or("The assistant could not answer.").to_string())),
        _ => Piece::Other,
    }
}

/// One line of `codex exec --json`. It gives whole messages, never pieces of one.
pub fn read_codex(line: &str) -> Piece {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { return Piece::Other };
    let said = |m: &serde_json::Value| m.as_str().filter(|t| !t.is_empty()).unwrap_or("The assistant could not answer.").to_string();
    match v["type"].as_str() {
        Some("thread.started") => v["thread_id"].as_str().map_or(Piece::Other, |t| Piece::Session(t.into())),
        Some("item.completed") if v["item"]["type"] == "agent_message" => v["item"]["text"].as_str().filter(|t| !t.is_empty()).map_or(Piece::Other, |t| Piece::More(format!("{t}\n\n"))),
        Some("turn.completed") => Piece::End(None),
        Some("turn.failed") => Piece::End(Some(said(&v["error"]["message"]))),
        Some("error") => Piece::End(Some(said(&v["message"]))),
        _ => Piece::Other,
    }
}

/// One line of a local model's answer, as OpenAI's Chat Completions streams it.
pub fn read_sse(line: &str) -> Piece {
    let Some(data) = line.strip_prefix("data:").map(str::trim) else { return Piece::Other };
    if data == "[DONE]" {
        return Piece::End(None);
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(data) else { return Piece::Other };
    if let Some(e) = v["error"]["message"].as_str() {
        return Piece::End(Some(e.to_string()));
    }
    v["choices"][0]["delta"]["content"].as_str().filter(|t| !t.is_empty()).map_or(Piece::Other, |t| Piece::More(t.into()))
}

/// A name for a chat from its first words.
pub fn title(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("Chat");
    let short: String = line.chars().take(TITLE).collect();
    if line.chars().count() > TITLE { format!("{}...", short.trim_end()) } else { short }
}

/// A new id in the shape the tool asks of a session: 32 hexadecimal digits in five groups.
pub fn new_id() -> String {
    let mut b = [0u8; 16];
    if getrandom::fill(&mut b).is_err() {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        b.copy_from_slice(&(t ^ (std::process::id() as u128) << 64).to_le_bytes());
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

fn is_id(s: &str) -> bool {
    s.len() == 36 && s.chars().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() && !c.is_ascii_uppercase() })
}

fn clip(text: &str, most: usize) -> String {
    text.chars().filter(|c| !c.is_control() || *c == '\n' || *c == '\t').take(most).collect()
}

/// The chats as they are kept: whole ones only, the newest first, and no more than there is room for.
pub fn tidy(mut all: Vec<Chat>) -> Vec<Chat> {
    let mut seen: Vec<String> = Vec::new();
    all.retain(|c| is_id(&c.id) && (is_id(&c.session) || (c.way != "claude" && c.session.is_empty())) && WAYS.iter().any(|w| w.0 == c.way) && !c.turns.is_empty() && !seen.contains(&c.id) && { seen.push(c.id.clone()); true });
    for c in &mut all {
        c.title = title(&clip(&c.title, TITLE + 3));
        c.project = clip(&c.project, 60).replace('\n', " ");
        if c.turns.len() > MOST_TURNS {
            c.turns.drain(..c.turns.len() - MOST_TURNS);
        }
        for t in &mut c.turns {
            t.text = clip(&t.text, if t.you { LONGEST } else { REPLY });
        }
    }
    all.sort_by_key(|c| std::cmp::Reverse(c.at));
    all.truncate(MOST_CHATS);
    all
}

pub fn load(file: &Path) -> Vec<Chat> {
    tidy(std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default())
}

pub fn save(file: &Path, all: &[Chat]) -> Result<(), String> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(file, serde_json::to_string(all).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// The first of `names` that is a file in one of the folders of `path`.
pub fn find(path: &std::ffi::OsStr, names: &[&str]) -> Option<PathBuf> {
    std::env::split_paths(path).filter(|d| d.is_absolute()).flat_map(|d| names.iter().map(move |n| d.join(n))).find(|f| f.is_file())
}

fn tool(way: &str) -> Option<PathBuf> {
    let names = WAYS.iter().find(|w| w.0 == way)?.2;
    find(&std::env::var_os("PATH")?, names)
}

/// What a tool is started with. Nothing of it comes from the page but which chat it is.
pub fn arguments(chat: &Chat) -> Vec<String> {
    let own = |all: &[&str]| all.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    if chat.way == "gpt" {
        // Read-only, and without the user's config: a connector set up there could run commands.
        let mut a = own(&["exec", "--json", "--skip-git-repo-check", "--sandbox", "read-only", "--ignore-user-config"]);
        if chat.begun && is_id(&chat.session) {
            a.extend(["resume".to_string(), chat.session.clone()]);
        }
        a.push("-".into());
        return a;
    }
    let mut a = own(&["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--tools", "", "--restricted", "--strict-mcp-config", "--disable-slash-commands"]);
    a.push(if chat.begun { "--resume" } else { "--session-id" }.into());
    a.push(chat.session.clone());
    a
}

/// Starts a tool on one message, in `room`, and gives it and what it writes.
pub fn start(program: &Path, chat: &Chat, room: &Path, text: &str) -> Result<(Child, std::process::ChildStdout), String> {
    let mut c = Command::new(program);
    c.args(arguments(chat)).current_dir(room).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = c.spawn().map_err(|e| format!("The assistant's tool would not start: {e}"))?;
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(text.as_bytes());
    }
    let out = child.stdout.take().ok_or("The assistant's tool gave nothing to read.")?;
    Ok((child, out))
}

// ---------- Claude Code's own chats ----------

/// What the list shows of one of them, and nothing more of it is read.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Found {
    pub id: String,
    pub title: String,
    pub at: i64,
    pub project: String,
}

/// Every chat file under Claude Code's projects folder with when it was last written, newest first.
pub fn sessions(root: &Path) -> Vec<(PathBuf, i64)> {
    let dirs = std::fs::read_dir(root).into_iter().flatten().flatten().map(|d| d.path()).filter(|d| d.is_dir());
    let mut all: Vec<(PathBuf, i64)> = dirs
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .filter_map(|f| {
            let path = f.path();
            let named = path.extension().is_some_and(|e| e == "jsonl") && path.file_stem().and_then(|s| s.to_str()).is_some_and(is_id);
            let at = f.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
            named.then_some((path, at))
        })
        .collect();
    all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    all
}

/// The title of a chat and the name of its project's folder, from the start of its file.
pub fn head(file: &Path) -> (String, String) {
    use std::io::Read;
    let mut text = Vec::new();
    if let Ok(f) = std::fs::File::open(file) {
        let _ = f.take(HEAD).read_to_end(&mut text);
    }
    let (mut named, mut first, mut project) = (None, None, String::new());
    for line in String::from_utf8_lossy(&text).lines() {
        // Most lines are long records of other kinds: only these two are looked into.
        let (titled, said) = (line.contains("\"custom-title\""), line.contains("\"type\":\"user\""));
        if !titled && !(said && (first.is_none() || project.is_empty())) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if v["type"] == "custom-title" {
            named = v["customTitle"].as_str().or(v["title"].as_str()).map(str::to_string).or(named);
        } else if v["type"] == "user" {
            if project.is_empty() {
                project = v["cwd"].as_str().and_then(|c| c.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next()).unwrap_or_default().to_string();
            }
            let words = v["message"]["content"].as_str().map(str::trim).filter(|w| !w.is_empty() && !w.starts_with('<'));
            if first.is_none() && v["isMeta"] != true && v["isSidechain"] != true {
                first = words.map(str::to_string);
            }
        }
    }
    if project.is_empty() {
        project = file.parent().and_then(|d| d.file_name()).and_then(|n| n.to_str()).and_then(|n| n.rsplit('-').next()).unwrap_or_default().to_string();
    }
    (title(&clip(&named.or(first).unwrap_or_default(), 400)), clip(&project, 60))
}

/// A page of them from the one numbered `from`: the chats, where the next page begins, and
/// whether there is one. Those in `skip` are left out.
pub fn found(root: &Path, skip: &[String], from: usize) -> (Vec<Found>, usize, bool) {
    let all = sessions(root);
    let page = all.iter().skip(from).take(PAGE).filter_map(|(file, at)| {
        let id = file.file_stem()?.to_str()?.to_string();
        let (title, project) = head(file);
        (!skip.contains(&id)).then_some(Found { id, title, at: *at, project })
    });
    (page.collect(), (from + PAGE).min(all.len()), from + PAGE < all.len())
}

fn claude_root() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).or_else(|| std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".claude"))).unwrap_or_default().join("projects")
}

// ---------- a model on this PC ----------

/// The program that answers on this PC now, and its port. Only 127.0.0.1 is ever asked.
fn local() -> Option<(&'static str, u16)> {
    LOCAL.iter().copied().find(|(_, port)| std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], *port)), Duration::from_millis(150)).is_ok())
}

/// What a local model is sent: the chat so far, to be answered in pieces.
pub fn local_body(model: &str, chat: &Chat) -> String {
    let said: Vec<_> = chat.turns.iter().map(|t| serde_json::json!({ "role": if t.you { "user" } else { "assistant" }, "content": t.text })).collect();
    serde_json::json!({ "model": model, "stream": true, "messages": said }).to_string()
}

async fn local_ask(port: u16, chat: &Chat, stop: &AtomicBool, mut hear: impl FnMut(&str)) -> Result<(), String> {
    let at = format!("http://127.0.0.1:{port}/v1");
    let client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(3)).build().map_err(|e| e.to_string())?;
    let models = client.get(format!("{at}/models")).timeout(Duration::from_secs(5)).send().await.map_err(|e| e.to_string())?.text().await.map_err(|e| e.to_string())?;
    let models: serde_json::Value = serde_json::from_str(&models).map_err(|e| e.to_string())?;
    let model = models["data"][0]["id"].as_str().ok_or("The local model server has no model. Pull or load one first.")?.to_string();
    let mut answer = client.post(format!("{at}/chat/completions")).header("content-type", "application/json").body(local_body(&model, chat)).send().await.map_err(|e| e.to_string())?;
    if !answer.status().is_success() {
        return Err(format!("The local model answered {}.", answer.status()));
    }
    let mut rest = String::new();
    while let Some(part) = answer.chunk().await.map_err(|e| e.to_string())? {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        rest.push_str(&String::from_utf8_lossy(&part));
        while let Some(end) = rest.find('\n') {
            let line: String = rest.drain(..=end).collect();
            match read_sse(line.trim()) {
                Piece::More(t) => hear(&t),
                Piece::End(None) => return Ok(()),
                Piece::End(Some(e)) => return Err(e),
                _ => {}
            }
        }
    }
    Ok(())
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn file() -> PathBuf {
    crate::data_dir().join("chats.json")
}

static STORE: Mutex<()> = Mutex::new(());
#[derive(Clone)]
enum Job {
    Tool(Arc<Mutex<Child>>),
    Asking(Arc<AtomicBool>),
}

impl Job {
    fn stop(&self) {
        match self {
            Job::Tool(child) => {
                let _ = child.lock().unwrap_or_else(|e| e.into_inner()).kill();
            }
            Job::Asking(stop) => stop.store(true, Ordering::Relaxed),
        }
    }
}

static RUNNING: Mutex<Option<HashMap<String, Job>>> = Mutex::new(None);

fn running<T>(f: impl FnOnce(&mut HashMap<String, Job>) -> T) -> T {
    f(RUNNING.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new))
}

fn ours(window: &WebviewWindow) -> Result<(), String> {
    if window.label() == crate::dash::LABEL {
        Ok(())
    } else {
        Err("Only the dashboard's Assistant tile chats.".into())
    }
}

#[derive(Serialize, Clone)]
pub struct Way {
    id: &'static str,
    name: &'static str,
    /// For the toggle, where the name is long.
    short: &'static str,
    /// It can chat on this PC now.
    there: bool,
    /// Why it cannot, where it cannot.
    why: &'static str,
    /// What the tile says of where the words go.
    sends: String,
    /// What else is worth saying of it.
    note: String,
}

#[derive(Serialize, Clone)]
pub struct Line {
    id: String,
    way: String,
    title: String,
    at: i64,
    /// A reply is being written.
    busy: bool,
    session: String,
    project: String,
}

#[derive(Serialize, Clone)]
pub struct State {
    ways: Vec<Way>,
    chats: Vec<Line>,
}

fn state() -> State {
    let ways = WAYS.iter().map(|w| {
        let served = if w.0 == "local" { local() } else { None };
        let there = if w.0 == "local" { served.is_some() } else { tool(w.0).is_some() };
        Way {
            id: w.0,
            name: w.1,
            short: if w.0 == "local" { "Local" } else { w.1 },
            there,
            why: match (w.0, there) {
                (_, true) => "",
                ("claude", _) => "Claude Code is not on this PC. With it installed and signed in, you can chat here.",
                ("gpt", _) => "Chatting with ChatGPT here goes through OpenAI's Codex command line tool, and it is not on this PC. With it installed and signed in, you can chat here. Until then the key opens the app.",
                _ => "No model is answering on this PC. Start Ollama or LM Studio with a model, and you can chat here.",
            },
            sends: match (w.0, served) {
                ("claude", _) => "Sent by your own Claude Code, on your own account. Ace Rig keeps no key and sends nothing itself.".into(),
                ("gpt", _) => "Sent by your own Codex, on your own account. Ace Rig keeps no key and sends nothing itself. Codex cannot change anything from here, but it can read files on this PC if you ask it to, and what it reads goes to OpenAI.".into(),
                (_, Some((name, _))) => format!("Stays on this PC: it goes to {name} at 127.0.0.1 and nowhere else."),
                _ => "Stays on this PC.".into(),
            },
            note: String::new(),
        }
    });
    let busy = running(|r| r.keys().cloned().collect::<Vec<_>>());
    let _held = STORE.lock().unwrap_or_else(|e| e.into_inner());
    State { ways: ways.collect(), chats: load(&file()).into_iter().map(|c| Line { busy: busy.contains(&c.id), id: c.id, way: c.way, title: c.title, at: c.at, session: c.session, project: c.project }).collect() }
}

#[derive(Serialize, Clone)]
pub struct Page {
    chats: Vec<Found>,
    next: usize,
    more: bool,
}

/// A page of Claude Code's own chats on this PC, for the list. Those kept here already are left out.
#[tauri::command(async)]
pub fn chat_found(window: WebviewWindow, from: usize) -> Result<Page, String> {
    ours(&window)?;
    let kept: Vec<String> = {
        let _held = STORE.lock().unwrap_or_else(|e| e.into_inner());
        load(&file()).into_iter().map(|c| c.session).collect()
    };
    let (chats, next, more) = found(&claude_root(), &kept, from);
    Ok(Page { chats, next, more })
}

#[tauri::command(async)]
pub fn chat_state(window: WebviewWindow) -> Result<State, String> {
    ours(&window)?;
    Ok(state())
}

/// One chat, with its words.
#[tauri::command(async)]
pub fn chat_read(window: WebviewWindow, id: String) -> Result<Chat, String> {
    ours(&window)?;
    let _held = STORE.lock().unwrap_or_else(|e| e.into_inner());
    load(&file()).into_iter().find(|c| c.id == id).ok_or_else(|| "That chat is not kept any more.".into())
}

/// What the tile hears while a reply is written: more of it, or its end.
#[derive(Serialize, Clone)]
struct Heard<'a> {
    id: &'a str,
    more: Option<&'a str>,
    done: bool,
    error: Option<String>,
}

/// What came of one asking is kept, and the tile is told that it is over.
fn end(app: &AppHandle, id: &str, reply: String, mut error: Option<String>, heard: bool, session: Option<String>) {
    let stopped = running(|r| r.remove(id)).is_none();
    if reply.is_empty() && error.is_none() && !stopped {
        error = Some("There was no answer. Is the assistant's tool signed in? Run it once in a terminal to see.".into());
    }
    {
        let _held = STORE.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = load(&file());
        if let Some(c) = all.iter_mut().find(|c| c.id == id) {
            if let Some(s) = session.filter(|s| is_id(s)) {
                c.session = s;
                c.begun = true;
            } else if heard && c.way == "claude" {
                c.begun = true;
            } else if !c.begun && c.way == "claude" {
                // The tool may or may not know the name by now: a new one is sure to work.
                c.session = new_id();
            }
            if !reply.trim().is_empty() {
                c.turns.push(Turn { you: false, text: reply.trim_end().to_string() });
                c.at = now();
            }
            let _ = save(&file(), &tidy(all));
        }
    }
    let _ = app.emit_to(crate::dash::LABEL, EVENT, Heard { id, more: None, done: true, error });
}

/// Says `text` in the chat `id`, or in a new one, or in one of Claude Code's own (`resume`,
/// its name there). The reply comes as events; this gives the chat.
#[tauri::command(async)]
pub fn chat_say(app: AppHandle, window: WebviewWindow, way: String, id: Option<String>, text: String, resume: Option<String>) -> Result<Chat, String> {
    ours(&window)?;
    let text = clip(text.trim(), LONGEST + 1);
    if text.is_empty() {
        return Err("There is nothing to say.".into());
    }
    if text.chars().count() > LONGEST {
        return Err(format!("That is too long: {LONGEST} characters at most."));
    }
    let served = if way == "local" { Some(local().ok_or("No model is answering on this PC.")?) } else { None };
    let program = if way == "local" { None } else { Some(tool(&way).ok_or("That assistant cannot chat here.")?) };
    // One of Claude Code's own: it has to be a chat that is really there, and its title and
    // project are read here again, not taken from the page.
    let carried = match resume.filter(|_| id.is_none()) {
        Some(s) if way == "claude" && is_id(&s) => {
            let file = sessions(&claude_root()).into_iter().map(|f| f.0).find(|f| f.file_stem().and_then(|n| n.to_str()) == Some(s.as_str())).ok_or("That chat is not on this PC any more.")?;
            Some((s, head(&file)))
        }
        Some(_) => return Err("That is not a chat that can be carried on.".into()),
        None => None,
    };
    let chat = {
        let _held = STORE.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = load(&file());
        let mut chat = match (&id, carried) {
            (Some(id), _) => {
                if running(|r| r.contains_key(id)) {
                    return Err("It is still answering.".into());
                }
                let at = all.iter().position(|c| &c.id == id && c.way == way).ok_or("That chat is not kept any more.")?;
                all.remove(at)
            }
            (None, Some((session, (title, project)))) => Chat { id: new_id(), way: way.clone(), title, session, begun: true, project, ..Chat::default() },
            (None, None) => Chat { id: new_id(), way: way.clone(), title: title(&text), session: if way == "claude" { new_id() } else { String::new() }, ..Chat::default() },
        };
        chat.turns.push(Turn { you: true, text: text.clone() });
        chat.at = now();
        all.insert(0, chat.clone());
        save(&file(), &tidy(all))?;
        chat
    };
    let id = chat.id.clone();
    let tell = |app: &AppHandle, id: &str, t: &str| {
        let _ = app.emit_to(crate::dash::LABEL, EVENT, Heard { id, more: Some(t), done: false, error: None });
    };
    if let Some((_, port)) = served {
        let stop = Arc::new(AtomicBool::new(false));
        running(|r| r.insert(id.clone(), Job::Asking(stop.clone())));
        let asked = chat.clone();
        tauri::async_runtime::spawn(async move {
            let mut reply = String::new();
            let error = local_ask(port, &asked, &stop, |t| {
                if reply.chars().count() < REPLY {
                    reply.push_str(t);
                    tell(&app, &id, t);
                }
            })
            .await
            .err();
            end(&app, &id, reply, error, true, None);
        });
        return Ok(chat);
    }
    // An empty folder of our own: the tool has nothing there to read.
    let room = crate::data_dir().join("chat-room");
    std::fs::create_dir_all(&room).map_err(|e| e.to_string())?;
    let (child, out) = match start(&program.unwrap_or_default(), &chat, &room, &text) {
        Ok(both) => both,
        Err(e) => {
            end(&app, &id, String::new(), Some(e.clone()), false, None);
            return Err(e);
        }
    };
    let child = Arc::new(Mutex::new(child));
    running(|r| r.insert(id.clone(), Job::Tool(child.clone())));
    let read: fn(&str) -> Piece = if way == "gpt" { read_codex } else { read_line };
    let _ = std::thread::Builder::new().name("chat".into()).spawn(move || {
        let (mut reply, mut error, mut heard, mut session) = (String::new(), None, false, None);
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            match read(&line) {
                Piece::More(t) => {
                    heard = true;
                    if reply.chars().count() < REPLY {
                        reply.push_str(&t);
                        tell(&app, &id, &t);
                    }
                }
                Piece::Whole(t) => {
                    heard = true;
                    if reply.is_empty() {
                        tell(&app, &id, &t);
                        reply = t;
                    }
                }
                Piece::Session(s) => session = Some(s),
                Piece::End(e) => {
                    error = e;
                    break;
                }
                Piece::Other => {}
            }
        }
        {
            let mut c = child.lock().unwrap_or_else(|e| e.into_inner());
            let _ = c.kill();
            let _ = c.wait();
        }
        end(&app, &id, reply, error, heard, session);
    });
    Ok(chat)
}

/// Stops the reply that is being written. What came so far is kept.
#[tauri::command(async)]
pub fn chat_stop(window: WebviewWindow, id: String) -> Result<(), String> {
    ours(&window)?;
    if let Some(job) = running(|r| r.remove(&id)) {
        job.stop();
    }
    Ok(())
}

/// Takes a chat off the list. The tool's own record of it, in the tool's folder, is the tool's.
#[tauri::command(async)]
pub fn chat_forget(window: WebviewWindow, id: String) -> Result<State, String> {
    ours(&window)?;
    if let Some(job) = running(|r| r.remove(&id)) {
        job.stop();
    }
    {
        let _held = STORE.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = load(&file());
        all.retain(|c| c.id != id);
        save(&file(), &all)?;
    }
    Ok(state())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_tools_lines() {
        assert_eq!(read_line(r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ok"}},"session_id":"x"}"#), Piece::More("ok".into()));
        assert_eq!(read_line(r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"hm"}}}"#), Piece::Other);
        assert_eq!(read_line(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Hello "},{"type":"tool_use","name":"x"},{"type":"text","text":"there"}]}}"#), Piece::Whole("Hello there".into()));
        assert_eq!(read_line(r#"{"type":"result","is_error":false,"result":"ok"}"#), Piece::End(None));
        assert_eq!(read_line(r#"{"type":"result","is_error":true,"result":"Not logged in"}"#), Piece::End(Some("Not logged in".into())));
        assert_eq!(read_line(r#"{"type":"result","is_error":true}"#), Piece::End(Some("The assistant could not answer.".into())));
        assert_eq!(read_line(r#"{"type":"system","subtype":"init","tools":[]}"#), Piece::Other);
        assert_eq!(read_line("SessionEnd hook failed"), Piece::Other);
    }

    #[test]
    fn names_a_chat_from_its_first_words() {
        assert_eq!(title("\n  What is a chamfer?  \nAnd more"), "What is a chamfer?");
        let long = title(&"word ".repeat(30));
        assert!(long.ends_with("...") && long.chars().count() <= TITLE + 3);
        assert_eq!(title("  \n "), "Chat");
    }

    #[test]
    fn makes_ids_the_tool_takes() {
        let (a, b) = (new_id(), new_id());
        assert!(is_id(&a) && is_id(&b) && a != b, "{a} {b}");
        assert_eq!(a.as_bytes()[14], b'4');
        assert!(!is_id("e026f558-239a-4cb9-bb71-6d79810814c7; calc") && !is_id("E026F558-239A-4CB9-BB71-6D79810814C7"));
    }

    fn chat(id: &str, at: i64, turns: usize) -> Chat {
        Chat { id: id.into(), way: "claude".into(), title: "T".into(), at, turns: (0..turns).map(|i| Turn { you: i % 2 == 0, text: format!("t{i}") }).collect(), session: new_id(), begun: true, project: String::new() }
    }

    #[test]
    fn keeps_whole_chats_newest_first() {
        let (a, b) = (new_id(), new_id());
        let mut all = vec![chat(&a, 5, 2), chat(&b, 9, MOST_TURNS + 6), chat(&a, 7, 2), chat("nope", 99, 2), chat(&new_id(), 50, 0), Chat { way: "gemini".into(), ..chat(&new_id(), 60, 2) }];
        all[0].turns[0].text = format!("a\u{7}b\r\n{}", "x".repeat(LONGEST + 50));
        let kept = tidy(all);
        assert_eq!(kept.iter().map(|c| c.id.clone()).collect::<Vec<_>>(), [b, a]);
        assert_eq!(kept[0].turns.len(), MOST_TURNS);
        assert_eq!(kept[0].turns[0].text, "t6");
        assert!(kept[1].turns[0].text.starts_with("ab\nxxx") && kept[1].turns[0].text.chars().count() == LONGEST);
        let many: Vec<Chat> = (0..MOST_CHATS as i64 + 5).map(|i| chat(&new_id(), i, 1)).collect();
        let kept = tidy(many);
        assert_eq!((kept.len(), kept[0].at), (MOST_CHATS, MOST_CHATS as i64 + 4));
    }

    #[test]
    fn saves_and_loads_and_finds_a_tool() {
        let dir = std::env::temp_dir().join(format!("ace-rig-chat-{}", new_id()));
        let file = dir.join("deep").join("chats.json");
        assert!(load(&file).is_empty());
        let all = vec![chat(&new_id(), 3, 2)];
        save(&file, &all).unwrap();
        assert_eq!(load(&file), all);
        std::fs::write(&file, "not json").unwrap();
        assert!(load(&file).is_empty());
        std::fs::write(dir.join("claude.cmd"), "").unwrap();
        let path = std::env::join_paths([PathBuf::from("relative"), dir.join("deep"), dir.clone()]).unwrap();
        assert_eq!(find(&path, &["claude.exe", "claude.cmd"]), Some(dir.join("claude.cmd")));
        assert_eq!(find(&path, &["codex.exe"]), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn starts_the_tool_with_no_tools_and_nothing_from_the_page() {
        let mut c = chat(&new_id(), 1, 1);
        c.begun = false;
        let a = arguments(&c);
        assert_eq!(&a[a.len() - 2..], ["--session-id".to_string(), c.session.clone()]);
        let at = a.iter().position(|x| x == "--tools").unwrap();
        assert_eq!(a[at + 1], "");
        assert!(a.contains(&"-p".to_string()) && a.contains(&"--restricted".to_string()) && a.contains(&"--strict-mcp-config".to_string()));
        c.begun = true;
        assert_eq!(arguments(&c)[a.len() - 2], "--resume");
        assert!(!arguments(&c).iter().any(|x| x.contains("t0")), "the words go in on standard input");
    }

    #[test]
    fn reads_codex_and_a_local_model() {
        assert_eq!(read_codex(r#"{"type":"thread.started","thread_id":"0199a213-81c0-7800-8aa1-bbab2a035a53"}"#), Piece::Session("0199a213-81c0-7800-8aa1-bbab2a035a53".into()));
        assert_eq!(read_codex(r#"{"type":"item.completed","item":{"id":"item_3","type":"agent_message","text":"Hello."}}"#), Piece::More("Hello.\n\n".into()));
        assert_eq!(read_codex(r#"{"type":"item.completed","item":{"id":"item_1","type":"command_execution","command":"ls"}}"#), Piece::Other);
        assert_eq!(read_codex(r#"{"type":"turn.completed","usage":{"input_tokens":1}}"#), Piece::End(None));
        assert_eq!(read_codex(r#"{"type":"turn.failed","error":{"message":"Not signed in"}}"#), Piece::End(Some("Not signed in".into())));
        assert_eq!(read_codex(r#"{"type":"error","message":"stream error"}"#), Piece::End(Some("stream error".into())));
        assert_eq!(read_sse(r#"data: {"choices":[{"delta":{"content":"Hi"}}]}"#), Piece::More("Hi".into()));
        assert_eq!(read_sse(r#"data: {"choices":[{"delta":{"role":"assistant"}}]}"#), Piece::Other);
        assert_eq!(read_sse("data: [DONE]"), Piece::End(None));
        assert_eq!(read_sse(r#"data: {"error":{"message":"model not found"}}"#), Piece::End(Some("model not found".into())));
        assert_eq!(read_sse(": keep-alive"), Piece::Other);
        let mut c = chat(&new_id(), 1, 3);
        let body: serde_json::Value = serde_json::from_str(&local_body("llama3", &c)).unwrap();
        assert_eq!((body["model"].as_str(), body["stream"].as_bool(), body["messages"].as_array().map(Vec::len)), (Some("llama3"), Some(true), Some(3)));
        assert_eq!((body["messages"][0]["role"].as_str(), body["messages"][1]["role"].as_str()), (Some("user"), Some("assistant")));
        // Codex: read-only and without the user's config, the words on standard input.
        c.way = "gpt".into();
        c.begun = false;
        c.session.clear();
        assert_eq!(arguments(&c), ["exec", "--json", "--skip-git-repo-check", "--sandbox", "read-only", "--ignore-user-config", "-"]);
        c.begun = true;
        c.session = "0199a213-81c0-7800-8aa1-bbab2a035a53".into();
        assert_eq!(&arguments(&c)[6..], ["resume", "0199a213-81c0-7800-8aa1-bbab2a035a53", "-"]);
        // A chat of Codex's has no name until Codex gives one, and is kept all the same.
        c.session.clear();
        assert_eq!(tidy(vec![c.clone()]).len(), 1);
        c.way = "claude".into();
        assert!(tidy(vec![c]).is_empty());
    }

    #[test]
    fn lists_claude_codes_own_chats_by_the_start_of_each() {
        let root = std::env::temp_dir().join(format!("ace-rig-chat-found-{}", new_id()));
        let (a, b) = (root.join("C--Users-me-code-shop"), root.join("C--Users-me-notes"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let (one, two, three) = (new_id(), new_id(), new_id());
        let big = "x".repeat(3000);
        std::fs::write(a.join(format!("{one}.jsonl")), format!("{{\"type\":\"api-request-blob\",\"blob\":\"{big}\"}}\n{{\"type\":\"user\",\"isMeta\":true,\"cwd\":\"C:\\\\Users\\\\me\\\\code\\\\shop\",\"message\":{{\"content\":\"<system>hidden</system>\"}}}}\n{{\"type\":\"user\",\"cwd\":\"C:\\\\Users\\\\me\\\\code\\\\shop\",\"message\":{{\"content\":\"Fix the basket total\\nplease\"}}}}\n{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\"}}]}}}}\n")).unwrap();
        std::fs::write(b.join(format!("{two}.jsonl")), "{\"type\":\"user\",\"message\":{\"content\":\"First words\"}}\n{\"type\":\"custom-title\",\"customTitle\":\"Shopping list\"}\nnot json\n").unwrap();
        std::fs::write(b.join(format!("{three}.jsonl")), "").unwrap();
        std::fs::write(b.join("notes.txt"), "{\"type\":\"user\"}").unwrap();
        std::fs::write(b.join("not-an-id.jsonl"), "").unwrap();
        assert_eq!(sessions(&root).len(), 3);
        assert_eq!(head(&a.join(format!("{one}.jsonl"))), ("Fix the basket total".to_string(), "shop".to_string()));
        assert_eq!(head(&b.join(format!("{two}.jsonl"))), ("Shopping list".to_string(), "notes".to_string()));
        assert_eq!(head(&b.join(format!("{three}.jsonl"))), ("Chat".to_string(), "notes".to_string()));
        let (page, next, more) = found(&root, &[two.clone()], 0);
        assert_eq!((page.len(), next, more), (2, 3, false));
        assert!(page.iter().all(|f| f.id != two && f.at > 0));
        assert_eq!(found(&root, &[], 3), (Vec::new(), 3, false));
        assert_eq!(found(&root.join("nothing-here"), &[], 0), (Vec::new(), 0, false));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// How long a page of the real list takes on this PC. Prints counts and times, never a title.
    #[test]
    #[ignore = "reads the real Claude Code folder"]
    fn pages_the_real_list_quickly() {
        let began = std::time::Instant::now();
        let all = sessions(&claude_root()).len();
        let listed = began.elapsed();
        let (page, next, more) = found(&claude_root(), &[], 0);
        println!("{all} chats listed in {listed:?}; a page of {} (next {next}, more {more}) in {:?}; {} untitled", page.len(), began.elapsed(), page.iter().filter(|f| f.title == "Chat").count());
        assert!(began.elapsed() < Duration::from_secs(5));
    }
    /// Asks the real tool, on the account it is signed in to. Costs a few words of its allowance.
    #[test]
    #[ignore = "asks the real Claude Code"]
    fn asks_the_real_tool_and_asks_again() {
        let program = tool("claude").expect("claude on the PATH");
        let room = std::env::temp_dir().join(format!("ace-rig-chat-room-{}", new_id()));
        std::fs::create_dir_all(&room).unwrap();
        let mut c = Chat { id: new_id(), way: "claude".into(), session: new_id(), ..Chat::default() };
        let ask = |c: &Chat, text: &str| {
            let (mut child, out) = start(&program, c, &room, text).unwrap();
            let (mut reply, mut end) = (String::new(), None);
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                match read_line(&line) {
                    Piece::More(t) => reply.push_str(&t),
                    Piece::Whole(t) if reply.is_empty() => reply = t,
                    Piece::End(e) => {
                        end = Some(e);
                        break;
                    }
                    _ => {}
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            (reply, end)
        };
        let (first, end) = ask(&c, "Remember the word plum. Reply with only: ok");
        assert_eq!(end, Some(None), "{first}");
        assert!(first.to_lowercase().contains("ok"), "{first}");
        c.begun = true;
        let (second, end) = ask(&c, "Which word did I ask you to remember? Reply with only that word.");
        assert_eq!(end, Some(None), "{second}");
        assert!(second.to_lowercase().contains("plum"), "{second}");
        let _ = std::fs::remove_dir_all(&room);
    }
}