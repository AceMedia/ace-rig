//! Claude and ChatGPT on the dashboard: whether each one's app is open, a key that opens it or
//! brings it to the front, and prompts of the user's own that start a new chat.
//!
//! A prompt is handed over as a link, with its words in the link's address: Ace Rig itself
//! sends nothing to anybody and holds no account or key. What the link is, and what opens the
//! app, are set on the Dashboard page of the main window and nowhere else; the dashboard only
//! ever says which app or which prompt was pressed.

use crate::AppState;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

/// The two assistants: its id, its name, its program's file name, what opens it, and the link
/// a prompt goes in.
const APPS: [(&str, &str, &str, &str, &str); 2] = [
    ("claude", "Claude", "claude.exe", "claude://", "https://claude.ai/new?q={prompt}"),
    ("gpt", "ChatGPT", "chatgpt.exe", "https://chatgpt.com/", "https://chatgpt.com/?q={prompt}"),
];
const SLOT: &str = "{prompt}";
pub const MOST: usize = 24;
const LONGEST: usize = 600;
/// Windows hands a link on only up to about this many characters.
const LINK: usize = 2000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Prompt {
    pub id: String,
    pub name: String,
    /// "claude" or "gpt".
    pub to: String,
    pub text: String,
}

/// What the user has set for one assistant. Empty means the usual.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Ways {
    /// What opens the app when it is not open: a link, a program or a shortcut.
    pub open: String,
    /// The link a prompt goes in, with `{prompt}` where its words belong.
    pub ask: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Assist {
    pub claude: Ways,
    pub gpt: Ways,
    pub prompts: Vec<Prompt>,
}

fn plain(s: &str, most: usize) -> bool {
    s.chars().count() <= most && !s.chars().any(char::is_control)
}

/// A link with a scheme and one place for the prompt.
fn link(s: &str) -> bool {
    let scheme = s.split_once(':').map(|x| x.0).unwrap_or_default();
    !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) && scheme.starts_with(|c: char| c.is_ascii_alphabetic()) && s.matches(SLOT).count() == 1
}

impl Ways {
    fn tidy(mut self, strict: bool) -> Result<Ways, String> {
        self.open = self.open.trim().to_string();
        self.ask = self.ask.trim().to_string();
        if !plain(&self.open, 400) {
            if strict {
                return Err("What opens the app is too long.".into());
            }
            self.open.clear();
        }
        if !self.ask.is_empty() && !(plain(&self.ask, 400) && link(&self.ask)) {
            if strict {
                return Err(format!("A prompt's link starts like https:// and has {SLOT} once, where the words go."));
            }
            self.ask.clear();
        }
        Ok(self)
    }
}

impl Assist {
    /// What is kept: at most `MOST` prompts, each with an id of its own, a short name, one of
    /// the two assistants and plain words. What cannot be kept is an error when `strict`, and
    /// otherwise dropped.
    pub fn tidy(self, strict: bool) -> Result<Assist, String> {
        let mut prompts: Vec<Prompt> = Vec::new();
        for mut p in self.prompts.into_iter().take(MOST) {
            p.name = p.name.trim().chars().filter(|c| !c.is_control()).take(24).collect();
            p.text = p.text.replace("\r\n", "\n").replace('\r', "\n").chars().filter(|c| *c == '\n' || !c.is_control()).collect();
            let fine = !p.id.is_empty() && p.id.len() <= 16 && p.id.chars().all(|c| c.is_ascii_alphanumeric()) && !prompts.iter().any(|o| o.id == p.id) && APPS.iter().any(|a| a.0 == p.to);
            if fine && p.text.chars().count() <= LONGEST {
                prompts.push(p);
            } else if strict {
                return Err(if fine { format!("A prompt holds {LONGEST} characters at most.") } else { "That is not a prompt the dashboard can keep.".into() });
            }
        }
        Ok(Assist { claude: self.claude.tidy(strict)?, gpt: self.gpt.tidy(strict)?, prompts })
    }

    fn ways(&self, app: &str) -> Option<(&'static (&'static str, &'static str, &'static str, &'static str, &'static str), &Ways)> {
        let known = APPS.iter().find(|a| a.0 == app)?;
        Some((known, if app == "gpt" { &self.gpt } else { &self.claude }))
    }

    /// What opens this app.
    fn opens(&self, app: &str) -> Option<String> {
        let (known, set) = self.ways(app)?;
        Some(if set.open.is_empty() { known.3.to_string() } else { set.open.clone() })
    }

    /// The link that hands this prompt over.
    fn asks(&self, id: &str) -> Result<String, String> {
        let p = self.prompts.iter().find(|p| p.id == id).ok_or("That prompt is no longer there.")?;
        if p.text.trim().is_empty() {
            return Err("That prompt has no words yet. Write them on the Dashboard page in Ace Rig.".into());
        }
        let (known, set) = self.ways(&p.to).ok_or("That prompt is for neither assistant.")?;
        let url = (if set.ask.is_empty() { known.4 } else { &set.ask }).replace(SLOT, &encoded(p.text.trim()));
        if url.len() > LINK {
            return Err("That prompt is too long to hand over in a link. Shorten it on the Dashboard page.".into());
        }
        Ok(url)
    }
}

/// The words as they go in a link: everything but letters, digits and `-._~` by its bytes.
fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// For the settings file: what is wrong in part keeps the rest.
pub fn lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Assist, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    let ways = |k: &str| serde_json::from_value::<Ways>(v[k].clone()).unwrap_or_default();
    let prompts = v["prompts"].as_array().map(|a| a.iter().filter_map(|p| serde_json::from_value(p.clone()).ok()).collect()).unwrap_or_default();
    Ok(Assist { claude: ways("claude"), gpt: ways("gpt"), prompts }.tidy(false).unwrap_or_default())
}

#[cfg(windows)]
mod os {
    use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow, SW_RESTORE};

    fn exe(pid: u32) -> Option<String> {
        unsafe {
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if p.is_null() {
                return None;
            }
            let (mut buf, mut len) = ([0u16; 1024], 1024u32);
            let ok = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut len) != 0;
            CloseHandle(p);
            ok.then(|| String::from_utf16_lossy(&buf[..len as usize]).to_lowercase())
        }
    }

    unsafe extern "system" fn each(w: HWND, found: LPARAM) -> BOOL {
        let found = &mut *(found as *mut Vec<(isize, u32)>);
        if IsWindowVisible(w) != 0 && GetWindowTextLengthW(w) > 0 {
            let mut pid = 0u32;
            GetWindowThreadProcessId(w, &mut pid);
            found.push((w as isize, pid));
        }
        1
    }

    /// The first window in view, with a title, of a program with this file name. A program of
    /// the same name that runs in a terminal has no window of its own and is not found.
    pub fn window(file: &str) -> Option<isize> {
        let mut found: Vec<(isize, u32)> = Vec::new();
        unsafe { EnumWindows(Some(each), &mut found as *mut _ as LPARAM) };
        let mut seen: Vec<(u32, bool)> = Vec::new();
        found.into_iter().find_map(|(w, pid)| {
            let is = match seen.iter().find(|s| s.0 == pid) {
                Some(s) => s.1,
                None => {
                    let is = exe(pid).is_some_and(|path| path.rsplit('\\').next() == Some(file));
                    seen.push((pid, is));
                    is
                }
            };
            is.then_some(w)
        })
    }

    pub fn front(w: isize) -> bool {
        unsafe {
            if IsIconic(w as HWND) != 0 {
                ShowWindow(w as HWND, SW_RESTORE);
            }
            SetForegroundWindow(w as HWND) != 0
        }
    }
}

#[cfg(not(windows))]
mod os {
    pub fn window(_file: &str) -> Option<isize> {
        None
    }
    pub fn front(_w: isize) -> bool {
        false
    }
}

/// What a tile and the Dashboard page show.
#[derive(Serialize, Clone)]
pub struct App {
    id: &'static str,
    name: &'static str,
    /// Its window is there now.
    open: bool,
    /// What is set, and what is used when nothing is.
    opens: String,
    asks: String,
    usual_opens: &'static str,
    usual_asks: &'static str,
}

#[derive(Serialize, Clone)]
pub struct State {
    apps: Vec<App>,
    prompts: Vec<Prompt>,
}

fn saved(app: &AppHandle) -> Assist {
    app.state::<AppState>().settings.lock().unwrap().assist.clone()
}

fn state_of(a: &Assist) -> State {
    let apps = APPS.iter().map(|k| {
        let set = if k.0 == "gpt" { &a.gpt } else { &a.claude };
        App { id: k.0, name: k.1, open: os::window(k.2).is_some(), opens: set.open.clone(), asks: set.ask.clone(), usual_opens: k.3, usual_asks: k.4 }
    });
    State { apps: apps.collect(), prompts: a.prompts.clone() }
}

#[tauri::command(async)]
pub fn assist_state(app: AppHandle) -> State {
    state_of(&saved(&app))
}

/// All of it, from the Dashboard page of the main window and from nowhere else.
#[tauri::command(async)]
pub fn assist_set(app: AppHandle, window: WebviewWindow, assist: Assist) -> Result<State, String> {
    crate::only_main(&window)?;
    if assist.prompts.len() > MOST {
        return Err(format!("The dashboard keeps {MOST} prompts at most."));
    }
    let assist = assist.tidy(true)?;
    {
        let st = app.state::<AppState>();
        let mut s = st.settings.lock().unwrap();
        let before = std::mem::replace(&mut s.assist, assist.clone());
        if let Err(e) = crate::store_settings(&s) {
            s.assist = before;
            return Err(e);
        }
    }
    let state = state_of(&assist);
    let _ = app.emit("assist", &state);
    Ok(state)
}

/// The app's own key was pressed: its window comes to the front, or the app is opened.
#[tauri::command(async)]
pub fn assist_open(app: AppHandle, window: WebviewWindow, which: String) -> Result<(), String> {
    crate::quick::from_our_controls(window.label())?;
    let a = saved(&app);
    let (known, _) = a.ways(&which).ok_or("That is neither assistant.")?;
    if let Some(w) = os::window(known.2) {
        if os::front(w) {
            return Ok(());
        }
    }
    crate::deck::open(&a.opens(&which).unwrap_or_default())
}

/// A prompt's key was pressed. It says which prompt and nothing of what it is to say.
#[tauri::command(async)]
pub fn assist_ask(app: AppHandle, window: WebviewWindow, id: String) -> Result<(), String> {
    crate::quick::from_our_controls(window.label())?;
    crate::deck::open(&saved(&app).asks(&id)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(id: &str, name: &str, to: &str, text: &str) -> Prompt {
        Prompt { id: id.into(), name: name.into(), to: to.into(), text: text.into() }
    }

    #[test]
    fn keeps_only_prompts_that_are_whole() {
        let all = vec![p("p1", "  Standup  ", "claude", "Write\r\nmy standup\u{7}"), p("p1", "Same id", "gpt", "x"), p("", "No id", "gpt", "x"), p("p2", "Other", "gemini", "x"), p("p3", &"n".repeat(40), "gpt", ""), p("p4", "Long", "gpt", &"x".repeat(LONGEST + 1))];
        let kept = Assist { prompts: all.clone(), ..Default::default() }.tidy(false).unwrap().prompts;
        assert_eq!(kept.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["p1", "p3"]);
        assert_eq!((kept[0].name.as_str(), kept[0].text.as_str(), kept[1].name.len()), ("Standup", "Write\nmy standup", 24));
        assert!(Assist { prompts: all, ..Default::default() }.tidy(true).is_err());
        let many = (0..40).map(|i| p(&format!("p{i}"), "", "gpt", "x")).collect();
        assert_eq!(Assist { prompts: many, ..Default::default() }.tidy(false).unwrap().prompts.len(), MOST);
    }

    #[test]
    fn a_prompt_goes_in_the_link_with_nothing_of_it_left_as_it_was() {
        let a = Assist { prompts: vec![p("a", "", "claude", " What's 2+2 & why?\n#now "), p("b", "", "gpt", "caf\u{e9}"), p("c", "", "gpt", "  ")], ..Default::default() };
        assert_eq!(a.asks("a").unwrap(), "https://claude.ai/new?q=What%27s%202%2B2%20%26%20why%3F%0A%23now");
        assert_eq!(a.asks("b").unwrap(), "https://chatgpt.com/?q=caf%C3%A9");
        assert!(a.asks("c").unwrap_err().contains("no words"));
        assert!(a.asks("nope").is_err());
        // A link of the user's own, and words that cannot break out of their place in it.
        let own = Assist { claude: Ways { open: String::new(), ask: "claude://claude.ai/new?q={prompt}&x=1".into() }, prompts: vec![p("a", "", "claude", "a&b={prompt}")], ..Default::default() };
        assert_eq!(own.asks("a").unwrap(), "claude://claude.ai/new?q=a%26b%3D%7Bprompt%7D&x=1");
        let long = Assist { prompts: vec![p("a", "", "gpt", &"\u{e9}".repeat(LONGEST))], ..Default::default() };
        assert!(long.asks("a").unwrap_err().contains("too long"));
    }

    #[test]
    fn a_link_of_the_users_own_has_a_scheme_and_one_place_for_the_words() {
        for good in ["https://claude.ai/new?q={prompt}", "claude://new?q={prompt}", "x-app+1.2:{prompt}"] {
            assert!(link(good), "{good}");
        }
        for bad in ["", "{prompt}", "claude.ai/new?q={prompt}", "https://x/?q=", "https://x/?a={prompt}&b={prompt}", "1x:{prompt}", ":{prompt}", "ht tp:{prompt}"] {
            assert!(!link(bad), "{bad}");
        }
        let set = |ask: &str| Assist { gpt: Ways { open: " notepad ".into(), ask: ask.into() }, ..Default::default() };
        assert!(set("nonsense").tidy(true).is_err());
        assert_eq!(set("nonsense").tidy(false).unwrap().gpt, Ways { open: "notepad".into(), ask: String::new() });
        assert_eq!(set("").tidy(true).unwrap().opens("gpt").unwrap(), "notepad");
        assert_eq!((Assist::default().opens("claude").unwrap(), Assist::default().opens("gpt").unwrap(), Assist::default().opens("other")), ("claude://".to_string(), "https://chatgpt.com/".to_string(), None));
    }

    #[test]
    fn a_settings_file_that_is_wrong_in_part_keeps_the_rest() {
        #[derive(Deserialize)]
        struct S {
            #[serde(deserialize_with = "lenient")]
            assist: Assist,
        }
        let s: S = serde_json::from_str(r#"{ "assist": { "claude": 7, "gpt": { "open": "x", "ask": "bad" }, "prompts": [{ "id": "a", "to": "gpt", "text": "hi" }, 7, { "id": "b", "to": "nobody" }] } }"#).unwrap();
        assert_eq!((s.assist.prompts.len(), s.assist.claude, s.assist.gpt), (1, Ways::default(), Ways { open: "x".into(), ask: String::new() }));
        let s: S = serde_json::from_str(r#"{ "assist": "none" }"#).unwrap();
        assert_eq!(s.assist, Assist::default());
    }

    #[test]
    fn only_the_main_window_sets_it_and_a_press_names_no_link() {
        let text = include_str!("assist.rs");
        let set = text.split_once("pub fn assist_set(").unwrap().1;
        assert!(set[..set.find("tidy(").unwrap()].contains("crate::only_main(&window)?;"));
        for (name, takes) in [("assist_open", "which: String"), ("assist_ask", "id: String")] {
            let f = text.split_once(&format!("pub fn {name}(")).unwrap().1;
            let head = &f[..f.find(')').unwrap()];
            assert!(head.contains(takes) && !head.contains("text") && !head.contains("url"), "{name}");
            assert!(f[..f.find("saved(").unwrap()].contains("from_our_controls(window.label())?;"), "{name}");
        }
    }
}
