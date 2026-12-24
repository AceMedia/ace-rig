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
        let e: FrameworkElement = root.FindName(&HSTRING::from(name))?.cast()?;
        FrameworkElementAutomationPeer::CreateInstanceWithOwner(&e)?.ShowContextMenu()
    })
}

thread_local! {
    static KEEP: RefCell<Option<(WindowsXamlManager, DesktopWindowXamlSource, FrameworkElement)>> = const { RefCell::new(None) };
}

/// Five icons of 44 px, and a tray of 200 px at the end. The outermost element has a fixed
/// thickness, as Explorer's may have.
fn markup(vertical: bool) -> String {
    // Or it is one further in that has it.
    let nested = std::env::args().any(|a| a == "--nested");
    let (fixed, along, icon, icons, tray) = if vertical {
        ("Width='48'", "Vertical", "Width='40' Height='44'", "HorizontalAlignment='Center' VerticalAlignment='Center'", "HorizontalAlignment='Stretch' VerticalAlignment='Bottom' Height='200'")
    } else {
        ("Height='48'", "Horizontal", "Width='44' Height='40'", "HorizontalAlignment='Center' VerticalAlignment='Center'", "HorizontalAlignment='Right' VerticalAlignment='Stretch' Width='200'")
    };
    let (fixed, inner) = if nested { ("", fixed) } else { (fixed, "") };
    let buttons: String = (0..5).map(|i| format!("<Button x:Name='Icon{i}' {icon} Padding='0' Content='{i}'/>")).collect();
    format!(
        "<Grid xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml' x:Name='Taskbar_TaskbarFrame' {fixed}>
           <Grid x:Name='RootGrid' {inner}>
             <Grid x:Name='Taskbar_TaskbarBackground'>
               <Rectangle x:Name='BackgroundFill' Fill='#FF202020'/>
             </Grid>
             <StackPanel x:Name='TaskbarFrameRepeater' Orientation='{along}' {icons}>{buttons}</StackPanel>
             <Grid x:Name='SystemTray_SystemTrayFrame' {tray}><Button x:Name='Clock' Content='12:00'/></Grid>
           </Grid>
         </Grid>"
    )
}

pub fn start(parent: HWND, vertical: bool) -> windows_core::Result<HWND> {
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
    source.SetContent(&root)?;
    KEEP.set(Some((manager, source, root)));
    Ok(w)
}

/// What a test wants to know about an element: its place in the island and how it is drawn.
pub fn look(name: &str) -> windows_core::Result<String> {
    KEEP.with_borrow(|k| {
        let Some((_, _, root)) = k else { return Ok("no island".into()) };
        let e: FrameworkElement = root.FindName(&HSTRING::from(name))?.cast()?;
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
        *root = XamlReader::Load(&HSTRING::from(markup(vertical)))?.cast()?;
        listen(root)?;
        source.SetContent(&*root)
    })
}
