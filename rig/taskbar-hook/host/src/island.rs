//! A real XAML island in the stand-in, with elements named after the ones in the taskbar.
//! A dot in a class name is an underscore here, as in `Taskbar_TaskbarFrame`.
#![allow(non_snake_case)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use taskbar_xaml::*;
use windows_core::{h, interface, IUnknown, IUnknown_Vtbl, Interface, HRESULT, HSTRING};
use windows_sys::Win32::Foundation::HWND;

#[interface("3cbcf1bf-2f76-4e9c-96ab-e84b37972554")]
unsafe trait IDesktopWindowXamlSourceNative: IUnknown {
    fn AttachToWindow(&self, parent: *mut c_void) -> HRESULT;
    fn WindowHandle(&self, out: *mut *mut c_void) -> HRESULT;
}

/// Only the first method of its own is called.
#[interface("a50a4bbd-8361-469c-90da-e9a40c7474df")]
unsafe trait IPanel: IUnknown {
    fn GetIids(&self, n: *mut u32, out: *mut *mut c_void) -> HRESULT;
    fn GetRuntimeClassName(&self, out: *mut *mut c_void) -> HRESULT;
    fn GetTrustLevel(&self, out: *mut i32) -> HRESULT;
    fn Children(&self, out: *mut *mut c_void) -> HRESULT;
}

fn children(of: &FrameworkElement) -> windows_core::Result<windows_collections::IVector<UIElement>> {
    let mut out = std::ptr::null_mut();
    unsafe {
        of.cast::<IPanel>()?.Children(&mut out).ok()?;
        IUnknown::from_raw(out).cast()
    }
}

/// Requests for a menu that reached the bar's outermost element, where Explorer would open one.
pub static CONTEXTS: AtomicU32 = AtomicU32::new(0);

fn listen(root: &FrameworkElement) -> windows_core::Result<()> {
    root.ContextRequested(&TypedEventHandler::<UIElement, ContextRequestedEventArgs>::new(|_, _| {
        CONTEXTS.fetch_add(1, Relaxed);
        Ok(())
    }))?;
    Ok(())
}

/// Asks for the menu of an element, as a screen reader does. No input is made for that.
pub fn context(name: &str) -> windows_core::Result<()> {
    KEEP.with_borrow(|k| {
        let Some((_, _, root)) = k else { return Ok(()) };
        let e = named(root, name)?;
        FrameworkElementAutomationPeer::CreateInstanceWithOwner(&e)?.ShowContextMenu()
    })
}

thread_local! {
    static KEEP: RefCell<Option<(WindowsXamlManager, DesktopWindowXamlSource, FrameworkElement)>> = const { RefCell::new(None) };
    /// An icon list that came later. It has names of its own.
    static ICONS: RefCell<Option<FrameworkElement>> = const { RefCell::new(None) };
    /// What enlarges the contents, as the scaling of a real screen does, and by how much.
    static SCALED: RefCell<Option<(FrameworkElement, f64)>> = const { RefCell::new(None) };
}

/// Shows the contents, inside what enlarges them if there is something.
fn show(source: &DesktopWindowXamlSource, root: &FrameworkElement) -> windows_core::Result<()> {
    SCALED.with_borrow(|s| {
        let Some((outer, _)) = s else { return source.SetContent(root) };
        let all = children(outer)?;
        all.Clear()?;
        all.Append(&root.cast::<UIElement>()?)?;
        source.SetContent(outer)
    })
}

/// The scaled contents fill an island of this many pixels.
pub fn fit(w: i32, h: i32) -> windows_core::Result<()> {
    SCALED.with_borrow(|s| {
        let Some((outer, by)) = s else { return Ok(()) };
        outer.SetMinWidth(w as f64 / by)?;
        outer.SetMinHeight(h as f64 / by)
    })
}

fn named(root: &FrameworkElement, name: &str) -> windows_core::Result<FrameworkElement> {
    let name = HSTRING::from(name);
    if let Some(list) = ICONS.with_borrow(Clone::clone) {
        if list.Name()? == name {
            return Ok(list);
        }
        if let Ok(e) = list.FindName(&name).and_then(|e| e.cast()) {
            return Ok(e);
        }
    }
    root.FindName(&name)?.cast()
}

const NS: &str = "xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'";

fn has(flag: &str) -> bool {
    std::env::args().any(|a| a == flag)
}

/// Lays one element out for a direction, by a style: these are not values of its own.
fn style(e: &FrameworkElement, kind: &str, set: &[(&str, &str)]) -> windows_core::Result<()> {
    let set: String = set.iter().map(|(p, v)| format!("<Setter Property='{p}' Value='{v}'/>")).collect();
    let style = XamlReader::Load(&HSTRING::from(format!("<Style {NS} TargetType='{kind}'>{set}</Style>")))?;
    e.SetValue(&FrameworkElement::StyleProperty()?, &style)
}

fn lay_out(root: &FrameworkElement, vertical: bool) -> windows_core::Result<()> {
    let v = vertical;
    style(&named(root, "TaskbarFrameRepeater")?, "StackPanel", &[("Orientation", if v { "Vertical" } else { "Horizontal" }), ("HorizontalAlignment", "Center"), ("VerticalAlignment", "Center")])?;
    for i in 0..5 {
        let (w, h) = if v { ("40", "44") } else { ("44", "40") };
        style(&named(root, &format!("Icon{i}"))?, "Button", &[("Width", w), ("Height", h)])?;
    }
    let tray = if v {
        [("HorizontalAlignment", "Stretch"), ("VerticalAlignment", "Bottom"), ("Height", "200")]
    } else {
        [("HorizontalAlignment", "Right"), ("VerticalAlignment", "Stretch"), ("Width", "200")]
    };
    style(&named(root, "SystemTray_SystemTrayFrame")?, "Grid", &tray)
}

/// The element that Explorer gives a fixed thickness.
fn fixed_one(root: &FrameworkElement) -> windows_core::Result<FrameworkElement> {
    if has("--nested") { named(root, "RootGrid") } else { Ok(root.clone()) }
}

/// Gives the contents their own thickness, as Explorer does for the direction it has.
pub fn insist(vertical: bool) -> windows_core::Result<()> {
    KEEP.with_borrow(|k| {
        let Some((_, _, root)) = k else { return Ok(()) };
        let e = fixed_one(root)?;
        if vertical { e.SetWidth(48.0) } else { e.SetHeight(48.0) }
    })
}

/// The same elements for another direction, as after docking the taskbar elsewhere.
pub fn turn(vertical: bool) -> windows_core::Result<()> {
    insist(vertical)?;
    KEEP.with_borrow(|k| {
        let Some((_, _, root)) = k else { return Ok(()) };
        fixed_one(root)?.ClearValue(&if vertical { FrameworkElement::HeightProperty()? } else { FrameworkElement::WidthProperty()? })?;
        lay_out(root, vertical)
    })
}

/// How wide the element that `--bound` limits may become.
pub fn room(px: i32) -> windows_core::Result<()> {
    KEEP.with_borrow(|k| {
        let Some((_, _, root)) = k else { return Ok(()) };
        let px = XamlReader::Load(&HSTRING::from(format!("<x:String {NS}>{px}</x:String>")))?;
        named(root, "RootGrid")?.SetTag(&px)
    })
}

/// Keeps XAML's own outermost element from getting any larger than this. 0: no longer.
pub fn bound(px: i32) -> windows_core::Result<()> {
    KEEP.with_borrow(|k| {
        let Some((_, _, root)) = k else { return Ok(()) };
        let mut top = root.clone();
        while let Ok(up) = VisualTreeHelper::GetParent(&top).and_then(|p| p.cast()) {
            top = up;
        }
        let px = if px == 0 { f64::INFINITY } else { px as f64 };
        top.SetMaxWidth(px)?;
        top.SetMaxHeight(px)
    })
}

/// Another icon list in the place of the old one. Everything else stays.
pub fn new_icons(vertical: bool) -> windows_core::Result<()> {
    KEEP.with_borrow(|k| {
        let Some((_, _, root)) = k else { return Ok(()) };
        let all = children(&named(root, "RootGrid")?)?;
        let new: FrameworkElement = XamlReader::Load(&HSTRING::from(icons(NS)))?.cast()?;
        all.SetAt(1, &new.cast::<UIElement>()?)?;
        ICONS.set(Some(new));
        lay_out(root, vertical)
    })
}

/// Takes the contents out of the window, or puts the same ones back.
pub fn contents(there: bool) -> windows_core::Result<()> {
    KEEP.with_borrow(|k| {
        let Some((_, source, root)) = k else { return Ok(()) };
        if there { show(source, root) } else { source.SetContent(None::<&UIElement>) }
    })
}

/// The width and height that were set on the elements that stand for all of the bar.
pub fn fixed() -> windows_core::Result<String> {
    KEEP.with_borrow(|k| {
        let Some((_, _, root)) = k else { return Ok(String::new()) };
        let mut all = Vec::new();
        for name in ["Taskbar_TaskbarFrame", "RootGrid", "Taskbar_TaskbarBackground", "BackgroundFill"] {
            let e = named(root, name)?;
            all.push(format!("{},{},{},{}", e.Width()?, e.Height()?, e.MaxWidth()?, e.MaxHeight()?));
        }
        Ok(all.join(" "))
    })
}

fn icons(ns: &str) -> String {
    let buttons: String = (0..5).map(|i| format!("<Button x:Name='Icon{i}' Padding='0' Content='{i}'/>")).collect();
    format!("<StackPanel {ns} x:Name='TaskbarFrameRepeater'>{buttons}</StackPanel>")
}

/// Five icons of 44 px, and a tray of 200 px at the end. The outermost element has a fixed
/// thickness, as Explorer's may have.
fn markup(vertical: bool) -> String {
    let fixed = if vertical { "Width='48'" } else { "Height='48'" };
    // Or it is one further in that has it.
    let (fixed, inner) = if has("--nested") { ("", fixed) } else { (fixed, "") };
    // One that cannot be made to follow, and one that never was as thick as the bar.
    let bound = if has("--bound") { "Tag='48' MaxWidth='{Binding Tag, RelativeSource={RelativeSource Self}}'" } else { "" };
    let inset = if has("--inset") { "Margin='8'" } else { "" };
    let icons = icons("");
    format!(
        "<Grid {NS} x:Name='Taskbar_TaskbarFrame' {fixed}>
           <Grid x:Name='RootGrid' {inner} {bound}>
             <Grid x:Name='Taskbar_TaskbarBackground' {inset}>
               <Rectangle x:Name='BackgroundFill' Fill='#FF202020'/>
             </Grid>
             {icons}
             <Grid x:Name='SystemTray_SystemTrayFrame'><Button x:Name='Clock' Content='12:00'/></Grid>
           </Grid>
         </Grid>"
    )
}
pub fn start(parent: HWND, vertical: bool, scale: f64) -> windows_core::Result<HWND> {
    let manager = WindowsXamlManager::InitializeForCurrentThread()?;
    let source = DesktopWindowXamlSource::new()?;
    let native: IDesktopWindowXamlSourceNative = source.cast()?;
    let mut w = std::ptr::null_mut();
    unsafe {
        native.AttachToWindow(parent).ok()?;
        native.WindowHandle(&mut w).ok()?;
    }
    let root: FrameworkElement = XamlReader::Load(&HSTRING::from(markup(vertical)))?.cast()?;
    listen(&root)?;
    lay_out(&root, vertical)?;
    if scale != 1.0 {
        let outer = XamlReader::Load(&HSTRING::from(format!(
            "<Grid {NS} HorizontalAlignment='Left' VerticalAlignment='Top'><Grid.RenderTransform><ScaleTransform ScaleX='{scale}' ScaleY='{scale}'/></Grid.RenderTransform></Grid>"
        )))?;
        SCALED.set(Some((outer.cast()?, scale)));
    }
    show(&source, &root)?;
    KEEP.set(Some((manager, source, root)));
    Ok(w)
}

/// What a test wants to know about an element: its place in the island and how it is drawn.
pub fn look(name: &str) -> windows_core::Result<String> {
    KEEP.with_borrow(|k| {
        let Some((_, _, root)) = k else { return Ok("no island".into()) };
        let e = named(root, name)?;
        let size = e.ActualSize()?;
        let r = e.TransformToVisual(None::<&UIElement>)?.TransformBounds(Rect { X: 0.0, Y: 0.0, Width: size.X, Height: size.Y })?;
        let clean = e.ReadLocalValue(&UIElement::RenderTransformProperty()?)?.GetRuntimeClassName()? != *h!("Windows.UI.Xaml.Media.CompositeTransform");
        Ok(format!("{:.0} {:.0} {:.0} {:.0} {:.2} {}", r.X, r.Y, r.X + r.Width, r.Y + r.Height, e.Opacity()?, clean))
    })
}

/// Takes the content away and makes it again, as Explorer does after some changes.
pub fn renew(vertical: bool) -> windows_core::Result<()> {
    KEEP.with_borrow_mut(|k| {
        let Some((_, source, root)) = k else { return Ok(()) };
        ICONS.set(None);
        *root = XamlReader::Load(&HSTRING::from(markup(vertical)))?.cast()?;
        listen(root)?;
        lay_out(root, vertical)?;
        show(source, root)
    })
}
