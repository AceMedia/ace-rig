//! Ace Rig: a control centre for this PC, with Linux (WSL) as one part of it.

mod bar;
mod colour;
mod colours;
#[allow(dead_code)]
mod controls;
mod debug_link;
mod dock;
#[allow(dead_code)]
mod dock_tray;
mod eyedropper;
mod game;
mod dashweather;
mod deck;
mod dictate;
mod notes;
mod obs;
mod assist;
mod chat;
mod term;
mod media;
mod mic_mix;
mod sound;
mod gpu;
mod hook;
mod icons;
mod live;
mod lyrics;
mod modes;
mod monitors;
mod panel;
mod pause;
mod notify;
mod perf;
mod power;
mod quick;
mod reg;
mod setup;
mod talkfuse;
mod startup;
mod buttons_art;
mod style;
mod switches;
mod taskbar;
mod tweaks;
mod update;
mod wallpaper;
mod space;
mod dash;
mod remote;
mod win;
mod windows_tools;
mod wsl;

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use sysinfo::{Disks, Networks, ProcessRefreshKind, ProcessesToUpdate, System};
use tauri::image::Image;
use tauri::tray::{MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, State, WindowEvent};

/// Provisional accent; the plan leaves the final Ace Rig colour open.
const ACCENT: [u8; 3] = [0xff, 0x4f, 0xd8];
const HISTORY: usize = 32;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Preset {
    name: String,
    memory_gb: u32,
    processors: u32,
}
impl Default for Preset {
    fn default() -> Self {
        Preset { name: String::new(), memory_gb: 8, processors: 4 }
    }
}

/// What to do with WSL when a named program starts.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Rule {
    /// Process name as Windows shows it, with or without `.exe`.
    process: String,
    /// "ask", "live" (apply a profile to the running WSL, no restart), "shutdown", "mode"
    /// (turn on a gaming mode) or "none".
    action: String,
    /// The profile a "live" rule applies, or the id of the mode a "mode" rule turns on.
    profile: String,
    enabled: bool,
}
impl Default for Rule {
    fn default() -> Self {
        Rule { process: String::new(), action: "ask".into(), profile: String::new(), enabled: true }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    theme: String,
    show_cpu_icon: bool,
    show_mem_icon: bool,
    glitch: bool,
    glitch_cpu_percent: f32,
    sample_ms: u64,
    close_to_tray: bool,
    confirm_shutdown: bool,
    run_hooks: bool,
    presets: Vec<Preset>,
    /// Which mark the tray shows: spliced, combined, acemedia or host.
    tray_icon: String,
    /// #rrggbb to recolour the mark, or empty for its own colours.
    tray_tint: String,
    /// The colour of Ace Rig's keys, marks and charts: empty for its own, "windows" for the accent
    /// colour of Windows, or #rrggbb.
    accent: String,
    /// Ask what to do with WSL when a listed game starts.
    game_watch: bool,
    rules: Vec<Rule>,
    /// False until the game list from the Ace WSL script has been copied into the rules.
    rules_imported: bool,
    /// Resting the pointer on a tray icon opens the tray menu.
    hover_open: bool,
    /// The tray menu takes the taskbar's colour.
    match_taskbar: bool,
    /// The controls click when they are pressed.
    click_sounds: bool,
    /// How loud that click is, as a percentage of the controls' own level.
    click_volume: u32,
    /// The animated background behind the window's pages: a scene name, or "none".
    backdrop: String,
    /// How the corners in Ace Rig's own windows are shaped: "round" or "squircle".
    corners: String,
    /// The live wallpaper behind the desktop icons.
    wallpaper: wallpaper::Wallpaper,
    /// The Windows taskbar: hiding, size, alignment and look.
    #[serde(deserialize_with = "bar::lenient")]
    taskbar: bar::Bar,
    /// What each gaming mode does.
    #[serde(deserialize_with = "modes::lenient")]
    modes: Vec<modes::Mode>,
    /// Where Windows' notification pop-ups go.
    #[serde(deserialize_with = "notify::lenient")]
    notifications: notify::Choice,
    /// Ace Rig's own dock and top bar.
    #[serde(deserialize_with = "dock::model::lenient")]
    dock: dock::model::Dock,
    /// A coding tool on this PC may look into the running app: see `debug_link`.
    debug_link: bool,
    /// The dashboard on a spare screen.
    #[serde(deserialize_with = "dash::lenient")]
    dashboard: dash::Dash,
    /// Keys of the user's own for the dashboard.
    #[serde(deserialize_with = "deck::lenient")]
    deck: Vec<deck::Key>,
    /// The voice typing button over chosen apps.
    #[serde(deserialize_with = "dictate::lenient")]
    dictate: dictate::Dictate,
    /// How the dashboard looks.
    #[serde(deserialize_with = "dash::look_lenient")]
    dash_look: dash::Look,
    /// Looks saved under names.
    #[serde(deserialize_with = "dash::themes_lenient")]
    dash_themes: Vec<dash::Theme>,
    /// Notes for the dashboard.
    #[serde(deserialize_with = "notes::lenient")]
    notes: Vec<notes::Note>,
    /// Claude and ChatGPT on the dashboard: what opens them, and prompts of the user's own.
    #[serde(deserialize_with = "assist::lenient")]
    assist: assist::Assist,
    /// Other computers, watched over SSH.
    remote: remote::Remote,
    /// Where the screens are in the room.
    #[serde(deserialize_with = "space::lenient")]
    space: space::Space,
    /// The user's own voice, mixed in with what plays.
    #[serde(deserialize_with = "mic_mix::lenient")]
    mic_mix: mic_mix::MicMix,
    /// The user agreed to the lyrics of what plays being looked up at LRCLIB: see `lyrics`.
    lyrics_online: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: "system".into(),
            show_cpu_icon: true,
            show_mem_icon: true,
            glitch: true,
            glitch_cpu_percent: 5.0,
            sample_ms: 1000,
            close_to_tray: true,
            confirm_shutdown: true,
            run_hooks: true,
            presets: Vec::new(),
            tray_icon: "spliced".into(),
            tray_tint: String::new(),
            accent: String::new(),
            game_watch: true,
            rules: Vec::new(),
            rules_imported: false,
            hover_open: true,
            match_taskbar: true,
            click_sounds: true,
            click_volume: 100,
            backdrop: "none".into(),
            corners: "round".into(),
            wallpaper: wallpaper::Wallpaper::default(),
            taskbar: bar::Bar::default(),
            modes: modes::defaults(),
            notifications: notify::Choice::default(),
            dock: dock::model::Dock::default(),
            debug_link: false,
            dashboard: dash::Dash::default(),
            deck: Vec::new(),
            dictate: dictate::Dictate::default(),
            notes: Vec::new(),
            dash_look: dash::Look::default(),
            dash_themes: Vec::new(),
            assist: assist::Assist::default(),
            remote: remote::Remote::default(),
            space: space::Space::default(),
            mic_mix: mic_mix::MicMix::default(),
            lyrics_online: false,
        }
    }
}

#[derive(Serialize, Clone, Default, Debug)]
pub struct Snapshot {
    cores: u32,
    /// WSL is set up on this PC. Without it the pages and the tray leave Linux out.
    wsl_installed: bool,
    host_cpu: f32,
    host_mem_total: u64,
    host_mem_used: u64,
    host_disk_total: u64,
    host_disk_used: u64,
    host_net_rx: f64,
    host_net_tx: f64,
    wsl_running: bool,
    /// Pausing WSL is offered in this version.
    wsl_can_pause: bool,
    wsl_cpu: f32,
    wsl_mem: u64,
    wsl_disk: u64,
    wsl_net_rx: f64,
    wsl_net_tx: f64,
    gpu_seen: bool,
    gpu_load: f32,
    gpu_mem: u64,
    /// Of the first card that tells its temperature, and only while the dashboard is up: nothing
    /// else shows them from here. None where the card does not say.
    gpu_temp_c: Option<f64>,
    gpu_fan_rpm: Option<f64>,
    gpu_power_w: Option<f64>,
    gpu_fps: Option<f64>,
    limit_mem_gb: Option<f64>,
    limit_cpus: Option<u32>,
    config_pending: bool,
    active: bool,
    /// True on the samples where the mark starts a glitch burst.
    glitch: bool,
    distros: Vec<wsl::Distro>,
}

struct AppState {
    snap: Mutex<Snapshot>,
    settings: Mutex<Settings>,
    popup_mode: Mutex<String>,
    busy_until: Mutex<Instant>,
    /// .wslconfig as it was when WSL was last seen starting; None if it was already running
    /// when Ace Rig started, in which case pending state cannot be known.
    applied_cfg: Mutex<Option<String>>,
    game: Mutex<Game>,
}

/// What the game popup is showing: a question when a game starts, or a note when it closes.
#[derive(Serialize, Clone, Debug)]
struct GameNote {
    kind: String,
    game: String,
    used_gb: f64,
    limit: String,
    low_gb: u32,
    wsl_running: bool,
}

#[derive(Default)]
struct Game {
    running: Option<String>,
    /// Raw `memory` and `processors` values from before a game changed them.
    saved: Option<(Option<String>, Option<String>)>,
    /// Processors online and memory cap from before a rule changed the running WSL.
    live_saved: Option<(Option<u32>, Option<u32>)>,
    note: Option<GameNote>,
}

/// For commands that only the main window has a use for. The tray pop-up and the wallpaper,
/// which may show something from elsewhere, are refused.
fn only_main(window: &tauri::WebviewWindow) -> Result<(), String> {
    is_main(window.label())
}

fn is_main(label: &str) -> Result<(), String> {
    if label == "main" {
        Ok(())
    } else {
        Err("Not from this window.".into())
    }
}

fn data_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("AceRig")
}

fn load_settings() -> Settings {
    let mut s: Settings = std::fs::read_to_string(data_dir().join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if !s.rules_imported {
        s.rules = game::config_file().processes.into_iter().map(|process| Rule { process, ..Rule::default() }).collect();
        s.rules_imported = true;
    }
    if s.presets.is_empty() {
        let mut sys = System::new();
        sys.refresh_memory();
        sys.refresh_cpu_usage();
        let gb = ((sys.total_memory() as f64) / 1_073_741_824.0).round().max(4.0) as u32;
        let cpus = sys.cpus().len().max(2) as u32;
        s.presets = vec![
            Preset { name: "Gaming".into(), memory_gb: 8.min(gb / 2).max(2), processors: (cpus / 4).max(2) },
            Preset { name: "Balanced".into(), memory_gb: (gb / 2).clamp(4, 16), processors: (cpus / 2).max(2) },
            Preset { name: "Build".into(), memory_gb: (gb * 3 / 4).max(4), processors: cpus },
        ];
    }
    s.sample_ms = s.sample_ms.clamp(500, 10_000);
    s.click_volume = s.click_volume.clamp(25, 400);
    s
}

fn store_settings(s: &Settings) -> Result<(), String> {
    let dir = data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("settings.json"), text).map_err(|e| e.to_string())
}

/// Hooks set up for the original Ace WSL script: programs to stop before a shutdown (they
/// would bring WSL straight back) and commands to run once it is up again.
fn legacy_hooks() -> (Vec<String>, Vec<String>) {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let path = PathBuf::from(base).join("AceWSL").join("config.json");
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default();
    let list = |k: &str| -> Vec<String> {
        v["hooks"][k]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str()).filter(|s| !s.trim().is_empty()).map(String::from).collect())
            .unwrap_or_default()
    };
    (list("stopBeforeShutdown"), list("afterRestore"))
}

fn stop_keepalives(patterns: &[String]) {
    if patterns.is_empty() {
        return;
    }
    let me = std::process::id();
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::everything());
    for (pid, p) in sys.processes() {
        if pid.as_u32() == me {
            continue;
        }
        let cmd = p.cmd().iter().map(|s| s.to_string_lossy().to_lowercase()).collect::<Vec<_>>().join(" ");
        if !cmd.is_empty() && patterns.iter().any(|pat| cmd.contains(&pat.to_lowercase())) {
            p.kill();
        }
    }
}

fn run_after_restore(cmds: &[String]) {
    for c in cmds {
        let mut cmd = std::process::Command::new("cmd.exe");
        cmd.args(["/c", c]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let _ = cmd.spawn();
    }
}

fn mark_busy(app: &AppHandle, secs: u64) {
    if let Some(st) = app.try_state::<AppState>() {
        *st.busy_until.lock().unwrap() = Instant::now() + Duration::from_secs(secs);
    }
}

// ---------- commands ----------

#[tauri::command(async)]
fn get_specs() -> Result<serde_json::Value, String> {
    static CACHE: Mutex<Option<serde_json::Value>> = Mutex::new(None);
    if let Some(v) = CACHE.lock().unwrap().clone() {
        return Ok(v);
    }
    let v = win::specs()?;
    *CACHE.lock().unwrap() = Some(v.clone());
    Ok(v)
}

#[tauri::command(async)]
fn get_power_plans() -> Result<Vec<win::PowerPlan>, String> {
    win::power_plans()
}

#[tauri::command(async)]
fn set_power_plan(app: AppHandle, guid: String) -> Result<Vec<win::PowerPlan>, String> {
    win::set_power_plan(&guid)?;
    modes::by_hand(&app, &["plan"]);
    win::power_plans()
}

#[tauri::command]
fn get_snapshot(state: State<AppState>) -> Snapshot {
    state.snap.lock().unwrap().clone()
}

#[tauri::command]
fn get_settings(state: State<AppState>) -> Settings {
    state.settings.lock().unwrap().clone()
}

#[tauri::command]
fn save_settings(app: AppHandle, state: State<AppState>, settings: Settings) -> Result<(), String> {
    let mut s = settings;
    s.sample_ms = s.sample_ms.clamp(500, 10_000);
    s.click_volume = s.click_volume.clamp(25, 400);
    s.accent = colours::tidy(&s.accent);
    s.wallpaper.tidy();
    if s.corners != "squircle" {
        s.corners = "round".into();
    }
    let wallpaper_changed = {
        let mut now = state.settings.lock().unwrap();
        // These have their own commands. A window's copy of them may be out of date.
        s.taskbar = now.taskbar.clone();
        // So do the gaming modes.
        s.modes = now.modes.clone();
        s.notifications = now.notifications;
        s.dock = now.dock.clone();
        s.dashboard = now.dashboard.clone();
        s.deck = now.deck.clone();
        s.notes = now.notes.clone();
        s.dash_look = now.dash_look.clone();
        s.dash_themes = now.dash_themes.clone();
        s.assist = now.assist.clone();
        s.remote = now.remote.clone();
        s.dictate = now.dictate.clone();
        s.space = now.space.clone();
        s.mic_mix = now.mic_mix.clone();
        s.lyrics_online = now.lyrics_online;
        store_settings(&s)?;
        let changed = now.wallpaper != s.wallpaper;
        *now = s.clone();
        changed
    };
    if let Some(t) = app.tray_by_id("cpu") {
        let _ = t.set_visible(s.show_cpu_icon);
    }
    if let Some(t) = app.tray_by_id("mem") {
        let _ = t.set_visible(s.show_mem_icon);
    }
    debug_link::set(&app, s.debug_link);
    let _ = app.emit("settings", s);
    if wallpaper_changed {
        wallpaper_later(&app);
    }
    Ok(())
}

/// Makes the wallpaper follow its saved setting, without keeping the caller waiting.
fn wallpaper_later(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(e) = wallpaper_sync(&app) {
            game::log(&data_dir(), &format!("wallpaper: {e}"));
            let _ = app.emit("wallpaper-error", e);
        }
    });
}

// ---------- live wallpaper ----------

/// When the current wallpaper started, for playlist turns.
static WALLPAPER_SINCE: Mutex<Option<Instant>> = Mutex::new(None);

fn wallpaper_elapsed() -> u64 {
    WALLPAPER_SINCE.lock().unwrap().map(|t| t.elapsed().as_secs()).unwrap_or(0)
}

/// The scene or video that is up right now, and whether it is being held still.
#[tauri::command]
fn wallpaper_get(state: State<AppState>) -> wallpaper::Wallpaper {
    state.settings.lock().unwrap().wallpaper.showing(wallpaper_elapsed())
}

/// Whether the wallpaper window that asks is held still. Each screen's window has its own
/// answer: a full-screen app holds only the screen it is on.
#[tauri::command]
fn wallpaper_paused(window: tauri::WebviewWindow) -> bool {
    let held = WALLPAPER_HELD.lock().unwrap_or_else(|e| e.into_inner());
    wallpaper::slot(window.label()).and_then(|n| held.get(n).copied()).unwrap_or(false)
}

/// Which wallpaper windows are held still, by the number in their names.
static WALLPAPER_HELD: Mutex<Vec<bool>> = Mutex::new(Vec::new());
/// The screens the wallpaper windows are on, in the same order.
static WALLPAPER_ROOMS: Mutex<Vec<wallpaper::Rect>> = Mutex::new(Vec::new());

/// Lets the wallpaper page read a video. Only files named in the settings are ever allowed.
fn wallpaper_allow(app: &AppHandle, wp: &wallpaper::Wallpaper) -> Result<(), String> {
    if wp.kind != "video" {
        return Ok(());
    }
    if !wallpaper::playable(&wp.video) || !PathBuf::from(&wp.video).is_file() {
        return Err(format!("{} is not a video file Ace Rig can play (.mp4, .webm, .mkv, .mov or .m4v).", wp.video));
    }
    app.asset_protocol_scope().allow_file(&wp.video).map_err(|e| e.to_string())
}

/// The screens of the PC and which of them show the wallpaper, for the Wallpaper page.
#[derive(Serialize)]
struct WallpaperScreens {
    screens: Vec<monitors::Place>,
    /// The picked ones, also those that are away. Empty is every screen.
    picked: Vec<String>,
}

#[tauri::command(async)]
fn wallpaper_screens(state: State<AppState>) -> WallpaperScreens {
    let picked = state.settings.lock().unwrap().wallpaper.screens.clone();
    WallpaperScreens { screens: monitors::places(), picked }
}

/// The room for the page that sets it: every screen with its place, and where the person sits.
#[derive(Serialize)]
struct SpaceView {
    on: bool,
    eye: [f64; 3],
    screens: Vec<space::Seen>,
    /// A moving wallpaper is up, so there are windows for the alignment guide to show in.
    wallpaper: bool,
}

#[tauri::command(async)]
fn space_get(state: State<AppState>) -> SpaceView {
    let (space, wallpaper) = {
        let s = state.settings.lock().unwrap();
        (s.space.clone(), s.wallpaper.active())
    };
    SpaceView { on: space.on, eye: space.eye, screens: space.seen(&monitors::places(), &space::reported), wallpaper }
}

/// Shows the alignment guide on the wallpaper windows in place of the scene, or takes it away.
/// The page that shows it says so again every few seconds: when it stops saying so, as when
/// its window is closed, the guide goes by itself.
#[tauri::command]
fn space_guide(app: AppHandle, on: bool) {
    let was = guide_now();
    *SPACE_GUIDE.lock().unwrap_or_else(|e| e.into_inner()) = on.then(Instant::now);
    if was != on {
        let _ = app.emit("wallpaper-screens", ());
    }
}

/// When the page last asked for the guide.
static SPACE_GUIDE: Mutex<Option<Instant>> = Mutex::new(None);

fn guide_now() -> bool {
    SPACE_GUIDE.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|at| at.elapsed() <= SPACE_TRIED_FOR)
}

/// Keeps the room. It has its own command so that a window saving its other settings cannot
/// put an older room back.
#[tauri::command]
fn space_set(app: AppHandle, state: State<AppState>, space: space::Space) -> Result<(), String> {
    let mut space = space;
    space.tidy();
    let s = {
        let mut now = state.settings.lock().unwrap();
        let mut s = now.clone();
        s.space = space;
        store_settings(&s)?;
        *SPACE_TRIED.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *now = s.clone();
        s
    };
    let _ = app.emit("settings", s);
    Ok(())
}

/// The room as it is while a screen is being dragged on the page: the wallpapers draw with it
/// at once, and nothing is written down. The drag ends with `space_set`, which keeps it.
#[tauri::command]
fn space_try(app: AppHandle, space: space::Space) {
    let mut space = space;
    space.tidy();
    *SPACE_TRIED.lock().unwrap_or_else(|e| e.into_inner()) = Some((space, Instant::now()));
    let _ = app.emit("wallpaper-screens", ());
}

/// The room a drag on the page is trying, and when it last said so. It is held apart from the
/// settings so that it is never written down by accident, and it is dropped when the drag is
/// kept or has said nothing for a while, as when the page went away in the middle of one.
static SPACE_TRIED: Mutex<Option<(space::Space, Instant)>> = Mutex::new(None);
const SPACE_TRIED_FOR: Duration = Duration::from_secs(20);

/// The room the wallpapers draw with: the one being tried if there is one, else the kept one.
fn space_now(state: &State<AppState>) -> space::Space {
    // The one lock is let go before the other is taken: `space_set` takes them the other way.
    let tried = {
        let mut tried = SPACE_TRIED.lock().unwrap_or_else(|e| e.into_inner());
        if tried.as_ref().is_some_and(|(_, at)| at.elapsed() > SPACE_TRIED_FOR) {
            *tried = None;
        }
        tried.as_ref().map(|(space, _)| space.clone())
    };
    tried.unwrap_or_else(|| state.settings.lock().unwrap().space.clone())
}

/// The place in the room of the screen the asking wallpaper window fills, and where the person
/// sits. Nothing when the room is off, so the window draws its scene on its own as before.
#[derive(Serialize)]
struct WallpaperPanel {
    eye: [f64; 3],
    screen: space::Seen,
    /// The alignment guide is shown in place of the scene.
    guide: bool,
}

#[tauri::command(async)]
fn wallpaper_panel(window: tauri::WebviewWindow, state: State<AppState>) -> Option<WallpaperPanel> {
    let (mut space, guide) = (space_now(&state), guide_now());
    // The guide is drawn in the room also when the scenes are not.
    space.on |= guide;
    let rect = wallpaper::slot(window.label()).and_then(|n| WALLPAPER_ROOMS.lock().unwrap_or_else(|e| e.into_inner()).get(n).copied())?;
    space.at(rect, &monitors::places(), &space::reported).map(|screen| WallpaperPanel { eye: space.eye, screen, guide })
}

/// Set once the saved wallpaper has been brought back after the start. Until then the watch
/// leaves the screens alone.
static WALLPAPER_UP: AtomicBool = AtomicBool::new(false);

/// Gives every screen that shows the wallpaper a window of its own, filling that screen, and
/// closes the windows of screens that are gone or no longer picked. Asked again and again: it
/// only moves what is not in its place. Never on the thread that runs the windows: making one
/// from there would wait for itself.
fn wallpaper_layout(app: &AppHandle) -> Result<(), String> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let wp = app.state::<AppState>().settings.lock().unwrap().wallpaper.clone();
    let rooms = if wp.active() { wallpaper::rooms(&wp.screens, &monitors::places()) } else { Vec::new() };
    for (label, w) in app.webview_windows() {
        if wallpaper::slot(&label).is_some_and(|n| n >= rooms.len()) {
            let _ = w.destroy();
        }
    }
    for (n, room) in rooms.iter().enumerate() {
        let label = wallpaper::label(n);
        let w = match app.get_webview_window(&label) {
            Some(w) => w,
            None => tauri::WebviewWindowBuilder::new(app, &label, tauri::WebviewUrl::App("wallpaper.html".into()))
                .title("Ace Rig wallpaper")
                .decorations(false)
                .shadow(false)
                .resizable(false)
                .skip_taskbar(true)
                .focused(false)
                .visible(false)
                .build()
                .map_err(|e| e.to_string())?,
        };
        #[cfg(windows)]
        let handle = w.hwnd().map_err(|e| e.to_string())?.0 as *mut std::ffi::c_void;
        #[cfg(not(windows))]
        let handle = std::ptr::null_mut();
        if let Err(e) = wallpaper::place(handle, *room) {
            let _ = w.destroy();
            return Err(e);
        }
    }
    let moved = std::mem::replace(&mut *WALLPAPER_ROOMS.lock().unwrap_or_else(|e| e.into_inner()), rooms.clone()) != rooms;
    if moved {
        // Each window asks again which screen it is on, for its place in the room.
        let _ = app.emit("wallpaper-screens", ());
    }
    Ok(())
}

/// Every two seconds: keeps the wallpaper on its screens as they come, go and move, applies the
/// pause rules and moves a playlist on.
fn wallpaper_watch(app: AppHandle) {
    std::thread::spawn(move || {
        let mut shown: Option<wallpaper::Wallpaper> = None;
        // After trouble with the desktop it is left alone for a while.
        let mut rest: Option<Instant> = None;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let wp = app.state::<AppState>().settings.lock().unwrap().wallpaper.clone();
            if wp.active() && WALLPAPER_UP.load(Ordering::SeqCst) && rest.is_none_or(|t| t.elapsed() > Duration::from_secs(30)) {
                rest = wallpaper_layout(&app).err().map(|e| {
                    if rest.is_none() {
                        game::log(&data_dir(), &format!("wallpaper: {e}"));
                    }
                    Instant::now()
                });
            }
            if app.get_webview_window("wallpaper").is_none() {
                shown = None;
                WALLPAPER_HELD.lock().unwrap_or_else(|e| e.into_inner()).clear();
                continue;
            }
            let rooms = WALLPAPER_ROOMS.lock().unwrap_or_else(|e| e.into_inner()).clone();
            // The windows are only looked through when the rule that needs them is on.
            let windows = if wp.pause_fullscreen { wallpaper::app_windows() } else { Vec::new() };
            let held = wp.held(&rooms, &windows, wallpaper::on_battery(), modes::holds_wallpaper());
            let (count, all) = (held.iter().filter(|h| **h).count(), !held.is_empty() && held.iter().all(|h| *h));
            let changed = {
                let mut last = WALLPAPER_HELD.lock().unwrap_or_else(|e| e.into_inner());
                let changed = *last != held;
                *last = held;
                changed
            };
            if changed {
                // Each window asks for its own answer when it hears this.
                let _ = app.emit("wallpaper-pause", all);
                game::log(&data_dir(), &match count {
                    0 => "wallpaper: moving again".to_string(),
                    _ if all => "wallpaper: held still by a pause rule".to_string(),
                    n => format!("wallpaper: held still on {n} of {} screens", rooms.len()),
                });
            }
            // A playlist waits only while nobody can see it move on.
            if wp.kind != "playlist" || all {
                continue;
            }
            let now = wp.showing(wallpaper_elapsed());
            if shown.as_ref() != Some(&now) {
                match wallpaper_allow(&app, &now) {
                    Ok(()) => {
                        let _ = app.emit("wallpaper", &now);
                    }
                    Err(e) => game::log(&data_dir(), &format!("wallpaper: {e}")),
                }
                shown = Some(now);
            }
        }
    });
}

/// Makes the wallpaper windows match the setting: opens one behind the desktop icons of each
/// screen, tells them what to show, or closes them. Closing them leaves the normal Windows
/// wallpaper showing.
fn wallpaper_sync(app: &AppHandle) -> Result<(), String> {
    WALLPAPER_UP.store(true, Ordering::SeqCst);
    let saved = app.state::<AppState>().settings.lock().unwrap().wallpaper.clone();
    if !saved.active() {
        return wallpaper_layout(app);
    }
    *WALLPAPER_SINCE.lock().unwrap() = Some(Instant::now());
    let wp = saved.showing(0);
    wallpaper_allow(app, &wp)?;
    // The windows that are up hear it; a new one asks when it has loaded.
    let _ = app.emit("wallpaper", &wp);
    wallpaper_layout(app)
}

#[tauri::command]
fn popup_mode(state: State<AppState>) -> String {
    state.popup_mode.lock().unwrap().clone()
}

#[tauri::command]
fn hide_popup(app: AppHandle) {
    HOVER_OPEN.store(false, Ordering::SeqCst);
    if let Some(w) = app.get_webview_window("popup") {
        let _ = w.hide();
    }
}

// ---------- tray menu on hover ----------

/// The tray icon the pointer last came to.
static HOVER_ICON: Mutex<&str> = Mutex::new("");
/// The menu is showing because of a hover, not a click, so moving away closes it.
static HOVER_OPEN: AtomicBool = AtomicBool::new(false);
/// Counts hovers, so a stale timer does nothing.
static HOVER_GEN: AtomicU64 = AtomicU64::new(0);
const HOVER_OPEN_AFTER: Duration = Duration::from_millis(450);
/// Long enough to move from the icon to the menu, short enough not to hold a hidden taskbar out.
const HOVER_CLOSE_AFTER: Duration = Duration::from_millis(250);

fn pointer_within(app: &AppHandle, left: f64, top: f64, width: f64, height: f64) -> bool {
    app.cursor_position().is_ok_and(|p| p.x >= left && p.x < left + width && p.y >= top && p.y < top + height)
}

/// Is the pointer over the tray icon it came to? This asks each time: the icon moves as a hidden
/// taskbar slides, and no leave event comes when it slides away from under the pointer.
fn over_icon(app: &AppHandle) -> bool {
    let id = *HOVER_ICON.lock().unwrap();
    app.tray_by_id(id).and_then(|t| t.rect().ok().flatten()).is_some_and(|r| {
        let (at, size) = (r.position.to_physical::<f64>(1.0), r.size.to_physical::<f64>(1.0));
        pointer_within(app, at.x, at.y, size.width, size.height)
    })
}

/// The pointer came to rest on a tray icon: show the menu shortly, unless it has moved on.
fn hover_enter(app: &AppHandle, mode: &'static str, at: PhysicalPosition<f64>) {
    if !app.state::<AppState>().settings.lock().unwrap().hover_open {
        return;
    }
    let gen = HOVER_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(HOVER_OPEN_AFTER);
        if HOVER_GEN.load(Ordering::SeqCst) != gen || game_popup_open(&app) || !over_icon(&app) {
            return;
        }
        let showing = app.get_webview_window("popup").and_then(|w| w.is_visible().ok()).unwrap_or(false);
        if !showing {
            HOVER_OPEN.store(true, Ordering::SeqCst);
            show_popup(&app, mode, at, false);
            hover_watch(&app);
        }
    });
}

/// Closes a hover-opened menu soon after the pointer has left both the icon and the menu. An
/// open menu keeps a hidden taskbar out, so it must not linger.
fn hover_watch(app: &AppHandle) {
    let mut last_over = Instant::now();
    while HOVER_OPEN.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(50));
        let Some(w) = app.get_webview_window("popup") else { return };
        let over_menu = w.outer_position().ok().zip(w.outer_size().ok()).is_some_and(|(at, s)| pointer_within(app, at.x as f64, at.y as f64, s.width as f64, s.height as f64));
        let over = over_menu || over_icon(app);
        if over {
            last_over = Instant::now();
        } else if last_over.elapsed() >= HOVER_CLOSE_AFTER && HOVER_OPEN.swap(false, Ordering::SeqCst) {
            let _ = w.hide();
        }
    }
}

/// How the Windows taskbar looks, so the tray menu can match it.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct TaskbarLook {
    /// The taskbar uses the light theme (it can differ from the theme apps use).
    light: bool,
    /// The taskbar's colour as #rrggbb when Windows shows the accent colour on it.
    accent: Option<String>,
    /// Transparency effects are on.
    transparent: bool,
}

/// The accent as the taskbar shows it: Windows uses a darker shade there than the raw accent.
fn taskbar_accent(abgr: u32) -> String {
    let shade = |v: u32| ((v & 0xff) as f32 * 0.62).round() as u32;
    format!("#{:02x}{:02x}{:02x}", shade(abgr), shade(abgr >> 8), shade(abgr >> 16))
}

// ---------- quick switches ----------

#[tauri::command(async)]
fn get_switches(app: AppHandle) -> switches::Board {
    board(&app)
}

fn board(app: &AppHandle) -> switches::Board {
    switches::board(bar::hide_wanted(app), notify::saved(app).on)
}

/// Flips one switch and returns the board as Windows now reports it.
#[tauri::command]
async fn set_switch(app: AppHandle, id: String, on: bool) -> Result<switches::Board, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if id == "taskbar_hide" {
            bar::set_hide(&app, on)?;
            return Ok(board(&app));
        }
        if id == "notify_place" {
            notify::set_on(&app, on)?;
            return Ok(board(&app));
        }
        switches::set(&id, on)?;
        modes::by_hand(&app, &[&id]);
        Ok(board(&app))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command(async)]
fn open_settings(id: String) -> Result<(), String> {
    switches::open(&id)
}

/// One shade of the accent palette as #rrggbb, dimmed by `dim`.
fn palette_shade(rgb: &[u8], dim: f32) -> String {
    let c = |v: u8| (v as f32 * dim).round() as u8;
    format!("#{:02x}{:02x}{:02x}", c(rgb[0]), c(rgb[1]), c(rgb[2]))
}

#[tauri::command]
fn taskbar_look() -> TaskbarLook {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let read = |path: &str, name: &str| hkcu.open_subkey(path).ok().and_then(|k| k.get_value::<u32, _>(name).ok());
        let themes = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
        let on_bar = read(themes, "ColorPrevalence") == Some(1);
        let transparent = read(themes, "EnableTransparency") != Some(0);
        TaskbarLook {
            light: read(themes, "SystemUsesLightTheme") == Some(1),
            accent: if on_bar {
                // The taskbar uses the sixth shade of the accent palette (four bytes a shade),
                // dimmed a little when transparency effects are on.
                let dim = if transparent { 0.8 } else { 1.0 };
                hkcu.open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent")
                    .ok()
                    .and_then(|k| k.get_raw_value("AccentPalette").ok())
                    .filter(|v| v.bytes.len() >= 24)
                    .map(|v| palette_shade(&v.bytes[20..23], dim))
                    .or_else(|| read(r"Software\Microsoft\Windows\DWM", "AccentColor").map(taskbar_accent))
            } else {
                None
            },
            transparent,
        }
    }
    #[cfg(not(windows))]
    TaskbarLook::default()
}

#[tauri::command]
fn show_main(app: AppHandle, tab: Option<String>) {
    if let Some(w) = app.get_webview_window("popup") {
        let _ = w.hide();
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        if let Some(t) = tab {
            let _ = w.emit("goto", t);
        }
    }
}

#[tauri::command]
fn close_main(app: AppHandle, state: State<AppState>) {
    if state.settings.lock().unwrap().close_to_tray {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.hide();
        }
    } else {
        app.exit(0);
    }
}

#[tauri::command]
fn quit(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn wsl_start(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    mark_busy(&app, 6);
    *state.applied_cfg.lock().unwrap() = Some(wsl::read_config_text());
    wsl::spawn(&["-e", "true"])?;
    if state.settings.lock().unwrap().run_hooks {
        run_after_restore(&legacy_hooks().1);
    }
    Ok(())
}

fn shutdown_blocking(run_hooks: bool) -> Result<(), String> {
    if run_hooks {
        stop_keepalives(&legacy_hooks().0);
    }
    modes::before_stop();
    wsl::run(&["--shutdown"])?;
    modes::stopped(None);
    Ok(())
}

#[tauri::command]
async fn wsl_shutdown(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    mark_busy(&app, 8);
    let hooks = state.settings.lock().unwrap().run_hooks;
    tauri::async_runtime::spawn_blocking(move || shutdown_blocking(hooks)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn wsl_restart(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    mark_busy(&app, 12);
    let hooks = state.settings.lock().unwrap().run_hooks;
    tauri::async_runtime::spawn_blocking(move || shutdown_blocking(hooks)).await.map_err(|e| e.to_string())??;
    *state.applied_cfg.lock().unwrap() = Some(wsl::read_config_text());
    wsl::spawn(&["-e", "true"])?;
    if hooks {
        run_after_restore(&legacy_hooks().1);
    }
    Ok(())
}

#[tauri::command]
fn set_limits(memory_gb: u32, processors: u32) -> Result<(), String> {
    if memory_gb < 1 || processors < 1 {
        return Err("memory and processors must be at least 1".into());
    }
    wsl::write_changes(&[
        ("wsl2".into(), "memory".into(), Some(format!("{memory_gb}GB"))),
        ("wsl2".into(), "processors".into(), Some(processors.to_string())),
    ])
}

/// Runs a script as root in a running distro. Asking a stopped one would start it, so there is
/// no asking just any. A modes change and a resume wait for this, so it has a time limit; making
/// WSL smaller has to move memory out first, which may take a while.
fn wsl_root(distro: &str, script: &str, wait: Duration) -> Result<String, String> {
    wsl::run_within(&["-d", distro, "-u", "root", "-e", "sh", "-c", script], wait)
}

const ASK_WSL: Duration = Duration::from_secs(15);
const CHANGE_WSL: Duration = Duration::from_secs(60);

/// The running distro to ask about the machine they share: the default one if it runs, else one
/// that is the user's own, else any.
fn one_to_ask(distros: &[wsl::Distro]) -> Option<String> {
    let running = || distros.iter().filter(|d| d.state.eq_ignore_ascii_case("running") && d.version == "2");
    running().find(|d| d.is_default).or_else(|| running().find(|d| !pause::not_ours(&d.name))).or_else(|| running().next()).map(|d| d.name.clone())
}

/// What the running machine has and what is in force. None when no distro is running or answers.
fn live_state(st: &AppState) -> Option<live::LiveState> {
    let seen = st.snap.lock().unwrap().distros.clone();
    // The list is a few seconds old, and empty when wsl.exe did not answer.
    let name = one_to_ask(&seen).filter(|n| wsl::list_distros().iter().any(|d| d.name == *n && d.state == "Running")).or_else(|| one_to_ask(&wsl::list_distros()))?;
    wsl_root(&name, live::state_script(), ASK_WSL).ok().map(|t| live::parse_state(&t)).filter(|s| s.vm_cpus > 0)
}

#[derive(Serialize)]
struct LiveResult {
    running: bool,
    message: String,
    state: Option<live::LiveState>,
}

/// What the running machine has and what is in force now. None when WSL is stopped.
#[tauri::command(async)]
fn get_live(state: State<AppState>) -> Option<live::LiveState> {
    if !state.snap.lock().unwrap().wsl_running {
        return None;
    }
    let _guard = live_lock();
    live_state(&state)
}

/// Saves the limit for the next start and applies as much of it as the running machine allows.
#[tauri::command(async)]
fn set_limits_live(app: AppHandle, state: State<AppState>, memory_gb: u32, processors: u32) -> Result<LiveResult, String> {
    set_limits(memory_gb, processors)?;
    let (running, distros) = {
        let s = state.snap.lock().unwrap();
        (s.wsl_running, s.distros.iter().filter(|d| d.state.eq_ignore_ascii_case("running")).map(|d| d.name.clone()).collect::<Vec<_>>())
    };
    let saved = format!("Saved {memory_gb} GB and {processors} threads for the next WSL start.");
    if !running {
        return Ok(LiveResult { running, message: saved, state: None });
    }
    let guard = live_lock();
    let Some(vm) = live_state(&state) else {
        return Ok(LiveResult { running, message: format!("{saved} It could not be applied to the running WSL."), state: None });
    };
    let (cpus, cap) = live::clamp(memory_gb, processors, &vm);
    let failed = !apply_live(&distros, cpus, cap);
    let after = live_state(&state);
    drop(guard);
    if !failed {
        modes::by_hand(&app, &["wsl_limits"]);
    }
    game::log(&data_dir(), &format!("live limits: asked {memory_gb} GB / {processors}, applied cpu cap {cpus:?}, memory cap {cap:?}, failed {failed}"));
    let message = if failed { format!("{saved} Part of it could not be applied to the running WSL.") } else { live::summary(memory_gb, processors, &vm, cpus, cap) };
    Ok(LiveResult { running, message, state: after })
}

fn raw_limits() -> (Option<String>, Option<String>) {
    let entries = wsl::parse_ini(&wsl::read_config_text());
    let get = |key: &str| entries.iter().find(|(s, k, _)| s.eq_ignore_ascii_case("wsl2") && k.eq_ignore_ascii_case(key)).map(|(_, _, v)| v.clone());
    (get("memory"), get("processors"))
}

fn game_popup_open(app: &AppHandle) -> bool {
    app.try_state::<AppState>().map(|st| *st.popup_mode.lock().unwrap() == "game").unwrap_or(false)
}

/// The game popup sits in the middle of the main screen and stays until it is answered.
fn show_game_popup(app: &AppHandle, note: GameNote) {
    let Some(st) = app.try_state::<AppState>() else { return };
    // The menu may be open from a hover, which would close it over the question.
    pin_popup();
    st.game.lock().unwrap().note = Some(note);
    *st.popup_mode.lock().unwrap() = "game".into();
    let Some(w) = app.get_webview_window("popup") else { return };
    let _ = w.emit("popup-mode", "game");
    bar::centre_popup(app);
    let _ = w.show();
    let _ = w.set_focus();
    // Test hook: in a dry run, answer the question after a pause so the whole path can be checked unattended.
    if game::dry_run() {
        if let Ok(choice) = std::env::var("ACE_RIG_TEST_CHOICE") {
            let w = w.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(8));
                let _ = w.emit("game-test-choice", choice);
            });
        }
    }
}

#[tauri::command]
fn get_game_note(state: State<AppState>) -> Option<GameNote> {
    state.game.lock().unwrap().note.clone()
}

/// The answer to the game question: "shutdown", "lower" or anything else to leave WSL alone.
#[tauri::command]
async fn game_choice(app: AppHandle, state: State<'_, AppState>, choice: String) -> Result<(), String> {
    let note = state.game.lock().unwrap().note.take();
    *state.popup_mode.lock().unwrap() = "menu".into();
    if let Some(w) = app.get_webview_window("popup") {
        let _ = w.hide();
    }
    let Some(note) = note else { return Ok(()) };
    if note.kind != "ask" {
        return Ok(());
    }
    let dry = game::dry_run();
    game::log(&data_dir(), &format!("game {} started, choice: {choice}{}", note.game, if dry { " (dry run)" } else { "" }));
    if choice == "live" {
        if dry {
            state.game.lock().unwrap().live_saved = Some((None, None));
            return Ok(());
        }
        let (distros, low) = (running_distros(&state), note.low_gb);
        let handle = app.clone();
        let saved = tauri::async_runtime::spawn_blocking(move || {
            let _guard = live_lock();
            temp_live(&handle.state::<AppState>(), &distros, None, Some(low))
        }).await.map_err(|e| e.to_string())?;
        if saved.is_none() {
            return Err("The running WSL could not be changed.".into());
        }
        state.game.lock().unwrap().live_saved = saved;
        return Ok(());
    }
    if choice != "shutdown" && choice != "lower" {
        return Ok(());
    }
    state.game.lock().unwrap().saved = Some(raw_limits());
    if dry {
        return Ok(());
    }
    let hooks = state.settings.lock().unwrap().run_hooks;
    mark_busy(&app, 12);
    if choice == "lower" {
        wsl::write_changes(&[("wsl2".into(), "memory".into(), Some(format!("{}GB", note.low_gb)))])?;
    }
    tauri::async_runtime::spawn_blocking(move || shutdown_blocking(hooks)).await.map_err(|e| e.to_string())??;
    if choice == "lower" {
        *state.applied_cfg.lock().unwrap() = Some(wsl::read_config_text());
        wsl::spawn(&["-e", "true"])?;
        if hooks {
            run_after_restore(&legacy_hooks().1);
        }
    }
    Ok(())
}

/// Called from the sampler with the listed game that is running now, if any.
/// The enabled rules, plus a stand-in from `ACE_RIG_TEST_GAME` (action from `ACE_RIG_TEST_ACTION`).
fn effective_rules(settings: &Settings) -> Vec<Rule> {
    let mut rules: Vec<Rule> = settings.rules.iter().filter(|r| r.enabled && !r.process.trim().is_empty()).cloned().collect();
    if let Ok(name) = std::env::var("ACE_RIG_TEST_GAME") {
        if !name.trim().is_empty() {
            let action = std::env::var("ACE_RIG_TEST_ACTION").unwrap_or_else(|_| "ask".into());
            let profile = settings.presets.first().map(|p| p.name.clone()).unwrap_or_default();
            rules.push(Rule { process: name.trim().into(), action, profile, enabled: true });
        }
    }
    rules
}

fn running_distros(st: &AppState) -> Vec<String> {
    st.snap.lock().unwrap().distros.iter().filter(|d| d.state.eq_ignore_ascii_case("running")).map(|d| d.name.clone()).collect()
}

type Caps = (Option<u32>, Option<u32>);

/// Held by whatever runs a command inside WSL: a pause must not freeze one of ours half-way.
fn live_lock() -> std::sync::MutexGuard<'static, ()> {
    static LIVE: Mutex<()> = Mutex::new(());
    LIVE.lock().unwrap_or_else(|e| e.into_inner())
}

fn wsl_up(st: &AppState) -> bool {
    wsl_known(st) == Some(true)
}

/// Whether WSL runs. None until it has been looked at once, which is not the same as stopped.
fn wsl_known(st: &AppState) -> Option<bool> {
    let s = st.snap.lock().unwrap();
    // The first sample fills in the processors.
    (s.cores > 0).then_some(s.wsl_running)
}

/// Waits for that first look, right after Ace Rig has started.
fn wait_for_wsl_state(app: &AppHandle, wait: Duration) {
    let end = Instant::now() + wait;
    while app.try_state::<AppState>().is_none_or(|st| wsl_known(&st).is_none()) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// While the game watch has lowered the limits, kept is what it puts back, and only that is
/// anyone else's to change.
fn under_watch(in_force: &mut Caps, kept: &mut Option<Caps>, new: Caps) {
    *kept.as_mut().unwrap_or(in_force) = new;
}

/// The limits of the running WSL as they are without the game watch.
fn base_caps(st: &AppState) -> Result<Caps, String> {
    let _guard = live_lock();
    if let Some(kept) = st.game.lock().unwrap().live_saved {
        return Ok(kept);
    }
    live_state(st).map(|s| (s.cpu_cap, s.cap_gb)).ok_or_else(|| "WSL did not answer.".into())
}

fn set_base_caps(st: &AppState, new: Caps) -> Result<(), String> {
    let _guard = live_lock();
    let mut in_force = (None, None);
    {
        let mut g = st.game.lock().unwrap();
        let watched = g.live_saved.is_some();
        under_watch(&mut in_force, &mut g.live_saved, new);
        if watched {
            return Ok(());
        }
    }
    if apply_live(&running_distros(st), in_force.0, in_force.1) {
        Ok(())
    } else {
        Err("part of it could not be applied to the running WSL.".into())
    }
}

/// What a profile comes to on the running WSL.
fn profile_caps(st: &AppState, name: &str) -> Option<Caps> {
    let p = st.settings.lock().unwrap().presets.iter().find(|p| p.name == name).cloned()?;
    let _guard = live_lock();
    let vm = live_state(st)?;
    Some(live::clamp(p.memory_gb, p.processors, &vm))
}

/// Caps are set inside each running distro. False when none is known to run: nothing was set.
fn apply_live(distros: &[String], cpus: Option<u32>, cap: Option<u32>) -> bool {
    let script = live::apply_script(cpus, cap);
    !distros.is_empty() && distros.iter().fold(true, |ok, d| wsl_root(d, &script, CHANGE_WSL).is_ok() && ok)
}

/// Lowers the running WSL for a while. Returns what was in force before, to put back later.
fn temp_live(st: &AppState, distros: &[String], cpus: Option<u32>, memory_gb: Option<u32>) -> Option<(Option<u32>, Option<u32>)> {
    let vm = live_state(st)?;
    let (c, cap) = live::clamp(memory_gb.unwrap_or(vm.vm_mem_gb), cpus.unwrap_or(vm.vm_cpus), &vm);
    // A choice that names only one of the two leaves the other as it is.
    let c = if cpus.is_some() { c } else { vm.cpu_cap };
    let cap = if memory_gb.is_some() { cap } else { vm.cap_gb };
    apply_live(distros, c, cap).then_some((vm.cpu_cap, vm.cap_gb))
}

fn game_watch(app: &AppHandle, st: &AppState, now: Option<Rule>, cfg: &game::GameConfig, wsl_running: bool, wsl_mem: u64, enabled: bool) {
    let was = st.game.lock().unwrap().running.clone();
    match (was, now) {
        (None, Some(rule)) => {
            let game = rule.process.clone();
            st.game.lock().unwrap().running = Some(game.clone());
            let dry = game::dry_run();
            if enabled && rule.action == "mode" {
                game::log(&data_dir(), &format!("rule {game}: mode {:?}{}", rule.profile, if dry { " (dry run)" } else { "" }));
                if !dry {
                    let app = app.clone();
                    std::thread::spawn(move || modes::game_started(&app, &game, &rule.profile));
                }
            } else if enabled && wsl_running && rule.action == "live" {
                let preset = st.settings.lock().unwrap().presets.iter().find(|p| p.name == rule.profile).cloned();
                game::log(&data_dir(), &format!("rule {game}: apply profile {:?} live{}", rule.profile, if dry { " (dry run)" } else { "" }));
                if let Some(p) = preset {
                    if dry {
                        st.game.lock().unwrap().live_saved = Some((None, None));
                    } else {
                        let (app, distros) = (app.clone(), running_distros(st));
                        std::thread::spawn(move || {
                            let _guard = live_lock();
                            if let Some(st) = app.try_state::<AppState>() {
                                let saved = temp_live(&st, &distros, Some(p.processors), Some(p.memory_gb));
                                st.game.lock().unwrap().live_saved = saved;
                            }
                        });
                    }
                }
            } else if enabled && wsl_running && rule.action == "shutdown" {
                game::log(&data_dir(), &format!("rule {game}: shut WSL down{}", if dry { " (dry run)" } else { "" }));
                if !dry {
                    let hooks = st.settings.lock().unwrap().run_hooks;
                    mark_busy(app, 12);
                    std::thread::spawn(move || { let _ = shutdown_blocking(hooks); });
                }
            } else if enabled && cfg.prompt && wsl_running && rule.action == "ask" && !modes::has_wsl(app) {
                let limit = raw_limits().0.unwrap_or_else(|| "the default".into());
                show_game_popup(app, GameNote { kind: "ask".into(), game, used_gb: wsl_mem as f64 / 1_073_741_824.0, limit, low_gb: cfg.low_gb, wsl_running });
            }
        }
        (Some(game), None) => {
            let (saved, live_saved) = {
                let mut g = st.game.lock().unwrap();
                g.running = None;
                (g.saved.take(), g.live_saved.take())
            };
            {
                let (app, game) = (app.clone(), game.clone());
                std::thread::spawn(move || modes::game_closed(&app, &game));
            }
            if let Some((cpus, cap)) = live_saved {
                let dry = game::dry_run();
                game::log(&data_dir(), &format!("{game} closed, running WSL put back{}", if dry { " (dry run)" } else { "" }));
                if !dry && wsl_running {
                    let distros = running_distros(st);
                    std::thread::spawn(move || {
                        let _guard = live_lock();
                        apply_live(&distros, cpus, cap);
                    });
                }
            }
            // An unanswered question no longer applies once the game has gone.
            if st.game.lock().unwrap().note.as_ref().map(|n| n.kind == "ask").unwrap_or(false) {
                st.game.lock().unwrap().note = None;
                *st.popup_mode.lock().unwrap() = "menu".into();
                if let Some(w) = app.get_webview_window("popup") {
                    let _ = w.hide();
                }
            }
            if let Some((mem, cpus)) = saved {
                let dry = game::dry_run();
                if !dry {
                    let _ = wsl::write_changes(&[("wsl2".into(), "memory".into(), mem.clone()), ("wsl2".into(), "processors".into(), cpus)]);
                    if st.settings.lock().unwrap().run_hooks {
                        run_after_restore(&legacy_hooks().1);
                    }
                }
                game::log(&data_dir(), &format!("game {game} closed, limit restored{}", if dry { " (dry run)" } else { "" }));
                let limit = mem.unwrap_or_else(|| "the default".into());
                show_game_popup(app, GameNote { kind: "restored".into(), game, used_gb: 0.0, limit, low_gb: cfg.low_gb, wsl_running });
            }
        }
        _ => {}
    }
}

#[derive(Serialize)]
struct ConfigEntry {
    section: String,
    key: String,
    value: String,
}

#[tauri::command]
fn read_wslconfig() -> Vec<ConfigEntry> {
    wsl::parse_ini(&wsl::read_config_text()).into_iter().map(|(section, key, value)| ConfigEntry { section, key, value }).collect()
}

#[derive(Deserialize)]
struct ConfigChange {
    section: String,
    key: String,
    value: Option<String>,
}

#[tauri::command]
fn write_wslconfig(changes: Vec<ConfigChange>) -> Result<(), String> {
    for c in &changes {
        let bad = |s: &str| s.is_empty() || s.chars().any(|ch| ch == '\n' || ch == '\r' || ch == '[' || ch == ']' || ch == '=');
        if bad(&c.section) || bad(&c.key) || c.value.as_deref().map(|v| v.contains('\n') || v.contains('\r')).unwrap_or(false) {
            return Err(format!("not a valid setting: {}.{}", c.section, c.key));
        }
    }
    let list: Vec<_> = changes.into_iter().map(|c| (c.section, c.key, c.value.filter(|v| !v.trim().is_empty()))).collect();
    wsl::write_changes(&list)
}

fn known_distro(name: &str) -> Result<(), String> {
    if wsl::list_distros().iter().any(|d| d.name == name) {
        Ok(())
    } else {
        Err(format!("no distro called {name}"))
    }
}

#[tauri::command(async)]
fn distro_terminate(app: AppHandle, name: String) -> Result<(), String> {
    known_distro(&name)?;
    mark_busy(&app, 4);
    modes::before_stop();
    wsl::run(&["--terminate", &name])?;
    modes::stopped(Some(&name));
    Ok(())
}

#[tauri::command(async)]
fn distro_start(app: AppHandle, name: String) -> Result<(), String> {
    known_distro(&name)?;
    mark_busy(&app, 6);
    wsl::spawn(&["-d", &name, "-e", "true"])
}

#[tauri::command(async)]
fn distro_set_default(name: String) -> Result<(), String> {
    known_distro(&name)?;
    wsl::run(&["--set-default", &name]).map(|_| ())
}

// ---------- distro tools ----------

/// A long distro job (export, import, clone, move, resize). One runs at a time.
#[derive(Serialize, Clone, Debug, Default)]
pub struct DistroJob {
    /// What is being done, in a few words.
    what: String,
    /// "running", "done" or "failed".
    status: String,
    message: String,
}
static DISTRO_JOB: Mutex<Option<DistroJob>> = Mutex::new(None);

#[derive(Serialize, Clone, Debug)]
pub struct DistroDefaults {
    backup_dir: String,
    install_dir: String,
}

#[tauri::command]
fn distro_defaults() -> DistroDefaults {
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into());
    DistroDefaults {
        backup_dir: PathBuf::from(&home).join("WSL backups").to_string_lossy().into_owned(),
        install_dir: PathBuf::from(&home).join("WSL").to_string_lossy().into_owned(),
    }
}

#[tauri::command]
fn distro_job() -> Option<DistroJob> {
    DISTRO_JOB.lock().unwrap().clone()
}

/// Runs `work` in the background as the one distro job, telling the windows how it goes.
fn start_distro_job(app: &AppHandle, what: String, work: impl FnOnce() -> Result<String, String> + Send + 'static) -> Result<(), String> {
    {
        let mut job = DISTRO_JOB.lock().unwrap();
        if job.as_ref().is_some_and(|j| j.status == "running") {
            return Err("Another distro job is still running. Wait for it to finish.".into());
        }
        *job = Some(DistroJob { what: what.clone(), status: "running".into(), message: String::new() });
    }
    let _ = app.emit("distro-job", DISTRO_JOB.lock().unwrap().clone());
    let app = app.clone();
    std::thread::spawn(move || {
        let (status, message) = match work() {
            Ok(m) => ("done", m),
            Err(e) => ("failed", e),
        };
        *DISTRO_JOB.lock().unwrap() = Some(DistroJob { what, status: status.into(), message });
        mark_busy(&app, 2);
        let _ = app.emit("distro-job", DISTRO_JOB.lock().unwrap().clone());
    });
    Ok(())
}

fn new_distro_name(name: &str) -> Result<(), String> {
    if !wsl::valid_name(name) {
        return Err("A distro name can use letters, digits, dots, dashes and underscores.".into());
    }
    if wsl::list_distros().iter().any(|d| d.name.eq_ignore_ascii_case(name)) {
        return Err(format!("There is already a distro called {name}."));
    }
    Ok(())
}

fn checked_path(path: &str, what: &str) -> Result<(), String> {
    if wsl::valid_path(path) {
        Ok(())
    } else {
        Err(format!("{what} must be a full path on a drive, such as D:\\WSL\\name."))
    }
}

/// Makes the folder a new file will go in.
fn make_parent(file: &str) -> Result<(), String> {
    match PathBuf::from(file).parent() {
        Some(dir) => std::fs::create_dir_all(dir).map_err(|e| format!("could not make {}: {e}", dir.display())),
        None => Ok(()),
    }
}

/// WSL keeps every distro's disk open while its virtual machine runs, even a stopped distro's.
/// Work on the disk itself (move, resize) therefore needs all of WSL shut down. This shuts it
/// down, runs `op`, and starts again the distros that were running.
fn with_wsl_stopped(op: impl Fn() -> Result<String, String>) -> Result<String, String> {
    let running: Vec<String> = wsl::list_distros().into_iter().filter(|d| d.state == "Running").map(|d| d.name).collect();
    modes::before_stop();
    wsl::run(&["--shutdown"])?;
    modes::stopped(None);
    let mut result = op();
    // The disk can take a moment to be released after the shutdown returns.
    for _ in 0..5 {
        if result.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_secs(2));
        result = op();
    }
    for name in &running {
        let _ = wsl::spawn(&["-d", name, "-e", "true"]);
    }
    result
}

/// Saves a distro to a .tar archive (works while it runs) or a .vhdx copy of its disk.
#[tauri::command(async)]
fn distro_export(app: AppHandle, name: String, file: String) -> Result<(), String> {
    known_distro(&name)?;
    checked_path(&file, "The backup file")?;
    if wsl::backup_kind(&file).is_none() {
        return Err("The backup file must end in .tar or .vhdx.".into());
    }
    if PathBuf::from(&file).exists() {
        return Err("That file already exists. Choose another name.".into());
    }
    make_parent(&file)?;
    start_distro_job(&app, format!("Exporting {name}"), move || {
        let vhd = wsl::backup_kind(&file) == Some("vhd");
        wsl::run(&wsl::export_args(&name, &file)).map(|_| format!("{name} saved to {file}")).map_err(|e| {
            if vhd {
                format!("WSL keeps the disk open while it runs, so a .vhdx copy needs WSL shut down first. Use a name ending in .tar to back up while it runs. ({e})")
            } else {
                e
            }
        })
    })
}

/// Registers a new distro from a backup file, with its disk in `folder`.
#[tauri::command(async)]
fn distro_import(app: AppHandle, name: String, folder: String, file: String) -> Result<(), String> {
    new_distro_name(&name)?;
    checked_path(&folder, "The folder")?;
    checked_path(&file, "The backup file")?;
    if wsl::backup_kind(&file).is_none() || !PathBuf::from(&file).is_file() {
        return Err("Choose an existing .tar or .vhdx backup file.".into());
    }
    if PathBuf::from(&folder).join("ext4.vhdx").exists() {
        return Err("That folder already holds a distro disk. Choose another folder.".into());
    }
    std::fs::create_dir_all(&folder).map_err(|e| format!("could not make {folder}: {e}"))?;
    start_distro_job(&app, format!("Importing {name}"), move || {
        wsl::run(&wsl::import_args(&name, &folder, &file)).map(|_| format!("{name} is ready, stored in {folder}"))
    })
}

/// Copies a distro under a new name: an export to a temporary archive, then an import.
#[tauri::command(async)]
fn distro_clone(app: AppHandle, name: String, new_name: String, folder: String) -> Result<(), String> {
    known_distro(&name)?;
    new_distro_name(&new_name)?;
    checked_path(&folder, "The folder")?;
    if PathBuf::from(&folder).join("ext4.vhdx").exists() {
        return Err("That folder already holds a distro disk. Choose another folder.".into());
    }
    std::fs::create_dir_all(&folder).map_err(|e| format!("could not make {folder}: {e}"))?;
    start_distro_job(&app, format!("Cloning {name} to {new_name}"), move || {
        let temp = PathBuf::from(&folder).join("ace-rig-clone.tar").to_string_lossy().into_owned();
        let result = wsl::run(&wsl::export_args(&name, &temp)).and_then(|_| wsl::run(&wsl::import_args(&new_name, &folder, &temp)));
        let _ = std::fs::remove_file(&temp);
        result.map(|_| format!("{new_name} is a copy of {name}, stored in {folder}"))
    })
}

/// Moves a distro's disk to another folder. All of WSL is shut down for it.
#[tauri::command(async)]
fn distro_move(app: AppHandle, name: String, folder: String) -> Result<(), String> {
    known_distro(&name)?;
    checked_path(&folder, "The folder")?;
    std::fs::create_dir_all(&folder).map_err(|e| format!("could not make {folder}: {e}"))?;
    start_distro_job(&app, format!("Moving {name}"), move || {
        with_wsl_stopped(|| wsl::run(&["--manage", &name, "--move", &folder]).map(|_| format!("{name} now lives in {folder}")))
    })
}

/// Sets the largest size a distro's disk may grow to. All of WSL is shut down for it.
#[tauri::command(async)]
fn distro_resize(app: AppHandle, name: String, size_gb: u32) -> Result<(), String> {
    known_distro(&name)?;
    if !(1..=16384).contains(&size_gb) {
        return Err("Choose a size between 1 GB and 16384 GB.".into());
    }
    start_distro_job(&app, format!("Resizing {name}"), move || {
        let size = format!("{size_gb}GB");
        with_wsl_stopped(|| wsl::run(&["--manage", &name, "--resize", &size]).map(|_| format!("{name}'s disk may now grow to {size_gb} GB")))
    })
}

#[tauri::command(async)]
fn distro_shell(name: String) -> Result<(), String> {
    known_distro(&name)?;
    wsl::open_shell(&name)
}

// ---------- tray ----------

/// What each tray icon says when pointed at: the PC first, then WSL's share while it runs.
struct Tips {
    cpu: String,
    mem: String,
    rig: String,
}

fn tray_tips(s: &Snapshot) -> Tips {
    let gb = |b: u64| b as f64 / 1_073_741_824.0;
    let cpu = format!("Processor: {:.0}%", s.host_cpu * 100.0);
    let mem = format!("Memory: {:.1} of {:.0} GB", gb(s.host_mem_used), gb(s.host_mem_total));
    let wsl = match (s.wsl_installed, s.wsl_running) {
        (false, _) => String::new(),
        (true, false) => "\nWSL stopped".into(),
        (true, true) => format!("\nWSL running, {:.1} GB", gb(s.wsl_mem)),
    };
    let rig = format!("Ace Rig\n{cpu}\n{mem}{wsl}");
    if s.wsl_installed && s.wsl_running {
        Tips { cpu: format!("{cpu}, WSL {:.0}%", s.wsl_cpu * 100.0), mem: format!("{mem}, WSL {:.1} GB", gb(s.wsl_mem)), rig }
    } else {
        Tips { cpu, mem, rig }
    }
}

fn icon(rgba: Vec<u8>) -> Image<'static> {
    Image::new_owned(rgba, icons::SIZE as u32, icons::SIZE as u32)
}

/// The chosen built-in mark, optionally recoloured. A glyph.png in %LOCALAPPDATA%\AceRig or
/// beside the exe still wins over the built-in "spliced" mark.
///
/// Also says whether it is the app's own mark as it is, with no other mark or colour chosen.
fn load_glyph(name: &str, tint: &str) -> (Vec<u8>, bool) {
    let built_in: &[u8] = match name {
        "combined" => include_bytes!("../icons/glyph-combined.png"),
        "acemedia" => include_bytes!("../icons/glyph-acemedia.png"),
        "host" => include_bytes!("../icons/glyph-host.png"),
        _ => include_bytes!("../icons/glyph.png"),
    };
    let mut base = None;
    if name == "spliced" || name.is_empty() {
        let mut candidates = vec![data_dir().join("glyph.png")];
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("glyph.png"));
                candidates.push(dir.join("assets").join("glyph.png"));
            }
        }
        base = candidates.iter().find_map(|p| Image::from_path(p).ok()).map(|img| icons::fit(img.rgba(), img.width() as usize, img.height() as usize));
    }
    let plain = base.is_none() && (name == "spliced" || name.is_empty()) && icons::parse_hex(tint).is_none();
    let mut base = base.unwrap_or_else(|| match Image::from_bytes(built_in) {
        Ok(img) => icons::fit(img.rgba(), img.width() as usize, img.height() as usize),
        Err(_) => icons::standin(ACCENT),
    });
    if let Some(rgb) = icons::parse_hex(tint) {
        icons::tint(&mut base, rgb);
    }
    (base, plain)
}

/// The icon of the window and of its button on the taskbar. That is the app's own icon as long as
/// the mark is `plain`: it fills its room and has a thin line around it, so its light parts are
/// seen on a light taskbar too. Standing still it is larger than the taskbar shows it.
fn window_icon(glyph: &[u8], plain: bool, frame: u32, glitching: bool) -> Image<'static> {
    let own = |bytes: &'static [u8]| Image::from_bytes(bytes).ok().filter(|_| plain);
    match (glitching, own(include_bytes!("../icons/64x64.png")), own(include_bytes!("../icons/32x32.png"))) {
        (false, Some(still), _) => still,
        (true, _, Some(small)) => icon(icons::glyph(&icons::fit(small.rgba(), small.width() as usize, small.height() as usize), frame, true, true)),
        _ => icon(icons::glyph(glyph, frame, glitching, true)),
    }
}

/// A popup opened on purpose, not by a hover, stays until focus leaves it.
fn pin_popup() {
    HOVER_OPEN.store(false, Ordering::SeqCst);
    HOVER_GEN.fetch_add(1, Ordering::SeqCst);
}

/// Shows the tray menu docked by the taskbar. `focus` is false for a hover, which must not
/// take the keyboard from what the user is doing.
fn show_popup(app: &AppHandle, mode: &str, at: PhysicalPosition<f64>, focus: bool) {
    let Some(w) = app.get_webview_window("popup") else { return };
    if let Some(st) = app.try_state::<AppState>() {
        *st.popup_mode.lock().unwrap() = mode.to_string();
    }
    let _ = w.emit("popup-mode", mode.to_string());
    bar::dock_popup(app, at);
    let _ = w.show();
    if focus {
        let _ = w.set_focus();
    }
}

/// Stands in for a click on the tray: the bottom right corner of the primary monitor, which is
/// inside a bottom or right taskbar.
fn tray_corner(app: &AppHandle) -> PhysicalPosition<f64> {
    app.get_webview_window("popup")
        .and_then(|w| w.primary_monitor().ok().flatten())
        .map(|m| PhysicalPosition::new((m.position().x + m.size().width as i32 - 6) as f64, (m.position().y + m.size().height as i32 - 6) as f64))
        .unwrap_or(PhysicalPosition::new(600.0, 700.0))
}

fn build_tray(app: &AppHandle, id: &'static str, tip: &str, rgba: Vec<u8>) -> tauri::Result<()> {
    TrayIconBuilder::with_id(id)
        .icon(icon(rgba))
        .tooltip(tip)
        .on_tray_icon_event(move |tray, event| {
            let mode = match id {
                "cpu" => "cpu",
                "mem" => "mem",
                _ => "menu",
            };
            match event {
                TrayIconEvent::Click { button_state: MouseButtonState::Up, position, .. } => {
                    pin_popup();
                    show_popup(tray.app_handle(), mode, position, true);
                }
                TrayIconEvent::Enter { position, .. } => {
                    *HOVER_ICON.lock().unwrap() = id;
                    hover_enter(tray.app_handle(), mode, position);
                }
                // Leaving before the menu opens cancels it.
                TrayIconEvent::Leave { .. } if !HOVER_OPEN.load(Ordering::SeqCst) => {
                    HOVER_GEN.fetch_add(1, Ordering::SeqCst);
                }
                _ => {}
            }
        })
        .build(app)?;
    Ok(())
}

// ---------- sampler ----------

/// Notes in the log when the thread that runs the windows stops answering, and for how long.
/// Windows closes an app in that state, and its own report does not say when it began.
fn watch_main_thread(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(5));
        let (send, answer) = std::sync::mpsc::channel();
        let asked = Instant::now();
        if app.run_on_main_thread(move || {
            let _ = send.send(());
        }).is_err() {
            return;
        }
        if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = answer.recv_timeout(Duration::from_secs(4)) {
            game::log(&data_dir(), "windows: not answering for 4 s");
            if answer.recv().is_ok() {
                game::log(&data_dir(), &format!("windows: answering again after {} s", asked.elapsed().as_secs()));
            }
        }
    });
}

fn sampler(app: AppHandle) {
    let mut glyph_key = (String::new(), String::from("?"));
    let (mut glyph_base, mut plain) = (Vec::new(), false);
    let mut sys = System::new();
    let mut nets = Networks::new_with_refreshed_list();
    let mut disks = Disks::new_with_refreshed_list();
    sys.refresh_cpu_usage();
    let mut cpu_hist: VecDeque<(f32, f32)> = VecDeque::with_capacity(HISTORY);
    let mut mem_hist: VecDeque<(f32, f32)> = VecDeque::with_capacity(HISTORY);
    let mut distros: Vec<wsl::Distro> = Vec::new();
    let mut last_sample = Instant::now() - Duration::from_secs(60);
    let mut last_distros = Instant::now() - Duration::from_secs(60);
    let mut last_disks = Instant::now();
    let mut was_running: Option<bool> = None;
    let mut state_changed_at = Instant::now() - Duration::from_secs(60);
    let mut last_tip = String::new();
    let mut frame: u32 = 0;
    let mut last_glyph: (bool, bool, u32) = (false, false, u32::MAX);
    let mut active = false;
    // The mark glitches in short bursts: now and then while WSL runs, more often while it is busy.
    let mut glitch_until = Instant::now();
    let mut next_glitch = Instant::now() + Duration::from_secs(20);
    let mut running = false;
    let mut wsl_installed = wsl::installed();
    let mut vm_cpu: Option<perf::VmCpu> = None;
    let gpu = perf::Gpu::new();

    loop {
        std::thread::sleep(Duration::from_millis(140));
        let Some(st) = app.try_state::<AppState>() else { continue };
        let settings = st.settings.lock().unwrap().clone();

        if last_sample.elapsed() >= Duration::from_millis(settings.sample_ms) {
            let secs = last_sample.elapsed().as_secs_f64().min(30.0).max(0.2);
            last_sample = Instant::now();
            bar::check_edge(&app);
            sys.refresh_cpu_usage();
            sys.refresh_memory();
            sys.refresh_processes(ProcessesToUpdate::All, true);
            nets.refresh(true);
            if last_disks.elapsed() > Duration::from_secs(30) {
                disks.refresh(true);
                last_disks = Instant::now();
            }
            let cores = sys.cpus().len().max(1) as f32;
            let mut wsl_cpu = 0.0f32;
            let mut wsl_mem = 0u64;
            running = false;
            for p in sys.processes().values() {
                let name = p.name().to_string_lossy().to_lowercase();
                if name.starts_with("vmmem") {
                    running = true;
                    wsl_cpu += p.cpu_usage();
                    wsl_mem += p.memory();
                }
            }
            modes::check(&app, running);
            let game_cfg = game::config();
            let rules = effective_rules(&settings);
            let names: Vec<String> = rules.iter().map(|r| r.process.clone()).collect();
            let rule_now = game::find(sys.processes().values().filter_map(|p| p.name().to_str()), &names).and_then(|g| rules.iter().find(|r| r.process == g).cloned());
            if game::set_running(rule_now.as_ref().map(|r| r.process.clone())) {
                // The dashboard asks about a mode and shows the game's own view.
                let _ = app.emit("game", game::running());
            }
            game_watch(&app, &st, rule_now, &game_cfg, running, wsl_mem, settings.game_watch);
            // The VM is a protected process: its CPU time comes from performance counters.
            if running {
                if vm_cpu.is_none() {
                    vm_cpu = perf::VmCpu::new();
                }
                match vm_cpu.as_ref().and_then(|c| c.sample()) {
                    Some(v) => wsl_cpu = v,
                    None => vm_cpu = None,
                }
            } else {
                vm_cpu = None;
            }
            let (mut hrx, mut htx, mut wrx, mut wtx) = (0u64, 0u64, 0u64, 0u64);
            for (name, data) in &nets {
                let lower = name.to_lowercase();
                if lower.contains("wsl") {
                    wrx += data.received();
                    wtx += data.transmitted();
                } else if !lower.contains("loopback") {
                    hrx += data.received();
                    htx += data.transmitted();
                }
            }
            let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_lowercase();
            let (mut dt, mut du) = (0u64, 0u64);
            for d in disks.list() {
                if d.mount_point().to_string_lossy().to_lowercase().starts_with(&sys_drive) {
                    dt = d.total_space();
                    du = d.total_space().saturating_sub(d.available_space());
                }
            }
            if last_distros.elapsed() > Duration::from_secs(5) || was_running != Some(running) {
                wsl_installed = running || wsl::installed();
                distros = if wsl_installed { wsl::list_distros() } else { Vec::new() };
                last_distros = Instant::now();
            }
            let cfg = wsl::read_config_text();
            if was_running != Some(running) {
                if was_running.is_some() {
                    state_changed_at = Instant::now();
                    *st.applied_cfg.lock().unwrap() = if running { Some(cfg.clone()) } else { None };
                }
                was_running = Some(running);
            }
            let pending = running && st.applied_cfg.lock().unwrap().as_ref().map(|a| *a != cfg).unwrap_or(false);
            let (limit_mem_gb, limit_cpus) = wsl::limits(&cfg);
            let host_cpu = (sys.global_cpu_usage() / 100.0).clamp(0.0, 1.0);
            let wsl_cpu = (wsl_cpu / cores / 100.0).clamp(0.0, 1.0);
            let busy = *st.busy_until.lock().unwrap() > Instant::now();
            active = busy || state_changed_at.elapsed() < Duration::from_secs(4) || (running && wsl_cpu * 100.0 >= settings.glitch_cpu_percent);
            let now = Instant::now();
            let changed = busy || state_changed_at.elapsed() < Duration::from_secs(2);
            let glitch_fire = settings.glitch && (changed || (running && now >= next_glitch));
            if glitch_fire {
                glitch_until = now + Duration::from_millis(1100);
                next_glitch = now + Duration::from_secs(if active { 14 } else { 70 });
            }

            let total = sys.total_memory().max(1);
            if cpu_hist.len() == HISTORY {
                cpu_hist.pop_front();
                mem_hist.pop_front();
            }
            // The charts pick out WSL's share in the accent colour. Without WSL the whole PC takes it.
            let host_mem = sys.used_memory() as f32 / total as f32;
            cpu_hist.push_back((host_cpu, if wsl_installed { wsl_cpu } else { host_cpu }));
            mem_hist.push_back((host_mem, if wsl_installed { wsl_mem as f32 / total as f32 } else { host_mem }));

            let gpu_now = gpu.as_ref().and_then(|g| g.sample());
            // Asking the driver costs a little each time, so only for someone who looks.
            let card = if dash::up() { gpu::sample().into_iter().map(|(_, m)| m).find(|m| m.temp_c.is_some()) } else { None };
            let snap = Snapshot {
                cores: cores as u32,
                wsl_installed,
                host_cpu,
                host_mem_total: sys.total_memory(),
                host_mem_used: sys.used_memory(),
                host_disk_total: dt,
                host_disk_used: du,
                host_net_rx: hrx as f64 / secs,
                host_net_tx: htx as f64 / secs,
                wsl_running: running,
                wsl_can_pause: pause::OFFERED,
                wsl_cpu,
                wsl_mem,
                wsl_disk: distros.iter().map(|d| d.disk_bytes).sum(),
                wsl_net_rx: wrx as f64 / secs,
                wsl_net_tx: wtx as f64 / secs,
                gpu_seen: gpu_now.is_some(),
                gpu_load: gpu_now.map(|g| g.0).unwrap_or(0.0),
                gpu_mem: gpu_now.map(|g| g.1).unwrap_or(0),
                gpu_temp_c: card.as_ref().and_then(|m| m.temp_c),
                gpu_fan_rpm: card.as_ref().and_then(|m| m.fan_rpm),
                gpu_power_w: card.as_ref().and_then(|m| m.power_w),
                gpu_fps: card.as_ref().and_then(|m| m.fps),
                limit_mem_gb,
                limit_cpus,
                config_pending: pending,
                active,
                glitch: glitch_fire,
                distros: distros.clone(),
            };
            *st.snap.lock().unwrap() = snap.clone();
            let _ = app.emit("snapshot", &snap);

            let tips = tray_tips(&snap);
            // Each tray change waits for Explorer, on the thread that runs the windows. So hidden
            // icons and unchanged tips are skipped, and all of it while the taskbar is busy.
            let ready = taskbar::answers();
            let accent = colours::own_accent(&settings.accent).unwrap_or(ACCENT);
            if let Some(t) = app.tray_by_id("cpu").filter(|_| ready && settings.show_cpu_icon) {
                let v: Vec<_> = cpu_hist.iter().copied().collect();
                let _ = t.set_icon(Some(icon(icons::chart(&v, accent))));
                let _ = t.set_tooltip(Some(tips.cpu));
            }
            if let Some(t) = app.tray_by_id("mem").filter(|_| ready && settings.show_mem_icon) {
                let v: Vec<_> = mem_hist.iter().copied().collect();
                let _ = t.set_icon(Some(icon(icons::chart(&v, accent))));
                let _ = t.set_tooltip(Some(tips.mem));
            }
            if let Some(t) = app.tray_by_id("rig") {
                if ready && tips.rig != last_tip {
                    let _ = t.set_tooltip(Some(&tips.rig));
                    last_tip = tips.rig;
                }
            }
        }

        if glyph_key.0 != settings.tray_icon || glyph_key.1 != settings.tray_tint {
            glyph_key = (settings.tray_icon.clone(), settings.tray_tint.clone());
            (glyph_base, plain) = load_glyph(&glyph_key.0, &glyph_key.1);
            last_glyph = (false, false, u32::MAX);
        }
        let glitching = settings.glitch && Instant::now() < glitch_until;
        if glitching {
            frame = frame.wrapping_add(1);
        }
        // The mark dims while WSL is stopped. Without WSL there is nothing to be stopped.
        let lit = running || !wsl_installed;
        let want = (lit, glitching, if glitching { frame } else { 0 });
        if want != last_glyph && taskbar::answers() {
            last_glyph = want;
            if let Some(t) = app.tray_by_id("rig") {
                let _ = t.set_icon(Some(icon(icons::glyph(&glyph_base, frame, glitching, lit))));
            }
            // The taskbar and window icon carry the same mark, glitching with it.
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_icon(window_icon(&glyph_base, plain, frame, glitching));
            }
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if debug_link::ran_as_bridge() || taskbar::ran_as_guard() || windows_tools::ran_as_guard() {
        return;
    }
    let settings = load_settings();
    let (show_cpu, show_mem) = (settings.show_cpu_icon, settings.show_mem_icon);
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app.clone(), None);
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState {
            snap: Mutex::new(Snapshot { wsl_installed: wsl::installed(), ..Snapshot::default() }),
            settings: Mutex::new(settings),
            popup_mode: Mutex::new("menu".into()),
            busy_until: Mutex::new(Instant::now()),
            applied_cfg: Mutex::new(None),
            game: Mutex::new(Game::default()),
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            get_settings,
            save_settings,
            popup_mode,
            distro_defaults,
            distro_job,
            distro_export,
            distro_import,
            distro_clone,
            distro_move,
            distro_resize,
            get_switches,
            set_switch,
            open_settings,
            taskbar_look,
            hide_popup,
            show_main,
            close_main,
            quit,
            wsl_start,
            wsl_shutdown,
            wsl_restart,
            set_limits,
            set_limits_live,
            get_live,
            read_wslconfig,
            write_wslconfig,
            distro_terminate,
            distro_start,
            distro_set_default,
            distro_shell,
            get_specs,
            get_power_plans,
            set_power_plan,
            quick::quick_state,
            quick::quick_power_mode,
            quick::quick_power_plan,
            quick::quick_mode,
            quick::game_now,
            quick::game_mode,
            quick::quick_mode_edit,
            quick::quick_pause,
            quick::quick_mute,
            quick::quick_lock,
            quick::panel_look,
            monitors::monitors_state,
            monitors::monitors_set,
            get_game_note,
            game_choice,
            update::update_check,
            update::update_install,
            wallpaper_get,
            wallpaper_paused,
            wallpaper_screens,
            wallpaper_panel,
            space_get,
            space_set,
            space_try, space_guide,
            dash::dash_state,
            dash::dash_set,
            dash::dash_pages,
            dash::dash_layout,
            remote::remote_state,
            media::media_state,
            media::media_press,
            lyrics::lyrics_state,
            lyrics::lyrics_online_set,
            lyrics::lyrics_for,
            lyrics::lyrics_forget,
            dashweather::dash_weather,
            dashweather::dash_towns,
            deck::deck_state,
            deck::deck_set,
            deck::deck_press,
            deck::deck_write,
            obs::obs_state,
            obs::obs_open,
            notes::notes_state,
            notes::notes_set,
            notes::notes_tick,
            notes::notes_write,
            assist::assist_state,
            assist::assist_set,
            assist::assist_open,
            assist::assist_ask,
            chat::chat_state,
            chat::chat_read,
            chat::chat_found,
            chat::chat_say,
            chat::chat_stop,
            chat::chat_forget,
            term::term_attach,
            term::term_write,
            term::term_size,
            term::term_close,
            dash::dash_keyboard,
            dash::dash_look,
            dash::dash_look_set,
            dash::dash_picture,
            dash::dash_themes,
            dash::dash_theme_set,
            dash::dash_timer_done,
            sound::sound_state,
            sound::sound_set,
            mic_mix::mic_mix_devices,
            mic_mix::mic_mix_settings,
            mic_mix::mic_mix_change,
            mic_mix::mic_mix_state,
            mic_mix::mic_mix_start,
            mic_mix::mic_mix_stop,
            mic_mix::mic_mix_watch,
            remote::remote_set,
            bar::taskbar_state,
            bar::taskbar_change,
            bar::taskbar_reset,
            bar::taskbar_sign_out,
            bar::open_task_manager,
            dock::dock_state,
            dock::dock_on,
            dock::dock_keep,
            dock::dock_escape,
            dock::dock_choose_picture,
            dock::dock_choose_folder,
            dock::dock_reveal,
            dock::dock_find_town,
            dock::dock_weather,
            dock::dash_find_town,
            dock::dash_weather_set,
            dock::dock_link,
            dock::dock_pin_icon,
            dock::dock_strips,
            dock::dock_layout,
            dock::dock_pins,
            dock::dock_with_start,
            setup::setup_state,
            setup::setup_save,
            setup::setup_look,
            setup::setup_take,
            setup::setup_undo,
            talkfuse::talkfuse_state,
            talkfuse::talkfuse_sign_in,
            talkfuse::talkfuse_cancel,
            talkfuse::talkfuse_check,
            talkfuse::talkfuse_sign_out,
            dock::dock_export,
            dock::dock_import,
            notify::notify_state,
            notify::notify_change,
            notify::notify_test,
            gpu::gpu_state,
            gpu::gpu_set,
            gpu::gpu_keep,
            gpu::gpu_undo,
            gpu::gpu_reset,
            startup::startup_list,
            startup::startup_set,
            tweaks::tweaks_board,
            tweaks::tweaks_set,
            tweaks::tweaks_undo,
            tweaks::tweaks_changed,
            windows_tools::tools_board,
            windows_tools::tools_set,
            windows_tools::tools_run,
            style::style_state,
            style::style_set,
            style::style_choose,
            style::style_part,
            style::style_save,
            style::style_rename,
            style::style_delete,
            style::style_reset,
            style::style_import,
            style::style_export,
            style::style_skip,
            style::style_programs,
            dictate::dictate_state,
            dictate::dictate_set,
            dictate::dictate_programs,
            style::style_buttons,
            colours::colours_kept,
            colours::colours_save,
            colours::colours_used,
            colours::colour_pick,
            colours::colour_accent,
            colours::colour_app,
            colours::colours_windows,
            colours::colours_windows_set,
            colours::colours_windows_undo,
            colours::colours_windows_undo_all,
            colours::colours_windows_go_on
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            let blank = icons::chart(&[], ACCENT);
            // The dock knows the charts by these names: `dock::pieces::CHART_TIPS`.
            build_tray(&handle, "mem", "Memory", blank.clone())?;
            build_tray(&handle, "cpu", "Processor", blank)?;
            build_tray(&handle, "rig", "Ace Rig", icons::glyph(&load_glyph("spliced", "").0, 0, false, false))?;
            if let Some(t) = handle.tray_by_id("cpu") {
                let _ = t.set_visible(show_cpu);
            }
            if let Some(t) = handle.tray_by_id("mem") {
                let _ = t.set_visible(show_mem);
            }
            // `--popup cpu|mem|menu` opens a tray popup at start, for checking them without a mouse.
            let args: Vec<String> = std::env::args().collect();
            if let Some(mode) = args.iter().position(|a| a == "--popup").and_then(|i| args.get(i + 1)).cloned() {
                let h = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(5));
                    // Stand in for a click on the tray: the bottom right corner of the
                    // primary monitor, which is inside a bottom or right taskbar.
                    show_popup(&h, &mode, tray_corner(&h), true);
                });
            }
            // `--show --tab distros` opens the window on a given tab.
            if let Some(tab) = args.iter().position(|a| a == "--tab").and_then(|i| args.get(i + 1)).cloned() {
                let h = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(3));
                    show_main(h, Some(tab));
                });
            }
            bar::start(&handle);
            dock::start(&handle);
            notify::start(&handle);
            // Puts back a power or fan change that was on trial when Ace Rig last ended.
            gpu::start();
            windows_tools::start(&handle);
            dictate::start(&handle);
            // On its own: with many windows open it need not hold up the start.
            std::thread::spawn(style::start);
            // Puts back a gaming mode that was on when Ace Rig last ended.
            // Before the modes: one that is put back may have changed a screen.
            monitors::start(&handle);
            modes::start(&handle);
            wallpaper_watch(handle.clone());
            // The saved wallpaper comes back a moment after start. `--wallpaper grid` or
            // `--wallpaper D:\clip.mp4` shows one without saving it, for testing.
            {
                let h = handle.clone();
                let test = args.iter().position(|a| a == "--wallpaper").and_then(|i| args.get(i + 1)).cloned();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(4));
                    if let Some(t) = test {
                        let video = wallpaper::playable(&t);
                        let saved = h.state::<AppState>().settings.lock().unwrap().wallpaper.clone();
                        h.state::<AppState>().settings.lock().unwrap().wallpaper = wallpaper::Wallpaper {
                            kind: if video { "video" } else { "scene" }.into(),
                            scene: if video { String::new() } else { t.clone() },
                            video: if video { t } else { String::new() },
                            ..saved
                        };
                    }
                    if let Err(e) = wallpaper_sync(&h) {
                        game::log(&data_dir(), &format!("wallpaper: {e}"));
                    }
                });
            }
            // `--backdrop grid` shows a background scene without saving it, for screenshots.
            if let Some(scene) = args.iter().position(|a| a == "--backdrop").and_then(|i| args.get(i + 1)).cloned() {
                let h = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(5));
                    let _ = h.emit("backdrop", scene);
                });
            }
            dash::start(&handle);
            remote::start(&handle);
            media::start(&handle);
            sound::start(&handle);
            mic_mix::start(&handle);
            debug_link::start(&handle);
            watch_main_thread(handle.clone());
            std::thread::spawn(move || sampler(handle));
            if std::env::args().any(|a| a == "--show") {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::Focused(false) if window.label() == "popup" && !std::env::args().any(|a| a == "--pin-popup") && !game_popup_open(window.app_handle()) => {
                HOVER_OPEN.store(false, Ordering::SeqCst);
                let _ = window.hide();
            }
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                let _ = window.hide();
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("error while running Ace Rig")
        .run(|app, event| {
            // Never leave the taskbar changed or hidden behind us.
            if let tauri::RunEvent::Exit = event {
                debug_link::stop();
                mic_mix::stop();
                dock::stop();
                notify::stop();
                bar::stop();
                gpu::stop();
                dictate::stop();
                windows_tools::stop();
                modes::stop(app);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_has_the_apps_own_icon_unless_another_mark_is_chosen() {
        let glyph = vec![9u8; icons::SIZE * icons::SIZE * 4];
        let still = window_icon(&glyph, true, 0, false);
        assert_eq!((still.width(), still.height()), (64, 64));
        assert_eq!(still.rgba(), Image::from_bytes(include_bytes!("../icons/64x64.png")).unwrap().rgba());
        let shaken = window_icon(&glyph, true, 3, true);
        assert_eq!(shaken.width(), icons::SIZE as u32);
        assert_ne!(shaken.rgba(), window_icon(&glyph, false, 3, true).rgba());
        assert_eq!(window_icon(&glyph, false, 0, false).rgba(), icons::glyph(&glyph, 0, false, true));
    }

    /// `colour_app` and `colour_accent` only tell a colour, and the other windows ask for it.
    #[test]
    fn styles_and_colours_are_for_the_main_window() {
        assert!(is_main("main").is_ok());
        for other in ["popup", "wallpaper", "", "main2"] {
            assert!(is_main(other).is_err());
        }
        let mut seen = 0;
        for text in [include_str!("style.rs"), include_str!("colours.rs")] {
            for command in text.split("#[tauri::command]").skip(1) {
                let name = command.split_once("fn ").unwrap().1.split('(').next().unwrap();
                if ["colour_app", "colour_accent"].contains(&name) {
                    continue;
                }
                let body = command.split_once(" {").unwrap().1.trim_start();
                assert!(body.starts_with("crate::only_main(&window)?;"), "{name}");
                seen += 1;
            }
        }
        assert!(seen >= 20, "{seen}");
    }

    #[test]
    fn asks_a_distro_that_runs_and_never_wakes_the_default_one() {
        let d = |name: &str, state: &str, is_default: bool| wsl::Distro { name: name.into(), state: state.into(), version: "2".into(), is_default, ..Default::default() };
        let ask = |all: &[wsl::Distro]| one_to_ask(all);
        assert_eq!(ask(&[d("a", "Stopped", true), d("docker-desktop", "Running", false), d("b", "Running", false)]).as_deref(), Some("b"));
        assert_eq!(ask(&[d("b", "Running", false), d("a", "Running", true)]).as_deref(), Some("a"));
        assert_eq!(ask(&[d("docker-desktop", "Running", false)]).as_deref(), Some("docker-desktop"));
        assert_eq!(ask(&[d("a", "Stopped", true)]), None);
        assert!(!apply_live(&[], Some(4), None), "nothing was running, so nothing was set");
    }

    #[test]
    fn commands_in_wsl_have_a_time_limit() {
        let lib = include_str!("lib.rs");
        let body = lib.split_once("fn wsl_root(").unwrap().1;
        assert!(body[..body.find("\n}").unwrap()].contains("wsl::run_within("));
    }

    #[test]
    fn tray_tips_put_the_pc_first() {
        let gb = 1_073_741_824u64;
        let mut s = Snapshot { host_cpu: 0.21, host_mem_total: 32 * gb, host_mem_used: 12 * gb, wsl_cpu: 0.04, wsl_mem: 3 * gb, ..Snapshot::default() };
        let t = tray_tips(&s);
        assert_eq!((t.cpu.as_str(), t.mem.as_str()), ("Processor: 21%", "Memory: 12.0 of 32 GB"));
        assert!(!t.rig.contains("WSL"), "nothing about WSL where it is not installed");
        s.wsl_installed = true;
        assert!(tray_tips(&s).rig.ends_with("WSL stopped"));
        s.wsl_running = true;
        let t = tray_tips(&s);
        assert_eq!(t.cpu, "Processor: 21%, WSL 4%");
        assert_eq!(t.rig, "Ace Rig\nProcessor: 21%\nMemory: 12.0 of 32 GB\nWSL running, 3.0 GB");
        assert!(t.rig.len() < 128, "Windows cuts a longer tip off");
    }

    #[test]
    fn settings_from_before_the_redesign_still_load() {
        let s: Settings = serde_json::from_str(r#"{"theme":"dark","glitch":false,"run_hooks":false,"confirm_shutdown":false,"rules":[{"process":"vodka","action":"live","profile":"Gaming","enabled":true}],"presets":[{"name":"Gaming","memory_gb":8,"processors":4}]}"#).unwrap();
        assert!(!s.glitch && !s.run_hooks && !s.confirm_shutdown && s.hover_open && s.click_sounds);
        assert_eq!((s.rules[0].action.as_str(), s.presets[0].memory_gb), ("live", 8));
    }

    #[test]
    fn corners_are_round_in_settings_from_before_there_was_a_choice() {
        let old: Settings = serde_json::from_str(r#"{"theme":"dark","backdrop":"grid"}"#).unwrap();
        assert_eq!((old.corners.as_str(), Settings::default().corners.as_str()), ("round", "round"));
        let new: Settings = serde_json::from_str(r#"{"corners":"squircle"}"#).unwrap();
        assert_eq!(new.corners, "squircle");
        assert_eq!(serde_json::to_value(&new).unwrap()["corners"], "squircle");
    }

    #[test]
    fn taskbar_shades() {
        assert_eq!(palette_shade(&[0x9a, 0x12, 0x0d], 0.8), "#7b0e0a");
        assert_eq!(palette_shade(&[0x9a, 0x12, 0x0d], 1.0), "#9a120d");
        assert_eq!(taskbar_accent(0xff0c00d0), "#810007");
    }
}
