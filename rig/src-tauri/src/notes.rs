//! Notes for the dashboard: short lists of lines, written on the Dashboard page of the main
//! window and kept with the settings. The dashboard never has the keyboard, so there a note can
//! only be read and its lines ticked off: a line that starts with `[x] ` is done.

use crate::AppState;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Note {
    pub id: String,
    pub name: String,
    pub text: String,
}

pub const MOST: usize = 12;
const LONGEST: usize = 2000;
const DONE: &str = "[x] ";

/// What is kept of a list of notes: at most `MOST`, each with an id of its own, a short name
/// and plain lines. One that cannot be kept is an error when `strict`, and otherwise dropped.
pub fn tidy(notes: Vec<Note>, strict: bool) -> Result<Vec<Note>, String> {
    let mut out: Vec<Note> = Vec::new();
    for mut n in notes.into_iter().take(MOST) {
        n.name = n.name.trim().chars().filter(|c| !c.is_control()).take(24).collect();
        n.text = n.text.replace("\r\n", "\n").replace('\r', "\n").chars().filter(|c| *c == '\n' || !c.is_control()).collect();
        let fine = !n.id.is_empty() && n.id.len() <= 16 && n.id.chars().all(|c| c.is_ascii_alphanumeric()) && !out.iter().any(|o| o.id == n.id);
        if fine && n.text.chars().count() <= LONGEST {
            out.push(n);
        } else if strict {
            return Err(if fine { format!("A note holds {LONGEST} characters at most.") } else { "That is not a note the dashboard can keep.".into() });
        }
    }
    Ok(out)
}

/// For the settings file: a list that is wrong in part keeps the rest.
pub fn lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Note>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    let notes = v.as_array().map(|a| a.iter().filter_map(|n| serde_json::from_value(n.clone()).ok()).collect()).unwrap_or_default();
    Ok(tidy(notes, false).unwrap_or_default())
}

/// The text with one of its lines ticked, or unticked if it was. `line` counts every line from
/// 0, empty ones too. None when there is no such line or it is empty.
pub fn ticked(text: &str, line: usize) -> Option<String> {
    let mut lines: Vec<String> = text.split('\n').map(String::from).collect();
    let l = lines.get_mut(line)?;
    *l = match l.strip_prefix(DONE) {
        Some(rest) => rest.to_string(),
        None if l.trim().is_empty() => return None,
        None => format!("{DONE}{l}"),
    };
    Some(lines.join("\n"))
}

fn saved(app: &AppHandle) -> Vec<Note> {
    app.state::<AppState>().settings.lock().unwrap().notes.clone()
}

fn keep(app: &AppHandle, notes: Vec<Note>) -> Result<Vec<Note>, String> {
    {
        let st = app.state::<AppState>();
        let mut s = st.settings.lock().unwrap();
        let before = std::mem::replace(&mut s.notes, notes.clone());
        if let Err(e) = crate::store_settings(&s) {
            s.notes = before;
            return Err(e);
        }
    }
    let _ = app.emit("notes", &notes);
    Ok(notes)
}

#[tauri::command]
pub fn notes_state(app: AppHandle) -> Vec<Note> {
    saved(&app)
}

/// The whole list, from the Dashboard page of the main window and from nowhere else.
#[tauri::command(async)]
pub fn notes_set(app: AppHandle, window: WebviewWindow, notes: Vec<Note>) -> Result<Vec<Note>, String> {
    crate::only_main(&window)?;
    if notes.len() > MOST {
        return Err(format!("The dashboard keeps {MOST} notes at most."));
    }
    keep(&app, tidy(notes, true)?)
}

/// A line was tapped on the dashboard. It says which line and nothing of what the line is to be.
#[tauri::command(async)]
pub fn notes_tick(app: AppHandle, window: WebviewWindow, id: String, line: usize) -> Result<Vec<Note>, String> {
    crate::quick::from_our_controls(window.label())?;
    let mut notes = saved(&app);
    let note = notes.iter_mut().find(|n| n.id == id).ok_or("That note is no longer there.")?;
    note.text = ticked(&note.text, line).ok_or("That line is no longer there.")?;
    // A tick makes the text four characters longer; a note that is full keeps its lines anyway.
    keep(&app, notes)
}

/// A note written on the dashboard itself: one note's name and words, or a new note when `id`
/// is none. Only the dashboard's own window writes this way, and only ever one note at a time.
#[tauri::command(async)]
pub fn notes_write(app: AppHandle, window: WebviewWindow, id: Option<String>, name: String, text: String) -> Result<Vec<Note>, String> {
    if window.label() != crate::dash::LABEL {
        return Err("Only the dashboard writes a note this way.".into());
    }
    keep(&app, tidy(written(saved(&app), id, name, text)?, true)?)
}

/// The list with one note written anew, or with a new one at its end.
fn written(mut notes: Vec<Note>, id: Option<String>, name: String, text: String) -> Result<Vec<Note>, String> {
    match id {
        Some(id) => {
            let n = notes.iter_mut().find(|n| n.id == id).ok_or("That note is no longer there.")?;
            (n.name, n.text) = (name, text);
        }
        None => {
            if notes.len() >= MOST {
                return Err(format!("The dashboard keeps {MOST} notes at most."));
            }
            let id = (1..).map(|k| format!("d{k}")).find(|id| !notes.iter().any(|n| &n.id == id)).unwrap();
            notes.push(Note { id, name, text });
        }
    }
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_written_or_added_from_the_dashboard() {
        let had = vec![n("a", "One", "x"), n("d1", "Two", "y")];
        let one = written(had.clone(), Some("a".into()), "New".into(), "z".into()).unwrap();
        assert_eq!((one[0].name.as_str(), one[0].text.as_str(), &one[1]), ("New", "z", &had[1]));
        // A new one gets an id no other has.
        let more = written(had.clone(), None, "Three".into(), "".into()).unwrap();
        assert_eq!((more.len(), more[2].id.as_str()), (3, "d2"));
        assert!(written(had.clone(), Some("gone".into()), "".into(), "".into()).is_err());
        let full: Vec<Note> = (0..MOST).map(|i| n(&format!("k{i}"), "", "")).collect();
        assert!(written(full, None, "".into(), "".into()).is_err());
        let text = include_str!("notes.rs");
        let f = text.split_once("pub fn notes_write(").unwrap().1;
        assert!(f[..f.find("keep(").unwrap()].contains("window.label() != crate::dash::LABEL"));
    }

    fn n(id: &str, name: &str, text: &str) -> Note {
        Note { id: id.into(), name: name.into(), text: text.into() }
    }

    #[test]
    fn keeps_only_notes_that_are_whole() {
        let all = vec![n("n1", "  Shopping  ", "milk\r\neggs\rtea\u{7}"), n("n1", "Same id", "x"), n("", "No id", "x"), n("n/2", "Id", "x"), n("n3", &"n".repeat(40), ""), n("n4", "Long", &"x".repeat(LONGEST + 1))];
        let kept = tidy(all.clone(), false).unwrap();
        assert_eq!(kept.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["n1", "n3"]);
        assert_eq!((kept[0].name.as_str(), kept[0].text.as_str(), kept[1].name.len()), ("Shopping", "milk\neggs\ntea", 24));
        assert!(tidy(all, true).is_err());
        assert_eq!(tidy(vec![n("a", "", &"x".repeat(LONGEST + 1))], true).unwrap_err(), "A note holds 2000 characters at most.");
        assert_eq!(tidy((0..20).map(|i| n(&format!("n{i}"), "", "x")).collect(), false).unwrap().len(), MOST);
    }

    #[test]
    fn a_tap_ticks_a_line_and_another_unticks_it() {
        let text = "milk\n\neggs";
        let once = ticked(text, 2).unwrap();
        assert_eq!(once, "milk\n\n[x] eggs");
        assert_eq!(ticked(&once, 2).unwrap(), text);
        assert_eq!(ticked(text, 0).unwrap(), "[x] milk\n\neggs");
        // No such line, and nothing to tick on an empty one.
        assert_eq!((ticked(text, 3), ticked(text, 1), ticked("", 0)), (None, None, None));
    }

    #[test]
    fn a_settings_file_that_is_wrong_in_part_keeps_the_rest() {
        #[derive(Deserialize)]
        struct S {
            #[serde(deserialize_with = "lenient")]
            notes: Vec<Note>,
        }
        let s: S = serde_json::from_str(r#"{ "notes": [{ "id": "a", "name": "One", "text": "x" }, 7, { "name": "no id" }, { "id": "c", "name": "Two", "text": "y\nz" }] }"#).unwrap();
        assert_eq!(s.notes.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        let s: S = serde_json::from_str(r#"{ "notes": "none" }"#).unwrap();
        assert!(s.notes.is_empty());
    }

    #[test]
    fn only_the_main_window_writes_notes_and_a_tick_names_no_text() {
        let text = include_str!("notes.rs");
        let set = text.split_once("pub fn notes_set(").unwrap().1;
        assert!(set[..set.find("tidy(").unwrap()].contains("crate::only_main(&window)?;"));
        let tick = text.split_once("pub fn notes_tick(").unwrap().1;
        let head = &tick[..tick.find(')').unwrap()];
        assert!(head.contains("line: usize") && !head.contains("text"));
        assert!(tick[..tick.find("saved(").unwrap()].contains("from_our_controls(window.label())?;"));
    }
}
