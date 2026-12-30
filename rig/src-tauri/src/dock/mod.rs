//! Ace Rig's own dock and top bar. See docs/DOCK.md for how it is put together.
//!
//! While it stands, Windows' own taskbar is tucked away by the code that hides it (`taskbar`),
//! with the same guard. The order matters and is kept here: the taskbar only goes once the dock
//! is there, and comes back at once when the dock is not, whatever the reason.

pub mod apps;
pub mod bin;
pub mod grow;
pub mod ink;
pub mod keys;
pub mod lanes;
pub mod layout;
pub mod live;
pub mod model;
pub mod pc;
pub mod pieces;
pub mod pixels;
pub mod press;
pub mod preview;
pub mod room;
pub mod scene;
pub mod sharp;
pub mod show;
pub mod signs;
pub mod squircle;
pub mod towns;
pub mod visit;
pub mod weather;

#[cfg(windows)]
pub mod click;
#[cfg(windows)]
pub mod host;
#[cfg(windows)]
pub mod paint;
#[cfg(windows)]
pub mod reader;
#[cfg(windows)]
pub mod shell;
#[cfg(windows)]
pub mod webapp;

use crate::taskbar::BarNow;
use crate::{bar, game, store_settings, AppState};
use model::{Dock, Pin, ESCAPES, KINDS, PRESETS, WORDS};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

/// The dock is there and has something to click, so Windows' taskbar may be away.
static STANDS: AtomicBool = AtomicBool::new(false);
static QUITTING: AtomicBool = AtomicBool::new(false);
/// Why it last did not start or ended by itself.
static ERROR: Mutex<Option<String>> = Mutex::new(None);

pub fn stands() -> bool {
    STANDS.load(Ordering::SeqCst)
}

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn log(text: &str) {
    game::log(&crate::data_dir(), &format!("dock: {text}"));
}

fn saved(app: &AppHandle) -> Dock {
    locked(&app.state::<AppState>().settings).dock.clone()
}

/// Changes the saved choices. Nothing changes if they cannot be written.
fn update(app: &AppHandle, f: impl FnOnce(&mut Dock) -> Result<(), String>) -> Result<Dock, String> {
    let state = app.state::<AppState>();
    let mut settings = locked(&state.settings);
    let mut next = settings.clone();
    f(&mut next.dock)?;
    next.dock = next.dock.clean();
    store_settings(&next)?;
    *settings = next;
    // A town that was taken away is forgotten at once, also while the dock is off.
    #[cfg(windows)]
    weather::station().want(settings.dock.towns());
    Ok(settings.dock.clone())
}

// ---------- running it ----------

#[cfg(windows)]
mod running;

#[cfg(not(windows))]
mod running {
    use super::*;

    pub fn apply(_app: &AppHandle) {}
    pub fn switch_off(_app: &AppHandle, _why: Option<String>) {}
    pub fn unblock(_was_on: bool) {}
    pub fn turned_off() {}
    pub fn kept() -> bool {
        true
    }
    pub fn trial() -> Option<u64> {
        None
    }
    pub fn wanted() -> bool {
        false
    }
    pub fn bare() -> bool {
        false
    }
    pub fn key_taken(_name: &str) -> bool {
        false
    }
    pub fn reveal_taken() -> bool {
        false
    }
    pub fn start(_app: &AppHandle) {}
    pub fn stop() {}
}

pub fn start(app: &AppHandle) {
    running::start(app);
}

/// On the way out, before `bar::stop` brings the taskbar back.
pub fn stop() {
    QUITTING.store(true, Ordering::SeqCst);
    running::stop();
}

/// Where the dock is in view, for what has to keep clear of it. Like taskbars: a group on its way
/// in counts as there already.
static PARTS: Mutex<Vec<BarNow>> = Mutex::new(Vec::new());

pub fn parts() -> Vec<BarNow> {
    locked(&PARTS).clone()
}

fn set_parts(now: Vec<BarNow>) {
    let mut parts = locked(&PARTS);
    if *parts != now {
        *parts = now;
        drop(parts);
        crate::notify::wake();
    }
}

/// The taskbar's times changed, which are the dock's too.
pub fn times_changed(app: &AppHandle) {
    if running::wanted() {
        let app = app.clone();
        std::thread::spawn(move || running::apply(&app));
    }
}

// ---------- commands ----------

#[derive(Serialize, Clone)]
struct Kind {
    id: &'static str,
    name: &'static str,
    ready: bool,
}

#[derive(Serialize, Clone)]
struct Preset {
    id: &'static str,
    name: &'static str,
    about: &'static str,
    strips: Vec<model::Strip>,
}

#[derive(Serialize, Clone)]
pub struct DockState {
    dock: Dock,
    /// It is there now.
    stands: bool,
    error: Option<String>,
    /// Why Windows' taskbar is still in view although the dock is on.
    waiting: Option<&'static str>,
    /// The same, but for a reason that signing in again does not change.
    stays: Option<&'static str>,
    /// Seconds left to say that the dock is to be kept. After that it goes by itself.
    trial: Option<u64>,
    /// The emergency shortcuts to choose from, and whether another program has the chosen one.
    escapes: Vec<&'static str>,
    escape_taken: bool,
    reveals: Vec<&'static str>,
    reveal_taken: bool,
    kinds: Vec<Kind>,
    presets: Vec<Preset>,
    words: Vec<(&'static str, &'static str)>,
    /// Whose data the weather is made from, and the name of their page.
    credits: [(&'static str, &'static str); 3],
}

const BARE: &str = "There is no Apps or Start piece on the dock on the screens you have now, so Windows' taskbar stays. Add one of them, or choose another screen.";

fn state(app: &AppHandle) -> DockState {
    let dock = saved(app);
    DockState {
        stands: stands(),
        error: locked(&ERROR).clone(),
        waiting: bar::dock_waits(app),
        stays: bar::dock_unguarded().or(running::bare().then_some(BARE)),
        trial: running::trial(),
        escapes: ESCAPES.iter().map(|e| e.0).collect(),
        escape_taken: running::key_taken(&dock.escape),
        reveals: keys::REVEALS.iter().map(|r| r.0).collect(),
        reveal_taken: running::reveal_taken(),
        kinds: KINDS.iter().map(|k| Kind { id: k.0, name: k.1, ready: k.2 }).collect(),
        presets: PRESETS.iter().map(|p| Preset { id: p.0, name: p.1, about: p.2, strips: model::preset(p.0).unwrap_or_default() }).collect(),
        words: WORDS.to_vec(),
        credits: [(weather::CREDIT, "met"), (towns::CREDIT, "geonames"), ("Licence of both", "licence")],
        dock,
    }
}

fn announce(app: &AppHandle) {
    let _ = app.emit("dock", state(app));
}

/// After the saved dock was changed from elsewhere, as when a whole setup is taken: what runs
/// follows it. Not on the thread that runs the windows.
pub fn refresh(app: &AppHandle) {
    #[cfg(windows)]
    weather::station().want(saved(app).towns());
    running::apply(app);
    announce(app);
}

/// Only Ace Rig's main window changes the dock: pins are commands that will be run.
fn from_main(window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("Only the Dock page can do that.".into())
    }
}

async fn change(app: AppHandle, f: impl FnOnce(&mut Dock) -> Result<(), String> + Send + 'static) -> Result<DockState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        update(&app, f)?;
        running::apply(&app);
        announce(&app);
        Ok(state(&app))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command(async)]
pub fn dock_state(app: AppHandle) -> DockState {
    state(&app)
}

/// Turns it on or off and leaves everything else.
#[tauri::command]
pub async fn dock_on(app: AppHandle, window: tauri::WebviewWindow, on: bool) -> Result<DockState, String> {
    from_main(&window)?;
    change(app, move |d| {
        let was = std::mem::replace(&mut d.on, on);
        if on {
            running::unblock(was);
        } else {
            running::turned_off();
        }
        Ok(())
    })
    .await
}

/// The answer to "Keep this dock?", which is asked for 20 seconds until it was once yes.
#[tauri::command]
pub async fn dock_keep(app: AppHandle, window: tauri::WebviewWindow, keep: bool) -> Result<DockState, String> {
    from_main(&window)?;
    if keep {
        return change(app, |d| {
            if !d.on || !running::kept() {
                return Err("The dock was already turned off again.".into());
            }
            d.kept = true;
            Ok(())
        })
        .await;
    }
    tauri::async_runtime::spawn_blocking(move || {
        running::switch_off(&app, None);
        Ok(state(&app))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Saves the strips as the page has them. Pins and the switch have their own ways, so a page
/// that is behind does not undo them.
#[tauri::command]
pub async fn dock_strips(app: AppHandle, window: tauri::WebviewWindow, strips: serde_json::Value) -> Result<DockState, String> {
    from_main(&window)?;
    let strips: Vec<model::Strip> = serde_json::from_value(strips).map_err(|e| e.to_string())?;
    change(app, move |d| {
        d.strips = strips;
        d.layout = "own".into();
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn dock_layout(app: AppHandle, window: tauri::WebviewWindow, id: String) -> Result<DockState, String> {
    from_main(&window)?;
    let strips = model::preset(&id).ok_or("There is no such layout.")?;
    change(app, move |d| {
        d.strips = strips;
        d.layout = id;
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn dock_pins(app: AppHandle, window: tauri::WebviewWindow, pins: Vec<Pin>) -> Result<DockState, String> {
    from_main(&window)?;
    change(app, move |d| {
        // Only the order, and which stay. A new one comes from an app that is running.
        d.pins = pins.iter().filter_map(|p| d.pins.iter().find(|x| x.id == p.id).cloned()).collect();
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn dock_with_start(app: AppHandle, window: tauri::WebviewWindow, on: bool) -> Result<DockState, String> {
    from_main(&window)?;
    change(app, move |d| {
        d.taskbar_with_start = on;
        Ok(())
    })
    .await
}

/// Lets the user choose a picture file. None if they did not.
#[tauri::command]
pub async fn dock_choose_picture(window: tauri::WebviewWindow) -> Result<Option<String>, String> {
    from_main(&window)?;
    choose(window, false).await
}

/// The same for the folder of a stack.
#[tauri::command]
pub async fn dock_choose_folder(window: tauri::WebviewWindow) -> Result<Option<String>, String> {
    from_main(&window)?;
    choose(window, true).await
}

async fn choose(window: tauri::WebviewWindow, folder: bool) -> Result<Option<String>, String> {
    #[cfg(windows)]
    {
        let owner = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
        let chosen = tauri::async_runtime::spawn_blocking(move || std::thread::spawn(move || if folder { shell::choose_folder(owner) } else { shell::choose_picture(owner) }).join().map_err(|_| "The file dialog failed.".to_string())?).await.map_err(|e| e.to_string())??;
        match &chosen {
            Some(path) if folder && !model::local_path(path) => return Err("Choose a folder on a drive of this PC.".into()),
            Some(path) if !folder => model::picture_path(path)?,
            _ => {}
        }
        Ok(chosen)
    }
    #[cfg(not(windows))]
    {
        let _ = (window, folder);
        Err("Only Windows has this.".into())
    }
}

/// Towns to choose from for the weather. They are looked up in Ace Rig itself.
#[tauri::command]
pub async fn dock_find_town(window: tauri::WebviewWindow, text: String) -> Result<Vec<towns::Town>, String> {
    use towns::Towns;
    from_main(&window)?;
    tauri::async_runtime::spawn_blocking(move || towns::Listed.find(&text, 8)).await.map_err(|e| e.to_string())
}

/// The user read what the weather sends and to whom, and agreed, or takes that back.
#[tauri::command]
pub async fn dock_weather(app: AppHandle, window: tauri::WebviewWindow, on: bool) -> Result<DockState, String> {
    from_main(&window)?;
    change(app, move |d| {
        d.weather = on;
        Ok(())
    })
    .await
}

fn from_dash(window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() == crate::dash::LABEL {
        Ok(())
    } else {
        Err("Only the dashboard's weather tile can do that.".into())
    }
}

/// Towns to choose from, for a weather tile on the dashboard. Looked up in Ace Rig itself.
#[tauri::command]
pub async fn dash_find_town(window: tauri::WebviewWindow, text: String) -> Result<Vec<towns::Town>, String> {
    use towns::Towns;
    from_dash(&window)?;
    tauri::async_runtime::spawn_blocking(move || towns::Listed.find(&text, 8)).await.map_err(|e| e.to_string())
}

/// All a weather tile on the dashboard may change, and nothing wider: the agreement to the
/// weather being asked for, a town of the dashboard's own added, and one taken away by its
/// place ("lat,lon"). A town added is the agreement too, as on the Dock page, where the page
/// has said what is sent and to whom before the town can be chosen.
#[tauri::command]
pub async fn dash_weather_set(app: AppHandle, window: tauri::WebviewWindow, add: Option<towns::Town>, remove: Option<String>) -> Result<(), String> {
    from_dash(&window)?;
    change(app, move |d| {
        if let Some(t) = add {
            if !t.fits() {
                return Err("That is not a town Ace Rig knows.".into());
            }
            if !d.dash_towns.iter().any(|o| (o.lat, o.lon) == (t.lat, t.lon)) {
                if d.dash_towns.len() >= model::DASH_TOWNS {
                    return Err(format!("The dashboard keeps {} towns at most. Take one away first.", model::DASH_TOWNS));
                }
                d.dash_towns.push(t);
            }
            d.weather = true;
        }
        if let Some(place) = remove {
            d.dash_towns.retain(|t| format!("{},{}", t.lat, t.lon) != place);
        }
        Ok(())
    })
    .await
    .map(|_| ())
}

/// Opens the page of those whose data is shown.
#[tauri::command]
pub async fn dock_link(window: tauri::WebviewWindow, name: String) -> Result<(), String> {
    from_main(&window)?;
    #[cfg(windows)]
    return tauri::async_runtime::spawn_blocking(move || std::thread::spawn(move || shell::visit(&name)).join().unwrap_or(Err("Windows did not open the page.".into()))).await.map_err(|e| e.to_string())?;
    #[cfg(not(windows))]
    Err(format!("Only Windows opens {name}."))
}

/// A picture of the user's own for a pinned app. Empty for the app's own again.
#[tauri::command]
pub async fn dock_pin_icon(app: AppHandle, window: tauri::WebviewWindow, id: String, icon: String) -> Result<DockState, String> {
    from_main(&window)?;
    model::picture_path(&icon)?;
    change(app, move |d| {
        d.pins.iter_mut().find(|p| p.id == id).ok_or("This app is no longer on the dock.")?.icon = icon;
        Ok(())
    })
    .await
}

/// Another shortcut to turn it off with.
#[tauri::command]
pub async fn dock_escape(app: AppHandle, window: tauri::WebviewWindow, key: String) -> Result<DockState, String> {
    from_main(&window)?;
    change(app, move |d| {
        d.escape = ESCAPES.iter().find(|e| e.0 == key).ok_or("There is no such shortcut.")?.0.into();
        Ok(())
    })
    .await
}

/// The shortcut that brings all of it out for the keyboard. "" is none.
#[tauri::command]
pub async fn dock_reveal(app: AppHandle, window: tauri::WebviewWindow, key: String) -> Result<DockState, String> {
    from_main(&window)?;
    change(app, move |d| {
        d.reveal = keys::REVEALS.iter().find(|r| r.0 == key).ok_or("There is no such shortcut.")?.0.into();
        Ok(())
    })
    .await
}

/// The layout as text to share.
#[tauri::command]
pub fn dock_export(app: AppHandle) -> Result<String, String> {
    saved(&app).export()
}

#[tauri::command]
pub async fn dock_import(app: AppHandle, window: tauri::WebviewWindow, text: String) -> Result<DockState, String> {
    from_main(&window)?;
    change(app, move |d| d.import(&text)).await
}
