//! Ace Rig's own dock and top bar. See docs/DOCK.md for how it is put together.
//!
//! While it stands, Windows' own taskbar is tucked away by the code that hides it (`taskbar`),
//! with the same guard. The order matters and is kept here: the taskbar only goes once the dock
//! is there, and comes back at once when the dock is not, whatever the reason.

pub mod apps;
pub mod layout;
pub mod model;
pub mod pieces;
pub mod pixels;
pub mod preview;
pub mod room;
pub mod scene;
pub mod show;
pub mod visit;

#[cfg(windows)]
pub mod host;
#[cfg(windows)]
pub mod paint;
#[cfg(windows)]
pub mod shell;

use crate::{bar, game, store_settings, AppState};
use model::{Dock, Pin, KINDS, PRESETS, WORDS};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

/// The dock is there, so Windows' taskbar may be away.
static STANDS: AtomicBool = AtomicBool::new(false);
static QUITTING: AtomicBool = AtomicBool::new(false);
/// Why it last did not start or ended by itself.
static ERROR: Mutex<Option<String>> = Mutex::new(None);
/// How often it ended by itself. After a few times it stays off until it is turned on again.
static FELL: Mutex<u32> = Mutex::new(0);
const MOST_FALLS: u32 = 3;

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
    Ok(settings.dock.clone())
}

// ---------- running it ----------

#[cfg(windows)]
mod running {
    use super::*;
    use crate::dock_tray::{Options, TrayReader, TraySource};
    use host::{Ask, Host, Orders};
    use std::sync::Arc;

    static HOST: Mutex<Option<Host>> = Mutex::new(None);

    /// Where the tray icons come from. Another source takes its place here.
    fn source() -> Arc<dyn TraySource> {
        Arc::new(TrayReader::start(Options::default()))
    }

    /// Makes what runs match what is saved.
    pub fn apply(app: &AppHandle) {
        let mut host = locked(&HOST);
        let dock = saved(app);
        let on = dock.on && !QUITTING.load(Ordering::SeqCst) && *locked(&FELL) < MOST_FALLS;
        let orders = Orders { dock, times: bar::times(app) };
        match (host.is_some(), on) {
            (true, true) => {
                if let Some(h) = &*host {
                    h.give(orders);
                }
            }
            (false, true) => {
                let (asks, ends) = (app.clone(), app.clone());
                let started = Host::start(orders, source(), move |a| answer(&asks, a), move || fell(&ends));
                match started {
                    Ok(h) => {
                        *host = Some(h);
                        *locked(&ERROR) = None;
                        STANDS.store(true, Ordering::SeqCst);
                    }
                    Err(e) => {
                        log(&format!("it did not start: {e}"));
                        *locked(&ERROR) = Some(format!("The dock did not start: {e}."));
                    }
                }
            }
            (true, false) => {
                // The taskbar first, so there is always one of the two.
                STANDS.store(false, Ordering::SeqCst);
                room::want(Vec::new());
                drop(bar::dock_changed(app));
                if let Some(h) = host.take() {
                    h.stop();
                }
            }
            (false, false) => {}
        }
        drop(host);
        if QUITTING.load(Ordering::SeqCst) {
            return;
        }
        if let Err(e) = bar::dock_changed(app) {
            log(&format!("the taskbar did not follow: {e}"));
        }
    }

    /// It ended by itself. The taskbar comes back first, then it is tried again a few times.
    fn fell(app: &AppHandle) {
        STANDS.store(false, Ordering::SeqCst);
        room::want(Vec::new());
        let app = app.clone();
        // Not on the dock's own thread, which has to end.
        std::thread::spawn(move || {
            let _ = bar::dock_changed(&app);
            if let Some(h) = locked(&HOST).take() {
                h.stop();
            }
            *locked(&FELL) += 1;
            std::thread::sleep(std::time::Duration::from_secs(2));
            apply(&app);
            announce(&app);
        });
    }

    /// Called now and then: a dock that hangs must not keep the taskbar away.
    pub fn check(app: &AppHandle) {
        let hangs = locked(&HOST).as_ref().is_some_and(|h| !h.alive());
        if hangs && stands() {
            log("it does not answer any more");
            *locked(&ERROR) = Some("The dock stopped answering.".into());
            fell(app);
        }
    }

    pub fn stop() {
        STANDS.store(false, Ordering::SeqCst);
        // Without waiting for a change that is under way: `bar::stop` still has to come.
        let host = HOST.try_lock().ok().and_then(|mut h| h.take());
        if let Some(h) = host {
            h.stop();
        }
    }

    fn answer(app: &AppHandle, a: Ask) {
        let done = match a {
            Ask::Problem(e) => {
                log(&e);
                *locked(&ERROR) = Some(e);
                return announce(app);
            }
            Ask::Pin(p) => pin(app, p),
            Ask::Unpin(id) => update(app, |d| {
                d.pins.retain(|p| !apps::same(&p.id, &id));
                Ok(())
            }),
        };
        if let Err(e) = done {
            *locked(&ERROR) = Some(e);
        }
        // The worker thread asks, and `apply` talks to it.
        let app = app.clone();
        std::thread::spawn(move || {
            apply(&app);
            announce(&app);
        });
    }

    fn pin(app: &AppHandle, p: Pin) -> Result<Dock, String> {
        update(app, |d| {
            if !d.pins.iter().any(|x| apps::same(&x.id, &p.id)) {
                d.pins.push(p);
            }
            Ok(())
        })
    }
}

#[cfg(not(windows))]
mod running {
    use super::*;

    pub fn apply(_app: &AppHandle) {}
    pub fn check(_app: &AppHandle) {}
    pub fn stop() {}
}

pub use running::check;

pub fn start(app: &AppHandle) {
    if !saved(app).on {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        running::apply(&app);
        announce(&app);
    });
}

/// On the way out, before `bar::stop` brings the taskbar back.
pub fn stop() {
    QUITTING.store(true, Ordering::SeqCst);
    running::stop();
}

/// The taskbar's times changed, which are the dock's too.
pub fn times_changed(app: &AppHandle) {
    if stands() {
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
    kinds: Vec<Kind>,
    presets: Vec<Preset>,
    words: Vec<(&'static str, &'static str)>,
}

fn state(app: &AppHandle) -> DockState {
    let dock = saved(app);
    DockState {
        stands: stands(),
        error: locked(&ERROR).clone().filter(|_| dock.on),
        waiting: bar::dock_waits(app),
        kinds: KINDS.iter().map(|k| Kind { id: k.0, name: k.1, ready: k.2 }).collect(),
        presets: PRESETS.iter().map(|p| Preset { id: p.0, name: p.1, about: p.2, strips: model::preset(p.0).unwrap_or_default() }).collect(),
        words: WORDS.to_vec(),
        dock,
    }
}

fn announce(app: &AppHandle) {
    let _ = app.emit("dock", state(app));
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
        let was = saved(&app).on;
        let now = update(&app, f)?;
        if now.on && !was {
            // Turned on by hand: a clean start.
            *locked(&FELL) = 0;
            *locked(&ERROR) = None;
        }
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
        d.on = on;
        Ok(())
    })
    .await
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
