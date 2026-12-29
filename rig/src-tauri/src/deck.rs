//! Keys of your own for the dashboard: each opens something (a program, a file, a folder, a
//! link) or presses a keyboard shortcut for whatever window has the keyboard. They are set up
//! on the Dashboard page of the main window and kept with the settings; the dashboard only
//! ever says which key was pressed, so nothing a page shows can make up a command.

use crate::AppState;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Key {
    pub id: String,
    pub name: String,
    /// "open" or "keys".
    pub does: String,
    /// What to open, or the shortcut, as in `Ctrl+Shift+Esc`.
    pub what: String,
}

pub const MOST: usize = 48;

const SHIFT: u16 = 0x10;
const CTRL: u16 = 0x11;
const ALT: u16 = 0x12;
const WIN: u16 = 0x5B;

/// The keys of a shortcut in the order they go down: the ones to hold, then at most one other.
pub fn shortcut(text: &str) -> Result<Vec<u16>, String> {
    let mut out: Vec<u16> = Vec::new();
    let mut last = false;
    for part in text.split('+').map(|p| p.trim().to_lowercase()) {
        if last {
            return Err("A shortcut is keys to hold and then one more, as in Ctrl+Shift+Esc.".into());
        }
        let held = match part.as_str() {
            "ctrl" | "control" => Some(CTRL),
            "shift" => Some(SHIFT),
            "alt" => Some(ALT),
            "win" | "windows" => Some(WIN),
            _ => None,
        };
        let vk = match held {
            Some(v) => v,
            None => {
                last = true;
                named(&part).ok_or_else(|| if part.is_empty() { "A key is missing from the shortcut.".to_string() } else { format!("\"{part}\" is not a key this knows.") })?
            }
        };
        if out.contains(&vk) {
            return Err("A key is in the shortcut twice.".into());
        }
        out.push(vk);
    }
    Ok(out)
}

fn named(key: &str) -> Option<u16> {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_alphanumeric() {
            return Some(c.to_ascii_uppercase() as u16);
        }
    }
    if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        return (1..=24).contains(&n).then_some(0x6F + n);
    }
    Some(match key {
        "enter" | "return" => 0x0D,
        "esc" | "escape" => 0x1B,
        "tab" => 0x09,
        "space" => 0x20,
        "backspace" => 0x08,
        "delete" | "del" => 0x2E,
        "insert" | "ins" => 0x2D,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "pgup" => 0x21,
        "pagedown" | "pgdn" => 0x22,
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        "printscreen" | "prtsc" => 0x2C,
        "playpause" | "play" => 0xB3,
        "next" => 0xB0,
        "previous" | "prev" => 0xB1,
        "stop" => 0xB2,
        "volumeup" => 0xAF,
        "volumedown" => 0xAE,
        "mute" => 0xAD,
        _ => return None,
    })
}

/// The keys that Windows wants marked as not being on the number pad.
fn extended(vk: u16) -> bool {
    matches!(vk, 0x21..=0x28 | 0x2C..=0x2E | 0x5B | 0xAD..=0xB3)
}

/// What is kept of a list of keys: at most `MOST`, each with an id of its own, a short name
/// and one of the two things a key does. A shortcut that cannot be read is an error when
/// `strict`, and otherwise that key is dropped.
pub fn tidy(keys: Vec<Key>, strict: bool) -> Result<Vec<Key>, String> {
    let mut out: Vec<Key> = Vec::new();
    for mut k in keys.into_iter().take(MOST) {
        k.name = k.name.trim().chars().take(24).collect();
        k.what = k.what.trim().to_string();
        let fine = !k.id.is_empty() && k.id.len() <= 16 && k.id.chars().all(|c| c.is_ascii_alphanumeric()) && !out.iter().any(|o| o.id == k.id) && ["open", "keys"].contains(&k.does.as_str()) && k.what.chars().count() <= 400 && !k.what.contains(['\0', '\r', '\n']);
        let read = if k.does == "keys" && !k.what.is_empty() { shortcut(&k.what).map(|_| ()) } else { Ok(()) };
        match (fine, read) {
            (true, Ok(())) => out.push(k),
            (true, Err(e)) if strict => return Err(format!("{}: {e}", if k.name.is_empty() { "A key" } else { &k.name })),
            (false, _) if strict => return Err("That is not a key the dashboard can keep.".into()),
            _ => {}
        }
    }
    Ok(out)
}

/// For the settings file: a list that is wrong in part keeps the rest.
pub fn lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Key>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    let keys = v.as_array().map(|a| a.iter().filter_map(|k| serde_json::from_value(k.clone()).ok()).collect()).unwrap_or_default();
    Ok(tidy(keys, false).unwrap_or_default())
}

#[cfg(windows)]
mod os {
    use super::*;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP};
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    pub fn open(what: &str) -> Result<(), String> {
        let code = unsafe { ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(what).as_ptr(), null(), null(), SW_SHOWNORMAL) } as usize;
        if code > 32 {
            Ok(())
        } else {
            Err(match code {
                2 | 3 => "Windows cannot find that.".to_string(),
                5 => "Windows may not open that.".to_string(),
                31 => "No program is set to open that.".to_string(),
                _ => format!("Windows did not open that ({code})."),
            })
        }
    }

    pub fn press(keys: &[u16]) -> Result<(), String> {
        // Held with another key it would be a different shortcut.
        if [SHIFT, CTRL, ALT, WIN, 0x5C].iter().any(|k| (unsafe { GetAsyncKeyState(*k as i32) }) < 0) {
            return Err("Let go of the keyboard first.".into());
        }
        let one = |vk: u16, up: bool| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 } | if extended(vk) { KEYEVENTF_EXTENDEDKEY } else { 0 }, time: 0, dwExtraInfo: 0 } } };
        let ups: Vec<INPUT> = keys.iter().rev().map(|k| one(*k, true)).collect();
        let all: Vec<INPUT> = keys.iter().map(|k| one(*k, false)).chain(ups.iter().copied()).collect();
        let size = std::mem::size_of::<INPUT>() as i32;
        if unsafe { SendInput(all.len() as u32, all.as_ptr(), size) } as usize == all.len() {
            return Ok(());
        }
        // No key must stay down.
        unsafe { SendInput(ups.len() as u32, ups.as_ptr(), size) };
        Err("Windows did not take the shortcut.".into())
    }
}

#[cfg(not(windows))]
mod os {
    pub fn open(_what: &str) -> Result<(), String> {
        Err("Only on Windows.".into())
    }
    pub fn press(_keys: &[u16]) -> Result<(), String> {
        Err("Only on Windows.".into())
    }
}

/// Presses a shortcut for whatever window has the keyboard.
pub fn press(text: &str) -> Result<(), String> {
    os::press(&shortcut(text)?)
}

/// Opens a program, a file, a folder or a link, as Windows would from its Run box.
pub(crate) fn open(what: &str) -> Result<(), String> {
    os::open(what)
}

fn saved(app: &AppHandle) -> Vec<Key> {
    app.state::<AppState>().settings.lock().unwrap().deck.clone()
}

#[tauri::command]
pub fn deck_state(app: AppHandle) -> Vec<Key> {
    saved(&app)
}

/// The whole list, from the Dashboard page of the main window and from nowhere else.
#[tauri::command(async)]
pub fn deck_set(app: AppHandle, window: WebviewWindow, keys: Vec<Key>) -> Result<Vec<Key>, String> {
    crate::only_main(&window)?;
    if keys.len() > MOST {
        return Err(format!("The dashboard keeps {MOST} keys at most."));
    }
    let keys = tidy(keys, true)?;
    {
        let st = app.state::<AppState>();
        let mut s = st.settings.lock().unwrap();
        let before = std::mem::replace(&mut s.deck, keys.clone());
        if let Err(e) = crate::store_settings(&s) {
            s.deck = before;
            return Err(e);
        }
    }
    let _ = app.emit("deck", &keys);
    Ok(keys)
}

/// A key was pressed, on the dashboard or where it is set up.
#[tauri::command(async)]
pub fn deck_press(app: AppHandle, window: WebviewWindow, id: String) -> Result<(), String> {
    crate::quick::from_our_controls(window.label())?;
    let key = saved(&app).into_iter().find(|k| k.id == id).ok_or("That key is no longer there.")?;
    if key.what.is_empty() {
        return Err("That key is not set up yet. Say what it does on the Dashboard page in Ace Rig.".into());
    }
    match key.does.as_str() {
        "keys" => os::press(&shortcut(&key.what)?),
        _ => os::open(&key.what),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(id: &str, name: &str, does: &str, what: &str) -> Key {
        Key { id: id.into(), name: name.into(), does: does.into(), what: what.into() }
    }

    #[test]
    fn reads_a_shortcut_in_the_order_its_keys_go_down() {
        assert_eq!(shortcut("Ctrl+Shift+Esc").unwrap(), [CTRL, SHIFT, 0x1B]);
        assert_eq!(shortcut(" win + d ").unwrap(), [WIN, b'D' as u16]);
        assert_eq!(shortcut("Alt+F4").unwrap(), [ALT, 0x73]);
        assert_eq!(shortcut("F24").unwrap(), [0x87]);
        assert_eq!(shortcut("PlayPause").unwrap(), [0xB3]);
        assert_eq!(shortcut("Win").unwrap(), [WIN]);
        assert_eq!(shortcut("Control+7").unwrap(), [CTRL, b'7' as u16]);
    }

    #[test]
    fn refuses_what_is_no_shortcut() {
        for bad in ["", "Ctrl+", "Ctrl+Bogus", "A+B", "A+Ctrl", "Ctrl+Ctrl+A", "F25", "F0", "Ctrl++"] {
            assert!(shortcut(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn keeps_only_keys_that_are_whole() {
        let long = "x".repeat(401);
        let all = vec![k("k1", "  Task Manager  ", "keys", "Ctrl+Shift+Esc"), k("k1", "Same id", "open", "notepad"), k("", "No id", "open", "notepad"), k("k2", "Runs", "run", "format c:"), k("k3", "Long", "open", &long), k("k4", "Lines", "open", "a\nb"), k("k5", "Bad", "keys", "Ctrl+Nope"), k("k6", &"n".repeat(40), "open", ""), k("k/7", "Id", "open", "x")];
        let kept = tidy(all.clone(), false).unwrap();
        assert_eq!(kept.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["k1", "k6"]);
        assert_eq!((kept[0].name.as_str(), kept[1].name.len()), ("Task Manager", 24));
        // From the page where they are set up, what is wrong is said and nothing is kept.
        assert!(tidy(all, true).is_err());
        assert_eq!(tidy(vec![k("a", "Bad", "keys", "Ctrl+Nope")], true).unwrap_err(), "Bad: \"nope\" is not a key this knows.");
        assert_eq!(tidy((0..60).map(|i| k(&format!("k{i}"), "", "open", "x")).collect(), false).unwrap().len(), MOST);
    }

    #[test]
    fn a_settings_file_that_is_wrong_in_part_keeps_the_rest() {
        #[derive(Deserialize)]
        struct S {
            #[serde(deserialize_with = "lenient")]
            deck: Vec<Key>,
        }
        let s: S = serde_json::from_str(r#"{ "deck": [{ "id": "a", "name": "Notes", "does": "open", "what": "notepad" }, 7, { "id": "b" }, { "id": "c", "name": "X", "does": "keys", "what": "Win+E" }] }"#).unwrap();
        assert_eq!(s.deck.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        let s: S = serde_json::from_str(r#"{ "deck": "none" }"#).unwrap();
        assert!(s.deck.is_empty());
    }

    /// By hand: `cargo test --lib deck -- --ignored`. F13 is on no keyboard here and nothing
    /// listens for it, so Windows takes the press and nothing happens.
    #[test]
    #[ignore]
    fn windows_takes_a_key_that_nothing_listens_for() {
        os::press(&shortcut("F13").unwrap()).unwrap();
        os::press(&shortcut("Shift+F13").unwrap()).unwrap();
    }

    #[test]
    fn only_the_main_window_sets_keys_and_a_press_names_no_command() {
        let text = include_str!("deck.rs");
        let set = text.split_once("pub fn deck_set(").unwrap().1;
        assert!(set[..set.find("tidy(").unwrap()].contains("crate::only_main(&window)?;"));
        let press = text.split_once("pub fn deck_press(").unwrap().1;
        let head = &press[..press.find(')').unwrap()];
        assert!(head.contains("id: String") && !head.contains("what"));
        assert!(press[..press.find("saved(").unwrap()].contains("from_our_controls(window.label())?;"));
    }
}
