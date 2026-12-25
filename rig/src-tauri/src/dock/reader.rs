//! The dock for screen readers (UI Automation). Each group is a toolbar with a button for each
//! thing one can press.
//!
//! Windows asks on threads of its own at any time, so nothing here touches the dock itself: it
//! reads a copy the drawing thread keeps, and leaves a note of what was pressed. Until something
//! asks for the first time no copy is made and none of this costs anything.
#![allow(non_upper_case_globals)]

use crate::taskbar::{inside, Rect};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;
use windows::core::{implement, Error, IUnknown, Interface, Result, BSTR, HRESULT};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_NULL};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    /// Its own within the group, for as long as it is there.
    pub key: String,
    pub name: String,
    pub rect: Rect,
}

/// One group.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub window: isize,
    pub name: String,
    pub rect: Rect,
    pub items: Vec<Item>,
    /// The key of the one the keyboard is on.
    pub chosen: Option<String>,
}

#[derive(Default)]
pub struct Board {
    /// None until the drawing thread has filled it for the first time.
    views: Mutex<Option<Vec<View>>>,
    filled: Condvar,
    heard: AtomicBool,
    pressed: Mutex<Vec<(isize, String)>>,
    /// The drawing thread, to wake it.
    pub thread: AtomicU32,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Board {
    /// Somebody wants to know, so the copy has to be kept.
    pub fn heard(&self) -> bool {
        self.heard.load(Ordering::SeqCst)
    }

    pub fn put(&self, now: Vec<View>) {
        *locked(&self.views) = Some(now);
        self.filled.notify_all();
    }

    pub fn pressed(&self) -> Vec<(isize, String)> {
        if self.heard() { std::mem::take(&mut *locked(&self.pressed)) } else { Vec::new() }
    }

    fn view(&self, window: isize) -> Option<View> {
        let views = locked(&self.views);
        // The first question comes just before the first copy.
        let (views, _) = self.filled.wait_timeout_while(views, Duration::from_millis(300), |v| v.is_none()).unwrap_or_else(|e| e.into_inner());
        views.as_ref()?.iter().find(|v| v.window == window).cloned()
    }
}

/// Something has asked since Ace Rig started.
static ASKED: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
pub static LET_GO: AtomicU32 = AtomicU32::new(0);

/// A window goes. Lets go of what Windows still holds of it for screen readers.
pub fn let_go(window: isize) {
    if ASKED.load(Ordering::SeqCst) {
        unsafe { UiaReturnRawElementProvider(HWND(window as *mut _), WPARAM(0), LPARAM(0), None::<&IRawElementProviderSimple>) };
        #[cfg(test)]
        LET_GO.fetch_add(1, Ordering::SeqCst);
    }
}

/// The answer to WM_GETOBJECT, or None when it was not for this.
pub fn answer(board: &Arc<Board>, window: isize, wp: usize, lp: isize) -> Option<isize> {
    if lp as i32 != UiaRootObjectId {
        return None;
    }
    board.heard.store(true, Ordering::SeqCst);
    ASKED.store(true, Ordering::SeqCst);
    let root: IRawElementProviderSimple = Element { board: board.clone(), window, item: None }.into();
    Some(unsafe { UiaReturnRawElementProvider(HWND(window as *mut _), WPARAM(wp), LPARAM(lp), &root) }.0)
}

/// Tells that the keyboard has gone to another button.
pub fn moved(board: &Arc<Board>, window: isize, item: &str) {
    if board.heard() {
        let now: IRawElementProviderSimple = Element { board: board.clone(), window, item: Some(item.into()) }.into();
        let _ = unsafe { UiaRaiseAutomationEvent(&now, UIA_AutomationFocusChangedEventId) };
    }
}

/// A group, or one button in it.
#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot, IInvokeProvider)]
struct Element {
    board: Arc<Board>,
    window: isize,
    item: Option<String>,
}

/// "Nothing", which is an answer and no failure.
fn nothing<T>() -> Result<T> {
    Err(Error::empty())
}

fn gone() -> Error {
    Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}

impl Element {
    fn other(&self, item: Option<String>) -> Element {
        Element { board: self.board.clone(), window: self.window, item }
    }

    fn view(&self) -> Result<View> {
        self.board.view(self.window).ok_or_else(gone)
    }

    /// The button it stands for.
    fn me(&self, v: &View) -> Result<Option<Item>> {
        match &self.item {
            None => Ok(None),
            Some(key) => v.items.iter().find(|i| i.key == *key).cloned().map(Some).ok_or_else(gone),
        }
    }
}

/// A number of its own for a button: UI Automation tells elements apart by numbers.
fn number(key: &str) -> i32 {
    // FNV-1a.
    let hash = key.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    (hash & 0x7fff_ffff) as i32
}

impl IRawElementProviderSimple_Impl for Element_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        if pattern == UIA_InvokePatternId && self.item.is_some() {
            let me: IInvokeProvider = self.other(self.item.clone()).into();
            return me.cast();
        }
        nothing()
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let v = self.view()?;
        let me = self.me(&v)?;
        let kind = if me.is_some() { UIA_ButtonControlTypeId } else { UIA_ToolBarControlTypeId };
        let name = me.as_ref().map_or(&v.name, |i| &i.name);
        Ok(match property {
            UIA_NamePropertyId => VARIANT::from(BSTR::from(name.as_str())),
            UIA_ControlTypePropertyId => VARIANT::from(kind.0),
            UIA_AutomationIdPropertyId => VARIANT::from(BSTR::from(self.item.as_deref().unwrap_or("dock"))),
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId | UIA_IsEnabledPropertyId => VARIANT::from(true),
            UIA_IsKeyboardFocusablePropertyId => VARIANT::from(me.is_some()),
            UIA_HasKeyboardFocusPropertyId => VARIANT::from(me.is_some() && v.chosen == self.item),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        if self.item.is_some() {
            return nothing();
        }
        unsafe { UiaHostProviderFromHwnd(HWND(self.window as *mut _)) }
    }
}

impl IRawElementProviderFragment_Impl for Element_Impl {
    fn Navigate(&self, to: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let v = self.view()?;
        let at = self.item.as_ref().and_then(|key| v.items.iter().position(|i| i.key == *key));
        let found = match (to, at) {
            (NavigateDirection_Parent, Some(_)) => return Ok(self.other(None).into()),
            (NavigateDirection_FirstChild, None) if self.item.is_none() => v.items.first(),
            (NavigateDirection_LastChild, None) if self.item.is_none() => v.items.last(),
            (NavigateDirection_NextSibling, Some(i)) => v.items.get(i + 1),
            (NavigateDirection_PreviousSibling, Some(i)) => i.checked_sub(1).and_then(|i| v.items.get(i)),
            _ => None,
        };
        found.map(|i| self.other(Some(i.key.clone())).into()).ok_or_else(Error::empty)
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        // The window has its own from Windows.
        let Some(key) = &self.item else { return nothing() };
        unsafe {
            let ids = SafeArrayCreateVector(VT_I4, 0, 2);
            if ids.is_null() {
                return nothing();
            }
            for (n, id) in [UiaAppendRuntimeId as i32, number(key)].iter().enumerate() {
                SafeArrayPutElement(ids, &(n as i32), (id as *const i32).cast())?;
            }
            Ok(ids)
        }
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let v = self.view()?;
        let r = self.me(&v)?.map_or(v.rect, |i| i.rect);
        Ok(UiaRect { left: r.0 as f64, top: r.1 as f64, width: (r.2 - r.0) as f64, height: (r.3 - r.1) as f64 })
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        nothing()
    }

    fn SetFocus(&self) -> Result<()> {
        // The keyboard comes to the dock by its shortcut only.
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.other(None).into())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Element_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let v = self.view()?;
        let at = v.items.iter().find(|i| inside((x as i32, y as i32), i.rect)).map(|i| i.key.clone());
        Ok(self.other(at).into())
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let chosen = self.view()?.chosen;
        if chosen.is_none() {
            return nothing();
        }
        Ok(self.other(chosen).into())
    }
}

impl IInvokeProvider_Impl for Element_Impl {
    fn Invoke(&self) -> Result<()> {
        let Some(key) = &self.item else { return Err(gone()) };
        locked(&self.board.pressed).push((self.window, key.clone()));
        unsafe { PostThreadMessageW(self.board.thread.load(Ordering::SeqCst), WM_NULL, 0, 0) };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board() -> Arc<Board> {
        let b = Arc::new(Board::default());
        let item = |key: &str, x| Item { key: key.into(), name: format!("The {key}"), rect: (x, 0, x + 40, 40) };
        b.put(vec![View { window: 7, name: "Apps".into(), rect: (0, 0, 100, 40), items: vec![item("start", 10), item("mail", 55)], chosen: Some("mail".into()) }]);
        b.heard.store(true, Ordering::SeqCst);
        b
    }

    fn name(e: &IRawElementProviderFragment) -> String {
        let e: IRawElementProviderSimple = e.cast().unwrap();
        BSTR::try_from(&unsafe { e.GetPropertyValue(UIA_NamePropertyId) }.unwrap()).unwrap().to_string()
    }

    #[test]
    fn a_reader_walks_through_the_buttons_and_presses_one() {
        let b = board();
        let root: IRawElementProviderFragment = Element { board: b.clone(), window: 7, item: None }.into();
        unsafe {
            assert_eq!(name(&root), "Apps");
            let first = root.Navigate(NavigateDirection_FirstChild).unwrap();
            assert_eq!(name(&first), "The start");
            let second = first.Navigate(NavigateDirection_NextSibling).unwrap();
            assert_eq!(name(&second), "The mail");
            assert!(second.Navigate(NavigateDirection_NextSibling).is_err());
            assert_eq!(name(&second.Navigate(NavigateDirection_Parent).unwrap()), "Apps");
            assert_eq!(second.BoundingRectangle().unwrap(), UiaRect { left: 55.0, top: 0.0, width: 40.0, height: 40.0 });
            let whole: IRawElementProviderFragmentRoot = root.cast().unwrap();
            assert_eq!(name(&whole.ElementProviderFromPoint(20.0, 20.0).unwrap()), "The start");
            assert_eq!(name(&whole.GetFocus().unwrap()), "The mail");
            let press: IRawElementProviderSimple = second.cast().unwrap();
            press.GetPatternProvider(UIA_InvokePatternId).unwrap().cast::<IInvokeProvider>().unwrap().Invoke().unwrap();
            assert_eq!(b.pressed(), [(7, "mail".to_string())]);
            // A button that has gone says so instead of being another.
            b.put(vec![View { window: 7, ..View::default() }]);
            assert!(press.GetPropertyValue(UIA_NamePropertyId).is_err());
        }
    }

    #[test]
    fn nobody_asked_means_no_copy_is_wanted() {
        let b = Arc::new(Board::default());
        assert!(!b.heard() && b.pressed().is_empty());
        assert!(answer(&b, 7, 0, 0).is_none() && !b.heard());
        assert_ne!(number("start"), number("mail"));
    }
}