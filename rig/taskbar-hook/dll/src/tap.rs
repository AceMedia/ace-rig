//! The way into the taskbar's XAML: Windows' own XAML diagnostics (xamlOM.h), the interface
//! Visual Studio's Live Visual Tree uses. It is asked once for the elements there are, and
//! let go of again.
#![allow(non_snake_case)]

use crate::{guarded, Inside};
use std::ffi::c_void;
use std::sync::atomic::{AtomicI32, Ordering::*};
use std::sync::Mutex;
use taskbar_hook::proto::wide;
use windows_core::{ComObject, implement, interface, IInspectable, IUnknown, IUnknown_Vtbl, Interface, BOOL, GUID, HRESULT};
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::System::Threading::{GetCurrentProcessId, Sleep};

const CLSID: GUID = GUID::from_u128(0x6b1f0f5e_3c0b_4c55_9a57_2f1c6c1b7a11);
const S_OK: HRESULT = HRESULT(0);
const E_FAIL: HRESULT = HRESULT(0x8000_4005_u32 as i32);
const E_POINTER: HRESULT = HRESULT(0x8000_4003_u32 as i32);
const CLASS_E_CLASSNOTAVAILABLE: HRESULT = HRESULT(0x8004_0111_u32 as i32);
const NOT_FOUND: HRESULT = HRESULT(0x8007_0490_u32 as i32);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Relation {
    parent: u64,
    child: u64,
    index: u32,
}
/// Strings are the caller's, and are not looked at here.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Element {
    handle: u64,
    file: *const u16,
    line: u32,
    column: u32,
    position: u32,
    hash: *const u16,
    class: *const u16,
    name: *const u16,
    children: u32,
}

#[interface("00000001-0000-0000-c000-000000000046")]
unsafe trait IClassFactory: IUnknown {
    fn CreateInstance(&self, outer: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    fn LockServer(&self, lock: BOOL) -> HRESULT;
}
#[interface("fc4801a3-2ba9-11cf-a229-00aa003d7352")]
unsafe trait IObjectWithSite: IUnknown {
    fn SetSite(&self, site: *mut c_void) -> HRESULT;
    fn GetSite(&self, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}
#[interface("AA7A8931-80E4-4FEC-8F3B-553F87B4966E")]
unsafe trait IVisualTreeServiceCallback: IUnknown {
    fn OnVisualTreeChange(&self, relation: Relation, element: Element, change: i32) -> HRESULT;
}
#[interface("BAD9EB88-AE77-4397-B948-5FA2DB0A19EA")]
unsafe trait IVisualTreeServiceCallback2: IVisualTreeServiceCallback {
    fn OnElementStateChanged(&self, element: u64, state: i32, context: *const u16) -> HRESULT;
}
/// Only the first methods: nothing after them is called.
#[interface("A593B11A-D17F-48BB-8F66-83910731C8A5")]
unsafe trait IVisualTreeService: IUnknown {
    fn AdviseVisualTreeChange(&self, callback: *mut c_void) -> HRESULT;
    fn UnadviseVisualTreeChange(&self, callback: *mut c_void) -> HRESULT;
}
#[interface("18C9E2B6-3F43-4116-9F2B-FF935D7770D2")]
unsafe trait IXamlDiagnostics: IUnknown {
    fn GetDispatcher(&self, out: *mut *mut c_void) -> HRESULT;
    fn GetUiLayer(&self, out: *mut *mut c_void) -> HRESULT;
    fn GetApplication(&self, out: *mut *mut c_void) -> HRESULT;
    fn GetIInspectableFromHandle(&self, handle: u64, out: *mut *mut c_void) -> HRESULT;
}

/// COM objects of ours that someone still holds.
pub static OBJECTS: AtomicI32 = AtomicI32::new(0);
struct Counted;
impl Counted {
    fn new() -> Self {
        OBJECTS.fetch_add(1, SeqCst);
        Counted
    }
}
impl Drop for Counted {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, SeqCst);
    }
}

/// What the diagnostics gave us. Kept as long as this load lasts.
struct Site(IUnknown);
unsafe impl Send for Site {}
static SITE: Mutex<Option<Site>> = Mutex::new(None);

#[implement(IClassFactory)]
struct Factory(Counted);
impl IClassFactory_Impl for Factory_Impl {
    unsafe fn CreateInstance(&self, outer: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        let _inside = Inside::enter();
        if out.is_null() || iid.is_null() || !outer.is_null() {
            return E_POINTER;
        }
        guarded(|| {
            let tap: IUnknown = Tap(Counted::new()).into();
            tap.query(iid, out)
        })
        .unwrap_or(E_FAIL)
    }
    unsafe fn LockServer(&self, _: BOOL) -> HRESULT {
        S_OK
    }
}

#[implement(IObjectWithSite)]
struct Tap(Counted);
impl IObjectWithSite_Impl for Tap_Impl {
    unsafe fn SetSite(&self, site: *mut c_void) -> HRESULT {
        let _inside = Inside::enter();
        guarded(|| {
            *SITE.lock().unwrap_or_else(|e| e.into_inner()) = IUnknown::from_raw_borrowed(&site).cloned().map(Site);
            S_OK
        })
        .unwrap_or(E_FAIL)
    }
    unsafe fn GetSite(&self, _: *const GUID, out: *mut *mut c_void) -> HRESULT {
        if !out.is_null() {
            *out = std::ptr::null_mut();
        }
        E_FAIL
    }
}

#[implement(IVisualTreeServiceCallback2, IVisualTreeServiceCallback)]
struct Listener {
    seen: Mutex<Vec<(u64, u64)>>,
    _count: Counted,
}
impl IVisualTreeServiceCallback_Impl for Listener_Impl {
    unsafe fn OnVisualTreeChange(&self, relation: Relation, element: Element, change: i32) -> HRESULT {
        let _inside = Inside::enter();
        guarded(|| {
            if change == 0 {
                self.seen.lock().unwrap_or_else(|e| e.into_inner()).push((element.handle, relation.parent));
            }
        });
        S_OK
    }
}

impl IVisualTreeServiceCallback2_Impl for Listener_Impl {
    unsafe fn OnElementStateChanged(&self, _: u64, _: i32, _: *const u16) -> HRESULT {
        S_OK
    }
}

/// # Safety
/// Called by COM.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(class: *const GUID, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let _inside = Inside::enter();
    if class.is_null() || iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    *out = std::ptr::null_mut();
    if *class != CLSID {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    guarded(|| {
        let f: IUnknown = Factory(Counted::new()).into();
        f.query(iid, out)
    })
    .unwrap_or(E_FAIL)
}

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    HRESULT(if OBJECTS.load(SeqCst) == 0 { 0 } else { 1 })
}

type Initialize = unsafe extern "system" fn(*const u16, u32, *const u16, *const u16, GUID, *const u16) -> HRESULT;

/// Connects to the XAML of this process. Called on the worker thread.
pub fn connect(module: *mut c_void) -> Result<(), String> {
    unsafe {
        let xaml = GetModuleHandleW(wide("Windows.UI.Xaml.dll").as_ptr());
        if xaml.is_null() {
            return Err("This taskbar has no XAML.".into());
        }
        let f = GetProcAddress(xaml, c"InitializeXamlDiagnosticsEx".as_ptr().cast()).ok_or("Windows has no XAML diagnostics.")?;
        let f: Initialize = std::mem::transmute(f);
        let mut path = [0u16; 1024];
        let n = GetModuleFileNameW(module, path.as_mut_ptr(), 1024);
        if n == 0 || n >= 1024 {
            return Err("The library's own path is not known.".into());
        }
        // Each connection needs a name of its own; other tools may hold the first ones.
        for i in 1..=1000 {
            let name = wide(&format!("VisualDiagConnection{i}"));
            let r = f(name.as_ptr(), GetCurrentProcessId(), std::ptr::null(), path.as_ptr(), CLSID, std::ptr::null());
            if r == NOT_FOUND {
                continue;
            }
            if r.is_err() {
                return Err(format!("XAML diagnostics answered {:#010x}.", r.0));
            }
            // The site comes on the taskbar's thread, a moment later.
            for _ in 0..100 {
                if connected() {
                    return Ok(());
                }
                Sleep(20);
            }
            return Err("XAML diagnostics did not connect.".into());
        }
        Err("XAML diagnostics are not available.".into())
    }
}

fn site() -> Option<IUnknown> {
    SITE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|s| s.0.clone())
}

pub fn connected() -> bool {
    site().is_some()
}

/// Lets go of the diagnostics.
pub fn disconnect() {
    let s = SITE.lock().unwrap_or_else(|e| e.into_inner()).take();
    drop(s);
}

/// The handles of all elements there are now. Called on the worker thread.
pub fn elements() -> Result<Vec<u64>, String> {
    let service: IVisualTreeService = site().ok_or("Not connected.")?.cast().map_err(|e| e.to_string())?;
    let listener = ComObject::new(Listener { seen: Mutex::default(), _count: Counted::new() });
    let callback: IVisualTreeServiceCallback = listener.to_interface();
    unsafe {
        // Answers with every element that exists before it returns.
        let r = service.AdviseVisualTreeChange(callback.as_raw());
        Sleep(300);
        windows_sys::Win32::System::Threading::Sleep(300);
        let _ = service.UnadviseVisualTreeChange(callback.as_raw());
        r.ok().map_err(|e| e.to_string())?;
    }
    let seen = std::mem::take(&mut *listener.seen.lock().unwrap_or_else(|e| e.into_inner()));
    Ok(seen.into_iter().map(|(h, _)| h).collect())
}

/// The element behind a handle. Called on the XAML's own thread.
pub fn element(handle: u64) -> Option<IInspectable> {
    let d: IXamlDiagnostics = site()?.cast().ok()?;
    let mut out = std::ptr::null_mut();
    unsafe {
        d.GetIInspectableFromHandle(handle, &mut out).ok().ok()?;
        (!out.is_null()).then(|| IInspectable::from_raw(out))
    }
}
