//! The taskbar's settings: what the Taskbar page and the taskbar menu change, how it is saved,
//! and handing it to `taskbar` (position, hiding) and `hook` (size, alignment, look).

use crate::hook::{self, Align, HookConfig, HookEvent, HookStatus, Look, Shape};
use crate::taskbar::{self, BarInfo, Edge, HideOptions, Rect};
use crate::{data_dir, dock, game, panel, show_popup, store_settings, AppState};
use serde::{Deserialize, Deserializer, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Mutex, TryLockError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};

/// The saved choices. The defaults leave the taskbar as Windows has it. The position is not
/// here because Windows remembers that itself.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Bar {
    pub hide: bool,
    pub reveal_ms: u32,
    pub linger_ms: u32,
    /// How long the taskbar takes to slide in or out. 0 does it in one step.
    pub slide_ms: u32,
    /// The user wants the part inside Explorer on. Cleared when the crash guard trips.
    pub hook: bool,
    /// The user was told what that part does and said yes. Without it nothing is loaded.
    pub allowed: bool,
    /// Why the crash guard last turned it off, until the user turns it on again.
    pub trip: Option<String>,
    /// Where the taskbar was before Ace Rig first moved it.
    pub edge_before: Option<Edge>,
    /// Thickness down a side and along the top or bottom. A comfortable width down the side
    /// would be far too tall along the bottom, so each is remembered. 0 keeps Windows' own.
    pub size_side: u32,
    pub size_flat: u32,
    pub align: Align,
    pub look: Look,
    pub drag_resize: bool,
    pub context_menu: bool,
    /// Ace Rig's own dock is to stand in for it. It keeps Windows' own size from the start then:
    /// a size of ours given at sign-in, before the dock is up, would keep it from hiding until
    /// the next one. Not saved here.
    #[serde(skip)]
    pub tucked: bool,
}

impl Default for Bar {
    fn default() -> Self {
        let (hide, hook) = (HideOptions::default(), HookConfig::default());
        Bar {
            hide: false,
            reveal_ms: hide.reveal_ms,
            linger_ms: hide.linger_ms,
            slide_ms: hide.slide_ms,
            hook: false,
            allowed: false,
            trip: None,
            edge_before: None,
            size_side: hook.thickness,
            size_flat: hook.thickness,
            align: hook.align,
            look: hook.look,
            drag_resize: hook.drag_resize,
            context_menu: hook.context_menu,
            tucked: false,
        }
    }
}

/// Reads the saved choices. Anything unreadable gives the defaults here, rather than failing
/// the whole settings file and losing every other setting with it.
pub fn lenient<'de, D: Deserializer<'de>>(d: D) -> Result<Bar, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value::<Bar>(value).unwrap_or_default().clean())
}

fn within(v: i64, low: u32, high: u32) -> u32 {
    v.clamp(low as i64, high as i64) as u32
}

/// 0 keeps Windows' own size; anything else is a usable thickness.
fn thickness(v: i64) -> u32 {
    if v <= 0 {
        0
    } else {
        within(v, 32, 400)
    }
}

fn is_side(edge: Edge) -> bool {
    matches!(edge, Edge::Left | Edge::Right)
}

impl Bar {
    fn clean(mut self) -> Self {
        // Saved by a version that did not ask yet.
        self.hook &= self.allowed;
        self.reveal_ms = self.reveal_ms.min(2000);
        self.linger_ms = self.linger_ms.min(5000);
        self.slide_ms = self.slide_ms.min(600);
        self.size_side = thickness(self.size_side as i64);
        self.size_flat = thickness(self.size_flat as i64);
        self.look.gap = self.look.gap.min(40);
        self.look.radius = self.look.radius.min(40);
        self.look.magnify = self.look.magnify.clamp(100, 200);
        self.look.opacity = self.look.opacity.map(|o| o.min(100));
        self
    }

    fn size(&self, edge: Edge) -> u32 {
        if is_side(edge) {
            self.size_side
        } else {
            self.size_flat
        }
    }

    fn set_size(&mut self, edge: Edge, size: u32) {
        if is_side(edge) {
            self.size_side = size;
        } else {
            self.size_flat = size;
        }
    }

    /// It is not to be seen, by the user's choice or because of the dock.
    fn away(&self) -> bool {
        self.hide || self.tucked
    }

    /// How it looks, as it may leave this PC in a setup: sizes, alignment, shape and how fast it
    /// comes and goes. Not whether it hides, and nothing of the part inside Explorer: those are
    /// for each PC to say yes to.
    pub fn shared(&self) -> serde_json::Value {
        serde_json::json!({ "size_side": self.size_side, "size_flat": self.size_flat, "align": self.align, "look": self.look, "reveal_ms": self.reveal_ms, "linger_ms": self.linger_ms, "slide_ms": self.slide_ms })
    }

    /// Takes a look from elsewhere, value by value. It is saved whatever the taskbar does now,
    /// and `config` decides as ever what of it Explorer is given. False for what is not a look.
    pub fn take(&mut self, v: &serde_json::Value) -> bool {
        if !v.is_object() {
            return false;
        }
        let number = |v: &serde_json::Value, key: &str| v[key].as_f64().filter(|n| n.is_finite()).map(|n| n as i64);
        if let Some(n) = number(v, "size_side") {
            self.size_side = thickness(n);
        }
        if let Some(n) = number(v, "size_flat") {
            self.size_flat = thickness(n);
        }
        if let Ok(a) = serde_json::from_value::<Align>(v["align"].clone()) {
            self.align = a;
        }
        let look = &v["look"];
        if let Ok(s) = serde_json::from_value::<Shape>(look["shape"].clone()) {
            self.look.shape = s;
        }
        if let Some(n) = number(look, "gap") {
            self.look.gap = within(n, 0, 40);
        }
        if let Some(n) = number(look, "radius") {
            self.look.radius = within(n, 0, 40);
        }
        if let Some(n) = number(look, "magnify") {
            self.look.magnify = within(n, 100, 200);
        }
        // null is Windows' own background, which is not the same as nothing said.
        match look.get("opacity") {
            Some(serde_json::Value::Null) => self.look.opacity = None,
            Some(_) => {
                if let Some(n) = number(look, "opacity") {
                    self.look.opacity = Some(within(n, 0, 100));
                }
            }
            None => {}
        }
        if let Some(n) = number(v, "reveal_ms") {
            self.reveal_ms = within(n, 0, 2000);
        }
        if let Some(n) = number(v, "linger_ms") {
            self.linger_ms = within(n, 0, 5000);
        }
        if let Some(n) = number(v, "slide_ms") {
            self.slide_ms = within(n, 0, 600);
        }
        true
    }

    fn hide_options(&self) -> HideOptions {
        HideOptions { reveal_ms: self.reveal_ms, linger_ms: self.linger_ms, slide_ms: self.slide_ms }
    }

    /// What the part inside Explorer is asked for while the taskbar is on `edge`. This is the one
    /// place where hiding and a size or shape of ours exclude each other: Explorer brings a size
    /// it has once had back together with its strip, so a taskbar that hides never gets one. The
    /// saved size and look stay, for when hiding is turned off.
    pub fn config(&self, edge: Edge) -> HookConfig {
        if self.away() {
            return HookConfig { align: self.align, context_menu: self.context_menu, drag_resize: false, ..HookConfig::default() };
        }
        HookConfig { thickness: self.size(edge), align: self.align, look: self.look.clone(), drag_resize: self.drag_resize, context_menu: self.context_menu }
    }

    /// Applies a change from a window. Every number is brought into range.
    fn change(&mut self, c: &Change, edge: Edge) -> Result<(), String> {
        if self.tucked && c.shapes() {
            return Err(NOT_WITH_DOCK.into());
        }
        if self.hide && c.hide != Some(false) && c.shapes() {
            return Err(NOT_WHILE_HIDING.into());
        }
        if c.hook == Some(true) && !(self.allowed || c.allow) {
            return Err(NOT_ASKED.into());
        }
        self.allowed |= c.allow;
        if let Some(id) = &c.preset {
            let (size, align, look) = preset(id).ok_or_else(|| format!("unknown look: {id}"))?;
            // A dock is one on every edge, and Windows' own look too. A size already chosen for
            // the other way round stays for a dock.
            let other = if is_side(edge) { Edge::Bottom } else { Edge::Left };
            if id == "windows" || (id == "dock" && self.size(other) == 0) {
                self.set_size(other, size);
            }
            self.set_size(edge, size);
            self.align = align.unwrap_or(self.align);
            self.look = look;
        }
        if let Some(v) = c.hide {
            self.hide = v;
        }
        if let Some(v) = c.reveal_ms {
            self.reveal_ms = within(v, 0, 2000);
        }
        if let Some(v) = c.linger_ms {
            self.linger_ms = within(v, 0, 5000);
        }
        if let Some(v) = c.slide_ms {
            self.slide_ms = within(v, 0, 600);
        }
        if let Some(v) = c.thickness {
            self.set_size(edge, thickness(v));
        }
        if let Some(v) = c.align {
            self.align = v;
        }
        if let Some(v) = c.shape {
            self.look.shape = v;
        }
        if let Some(v) = c.gap {
            self.look.gap = within(v, 0, 40);
        }
        if let Some(v) = c.radius {
            self.look.radius = within(v, 0, 40);
        }
        if let Some(v) = c.magnify {
            self.look.magnify = within(v, 100, 200);
        }
        if let Some(v) = c.opacity {
            self.look.opacity = v.map(|o| within(o, 0, 100));
        }
        if let Some(v) = c.drag_resize {
            self.drag_resize = v;
        }
        if let Some(v) = c.context_menu {
            self.context_menu = v;
        }
        if let Some(v) = c.hook {
            self.hook = v;
            self.trip = None;
        }
        Ok(())
    }
}

const NOT_WHILE_HIDING: &str = "The taskbar cannot hide and have its own size or look at the same time: Windows Explorer would keep bringing it back. Turn off \"Hide the taskbar\" first.";
const NOT_ASKED: &str = "Turn on \"Change the taskbar from inside Explorer\" on the Taskbar page. It tells you first what that does.";
const NOT_WITH_DOCK: &str = "Ace Rig's own dock is on, so Windows' taskbar is tucked away. Turn the dock off on its page to change the taskbar's size or look.";

const DOCK_WAITS: &str = "Windows' own taskbar will make room for the dock the next time you sign in to Windows. Until then Windows Explorer would keep bringing it back.";

const HIDES_LATER: &str = "The taskbar will hide the next time you sign in to Windows. Until then Windows Explorer would keep bringing back the size the taskbar had before.";
const WORKS_LATER: &str = "Size, alignment and shape will work the next time you sign in to Windows. The part that Ace Rig loaded earlier is still in Windows Explorer, and keeps the taskbar at Windows' own size.";
const STILL_IN: &str = "This is off, but the part that Ace Rig loaded stays in Windows Explorer until you sign out. It only keeps the taskbar at Windows' own size.";
const SIZE_BACK: &str = "The taskbar is back at Windows' own size. If it does not look right, it will the next time you sign in to Windows.";

/// What is waiting for the next Explorer, if anything. `used` and `stays` as in `hook`.
fn waiting(bar: &Bar, edge: Edge, used: bool, stays: bool) -> Option<&'static str> {
    let c = bar.config(edge);
    match () {
        _ if bar.away() && used => Some(HIDES_LATER),
        _ if stays && bar.hook => Some(WORKS_LATER),
        _ if stays => Some(STILL_IN),
        _ if used && c.thickness == 0 && c.look.shape == Shape::Bar => Some(SIZE_BACK),
        _ => None,
    }
}

/// Nothing can be loaded into this Explorer any more, but into the next one.
fn waits() -> bool {
    hook::stays() || hook::outdated()
}

/// The ready-made looks: size, alignment and look together.
const PRESETS: [&str; 3] = ["windows", "dock", "slim"];

/// Size, alignment (None leaves it as it is) and look. The dock leaves icon growth and the
/// background alone until both have been seen to work on a real taskbar.
fn preset(id: &str) -> Option<(u32, Option<Align>, Look)> {
    match id {
        "windows" => Some((0, Some(Align::Windows), Look::default())),
        "dock" => Some((64, Some(Align::Center), Look { shape: Shape::Dock, gap: 8, radius: 18, ..Look::default() })),
        "slim" => Some((36, None, Look::default())),
        _ => None,
    }
}

/// The ready-made look that `config` is, if any.
fn preset_of(config: &HookConfig) -> Option<&'static str> {
    PRESETS.into_iter().find(|id| preset(id).is_some_and(|(size, align, look)| size == config.thickness && look == config.look && align.is_none_or(|a| a == config.align)))
}

/// A change from a window: only the named parts change.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Change {
    edge: Option<Edge>,
    hide: Option<bool>,
    reveal_ms: Option<i64>,
    linger_ms: Option<i64>,
    slide_ms: Option<i64>,
    hook: Option<bool>,
    /// The user has just said yes to what `hook` does.
    allow: bool,
    /// The user was told about the kill switch file and wants it gone.
    clear_off: bool,
    preset: Option<String>,
    thickness: Option<i64>,
    align: Option<Align>,
    shape: Option<Shape>,
    gap: Option<i64>,
    radius: Option<i64>,
    magnify: Option<i64>,
    /// null keeps Windows' own background, which is not the same as leaving it out.
    #[serde(deserialize_with = "given")]
    opacity: Option<Option<i64>>,
    drag_resize: Option<bool>,
    context_menu: Option<bool>,
}

impl Change {
    /// It is about the size or look, which only a taskbar that does not hide can have.
    fn shapes(&self) -> bool {
        self.preset.is_some() || self.shape.is_some() || self.opacity.is_some() || self.drag_resize.is_some() || [self.thickness, self.gap, self.radius, self.magnify].iter().any(Option::is_some)
    }
}

fn given<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<i64>>, D::Error> {
    Option::<i64>::deserialize(d).map(Some)
}

/// What the windows show.
#[derive(Serialize, Clone, Debug)]
pub struct BarState {
    edge: Edge,
    hide: bool,
    /// Ace Rig's own dock is there instead of it.
    dock: bool,
    reveal_ms: u32,
    linger_ms: u32,
    slide_ms: u32,
    /// The user asked for the part inside Explorer, whether or not it is running.
    wanted: bool,
    /// Whether the user has agreed to it.
    allowed: bool,
    /// The kill switch file, if there is one.
    off_file: Option<String>,
    status: HookStatus,
    /// Why it is not running although it was asked for.
    error: Option<String>,
    /// What takes effect only at the next sign-in, in words for the user.
    waiting: Option<&'static str>,
    /// As in `hook`: this Explorer has had a size of ours, or cannot take a new one.
    used: bool,
    stays: bool,
    preset: Option<&'static str>,
    config: HookConfig,
}

/// Why the part inside Explorer last failed to start.
static ERROR: Mutex<Option<String>> = Mutex::new(None);
/// What the part inside Explorer was last given, while it is running.
static APPLIED: Mutex<Option<HookConfig>> = Mutex::new(None);
/// The edge the taskbar was last seen on.
static SEEN: Mutex<Option<Edge>> = Mutex::new(None);
/// One change to Explorer at a time.
static APPLYING: Mutex<()> = Mutex::new(());

/// Ace Rig is on its way out: nothing may load the library again.
static QUITTING: AtomicBool = AtomicBool::new(false);
/// A library that is not at work was in Explorer when last looked at.
static STAYED: AtomicBool = AtomicBool::new(false);
/// Where the popup was last opened, to dock it again when the taskbar moves.
static ANCHOR: Mutex<Option<(f64, f64)>> = Mutex::new(None);

fn log(text: &str) {
    game::log(&data_dir(), &format!("taskbar: {text}"));
}

fn edge_now() -> Option<Edge> {
    let bars = taskbar::bars();
    bars.iter().find(|b| b.primary).or(bars.first()).map(|b| b.edge)
}

fn saved(app: &AppHandle) -> Bar {
    let settings = app.state::<AppState>().settings.lock().unwrap().clone();
    Bar { tucked: settings.dock.on, ..settings.taskbar }
}

/// Changes the saved choices. Nothing changes if they cannot be written.
fn update(app: &AppHandle, f: impl FnOnce(&mut Bar) -> Result<(), String>) -> Result<Bar, String> {
    let state = app.state::<AppState>();
    let mut settings = state.settings.lock().unwrap();
    let mut next = settings.clone();
    next.taskbar.tucked = next.dock.on;
    f(&mut next.taskbar)?;
    store_settings(&next)?;
    hook::allow(next.taskbar.allowed);
    *settings = next;
    Ok(settings.taskbar.clone())
}

/// The status to show. A trip is remembered by Ace Rig too, so it still shows after a restart.
fn shown_status(now: HookStatus, bar: &Bar) -> HookStatus {
    match (now, &bar.trip) {
        (HookStatus::Off, Some(reason)) => HookStatus::Tripped { reason: reason.clone() },
        (s, _) => s,
    }
}

fn state(app: &AppHandle) -> BarState {
    let bar = saved(app);
    let edge = edge_now().unwrap_or(Edge::Bottom);
    let config = bar.config(edge);
    let (used, stays) = (hook::used(), hook::stays());
    let later = hook::later().filter(|_| bar.hook);
    BarState {
        edge,
        hide: bar.hide,
        dock: bar.tucked,
        reveal_ms: bar.reveal_ms,
        linger_ms: bar.linger_ms,
        slide_ms: bar.slide_ms,
        wanted: bar.hook,
        allowed: bar.allowed,
        off_file: hook::off_file().map(|f| f.display().to_string()),
        status: shown_status(hook::status(), &bar),
        // While a library stays in, `waiting` says why another cannot be loaded.
        error: ERROR.lock().unwrap().clone().or_else(hook::shortfall).filter(|_| !stays && later.is_none()),
        waiting: waiting(&bar, edge, used, stays).or(later),
        used,
        stays,
        preset: preset_of(&config),
        config,
    }
}

fn announce(app: &AppHandle) {
    let _ = app.emit("taskbar", state(app));
}

/// Explorer takes a moment to move the taskbar: say again where it is, and dock an open popup
/// beside its new place.
fn announce_soon(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        announce(&app);
        let at = *ANCHOR.lock().unwrap();
        if let Some((x, y)) = at.filter(|_| popup_open(&app) && !crate::game_popup_open(&app)) {
            dock_popup(&app, PhysicalPosition::new(x, y));
        }
        // It was given the size for its new edge in advance. If it has not moved, that is wrong.
        std::thread::sleep(Duration::from_secs(3));
        fit(&app);
    });
}

fn popup_open(app: &AppHandle) -> bool {
    app.get_webview_window("popup").and_then(|w| w.is_visible().ok()).unwrap_or(false)
}

/// Whether to hide it now. Not while this Explorer may bring back a size of ours.
pub fn hides(bar: &Bar) -> bool {
    (bar.hide || (bar.tucked && dock::stands())) && !hook::used()
}

/// The guard, which would bring the taskbar back after a crash, did not start.
static UNGUARDED: AtomicBool = AtomicBool::new(false);
const NO_GUARD: &str = "Windows' taskbar stays, because the helper that would bring it back if Ace Rig crashed did not start.";

/// Whether to hide the taskbar, and whether as the dock wants it. For the dock it only goes with
/// the guard there: nothing else brings it back then. The user's own hiding never asked for that,
/// as a touch of the edge brings the taskbar out.
fn allowed(wants: bool, own: bool, dock: bool, guarded: bool) -> (bool, bool) {
    (wants && (own || guarded), dock && guarded)
}

/// Why the taskbar stays although the dock is on, if it is this.
pub fn dock_unguarded() -> Option<&'static str> {
    (dock::stands() && UNGUARDED.load(Ordering::SeqCst)).then_some(NO_GUARD)
}

/// Hides or shows the taskbar as the saved choice says. One at a time, and never on the way
/// out: the choice is read inside the lock, so the last one made wins.
fn apply_hide(app: &AppHandle) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if QUITTING.load(Ordering::SeqCst) {
        return;
    }
    let bar = saved(app);
    taskbar::set_hide_options(bar.hide_options());
    let wants = hides(&bar);
    // Does nothing while the guard is alive.
    let guard = if wants { taskbar::start_guard() } else { Ok(()) };
    let guarded = guard.is_ok();
    if UNGUARDED.swap(!guarded, Ordering::SeqCst) == guarded {
        if let Err(e) = guard {
            log(&format!("the taskbar guard did not start: {e}"));
        }
    }
    let (hide, stands) = allowed(wants, bar.hide, bar.tucked && dock::stands(), guarded);
    taskbar::set_tuck(tuck(stands, app.state::<AppState>().settings.lock().unwrap().dock.taskbar_with_start));
    if hide == taskbar::hidden() {
        return;
    }
    // The taskbar stays on screen while the tray menu is open.
    let app = app.clone();
    taskbar::set_hidden(hide, move || popup_open(&app));
    if !hide || QUITTING.load(Ordering::SeqCst) {
        taskbar::restore();
    }
}

fn record_trip(app: &AppHandle, reason: &str) {
    log(&format!("the crash guard turned the Explorer part off: {reason}"));
    let _ = update(app, |b| {
        b.hook = false;
        b.trip = Some(reason.to_string());
        Ok(())
    });
}

/// Makes the part inside Explorer match the saved choices. `asked` is true only when the user
/// has just turned it on: nothing else may start it again after the crash guard tripped. `edge`
/// is where the taskbar is going, when it has only just been told to move.
fn apply_hook(app: &AppHandle, asked: bool, edge: Option<Edge>) -> Result<(), String> {
    let _one = APPLYING.lock().unwrap_or_else(|e| e.into_inner());
    if QUITTING.load(Ordering::SeqCst) {
        return Ok(());
    }
    let bar = saved(app);
    *APPLIED.lock().unwrap() = None;
    if !bar.hook {
        *ERROR.lock().unwrap() = None;
        return hook::disable();
    }
    if !asked {
        if let HookStatus::Tripped { reason } = hook::status() {
            record_trip(app, &reason);
            return Ok(());
        }
    }
    let config = bar.config(edge.or_else(edge_now).unwrap_or(Edge::Bottom));
    if let Err(e) = taskbar::start_guard() {
        log(&format!("the taskbar guard did not start: {e}"));
    }
    // Only a click may bring it back after a trip.
    let result = if asked { hook::enable(&config) } else { hook::resume(&config) };
    *ERROR.lock().unwrap() = result.clone().err();
    if result.is_ok() {
        *APPLIED.lock().unwrap() = Some(config);
    }
    if let Err(e) = &result {
        log(&format!("the Explorer part: {e}"));
        if let HookStatus::Tripped { reason } = hook::status() {
            record_trip(app, &reason);
        }
    }
    result
}

/// Notes where the taskbar is and says whether it has moved. A moment without a taskbar, while
/// Explorer restarts, is not a move.
fn moved(seen: &mut Option<Edge>, now: Option<Edge>) -> bool {
    let Some(now) = now else { return false };
    seen.replace(now).is_some_and(|was| was != now)
}

/// Loads the part inside Explorer when Ace Rig starts. Right after signing in, Explorer may
/// still be building its taskbar, so this waits for that and tries again once or twice before
/// anything is shown as wrong.
fn load_at_start(app: &AppHandle) {
    const TRIES: u32 = 3;
    for n in 1..=TRIES {
        let ready = hook::wait_until_ready();
        // Meanwhile the user may have changed it, or it was loaded by a click.
        if QUITTING.load(Ordering::SeqCst) || !saved(app).hook || APPLIED.lock().unwrap().is_some() {
            return;
        }
        if !ready {
            // Loading it into an Explorer this busy would count as a hang and turn it off.
            log("the Explorer part was not loaded: the taskbar does not answer promptly yet");
            *ERROR.lock().unwrap() = Some(hook::TOO_BUSY.into());
        } else if apply_hook(app, false, None).is_ok() || matches!(hook::status(), HookStatus::Tripped { .. }) || waits() || hook::switched_off() {
            break;
        }
        if n < TRIES {
            *ERROR.lock().unwrap() = None;
            std::thread::sleep(Duration::from_secs(10));
        }
    }
    announce(app);
}

/// Gives the taskbar what is saved for the edge it is on, if it has something else. A move made
/// from Ace Rig has already been given its size.
fn fit(app: &AppHandle) {
    let bar = saved(app);
    let config = bar.config(edge_now().unwrap_or(Edge::Bottom));
    if bar.hook && APPLIED.lock().unwrap().as_ref().is_some_and(|a| *a != config) {
        let _ = apply_hook(app, false, None);
    }
}

/// Called now and then. When the taskbar was moved, perhaps in Windows Settings, the size saved
/// for its new edge applies.
pub fn check_edge(app: &AppHandle) {
    // It also watches over the part inside Explorer when this Ace Rig is ended.
    let needed = taskbar::hidden() || APPLIED.lock().unwrap().is_some();
    if needed && !QUITTING.load(Ordering::SeqCst) {
        // Does nothing while the guard is alive.
        let _ = taskbar::start_guard();
    }
    let (bar, stays) = (saved(app), waits());
    let back = STAYED.swap(stays, Ordering::SeqCst) && !stays && bar.hook;
    // Without its guard the taskbar cannot go for the dock. That is tried again now and then.
    static TRIED: AtomicU32 = AtomicU32::new(0);
    let no_use = UNGUARDED.load(Ordering::SeqCst) && !bar.hide && TRIED.fetch_add(1, Ordering::SeqCst) % 30 != 0;
    if back || (hides(&bar) != taskbar::hidden() && !no_use) {
        // Explorer has restarted, or has just had a size of ours after all.
        let app = app.clone();
        std::thread::spawn(move || {
            apply_hide(&app);
            announce(&app);
            if back {
                load_at_start(&app);
            }
        });
    }
    if !moved(&mut SEEN.lock().unwrap(), edge_now()) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        fit(&app);
        announce(&app);
    });
}

impl Change {
    /// The yes, and taking the emergency switch away, belong to the page that asks about them.
    fn may_come_from(&self, window: &str) -> Result<(), String> {
        if (self.allow || self.clear_off) && window != "main" {
            return Err(NOT_ASKED.into());
        }
        Ok(())
    }
}

fn change(app: &AppHandle, c: Change) -> Result<BarState, String> {
    let edge_was = edge_now();
    let was = saved(app);
    // A size sent together with a new position belongs to that position.
    let edge = c.edge.or(edge_was).unwrap_or(Edge::Bottom);
    let bar = update(app, |b| {
        b.change(&c, edge)?;
        if let (Some(to), Some(from)) = (c.edge, edge_was) {
            if to != from {
                let first = *b.edge_before.get_or_insert(from);
                if first == to {
                    b.edge_before = None;
                }
            }
        }
        Ok(())
    })?;
    if !bar.away() {
        apply_hide(app);
    }
    let mut result = Ok(());
    if let Some(to) = c.edge.filter(|e| Some(*e) != edge_was) {
        result = taskbar::set_edge(to);
        if result.is_err() {
            let _ = update(app, |b| {
                b.edge_before = was.edge_before;
                Ok(())
            });
        }
        announce_soon(app);
    }
    let asked = c.hook == Some(true);
    let changed = c.hook.is_some() || c.edge.is_some() || was.config(edge) != bar.config(edge);
    if changed && (bar.hook || c.hook.is_some()) {
        let going = c.edge.filter(|_| result.is_ok());
        let cleared = if asked && c.clear_off { hook::clear_off() } else { Ok(()) };
        if let Err(e) = cleared.and_then(|_| apply_hook(app, asked, going)) {
            // It did not start, so the switch goes back to off, unless it only has to wait.
            if asked && !waits() {
                let _ = update(app, |b| {
                    b.hook = false;
                    Ok(())
                });
            }
            if !waits() {
                result = result.and(Err(e));
            }
        }
    }
    // Only now, so that Explorer has not just been given a size.
    apply_hide(app);
    dock::times_changed(app);
    announce(app);
    result.map(|_| {
        let mut s = state(app);
        if let Some(to) = c.edge {
            s.edge = to;
            s.config = saved(app).config(to);
        }
        s
    })
}

/// After the saved choices were changed from elsewhere, as when a whole setup is taken: the
/// taskbar follows them as far as it may now. It may wait for Explorer, so not on a thread that
/// must answer.
pub fn refresh(app: &AppHandle) {
    fit(app);
    apply_hide(app);
    dock::times_changed(app);
    announce(app);
}

/// Hides or shows the taskbar, for the quick switch.
pub fn set_hide(app: &AppHandle, on: bool) -> Result<(), String> {
    let now = change(app, Change { hide: Some(on), ..Change::default() })?;
    if on && now.waiting.is_some() {
        // Its page says why nothing happens yet.
        crate::show_main(app.clone(), Some("taskbar".into()));
    }
    Ok(())
}

/// How the dock wants it: with none standing, exactly as before there was one.
fn tuck(stands: bool, with_start: bool) -> taskbar::Tuck {
    match (stands, with_start) {
        (false, _) => taskbar::Tuck::No,
        (true, false) => taskbar::Tuck::Away,
        (true, true) => taskbar::Tuck::WithStart,
    }
}

/// Whether the part inside Explorer is at work. Waits for a change to it that is under way.
fn loaded() -> bool {
    let _one = APPLYING.lock().unwrap_or_else(|e| e.into_inner());
    APPLIED.lock().unwrap().is_some()
}

/// Whether the dock's coming or going changes the part inside Explorer. Only one that is at work:
/// at sign-in Explorer is busy, and loading it then is left to `load_at_start`, which waits.
fn refits(bar: &Bar, waits: bool, loaded: &dyn Fn() -> bool) -> bool {
    bar.hook && !waits && loaded()
}

/// The dock came or went: the taskbar goes away or comes back, as the user has it without one.
pub fn dock_changed(app: &AppHandle) -> Result<(), String> {
    let bar = saved(app);
    if !dock::stands() {
        // First of all: with the user's own hiding on, the edge brings the taskbar again from here.
        taskbar::set_tuck(taskbar::Tuck::No);
    }
    let going = hides(&bar);
    if !going {
        // Into view before anything else: the part inside Explorer may take seconds to answer.
        apply_hide(app);
    }
    // On its way out its own size has to go before it is hidden, as when hiding is turned on.
    let result = if refits(&bar, waits(), &loaded) { apply_hook(app, false, None) } else { Ok(()) };
    if going {
        apply_hide(app);
    }
    announce(app);
    result
}

/// Why the taskbar cannot make room for the dock yet.
pub fn dock_waits(app: &AppHandle) -> Option<&'static str> {
    (saved(app).tucked && hook::used()).then_some(DOCK_WAITS)
}

/// How it comes and goes. The dock does the same.
pub fn times(app: &AppHandle) -> HideOptions {
    saved(app).hide_options()
}

/// Whether the taskbar is to hide, for the quick switch.
pub fn hide_wanted(app: &AppHandle) -> bool {
    saved(app).hide
}

fn reset(app: &AppHandle) -> Result<BarState, String> {
    let before = saved(app).edge_before;
    update(app, |b| {
        *b = Bar { edge_before: before, ..Bar::default() };
        Ok(())
    })?;
    let mut result = apply_hook(app, false, None);
    apply_hide(app);
    if let Some(edge) = before {
        let moved = taskbar::set_edge(edge);
        if moved.is_ok() {
            let _ = update(app, |b| {
                b.edge_before = None;
                Ok(())
            });
        }
        result = result.and(moved);
        announce_soon(app);
    }
    announce(app);
    result.map(|_| {
        let mut s = state(app);
        s.edge = before.unwrap_or(s.edge);
        s
    })
}

// ---------- commands ----------

#[tauri::command(async)]
pub fn taskbar_state(app: AppHandle) -> BarState {
    state(&app)
}

async fn off_thread<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn taskbar_change(app: AppHandle, window: tauri::WebviewWindow, change: Change) -> Result<BarState, String> {
    change.may_come_from(window.label())?;
    off_thread(move || self::change(&app, change)).await
}

#[tauri::command]
pub async fn taskbar_reset(app: AppHandle) -> Result<BarState, String> {
    off_thread(move || reset(&app)).await
}

/// Signs the user out of Windows. Only the Taskbar page's button leads here, after its question
/// was answered. Apps may still object to closing with unsaved work.
#[tauri::command]
pub fn taskbar_sign_out(window: tauri::WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Sign out from the Taskbar page.".into());
    }
    log("signing out of Windows, as the user asked");
    sign_out()
}

#[cfg(all(windows, not(test)))]
fn sign_out() -> Result<(), String> {
    use windows_sys::Win32::System::Shutdown::*;
    match unsafe { ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_MAJOR_APPLICATION | SHTDN_REASON_FLAG_PLANNED) } {
        0 => Err(format!("Windows did not sign out: {}", std::io::Error::last_os_error())),
        _ => Ok(()),
    }
}

#[cfg(any(test, not(windows)))]
fn sign_out() -> Result<(), String> {
    Err("Not here.".into())
}

#[tauri::command(async)]
pub fn open_task_manager() -> Result<(), String> {
    crate::switches::task_manager()
}

// ---------- start, events and exit ----------

/// Brings the saved choices back at start and listens to the part inside Explorer.
pub fn start(app: &AppHandle) {
    let (send, events) = mpsc::channel::<HookEvent>();
    // The listener may be called from the library's own thread, so it only passes the event on.
    let send = Mutex::new(send);
    hook::listen(move |e| {
        if let Ok(s) = send.lock() {
            let _ = s.send(e);
        }
    });
    hook::allow(saved(app).allowed);
    let app = app.clone();
    std::thread::spawn(move || {
        // Asks Explorer things, so not on the thread that runs the windows.
        taskbar::recover();
        apply_hide(&app);
        if saved(&app).hook {
            // Not here: this thread also passes the events on.
            let app = app.clone();
            std::thread::spawn(move || load_at_start(&app));
        }
        announce(&app);
        for e in events {
            on_event(&app, e);
        }
    });
}

/// The size to save after a drag, or None when it is already saved. Applying a size can report
/// it back, and that must not start the round again.
fn dragged(bar: &Bar, edge: Edge, size: u32) -> Option<u32> {
    let size = size.clamp(32, 400);
    // One that comes late, when hiding has just been turned on, is not a choice any more.
    (!bar.away() && bar.size(edge) != size).then_some(size)
}

fn on_event(app: &AppHandle, event: HookEvent) {
    match event {
        HookEvent::Resized(size) => {
            let edge = edge_now().unwrap_or(Edge::Bottom);
            let bar = saved(app);
            if bar.away() {
                // The drag ended as hiding was turned on, and must not leave a size behind.
                let _ = apply_hook(app, false, None);
            }
            let Some(size) = dragged(&bar, edge, size) else { return };
            let saved = update(app, |b| {
                b.set_size(edge, size);
                Ok(())
            });
            if saved.is_ok() {
                let _ = apply_hook(app, false, None);
            }
        }
        HookEvent::ContextMenu { x, y } => {
            // A question about a game stays until it is answered.
            if !crate::game_popup_open(app) {
                crate::pin_popup();
                show_popup(app, "taskbar", PhysicalPosition::new(x as f64, y as f64), true);
            }
            return;
        }
        HookEvent::Status(HookStatus::Tripped { reason }) => record_trip(app, &reason),
        HookEvent::Status(_) => {
            if let Some(why) = hook::shortfall() {
                log(&why);
            }
        }
    }
    announce(app);
}

/// True once `stop` has run.
pub fn stopped() -> bool {
    QUITTING.load(Ordering::SeqCst)
}

/// On the way out: the library leaves Explorer first, then a hidden taskbar comes back.
pub fn stop() {
    let again = QUITTING.swap(true, Ordering::SeqCst);
    // Waits for a change in progress, but not for ever.
    let begun = Instant::now();
    let _one = loop {
        match APPLYING.try_lock() {
            Ok(g) => break Some(g),
            Err(TryLockError::Poisoned(e)) => break Some(e.into_inner()),
            Err(TryLockError::WouldBlock) if begun.elapsed() < Duration::from_secs(3) => std::thread::sleep(Duration::from_millis(20)),
            Err(TryLockError::WouldBlock) => break None,
        }
    };
    if !again {
        if let Err(e) = hook::disable() {
            log(&format!("the Explorer part did not leave cleanly: {e}"));
        }
    }
    if taskbar::hidden() {
        taskbar::restore();
    }
}

// ---------- docking the popup ----------

fn contains(r: Rect, at: (i32, i32)) -> bool {
    at.0 >= r.0 && at.0 < r.2 && at.1 >= r.1 && at.1 < r.3
}

/// Where a popup of `size` goes for a click at `at`: flush beside the taskbar, near the click,
/// and always on this screen. With no taskbar on the screen it goes by the click. All in
/// screen pixels.
fn place(at: (i32, i32), size: (i32, i32), screen: Rect, bar: Option<&BarInfo>) -> (i32, i32) {
    const MARGIN: i32 = 8;
    const LIFT: i32 = 14;
    let (w, h) = size;
    let (mut x, mut y) = (at.0 - w / 2, at.1 - h / 2);
    let (mut mx, mut my) = (MARGIN, MARGIN);
    match bar {
        Some(b) => {
            // A hidden taskbar may be parked off the screen. It comes back while the popup is
            // open, so leave room for it at the edge.
            let (bw, bh) = (b.rect.2 - b.rect.0, b.rect.3 - b.rect.1);
            match b.edge {
                Edge::Left => x = if b.on_screen { b.rect.2 } else { screen.0 + bw },
                Edge::Right => x = if b.on_screen { b.rect.0 } else { screen.2 - bw } - w,
                Edge::Top => y = if b.on_screen { b.rect.3 } else { screen.1 + bh },
                Edge::Bottom => y = if b.on_screen { b.rect.1 } else { screen.3 - bh } - h,
            }
            if is_side(b.edge) {
                mx = 0;
            } else {
                my = 0;
            }
        }
        None => y = if at.1 < (screen.1 + screen.3) / 2 { at.1 + LIFT } else { at.1 - h - LIFT },
    }
    // The top left corner wins on a screen too small for the popup.
    (x.min(screen.2 - w - mx).max(screen.0 + mx), y.min(screen.3 - h - my).max(screen.1 + my))
}

/// Moves the popup beside the taskbar on the screen that holds `at`.
pub fn dock_popup(app: &AppHandle, at: PhysicalPosition<f64>) {
    let Some(w) = app.get_webview_window("popup") else { return };
    *ANCHOR.lock().unwrap() = Some((at.x, at.y));
    let point = (at.x as i32, at.y as i32);
    let monitors = w.available_monitors().unwrap_or_default();
    let rect = |m: &tauri::Monitor| -> Rect {
        let (p, s) = (m.position(), m.size());
        (p.x, p.y, p.x + s.width as i32, p.y + s.height as i32)
    };
    let Some(m) = monitors.iter().find(|m| contains(rect(m), point)).cloned().or_else(|| w.primary_monitor().ok().flatten()) else { return };
    place_popup(&w, &m, rect(&m), Some(point));
}

/// The game's question, in the middle of the main screen.
pub fn centre_popup(app: &AppHandle) {
    let Some(w) = app.get_webview_window("popup") else { return };
    let Some(m) = w.primary_monitor().ok().flatten() else { return };
    let (p, s) = (m.position(), m.size());
    place_popup(&w, &m, (p.x, p.y, p.x + s.width as i32, p.y + s.height as i32), None);
}

/// Beside the taskbar nearest to `point`, or in the middle without one.
fn place_popup(w: &tauri::WebviewWindow, m: &tauri::Monitor, screen: Rect, point: Option<(i32, i32)>) {
    // The popup takes the scale of the screen it moves to.
    let scale = m.scale_factor() / w.scale_factor().unwrap_or(1.0);
    let bars = taskbar::bars();
    let bar = bars.iter().find(|b| b.monitor == screen);
    let area = m.work_area();
    let work = (area.position.x, area.position.y, area.position.x + area.size.width as i32, area.position.y + area.size.height as i32);
    let room = panel::room(work, screen, bar.map(|b| (b.edge, if is_side(b.edge) { b.rect.2 - b.rect.0 } else { b.rect.3 - b.rect.1 })));
    let size = panel::size(&crate::popup_mode(w.state()), room, m.scale_factor());
    let (x, y) = point.map_or_else(|| panel::middle(size, room), |p| panel::inside(place(p, size, screen, bar), size, room));
    let to = PhysicalPosition::new(x, y);
    let _ = w.set_position(to);
    // After the move, so that it is not scaled once more on the way to another screen.
    let _ = w.set_size(tauri::PhysicalSize::new(size.0 as u32, size.1 as u32));
    if scale != 1.0 {
        // Windows may shift the window as its scale changes.
        let _ = w.set_position(to);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Settings;
    use serde_json::json;

    fn edit(b: &mut Bar, edge: Edge, v: serde_json::Value) -> Result<(), String> {
        b.change(&serde_json::from_value::<Change>(v).map_err(|e| e.to_string())?, edge)
    }

    #[test]
    fn old_settings_files_still_load() {
        let s: Settings = serde_json::from_value(json!({ "theme": "dark", "sample_ms": 2000, "hover_open": false })).unwrap();
        assert_eq!((s.theme.as_str(), s.sample_ms, s.hover_open), ("dark", 2000, false));
        assert_eq!(s.taskbar, Bar::default());
        assert!(!s.taskbar.hook && !s.taskbar.hide);
        // The defaults ask Explorer for nothing.
        assert_eq!(s.taskbar.config(Edge::Bottom), HookConfig::default());
    }

    #[test]
    fn settings_round_trip() {
        let mut s = Settings::default();
        s.taskbar = Bar { hide: true, hook: true, allowed: true, size_side: 180, edge_before: Some(Edge::Bottom), trip: Some("why".into()), align: Align::End, ..Bar::default() };
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.taskbar, s.taskbar);
    }

    #[test]
    fn it_stays_off_until_the_user_has_said_yes() {
        // An earlier version had it on without asking.
        let s: Settings = serde_json::from_value(json!({ "taskbar": { "hook": true, "size_side": 64, "align": "center" } })).unwrap();
        let mut b = s.taskbar;
        assert_eq!((b.hook, b.allowed, b.size_side, b.align), (false, false, 64, Align::Center));
        for v in [json!({ "hook": true }), json!({ "hook": true, "preset": "dock" }), json!({ "hook": true, "clear_off": true })] {
            let was = b.clone();
            assert_eq!(edit(&mut b, Edge::Left, v), Err(NOT_ASKED.into()));
            assert_eq!(b, was);
        }
        edit(&mut b, Edge::Left, json!({ "preset": "dock" })).unwrap();
        assert!(!b.hook && !b.allowed, "a look is no yes");
        edit(&mut b, Edge::Left, json!({ "hook": true, "allow": true })).unwrap();
        assert!(b.hook && b.allowed);
        // Asked once. Off and on again is a click.
        edit(&mut b, Edge::Left, json!({ "hook": false })).unwrap();
        edit(&mut b, Edge::Left, json!({ "hook": true })).unwrap();
        let back: Settings = serde_json::from_str(&serde_json::to_string(&Settings { taskbar: b.clone(), ..Settings::default() }).unwrap()).unwrap();
        assert!(back.taskbar == b && b.hook);
    }

    /// The dock stands in for the taskbar, whatever the user has set for it, and leaves that alone.
    #[test]
    fn a_dock_of_ours_tucks_it_away_and_changes_no_choice() {
        let own = Bar { hook: true, allowed: true, size_side: 180, size_flat: 80, ..Bar::default() };
        let mut b = Bar { tucked: true, ..own.clone() };
        for edge in [Edge::Left, Edge::Bottom] {
            assert_eq!(b.config(edge).thickness, 0);
            assert_eq!(b.config(edge).look.shape, HookConfig::default().look.shape);
        }
        assert_eq!(dragged(&b, Edge::Bottom, 120), None);
        assert_eq!(b.change(&Change { preset: Some("dock".into()), ..Change::default() }, Edge::Bottom), Err(NOT_WITH_DOCK.into()));
        // How it comes and goes is the dock's too, so that can be changed.
        b.change(&Change { slide_ms: Some(300), ..Change::default() }, Edge::Bottom).unwrap();
        assert_eq!((tuck(true, false), tuck(true, true)), (taskbar::Tuck::Away, taskbar::Tuck::WithStart));
        assert_eq!((tuck(false, false), tuck(false, true)), (taskbar::Tuck::No, taskbar::Tuck::No));
        // With no dock standing, one that is only wanted does not take the taskbar away.
        assert!(!dock::stands() && !hides(&b));
        // Never for the dock without the guard, and the user's own hiding as before.
        assert_eq!((allowed(true, false, true, true), allowed(true, false, true, false)), ((true, true), (false, false)));
        assert_eq!((allowed(true, true, true, false), allowed(true, true, false, false)), ((true, false), (true, false)));
        assert_eq!(allowed(false, true, false, true), (false, false));
        // It never loads the part inside Explorer, only fits one that is there.
        assert!(!refits(&b, false, &|| false) && refits(&b, false, &|| true) && !refits(&b, true, &|| true));
        assert!(!refits(&Bar { hook: false, ..b.clone() }, false, &|| true));
        let read: Bar = serde_json::from_value(serde_json::to_value(&b).unwrap()).unwrap();
        assert_eq!(read, Bar { slide_ms: 300, ..own });
    }

    #[test]
    fn only_the_page_that_asks_can_pass_the_yes_on() {
        let change = |v| serde_json::from_value::<Change>(v).unwrap();
        for v in [json!({ "hook": true, "allow": true }), json!({ "clear_off": true })] {
            assert_eq!((change(v.clone()).may_come_from("main"), change(v).may_come_from("popup")), (Ok(()), Err(NOT_ASKED.into())));
        }
        assert_eq!(change(json!({ "hook": true, "edge": "left" })).may_come_from("popup"), Ok(()));
    }

    #[test]
    fn a_dock_is_a_dock_on_every_edge() {
        for (at, other) in [(Edge::Right, Edge::Bottom), (Edge::Top, Edge::Left)] {
            let mut b = Bar::default();
            edit(&mut b, at, json!({ "preset": "dock" })).unwrap();
            for edge in EVERY_EDGE {
                let c = b.config(edge);
                assert_eq!((c.thickness, c.look.shape, c.look.magnify, c.look.opacity, preset_of(&c)), (64, Shape::Dock, 100, None, Some("dock")));
            }
            // Each way round keeps its own size after that, also for the next dock.
            edit(&mut b, other, json!({ "thickness": 90 })).unwrap();
            edit(&mut b, at, json!({ "preset": "dock" })).unwrap();
            assert_eq!((b.config(at).thickness, b.config(other).thickness), (64, 90));
            // A size that comes with a new position is for that position.
            edit(&mut b, other, json!({ "edge": "left", "thickness": 100 })).unwrap();
            assert_eq!((b.config(at).thickness, b.config(other).thickness), (64, 100));
            edit(&mut b, at, json!({ "preset": "windows" })).unwrap();
            assert!(EVERY_EDGE.iter().all(|e| b.config(*e) == HookConfig::default()));
        }
    }

    #[test]
    fn bad_taskbar_settings_do_not_lose_the_rest() {
        let s: Settings = serde_json::from_value(json!({ "theme": "light", "taskbar": { "align": "sideways", "hide": true } })).unwrap();
        assert_eq!((s.theme.as_str(), &s.taskbar), ("light", &Bar::default()));
        // Partial and out of range values are filled in and brought into range.
        let s: Settings = serde_json::from_value(json!({ "taskbar": { "size_side": 9999, "linger_ms": 9000, "slide_ms": 9000, "look": { "gap": 900, "magnify": 5 } } })).unwrap();
        assert_eq!((s.taskbar.size_side, s.taskbar.linger_ms, s.taskbar.slide_ms), (400, 5000, 600));
        assert_eq!((s.taskbar.look.gap, s.taskbar.look.magnify, s.taskbar.reveal_ms), (40, 100, HideOptions::default().reveal_ms));
    }

    #[test]
    fn changes_are_clamped() {
        let mut b = Bar::default();
        edit(&mut b, Edge::Left, json!({ "thickness": 9999, "gap": -5, "radius": 99, "magnify": 1, "opacity": 300, "reveal_ms": -1, "linger_ms": 99999, "slide_ms": 601 })).unwrap();
        assert_eq!((b.size_side, b.size_flat, b.reveal_ms, b.linger_ms, b.slide_ms), (400, 0, 0, 5000, 600));
        assert_eq!((b.look.gap, b.look.radius, b.look.magnify, b.look.opacity), (0, 40, 100, Some(100)));
        edit(&mut b, Edge::Left, json!({ "thickness": 5, "gap": 41, "magnify": 201, "reveal_ms": 2001, "linger_ms": -1, "slide_ms": 0 })).unwrap();
        assert_eq!((b.size_side, b.look.gap, b.look.magnify, b.reveal_ms, b.linger_ms, b.slide_ms), (32, 40, 200, 2000, 0, 0));
        edit(&mut b, Edge::Left, json!({ "thickness": 0 })).unwrap();
        assert_eq!(b.size_side, 0);
    }

    #[test]
    fn only_known_ids() {
        let mut b = Bar::default();
        assert!(edit(&mut b, Edge::Left, json!({ "preset": "calc.exe" })).is_err());
        assert!(edit(&mut b, Edge::Left, json!({ "edge": "middle" })).is_err());
        assert!(edit(&mut b, Edge::Left, json!({ "align": "justify" })).is_err());
        assert!(edit(&mut b, Edge::Left, json!({ "shape": "blob" })).is_err());
        assert!(edit(&mut b, Edge::Left, json!({ "surprise": 1 })).is_err());
        assert_eq!(b, Bar::default());
        assert!(PRESETS.iter().all(|id| preset(id).is_some()));
    }

    #[test]
    fn null_opacity_is_windows_own() {
        let mut b = Bar::default();
        edit(&mut b, Edge::Top, json!({ "opacity": 40 })).unwrap();
        edit(&mut b, Edge::Top, json!({ "gap": 3 })).unwrap();
        assert_eq!(b.look.opacity, Some(40));
        edit(&mut b, Edge::Top, json!({ "opacity": null })).unwrap();
        assert_eq!(b.look.opacity, None);
    }

    #[test]
    fn each_way_round_has_its_own_size() {
        let mut b = Bar::default();
        edit(&mut b, Edge::Right, json!({ "thickness": 220 })).unwrap();
        assert_eq!((b.config(Edge::Left).thickness, b.config(Edge::Bottom).thickness), (220, 0));
        edit(&mut b, Edge::Bottom, json!({ "preset": "slim" })).unwrap();
        assert_eq!((b.config(Edge::Right).thickness, b.config(Edge::Top).thickness), (220, 36));
    }

    #[test]
    fn alignment_is_left_to_windows_unless_chosen() {
        assert_eq!(Bar::default().align, Align::Windows);
        let s: Settings = serde_json::from_value(json!({ "taskbar": { "hide": true } })).unwrap();
        assert_eq!((s.taskbar.hide, s.taskbar.align), (true, Align::Windows));
        let mut b = Bar::default();
        edit(&mut b, Edge::Left, json!({ "preset": "dock" })).unwrap();
        assert_eq!((b.align, preset_of(&b.config(Edge::Left))), (Align::Center, Some("dock")));
        // Slim keeps the alignment. Windows gives it back.
        edit(&mut b, Edge::Left, json!({ "align": "end" })).unwrap();
        assert_eq!(preset_of(&b.config(Edge::Left)), None);
        edit(&mut b, Edge::Left, json!({ "preset": "slim" })).unwrap();
        assert_eq!((b.align, preset_of(&b.config(Edge::Left))), (Align::End, Some("slim")));
        edit(&mut b, Edge::Left, json!({ "preset": "windows" })).unwrap();
        assert_eq!((b.align, preset_of(&b.config(Edge::Left))), (Align::Windows, Some("windows")));
        edit(&mut b, Edge::Left, json!({ "align": "start" })).unwrap();
        edit(&mut b, Edge::Left, json!({ "align": "windows" })).unwrap();
        assert_eq!(b.align, Align::Windows);
    }

    const EVERY_EDGE: [Edge; 4] = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom];

    /// What must hold however the two came together.
    fn exclusive(b: &Bar) {
        for edge in EVERY_EDGE {
            let c = b.config(edge);
            let ours = c.thickness != 0 || c.look != Look::default() || c.drag_resize;
            assert!(!(b.hide && ours), "{edge:?}: {c:?}");
            assert_eq!((c.align, c.context_menu), (b.align, b.context_menu), "these go together with hiding");
        }
    }

    #[test]
    fn hiding_and_a_size_of_ours_exclude_each_other() {
        // A settings file with both keeps hiding, and does not lose the size.
        let s: Settings = serde_json::from_value(json!({ "taskbar": { "hide": true, "hook": true, "size_side": 64, "size_flat": 36, "align": "center", "look": { "shape": "dock", "magnify": 150, "opacity": 60 } } })).unwrap();
        let mut b = Bar { allowed: true, ..s.taskbar };
        exclusive(&b);
        assert_eq!((b.hide, b.size_side, b.size_flat, b.look.shape), (true, 64, 36, Shape::Dock));
        // Nothing gives it a size or look while it hides, and what is saved stays as it was.
        let was = b.clone();
        for v in [json!({ "preset": "dock" }), json!({ "preset": "slim" }), json!({ "preset": "windows" }), json!({ "thickness": 100 }), json!({ "shape": "bar" }), json!({ "gap": 1 }), json!({ "radius": 1 }), json!({ "magnify": 120 }), json!({ "opacity": null }), json!({ "drag_resize": true }), json!({ "hook": true, "thickness": 64 })] {
            assert_eq!(edit(&mut b, Edge::Left, v.clone()), Err(NOT_WHILE_HIDING.into()), "{v}");
            assert_eq!(b, was);
        }
        assert_eq!(dragged(&b, Edge::Left, 180), None);
        for v in [json!({ "align": "end" }), json!({ "context_menu": false }), json!({ "hook": false }), json!({ "hook": true }), json!({ "edge": "top" }), json!({ "linger_ms": 5 })] {
            edit(&mut b, Edge::Left, v).unwrap();
            exclusive(&b);
        }
        // Without hiding the size is back.
        edit(&mut b, Edge::Left, json!({ "hide": false })).unwrap();
        let c = b.config(Edge::Left);
        assert_eq!((c.thickness, c.look.shape, c.drag_resize), (64, Shape::Dock, true));
        // Hiding a taskbar that has a size, from any of the switches, and both in one go.
        for v in [json!({ "hide": true }), json!({ "hide": true, "preset": "dock" }), json!({ "hide": true, "thickness": 90 })] {
            let mut b = Bar { hide: false, ..b.clone() };
            edit(&mut b, Edge::Left, v).unwrap();
            exclusive(&b);
            assert!(b.hide && b.size_side >= 64);
        }
        edit(&mut b, Edge::Left, json!({ "hide": true })).unwrap();
        edit(&mut b, Edge::Left, json!({ "hide": false, "preset": "slim" })).unwrap();
        assert_eq!((b.hide, b.config(Edge::Left).thickness), (false, 36));
    }

    #[test]
    fn it_says_what_waits_for_explorer() {
        let edge = Edge::Right;
        let sized = Bar { hook: true, size_side: 64, ..Bar::default() };
        let hiding = Bar { hide: true, ..sized.clone() };
        let plain = Bar { size_side: 0, ..sized.clone() };
        let off = Bar { hook: false, ..sized.clone() };
        for b in [&sized, &hiding, &plain, &off] {
            assert_eq!(waiting(b, edge, false, false), None, "a new Explorer");
        }
        assert_eq!(waiting(&sized, edge, true, false), None, "it has the size that is wanted");
        assert_eq!(waiting(&hiding, edge, true, false), Some(HIDES_LATER));
        assert_eq!(waiting(&hiding, edge, true, true), Some(HIDES_LATER));
        assert_eq!(waiting(&plain, edge, true, false), Some(SIZE_BACK));
        assert_eq!(waiting(&sized, edge, true, true), Some(WORKS_LATER));
        assert_eq!(waiting(&off, edge, true, true), Some(STILL_IN));
    }

    #[test]
    fn notices_a_move_once() {
        let mut seen = None;
        assert!(!moved(&mut seen, Some(Edge::Left)));
        assert!(!moved(&mut seen, Some(Edge::Left)));
        assert!(moved(&mut seen, Some(Edge::Bottom)));
        assert!(!moved(&mut seen, Some(Edge::Bottom)));
        // Explorer restarting, then the taskbar back where it was, is not a move.
        assert!(!moved(&mut seen, None));
        assert!(!moved(&mut seen, Some(Edge::Bottom)));
        assert!(moved(&mut seen, Some(Edge::Top)));
    }

    #[test]
    fn a_drag_is_saved_once() {
        let mut b = Bar::default();
        assert_eq!(dragged(&b, Edge::Left, 180), Some(180));
        b.set_size(Edge::Left, 180);
        assert_eq!(dragged(&b, Edge::Left, 180), None);
        b.set_size(Edge::Left, 400);
        assert_eq!(dragged(&b, Edge::Left, 900), None);
        assert_eq!(dragged(&b, Edge::Left, 2), Some(32));
    }

    #[test]
    fn a_trip_shows_until_it_is_turned_on_again() {
        let mut b = Bar { trip: Some("Explorer stopped".into()), allowed: true, ..Bar::default() };
        assert_eq!(shown_status(HookStatus::Off, &b), HookStatus::Tripped { reason: "Explorer stopped".into() });
        edit(&mut b, Edge::Left, json!({ "align": "end" })).unwrap();
        assert!(b.trip.is_some() && !b.hook);
        edit(&mut b, Edge::Left, json!({ "hook": true })).unwrap();
        assert!(b.trip.is_none() && b.hook);
        assert_eq!(shown_status(HookStatus::On, &b), HookStatus::On);
    }

    const MAIN: Rect = (0, 0, 2560, 1440);
    const SECOND: Rect = (-1920, 200, 0, 1280);
    const POPUP: (i32, i32) = (380, 760);

    fn bar(monitor: Rect, edge: Edge, on_screen: bool) -> BarInfo {
        let (l, t, r, b) = monitor;
        // Parked off the screen when hidden.
        let out = if on_screen { 0 } else { 48 };
        let rect = match edge {
            Edge::Left => (l - out, t, l + 48 - out, b),
            Edge::Right => (r - 48 + out, t, r + out, b),
            Edge::Top => (l, t - out, r, t + 48 - out),
            Edge::Bottom => (l, b - 48 + out, r, b + out),
        };
        BarInfo { monitor, primary: true, edge, rect, on_screen }
    }

    #[test]
    fn popup_docks_beside_the_bar_on_every_edge() {
        for shown in [true, false] {
            let at = |edge, p| place(p, POPUP, MAIN, Some(&bar(MAIN, edge, shown)));
            assert_eq!(at(Edge::Left, (20, 700)), (48, 320));
            assert_eq!(at(Edge::Right, (2540, 700)), (2512 - 380, 320));
            assert_eq!(at(Edge::Top, (1000, 10)), (810, 48));
            assert_eq!(at(Edge::Bottom, (1000, 1430)), (810, 1392 - 760));
        }
    }

    /// A dock's window reaches to the edge, so its thickness is with the gap. Each way at 150%.
    #[test]
    fn popup_docks_beside_a_dock_on_every_edge() {
        let (l, t, r, b) = MAIN;
        for (edge, rect, want) in [
            (Edge::Left, (l, t, l + 108, b), (108, 320)),
            (Edge::Right, (r - 108, t, r, b), (2452 - 380, 320)),
            (Edge::Top, (l, t, r, t + 108), (810, 108)),
            (Edge::Bottom, (l, b - 108, r, b), (810, 1332 - 760)),
        ] {
            let info = BarInfo { monitor: MAIN, primary: true, edge, rect, on_screen: true };
            assert_eq!(place((1000, 700), POPUP, MAIN, Some(&info)), want, "{edge:?}");
        }
    }

    /// With its size as `dock_popup` works it out: beside the taskbar, never over it, whatever
    /// the screen, the scale and the edge, also while the taskbar is away.
    #[test]
    fn popup_fits_beside_the_bar_on_small_and_scaled_screens() {
        for (w, h, scale) in [(1366, 768, 1.0), (1280, 720, 1.5), (1920, 1080, 2.0), (3840, 2160, 3.0), (2560, 1440, 1.0)] {
            let screen: Rect = (-w, 100, 0, 100 + h);
            for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
                for shown in [true, false] {
                    let b = bar(screen, edge, shown);
                    let room = panel::room(screen, screen, Some((edge, 48)));
                    let size = panel::size("menu", room, scale);
                    for at in [(screen.0, screen.1), (screen.2 - 1, screen.3 - 1), (-w / 2, 100 + h / 2)] {
                        let p = place(at, size, screen, Some(&b));
                        assert_eq!(panel::inside(p, size, room), p, "{w}x{h} {scale} {edge:?} {shown}");
                        assert!(p.0 >= room.0 && p.1 >= room.1 && p.0 + size.0 <= room.2 && p.1 + size.1 <= room.3);
                    }
                }
            }
        }
    }

    #[test]
    fn popup_stays_on_screen() {
        let inside = |(x, y): (i32, i32), s: Rect| x >= s.0 && y >= s.1 && x + POPUP.0 <= s.2 && y + POPUP.1 <= s.3;
        for screen in [MAIN, SECOND] {
            let corners = [(screen.0, screen.1), (screen.2 - 1, screen.1), (screen.0, screen.3 - 1), (screen.2 - 1, screen.3 - 1)];
            for at in corners {
                for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
                    for shown in [true, false] {
                        assert!(inside(place(at, POPUP, screen, Some(&bar(screen, edge, shown))), screen), "{at:?} {edge:?}");
                    }
                }
                assert!(inside(place(at, POPUP, screen, None), screen));
            }
        }
        // Too small a screen: the start of the menu is what shows.
        let tiny = (0, 0, 300, 400);
        assert_eq!(place((10, 390), POPUP, tiny, Some(&bar(tiny, Edge::Bottom, true))), (8, 0));
    }
}
