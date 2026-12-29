//! Chat in the dashboard's Assistant tile, through a tool the person has on this PC and has
//! signed in to themselves. Ace Rig holds no key and no account, and sends nothing itself: it
//! starts the person's own tool with one fixed command line, hands it the words on standard
//! input and reads the reply as it is written.
//!
//! The one way there is now is Claude Code's `claude`, asked to print and to have no tools at
//! all, in an empty folder of Ace Rig's own: it can read no project, run nothing and change
//! nothing. Only the dashboard's window may ask, and what it sends is the words and which chat,
//! never a command.
//!
//! The chats begun here are kept in `chats.json` beside the settings, so that the tile can
//! list them. Nothing else on the PC is read for that list.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, WebviewWindow};

/// The ways to chat: its id, its name, and the files its tool may be called on the PATH.
const WAYS: [(&str, &str, &[&str]); 2] = [("claude", "Claude", &["claude.exe", "claude.cmd"]), ("gpt", "ChatGPT", &[])];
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
    all.retain(|c| is_id(&c.id) && is_id(&c.session) && WAYS.iter().any(|w| w.0 == c.way) && !c.turns.is_empty() && !seen.contains(&c.id) && { seen.push(c.id.clone()); true });
    for c in &mut all {
        c.title = title(&clip(&c.title, TITLE + 3));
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

/// What the tool is started with. Nothing of it comes from the page but which chat it is.
pub fn arguments(chat: &Chat) -> Vec<String> {
    let mut a: Vec<String> = ["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--tools", "", "--restricted", "--strict-mcp-config", "--disable-slash-commands"].iter().map(|s| s.to_string()).collect();
    a.push(if chat.begun { "--resume" } else { "--session-id" }.into());
    a.push(chat.session.clone());
    a
}

/// Starts the tool on one message, in `room`, and gives it and what it writes.
pub fn start(program: &Path, chat: &Chat, room: &Path, text: &str) -> Result<(Child, std::process::ChildStdout), String> {
    let mut c = Command::new(program);
    c.args(arguments(chat)).current_dir(room).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = c.spawn().map_err(|e| format!("Claude Code would not start: {e}"))?;
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(text.as_bytes());
    }
    let out = child.stdout.take().ok_or("Claude Code gave nothing to read.")?;
    Ok((child, out))
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn file() -> PathBuf {
    crate::data_dir().join("chats.json")
}

static STORE: Mutex<()> = Mutex::new(());
static RUNNING: Mutex<Option<HashMap<String, Arc<Mutex<Child>>>>> = Mutex::new(None);

fn running<T>(f: impl FnOnce(&mut HashMap<String, Arc<Mutex<Child>>>) -> T) -> T {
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
    /// Its tool is on this PC.
    there: bool,
    /// Why it cannot chat here, where it cannot.
    why: &'static str,
    /// What the tile says of where the words go.
    sends: &'static str,
}

#[derive(Serialize, Clone)]
pub struct Line {
    id: String,
    way: String,
    title: String,
    at: i64,
    /// A reply is being written.
    busy: bool,
}

#[derive(Serialize, Clone)]
pub struct State {
    ways: Vec<Way>,
    chats: Vec<Line>,
}

fn state() -> State {
    let ways = WAYS.iter().map(|w| {
        let there = tool(w.0).is_some();
        Way {
            id: w.0,
            name: w.1,
            there,
            why: match (w.0, there) {
                (_, true) => "",
                ("claude", _) => "Claude Code is not on this PC. With it installed and signed in, you can chat here.",
                _ => "Nothing on this PC lets Ace Rig chat with ChatGPT yet. Its key opens the app.",
            },
            sends: if w.0 == "claude" { "Sent by your own Claude Code, on your own account. Ace Rig keeps no key and sends nothing itself." } else { "" },
        }
    });
    let busy = running(|r| r.keys().cloned().collect::<Vec<_>>());
    let _held = STORE.lock().unwrap_or_else(|e| e.into_inner());
    State { ways: ways.collect(), chats: load(&file()).into_iter().map(|c| Line { busy: busy.contains(&c.id), id: c.id, way: c.way, title: c.title, at: c.at }).collect() }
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

/// Says `text` in the chat `id`, or in a new one. The reply comes as events; this gives the chat.
#[tauri::command(async)]
pub fn chat_say(app: AppHandle, window: WebviewWindow, way: String, id: Option<String>, text: String) -> Result<Chat, String> {
    ours(&window)?;
    let text = clip(text.trim(), LONGEST + 1);
    if text.is_empty() {
        return Err("There is nothing to say.".into());
    }
    if text.chars().count() > LONGEST {
        return Err(format!("That is too long: {LONGEST} characters at most."));
    }
    let program = tool(&way).filter(|_| way == "claude").ok_or("That assistant cannot chat here.")?;
    let chat = {
        let _held = STORE.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = load(&file());
        let mut chat = match &id {
            Some(id) => {
                if running(|r| r.contains_key(id)) {
                    return Err("It is still answering.".into());
                }
                let at = all.iter().position(|c| &c.id == id && c.way == way).ok_or("That chat is not kept any more.")?;
                all.remove(at)
            }
            None => Chat { id: new_id(), way: way.clone(), title: title(&text), session: new_id(), ..Chat::default() },
        };
        chat.turns.push(Turn { you: true, text: text.clone() });
        chat.at = now();
        all.insert(0, chat.clone());
        save(&file(), &tidy(all))?;
        chat
    };
    // An empty folder of our own: the tool has nothing there to read.
    let room = crate::data_dir().join("chat-room");
    std::fs::create_dir_all(&room).map_err(|e| e.to_string())?;
    let (child, out) = start(&program, &chat, &room, &text)?;
    let child = Arc::new(Mutex::new(child));
    running(|r| r.insert(chat.id.clone(), child.clone()));
    let id = chat.id.clone();
    let _ = std::thread::Builder::new().name("chat".into()).spawn(move || {
        let (mut reply, mut error, mut heard) = (String::new(), None, false);
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            match read_line(&line) {
                Piece::More(t) => {
                    heard = true;
                    if reply.chars().count() < REPLY {
                        reply.push_str(&t);
                        let _ = app.emit_to(crate::dash::LABEL, EVENT, Heard { id: &id, more: Some(&t), done: false, error: None });
                    }
                }
                Piece::Whole(t) => {
                    heard = true;
                    if reply.is_empty() {
                        let _ = app.emit_to(crate::dash::LABEL, EVENT, Heard { id: &id, more: Some(&t), done: false, error: None });
                        reply = t;
                    }
                }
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
        let stopped = running(|r| r.remove(&id)).is_none();
        if reply.is_empty() && error.is_none() && !stopped {
            error = Some("Claude Code gave no answer. Is it signed in? Open a terminal and run claude once.".into());
        }
        {
            let _held = STORE.lock().unwrap_or_else(|e| e.into_inner());
            let mut all = load(&file());
            if let Some(c) = all.iter_mut().find(|c| c.id == id) {
                if heard {
                    c.begun = true;
                } else if !c.begun {
                    // The tool may or may not know the name by now: a new one is sure to work.
                    c.session = new_id();
                }
                if !reply.is_empty() {
                    c.turns.push(Turn { you: false, text: reply });
                    c.at = now();
                }
                let _ = save(&file(), &tidy(all));
            }
        }
        let _ = app.emit_to(crate::dash::LABEL, EVENT, Heard { id: &id, more: None, done: true, error });
    });
    Ok(chat)
}

/// Stops the reply that is being written. What came so far is kept.
#[tauri::command(async)]
pub fn chat_stop(window: WebviewWindow, id: String) -> Result<(), String> {
    ours(&window)?;
    if let Some(child) = running(|r| r.remove(&id)) {
        let _ = child.lock().unwrap_or_else(|e| e.into_inner()).kill();
    }
    Ok(())
}

/// Takes a chat off the list. The tool's own record of it, in the tool's folder, is the tool's.
#[tauri::command(async)]
pub fn chat_forget(window: WebviewWindow, id: String) -> Result<State, String> {
    ours(&window)?;
    if let Some(child) = running(|r| r.remove(&id)) {
        let _ = child.lock().unwrap_or_else(|e| e.into_inner()).kill();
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
        Chat { id: id.into(), way: "claude".into(), title: "T".into(), at, turns: (0..turns).map(|i| Turn { you: i % 2 == 0, text: format!("t{i}") }).collect(), session: new_id(), begun: true }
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