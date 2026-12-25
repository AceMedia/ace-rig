//! What is done to the elements inside the taskbar: where the icons sit, the dock's shape,
//! growing icons, the background, and telling empty space from icons.
//! Everything here runs on the taskbar's own thread.
//!
//! Only properties of existing elements are changed, never the tree. Each one is noted
//! before its first change and put back on leaving. A property that Explorer has already
//! given a value that could not be put back is left alone.
#![allow(non_snake_case)]

use crate::{guarded, tap, Inside};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::*};
use std::time::{Duration, Instant};
use taskbar_hook::geom::{self, Edge};
use taskbar_hook::proto::{self, Config};
use taskbar_xaml::*;
use std::ffi::c_void;
use windows_core::{interface, IInspectable, IUnknown, IUnknown_Vtbl, Interface, Result, HRESULT};

/// Space around the icons of a dock, in the units of XAML (pixels at 100%).
const PAD: f64 = 8.0;

/// Elements that are only there to hold or draw others. A right-click that meets nothing
/// else was on an empty part. Anything not listed counts as something of Windows' own.
const EMPTY: [&str; 13] = [
    "Taskbar.TaskbarFrame",
    "Taskbar.TaskbarBackground",
    "Microsoft.UI.Xaml.Controls.ItemsRepeater",
    "Windows.UI.Xaml.Controls.Grid",
    "Windows.UI.Xaml.Controls.Border",
    "Windows.UI.Xaml.Controls.Canvas",
    "Windows.UI.Xaml.Controls.StackPanel",
    "Windows.UI.Xaml.Controls.ContentPresenter",
    "Windows.UI.Xaml.Controls.ItemsPresenter",
    "Windows.UI.Xaml.Controls.ScrollViewer",
    "Windows.UI.Xaml.Controls.ScrollContentPresenter",
    "Windows.UI.Xaml.Shapes.Rectangle",
    "Windows.UI.Xaml.Shapes.Path",
];

/// Set by a test: the next property that is put back brings a panic.
pub static SABOTAGE: AtomicBool = AtomicBool::new(false);

/// The part of a dock's window that shows, in the window's own pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shown {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
    pub radius: i32,
}

/// The bar around the elements, as the window side knows it.
#[derive(Clone, Copy)]
pub struct Around {
    pub edge: Edge,
    /// The window's size in real pixels.
    pub size: (i32, i32),
    pub dpi: u32,
    /// The bar has a size of ours, which the elements must follow.
    pub resized: bool,
    /// Windows' own thickness in real pixels.
    pub own: i32,
    /// Where the window is on the desktop, and whether all of it shows.
    pub at: (i32, i32),
    pub shown: bool,
}

/// Our listeners on one element, for its two events that ask for a menu.
struct Claim {
    on: UIElement,
    context: i64,
    tapped: i64,
}
impl Drop for Claim {
    fn drop(&mut self) {
        let _ = self.on.RemoveContextRequested(self.context);
        let _ = self.on.RemoveRightTapped(self.tapped);
    }
}

struct Noted {
    on: UIElement,
    what: DependencyProperty,
    was: Option<IInspectable>,
    /// What was put there instead.
    ours: Is,
}

/// A property's own value, to compare with a later one.
#[derive(Clone, PartialEq)]
enum Is {
    Unset,
    Number(f64),
    /// Held on to: XAML would give one that nobody holds another address next time.
    Object(IUnknown),
    Unknown,
}

/// Windows.Foundation.IPropertyValue: numbers come out of XAML wrapped in this. Nothing after
/// these methods is called.
#[interface("4bd682dd-7554-40e9-9a9b-82654ede7e62")]
unsafe trait IPropertyValue: IUnknown {
    fn GetIids(&self, n: *mut u32, out: *mut *mut c_void) -> HRESULT;
    fn GetRuntimeClassName(&self, out: *mut *mut c_void) -> HRESULT;
    fn GetTrustLevel(&self, out: *mut i32) -> HRESULT;
    fn Type(&self, out: *mut i32) -> HRESULT;
    fn IsNumericScalar(&self, out: *mut bool) -> HRESULT;
    fn GetUInt8(&self, out: *mut u8) -> HRESULT;
    fn GetInt16(&self, out: *mut i16) -> HRESULT;
    fn GetUInt16(&self, out: *mut u16) -> HRESULT;
    fn GetInt32(&self, out: *mut i32) -> HRESULT;
    fn GetUInt32(&self, out: *mut u32) -> HRESULT;
    fn GetInt64(&self, out: *mut i64) -> HRESULT;
    fn GetUInt64(&self, out: *mut u64) -> HRESULT;
    fn GetSingle(&self, out: *mut f32) -> HRESULT;
    fn GetDouble(&self, out: *mut f64) -> HRESULT;
}

fn is_now(on: &UIElement, what: &DependencyProperty) -> Is {
    let Ok(v) = on.ReadLocalValue(what) else { return Is::Unknown };
    if DependencyProperty::UnsetValue().is_ok_and(|u| u == v) {
        return Is::Unset;
    }
    if let Ok(p) = v.cast::<IPropertyValue>() {
        let mut n = 0.0;
        return if unsafe { p.GetDouble(&mut n) }.is_ok() { Is::Number(n) } else { Is::Unknown };
    }
    v.cast().map_or(Is::Unknown, Is::Object)
}

/// Something worth telling about the elements.
pub struct Complaint {
    pub what: String,
    /// The bar had better go back to Windows' own size.
    pub hopeless: bool,
}

pub struct Xaml {
    pretend: bool,
    top: UIElement,
    frame: FrameworkElement,
    icons: Option<FrameworkElement>,
    tray: Option<FrameworkElement>,
    background: Option<FrameworkElement>,
    noted: Vec<Noted>,
    claim: Option<Claim>,
    moved: HashMap<usize, (UIElement, CompositeTransform)>,
    /// How far the growing of icons has come, 0 to 1, and where the pointer is.
    grown: f64,
    pointer: Option<f64>,
    leaving: bool,
    /// Since when some element has not been as thick as the bar.
    short: Option<Instant>,
    /// Elements that had a thickness of their own before the bar changed. None: not looked yet.
    odd: Option<Vec<FrameworkElement>>,
    /// When the bar got a size of ours, and whether the ones above were mentioned.
    since: Option<Instant>,
    told: bool,
    /// The thickness to follow, and whether that is a width.
    goal: (f64, bool),
    /// Where the window was last.
    at: (i32, i32),
    /// When Windows began to undo the thickness of the elements, and how often it has.
    tug: Option<(Instant, u32)>,
    /// When the icon list was last looked for, while there was none.
    searched: Cell<Instant>,
}

/// So many times within so long is no coincidence.
const TUGS: u32 = 12;
const TUG_TIME: Duration = Duration::from_secs(10);

fn children(of: &DependencyObject) -> Vec<DependencyObject> {
    let n = VisualTreeHelper::GetChildrenCount(of).unwrap_or(0).clamp(0, 2000);
    (0..n).filter_map(|i| VisualTreeHelper::GetChild(of, i).ok()).collect()
}

/// An element's class. The stand-in cannot have the taskbar's classes, so there a name with
/// an underscore stands for one.
fn class_of(e: &IInspectable, pretend: bool) -> String {
    if pretend {
        let name = e.cast::<FrameworkElement>().and_then(|f| f.Name()).unwrap_or_default().to_string();
        if name.starts_with("Taskbar_") || name.starts_with("SystemTray_") {
            return name.replacen('_', ".", 1);
        }
    }
    e.GetRuntimeClassName().unwrap_or_default().to_string()
}

/// Whether an element has no transform of its own: none, or the one that does nothing which
/// XAML shows in its place.
fn untouched(e: &UIElement) -> bool {
    let Ok(t) = e.RenderTransform() else { return true };
    let same = |x: f32, y: f32| t.TransformPoint(Point { X: x, Y: y }).is_ok_and(|p| (p.X - x).abs() < 0.001 && (p.Y - y).abs() < 0.001);
    let unset = UIElement::RenderTransformProperty().and_then(|p| Ok(e.ReadLocalValue(&p)? == DependencyProperty::UnsetValue()?));
    unset.unwrap_or(false) && same(0.0, 0.0) && same(100.0, 50.0)
}

fn key(e: &UIElement) -> usize {
    // One object may have several interface pointers; its IUnknown is always the same.
    e.cast::<windows_core::IUnknown>().map_or(0, |u| u.as_raw() as usize)
}

impl Xaml {
    /// Finds the taskbar among the elements the diagnostics listed.
    pub fn find(handles: &[u64], pretend: bool) -> std::result::Result<Xaml, String> {
        let mut frames: Vec<FrameworkElement> = Vec::new();
        for e in handles.iter().filter_map(|&h| tap::element(h)) {
            if class_of(&e, pretend) == "Taskbar.TaskbarFrame" {
                if let Ok(f) = e.cast::<FrameworkElement>() {
                    // One that Explorer has taken away meanwhile, or has not put in yet, is none.
                    if f.IsLoaded().unwrap_or(false) && !frames.contains(&f) {
                        frames.push(f);
                    }
                }
            }
        }
        // One per screen. With several it is not certain which is this window's.
        let [frame] = &frames[..] else {
            return Err(format!("{} taskbars were found inside Explorer, not one ({} elements).", frames.len(), handles.len()));
        };
        let mut top: DependencyObject = frame.cast().map_err(|e| e.to_string())?;
        while let Ok(up) = VisualTreeHelper::GetParent(&top) {
            top = up;
        }
        let mut x = Xaml {
            pretend,
            top: top.cast().map_err(|e| e.to_string())?,
            frame: frame.clone(),
            icons: None,
            tray: None,
            background: None,
            noted: Vec::new(),
            claim: None,
            moved: HashMap::new(),
            grown: 0.0,
            pointer: None,
            leaving: false,
            short: None,
            odd: None,
            since: None,
            told: false,
            goal: (0.0, false),
            at: (0, 0),
            tug: None,
            searched: Cell::new(Instant::now()),
        };
        let mut open = vec![top];
        let mut seen = 0;
        while let Some(e) = open.pop() {
            seen += 1;
            if seen > 5000 {
                break;
            }
            if let Ok(f) = e.cast::<FrameworkElement>() {
                let name = f.Name().unwrap_or_default().to_string();
                match name.as_str() {
                    "TaskbarFrameRepeater" => x.icons = Some(f.clone()),
                    "BackgroundFill" if x.background.is_none() => x.background = Some(f.clone()),
                    _ => {}
                }
                if x.tray.is_none() && class_of(&f.cast().unwrap(), pretend) == "SystemTray.SystemTrayFrame" {
                    x.tray = Some(f);
                }
            }
            open.extend(children(&e));
        }
        if x.icons.as_ref().is_some_and(|i| !i.IsLoaded().unwrap_or(false)) {
            return Err("The taskbar's icon list is not there yet.".into());
        }
        Ok(x)
    }

    /// What can be done here, as CAP_ flags.
    pub fn caps(&self) -> u32 {
        let free = |e: &Option<FrameworkElement>| e.as_ref().is_some_and(|e| self.ours(e) || e.cast().is_ok_and(|e| untouched(&e)));
        let mut caps = proto::CAP_MENU;
        if free(&self.icons) {
            caps |= proto::CAP_ALIGN;
            if free(&self.tray) && self.background.is_some() {
                caps |= proto::CAP_DOCK;
            }
        }
        caps
    }

    fn ours(&self, e: &FrameworkElement) -> bool {
        e.cast::<UIElement>().is_ok_and(|e| self.moved.contains_key(&key(&e)))
    }

    /// False once Explorer has replaced these elements, or some of them.
    pub fn alive(&self) -> bool {
        let loaded = |e: &FrameworkElement| e.IsLoaded().unwrap_or(false);
        loaded(&self.frame) && self.icons.as_ref().map_or_else(|| !self.icons_came(), loaded)
    }

    /// There was no icon list, perhaps because Explorer was just replacing it. Now there is.
    fn icons_came(&self) -> bool {
        if self.searched.get().elapsed() < Duration::from_secs(2) {
            return false;
        }
        self.searched.set(Instant::now());
        let Ok(top) = self.frame.cast::<DependencyObject>() else { return false };
        let (mut open, mut seen) = (vec![top], 0);
        while let Some(e) = open.pop() {
            seen += 1;
            if seen > 5000 {
                break;
            }
            if e.cast::<FrameworkElement>().and_then(|f| f.Name()).is_ok_and(|n| n == "TaskbarFrameRepeater") {
                return true;
            }
            open.extend(children(&e));
        }
        false
    }

    /// Whether nothing but the bar itself is at this place (window pixels).
    pub fn is_empty(&self, x: i32, y: i32, dpi: u32) -> bool {
        let at = |v: i32| v as f32 * 96.0 / dpi as f32;
        // Gaps between the tray's icons belong to the tray, though nothing in them is hit.
        let covers = |e: &FrameworkElement| -> Result<bool> {
            let s = e.ActualSize()?;
            let r = e.TransformToVisual(&self.top)?.TransformBounds(Rect { X: 0.0, Y: 0.0, Width: s.X, Height: s.Y })?;
            Ok(at(x) >= r.X && at(x) < r.X + r.Width && at(y) >= r.Y && at(y) < r.Y + r.Height)
        };
        if self.tray.as_ref().is_some_and(|t| covers(t).unwrap_or(true)) {
            return false;
        }
        let Ok(hits) = VisualTreeHelper::FindElementsInHostCoordinatesPoint(Point { X: at(x), Y: at(y) }, &self.top) else {
            return false;
        };
        let mut any = false;
        for e in hits {
            let Ok(e) = e.cast::<IInspectable>() else { return false };
            if !EMPTY.contains(&class_of(&e, self.pretend).as_str()) {
                return false;
            }
            any = true;
        }
        any
    }

    /// Notes what a property is now, before it is changed. False when it cannot be put back
    /// later. When Windows has set it anew since, that is what it goes back to.
    fn note(&mut self, on: &UIElement, what: &DependencyProperty) -> Result<bool> {
        if let Some(i) = self.noted.iter().position(|n| n.on == *on && n.what == *what) {
            let ours = &self.noted[i].ours;
            if *ours == Is::Unknown || is_now(on, what) == *ours {
                return Ok(true);
            }
            self.noted.remove(i);
        }
        let now = on.ReadLocalValue(what);
        let unset = DependencyProperty::UnsetValue()?;
        let was = match now {
            Ok(v) if v == unset => None,
            Ok(v) if v.GetRuntimeClassName().unwrap_or_default().to_string().contains("BindingExpression") => return Ok(false),
            Ok(v) => Some(v),
            Err(_) => return Ok(false), // Set to nothing on purpose.
        };
        self.noted.push(Noted { on: on.clone(), what: what.clone(), was, ours: Is::Unknown });
        Ok(true)
    }

    /// Remembers what a noted property has just been set to.
    fn ours_now(&mut self, on: &UIElement, what: &DependencyProperty) {
        if let Some(n) = self.noted.iter_mut().find(|n| n.on == *on && n.what == *what) {
            n.ours = is_now(on, what);
        }
    }

    /// Keeps the taskbar's own menu from opening after a right-click that was ours, or stops
    /// doing so. The request for the menu travels up from the element that was hit; one level
    /// below the taskbar's frame it is marked as dealt with, as any XAML program may do. The
    /// pointer's messages themselves always reach the taskbar.
    fn claim(&mut self, on: bool) -> Result<()> {
        if on == self.claim.is_some() {
            return Ok(());
        }
        self.claim = None;
        if on {
            let below: UIElement = VisualTreeHelper::GetChild(&self.frame, 0)?.cast()?;
            let (a, b) = (tap::Counted::new(), tap::Counted::new());
            let context = below.ContextRequested(&TypedEventHandler::<UIElement, ContextRequestedEventArgs>::new(move |_, e| {
                let (_inside, _) = (Inside::enter(), &a);
                match (guarded(crate::bar::claimed), e.as_ref()) {
                    (Some(true), Some(e)) => e.SetHandled(true),
                    _ => Ok(()),
                }
            }))?;
            let mut claim = Claim { on: below.clone(), context, tapped: 0 };
            claim.tapped = below.RightTapped(&RightTappedEventHandler::new(move |_, e| {
                let (_inside, _) = (Inside::enter(), &b);
                match (guarded(crate::bar::claimed), e.as_ref()) {
                    (Some(true), Some(e)) => e.SetHandled(true),
                    _ => Ok(()),
                }
            }))?;
            self.claim = Some(claim);
        }
        Ok(())
    }

    fn put_back(n: &Noted) {
        assert!(!SABOTAGE.swap(false, SeqCst), "asked for by a test");
        // Windows has given it another value meanwhile, which is the right one now.
        if n.ours != Is::Unknown && is_now(&n.on, &n.what) != n.ours {
            return;
        }
        let _ = match &n.was {
            Some(v) => n.on.SetValue(&n.what, v),
            None => n.on.ClearValue(&n.what),
        };
    }

    /// The transform that is ours on an element, made on first use.
    fn transform(&mut self, on: &UIElement) -> Result<Option<CompositeTransform>> {
        if let Some((_, t)) = self.moved.get(&key(on)) {
            return Ok(Some(t.clone()));
        }
        if !untouched(on) || !self.note(on, &UIElement::RenderTransformProperty()?)? {
            return Ok(None); // Explorer uses it itself.
        }
        let t = CompositeTransform::new()?;
        on.SetRenderTransform(&t)?;
        self.ours_now(on, &UIElement::RenderTransformProperty()?);
        self.moved.insert(key(on), (on.clone(), t.clone()));
        Ok(Some(t))
    }

    /// Takes back everything done to one element's transform.
    fn release(&mut self, on: &UIElement) {
        self.moved.remove(&key(on));
        self.noted.retain(|n| {
            let keep = n.on != *on;
            if !keep {
                Self::put_back(n);
            }
            keep
        });
    }

    /// Where an element is along the bar, without what this library has added: start, length.
    fn along(&self, e: &FrameworkElement, edge: Edge) -> Result<(f64, f64)> {
        let size = e.ActualSize()?;
        // Through the parent, so that the element's own transform does not count.
        let parent: UIElement = VisualTreeHelper::GetParent(e)?.cast()?;
        let slot = e.ActualOffset()?;
        let p = parent.TransformToVisual(&self.frame)?.TransformPoint(Point { X: slot.X, Y: slot.Y })?;
        Ok(if edge.vertical() { (p.Y as f64, size.Y as f64) } else { (p.X as f64, size.X as f64) })
    }

    fn icon_list(&self) -> Vec<UIElement> {
        let Some(icons) = &self.icons else { return Vec::new() };
        let Ok(d) = icons.cast::<DependencyObject>() else { return Vec::new() };
        children(&d).into_iter().filter_map(|c| c.cast::<UIElement>().ok()).filter(|e| e.ActualSize().is_ok_and(|s| s.X > 1.0 && s.Y > 1.0)).collect()
    }

    /// The icons' extent along the bar as Windows laid them out: start and end.
    fn extent(&self, list: &[UIElement], edge: Edge) -> Option<(f64, f64)> {
        let host = self.icons.as_ref()?;
        let (base, _) = self.along(host, edge).ok()?;
        let mut all: Option<(f64, f64)> = None;
        for e in list {
            let (o, s) = (e.ActualOffset().ok()?, e.ActualSize().ok()?);
            let (from, len) = if edge.vertical() { (o.Y as f64, s.Y as f64) } else { (o.X as f64, s.X as f64) };
            // Recycled icons are parked far outside.
            if from < -1000.0 {
                continue;
            }
            let (from, to) = (base + from, base + from + len);
            all = Some(all.map_or((from, to), |(a, b)| (a.min(from), b.max(to))));
        }
        all
    }

    /// Applies the settings. For a dock, answers which part of the window should show.
    pub fn apply(&mut self, c: &Config, around: Around) -> Result<Option<Shown>> {
        let unit = around.dpi as f64 / 96.0;
        let v = around.edge.vertical();
        let (w, h) = (around.size.0 as f64 / unit, around.size.1 as f64 / unit);
        let (length, across) = if v { (h, w) } else { (w, h) };

        // Without it both menus open, which is no reason to stop here.
        let _ = self.claim(c.menu && c.claim);
        self.fill(across, v, around, around.own as f64 / unit)?;
        self.fade(c.opacity)?;

        let list = self.icon_list();
        self.grow(c, &list, around.edge)?;
        let extra: f64 = self.extra(c, &list, around.edge).iter().sum();

        let caps = self.caps();
        let Some((from, to)) = self.extent(&list, around.edge) else { return Ok(None) };
        let tray_at = self.tray.clone().and_then(|t| self.along(&t, around.edge).ok()).filter(|t| t.1 > 0.0);

        if c.dock && caps & proto::CAP_DOCK != 0 {
            let gap = c.gap as f64;
            let (icons_len, tray_len) = (to - from, tray_at.map_or(0.0, |t| t.1));
            let need = icons_len + extra + tray_len + PAD * 2.0 + if tray_len > 0.0 { PAD } else { 0.0 };
            let room = length - 2.0 * gap;
            let need = need.min(room);
            let start = gap
                + match c.align {
                    0 => 0.0,
                    2 => room - need,
                    _ => (room - need) / 2.0,
                };
            // The content is centred in the window; the dock is the part away from the edge.
            let sideways = match around.edge {
                Edge::Right | Edge::Bottom => -gap / 2.0,
                Edge::Left | Edge::Top => gap / 2.0,
            };
            if let Some(i) = self.icons.clone() {
                self.shift(&i, start + PAD + extra / 2.0 - from, sideways, v)?;
            }
            if let (Some(t), Some((at, len))) = (self.tray.clone(), tray_at) {
                self.shift(&t, start + need - len - at - PAD.min(need - len), sideways, v)?;
            }
            let px = |d: f64| (d * unit).round() as i32;
            let thick = across - gap;
            let (a, b) = match around.edge {
                Edge::Right | Edge::Bottom => (0.0, thick),
                Edge::Left | Edge::Top => (gap, across),
            };
            let (l, t, r, b) = if v { (a, start, b, start + need) } else { (start, a, start + need, b) };
            return Ok(Some(Shown { l: px(l), t: px(t), r: px(r), b: px(b), radius: px((c.radius as f64).min(thick / 2.0)) }));
        }

        if let Some(t) = self.tray.clone() {
            self.unshift(&t);
        }
        if let Some(i) = self.icons.clone() {
            if c.align < 3 && caps & proto::CAP_ALIGN != 0 {
                let len = to - from;
                let end = tray_at.map_or(length, |t| t.0);
                let to = match c.align {
                    0 => 0.0,
                    // The middle of the whole bar, as far as the tray leaves room.
                    1 => ((length - len) / 2.0).min(end - len),
                    _ => end - len,
                };
                self.shift(&i, to.max(0.0) - from, 0.0, v)?;
            } else {
                self.unshift(&i);
            }
        }
        Ok(None)
    }

    fn shift(&mut self, e: &FrameworkElement, along: f64, across: f64, vertical: bool) -> Result<()> {
        let Some(t) = self.transform(&e.cast()?)? else { return Ok(()) };
        let (x, y) = if vertical { (across, along) } else { (along, across) };
        // Setting it again would make XAML draw again.
        if (t.TranslateX()? - x).abs() > 0.4 || (t.TranslateY()? - y).abs() > 0.4 {
            t.SetTranslateX(x)?;
            t.SetTranslateY(y)?;
        }
        Ok(())
    }

    fn unshift(&mut self, e: &FrameworkElement) {
        if let Ok(e) = e.cast::<UIElement>() {
            if self.moved.contains_key(&key(&e)) {
                self.release(&e);
            }
        }
    }

    /// The elements that have to be as thick as the bar, outermost first: those around the
    /// taskbar's frame, the frame, and those from there to the background. The outermost ones,
    /// marked true, have both a width and a height set: XAML keeps those the size of its window by
    /// itself, and a value put back there would be from before the taskbar moved to another edge.
    fn layers(&self) -> Vec<(FrameworkElement, bool)> {
        let mut all = Vec::new();
        let mut at = self.background.clone().unwrap_or_else(|| self.frame.clone());
        let (mut around, mut own) = (false, false);
        let xamls = |e: &FrameworkElement| e.Width().is_ok_and(f64::is_finite) && e.Height().is_ok_and(f64::is_finite);
        loop {
            own |= around && xamls(&at);
            all.push((at.clone(), own));
            around |= at == self.frame;
            match VisualTreeHelper::GetParent(&at).and_then(|p| p.cast()) {
                Ok(up) if all.len() < 100 => at = up,
                _ => break,
            }
        }
        all.reverse();
        all
    }

    /// Explorer gives some element of the taskbar a fixed thickness. It must follow the
    /// window's, or what shows is only a part of the bar.
    fn fill(&mut self, across: f64, vertical: bool, around: Around, own: f64) -> Result<()> {
        let resized = around.resized;
        let sizes = [FrameworkElement::WidthProperty()?, FrameworkElement::HeightProperty()?, FrameworkElement::MaxWidthProperty()?, FrameworkElement::MaxHeightProperty()?];
        let (size, most) = if vertical { (&sizes[0], &sizes[2]) } else { (&sizes[1], &sizes[3]) };
        // On another edge the bar lies the other way, and what was its thickness is its length.
        while let Some(i) = self.noted.iter().position(|n| sizes.contains(&n.what) && (!resized || (n.what != *size && n.what != *most))) {
            Self::put_back(&self.noted.remove(i));
        }
        if !resized {
            (self.short, self.since, self.tug, self.odd) = (None, None, None, None);
            return Ok(());
        }
        let new_goal = std::mem::replace(&mut self.goal, (across, vertical)) != (across, vertical);
        let moved = std::mem::replace(&mut self.at, around.at) != around.at;
        // Whether the elements follow is only judged on a bar that is there to see: a hidden
        // one need not be laid out. And they need time, as after every step of a drag.
        if new_goal || !around.shown {
            self.short = None;
        }
        if new_goal || moved || !around.shown {
            self.tug = None;
        }
        self.since = self.since.or_else(|| Some(Instant::now())).filter(|_| around.shown);
        let thick = |f: &FrameworkElement| if vertical { f.ActualWidth() } else { f.ActualHeight() }.unwrap_or(0.0);
        // The layout follows later, so this is still what Windows had made of them.
        if self.odd.is_none() {
            let far = |a: f64, b: f64| (a - b).abs() > 4.0;
            self.odd = Some(self.layers().into_iter().map(|l| l.0).filter(|f| thick(f) > 0.0 && far(thick(f), own) && far(thick(f), across)).collect());
        }
        let mut undone = false;
        let mut inside = false;
        // One of XAML's own that is too thin cuts off what is in it, whatever that is told.
        let (mut short, mut cut) = (None, false);
        for (f, xamls) in self.layers() {
            let is = thick(&f);
            let thin = is > 0.0 && (is - across).abs() > 4.0 && !self.odd.iter().flatten().any(|o| *o == f);
            if xamls {
                cut |= thin;
                continue;
            }
            let on: UIElement = f.cast()?;
            let fixed = if vertical { f.Width()? } else { f.Height()? };
            let limit = if vertical { f.MaxWidth()? } else { f.MaxHeight()? };
            let ours = self.noted.iter().any(|n| n.on == on && n.what == *size);
            // Inside the frame, only what is as thick as Windows' own bar stands for all of it.
            let counts = !inside || ours || (fixed - own).abs() < 2.0;
            inside |= f == self.frame;
            if limit < across && (!inside || limit > own - 2.0) {
                undone |= self.set_size(&f, most, across)?;
            }
            if !fixed.is_nan() && counts && (fixed - across).abs() >= 0.6 {
                undone |= self.set_size(&f, size, across)?;
            }
            if short.is_none() && thin {
                short = Some(f);
            }
        }
        if undone && around.shown && !moved && !new_goal {
            let (since, n) = self.tug.filter(|t| t.0.elapsed() < TUG_TIME).unwrap_or((Instant::now(), 0));
            self.tug = Some((since, n + 1));
        }
        // The layout follows a moment later. Whoever is still too thin then is told outright.
        if !around.shown || !(cut || short.is_some()) {
            self.short = None;
        } else if self.short.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(400) {
            if let Some(f) = short {
                self.set_size(&f, size, across)?;
            }
        }
        Ok(())
    }

    /// Sets one of an element's sizes, if it can be put back. True when Windows had undone an
    /// earlier one of ours.
    fn set_size(&mut self, f: &FrameworkElement, what: &DependencyProperty, to: f64) -> Result<bool> {
        let on: UIElement = f.cast()?;
        let before = self.noted.iter().find(|n| n.on == on && n.what == *what).map(|n| n.ours.clone());
        let undone = before.is_some_and(|b| b != Is::Unknown && b != is_now(&on, what));
        if self.note(&on, what)? {
            if *what == FrameworkElement::WidthProperty()? {
                f.SetWidth(to)?;
            } else if *what == FrameworkElement::HeightProperty()? {
                f.SetHeight(to)?;
            } else if *what == FrameworkElement::MaxWidthProperty()? {
                f.SetMaxWidth(to)?;
            } else {
                f.SetMaxHeight(to)?;
            }
            self.ours_now(&on, what);
        }
        Ok(undone)
    }

    /// Says so when the elements have not followed the bar's size for some time, or Windows
    /// keeps undoing it.
    pub fn complaint(&mut self) -> Option<Complaint> {
        let long = |t: Option<Instant>| t.is_some_and(|t| t.elapsed() > Duration::from_secs(3));
        let (what, hopeless) = if self.tug.is_some_and(|t| t.1 >= TUGS) {
            ("Windows keeps giving the taskbar's contents its own size", true)
        } else if long(self.short) {
            ("The taskbar's contents do not fill it", true)
        } else if long(self.since) && !self.told && self.odd.as_ref().is_some_and(|o| !o.is_empty()) {
            self.told = true;
            ("Some of the taskbar's contents had a size of their own before", false)
        } else {
            return None;
        };
        let sizes: Vec<String> = self.layers().iter().map(|(f, _)| format!("{}x{}", f.ActualWidth().unwrap_or(-1.0).round(), f.ActualHeight().unwrap_or(-1.0).round())).collect();
        Some(Complaint { what: format!("{what}. Outermost first: {}.", sizes.join(", ")), hopeless })
    }

    /// Puts one property back, if it was changed.
    fn forget(&mut self, on: &UIElement, what: &DependencyProperty) {
        if let Some(i) = self.noted.iter().position(|n| n.on == *on && n.what == *what) {
            Self::put_back(&self.noted.remove(i));
        }
    }

    fn fade(&mut self, opacity: Option<u32>) -> Result<()> {
        let Some(b) = self.background.clone() else { return Ok(()) };
        let on: UIElement = b.cast()?;
        let what = UIElement::OpacityProperty()?;
        match opacity {
            Some(p) => {
                if self.note(&on, &what)? && (on.Opacity()? - p as f64 / 100.0).abs() > 0.004 {
                    on.SetOpacity(p as f64 / 100.0)?;
                    self.ours_now(&on, &what);
                }
            }
            None => self.forget(&on, &what),
        }
        Ok(())
    }

    /// How much longer each icon becomes along the bar.
    fn extra(&self, c: &Config, list: &[UIElement], edge: Edge) -> Vec<f64> {
        let base = self.icons.as_ref().and_then(|i| self.along(i, edge).ok()).map_or(0.0, |a| a.0);
        list.iter()
            .map(|e| {
                let (Some(p), Ok(o), Ok(s)) = (self.pointer, e.ActualOffset(), e.ActualSize()) else { return 0.0 };
                let (at, len) = if edge.vertical() { (o.Y as f64, s.Y as f64) } else { (o.X as f64, s.X as f64) };
                (geom::magnify(base + at + len / 2.0 - p, len, c.magnify) - 1.0) * self.grown * len
            })
            .collect()
    }

    fn grow(&mut self, c: &Config, list: &[UIElement], edge: Edge) -> Result<()> {
        // Icons that Explorer has taken away get their own look back.
        let host = self.icons.as_ref().and_then(|i| i.cast::<UIElement>().ok());
        let tray = self.tray.as_ref().and_then(|i| i.cast::<UIElement>().ok());
        let still = c.magnify <= 100 || self.pointer.is_none() || self.grown <= 0.0;
        let gone: Vec<UIElement> = self.moved.values().map(|m| m.0.clone()).filter(|e| Some(e) != host.as_ref() && Some(e) != tray.as_ref() && (still || !list.contains(e))).collect();
        for e in gone {
            self.release(&e);
        }
        if still {
            return Ok(());
        }
        let extra = self.extra(c, list, edge);
        let total: f64 = extra.iter().sum();
        let mut before = 0.0;
        for (e, x) in list.iter().zip(&extra) {
            let s = e.ActualSize()?;
            let (sx, sy) = (s.X as f64, s.Y as f64);
            let len = if edge.vertical() { sy } else { sx };
            let along = before + x / 2.0 - total / 2.0;
            before += x;
            let Some(t) = self.transform(e)? else { continue };
            let f = 1.0 + x / len.max(1.0);
            // They grow away from the screen's edge.
            let (cx, cy) = match edge {
                Edge::Left => (0.0, sy / 2.0),
                Edge::Right => (sx, sy / 2.0),
                Edge::Top => (sx / 2.0, 0.0),
                Edge::Bottom => (sx / 2.0, sy),
            };
            t.SetCenterX(cx)?;
            t.SetCenterY(cy)?;
            t.SetScaleX(f)?;
            t.SetScaleY(f)?;
            if edge.vertical() {
                t.SetTranslateY(along)?;
            } else {
                t.SetTranslateX(along)?;
            }
        }
        Ok(())
    }

    /// The pointer is at this place of the window, or has left. True when that matters.
    pub fn point(&mut self, at: Option<(i32, i32)>, around: Around) -> bool {
        match at {
            Some((x, y)) => {
                let mut p = if around.edge.vertical() { y } else { x } as f64 * 96.0 / around.dpi as f64;
                // The icons may be shown somewhere else than Windows laid them out.
                if let Some((_, t)) = self.icons.as_ref().and_then(|i| i.cast::<UIElement>().ok()).and_then(|i| self.moved.get(&key(&i))) {
                    p -= if around.edge.vertical() { t.TranslateY() } else { t.TranslateX() }.unwrap_or(0.0);
                }
                self.pointer = Some(p);
                self.leaving = false;
                true
            }
            None => {
                self.leaving = true;
                self.pointer.is_some()
            }
        }
    }

    /// One step of growing or shrinking. True while there is more to do.
    pub fn step(&mut self) -> bool {
        let to = if self.leaving { 0.0 } else { 1.0 };
        let d: f64 = to - self.grown;
        let done = d.abs() <= 0.2;
        self.grown = if done { to } else { self.grown + 0.2 * d.signum() };
        if done && self.leaving {
            self.pointer = None;
        }
        !done
    }

    /// Puts back every property that was changed, each on its own: one that fails does not
    /// keep the others from it.
    pub fn restore(&mut self) {
        guarded(|| self.claim = None);
        self.moved.clear();
        while let Some(n) = self.noted.pop() {
            guarded(|| Self::put_back(&n));
        }
    }
}
