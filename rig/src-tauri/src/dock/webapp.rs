//! Firefox's web apps. Firefox makes the icon of one from the small picture it has for the tab,
//! often 16 points, and only stretches it, so that is all Windows has to show. The site's own
//! large picture lies in the same profile, in Firefox's store of icons, and is taken from there.
//!
//! Only for an app of Firefox's own list, only the picture of the page that app opens, and
//! nothing is written, locked or asked of the internet.

use super::pixels::Pixels;
use std::collections::BTreeSet;
use std::ffi::{c_char, c_int, c_void, CString};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

/// Ids that Firefox gives its web apps: 8-4-4-4-12 of 0 to f.
fn is_firefox_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12]) && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// The site's picture for one of Firefox's web apps, if it has a larger one than for a tab.
pub fn picture(id: &str) -> Option<Pixels> {
    if !is_firefox_id(id) {
        return None;
    }
    let found = picture_in(&PathBuf::from(std::env::var_os("APPDATA")?).join(r"Mozilla\Firefox\Profiles"), id);
    note(id, found.is_none());
    found
}

/// Web apps whose site had no picture in the store when it was last looked at.
static MISSING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn note(id: &str, none: bool) {
    let mut all = MISSING.lock().unwrap_or_else(|e| e.into_inner());
    if none {
        all.insert(id.into());
    } else {
        all.remove(id);
    }
}

/// Whether it is worth looking again later. Firefox writes to a file beside its store first, which
/// is not read here, so the picture of a new web app can be a while in coming.
pub fn missing(id: &str) -> bool {
    MISSING.lock().unwrap_or_else(|e| e.into_inner()).contains(id)
}

fn picture_in(profiles: &Path, id: &str) -> Option<Pixels> {
    std::fs::read_dir(profiles).ok()?.flatten().find_map(|profile| {
        let profile = profile.path();
        let page = page_of(&std::fs::read_to_string(profile.join(r"taskbartabs\taskbartabs.json")).ok()?, id)?;
        largest(&profile.join("favicons.sqlite"), &page).as_deref().and_then(Pixels::from_png)
    })
}

/// The page that a web app opens, as Firefox's list of them has it.
fn page_of(list: &str, id: &str) -> Option<String> {
    let list: serde_json::Value = serde_json::from_str(list).ok()?;
    let app = list["taskbarTabs"].as_array()?.iter().find(|t| t["id"].as_str().is_some_and(|i| i.eq_ignore_ascii_case(id)))?;
    let page = app["startUrl"].as_str()?;
    let site = page.strip_prefix("https://")?;
    // A page has a path in Firefox's store, if only the first stroke.
    Some(if site.contains(['/', '?', '#']) { page.into() } else { format!("{page}/") })
}

/// The number Firefox's store finds a page by.
fn page_number(url: &str) -> i64 {
    const MOST: usize = 1500;
    let of = |text: &str| text.bytes().take(MOST).fold(0u32, |h, b| 0x9e37_79b9u32.wrapping_mul(h.rotate_left(5) ^ b as u32));
    let scheme = url.split(':').next().unwrap_or("");
    ((of(scheme) as i64 & 0xffff) << 32) + of(url) as i64
}

/// The largest PNG that a store has for a page.
fn largest(store: &Path, page: &str) -> Option<Vec<u8>> {
    const ASK: &str = "SELECT i.data FROM moz_pages_w_icons p JOIN moz_icons_to_pages t ON t.page_id = p.id JOIN moz_icons i ON i.id = t.icon_id \
        WHERE p.page_url_hash = ?1 AND p.page_url = ?2 AND i.width BETWEEN 17 AND 1024 AND substr(i.data, 2, 3) = CAST('PNG' AS BLOB) ORDER BY i.width DESC, i.id DESC LIMIT 1";
    const TRIES: u32 = 3;
    if !store.is_file() {
        return None;
    }
    let sql = Sql::get()?;
    for _ in 0..TRIES {
        // It is read without a lock, so Firefox is never held up. If it writes at that very
        // moment, the answer is a mistake, and the next one is right.
        match sql.ask(store, ASK, page_number(page), page) {
            Ok(found) => return found,
            Err(()) => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
    None
}

type Handle = *mut c_void;

/// The few calls that are needed of the SQLite that is a part of Windows. It is loaded when it is
/// first asked for, so an app of no browser costs nothing, and a Windows without it does no harm.
#[derive(Clone, Copy)]
struct Sql {
    open: unsafe extern "C" fn(*const c_char, *mut Handle, c_int, *const c_char) -> c_int,
    close: unsafe extern "C" fn(Handle) -> c_int,
    prepare: unsafe extern "C" fn(Handle, *const c_char, c_int, *mut Handle, *mut *const c_char) -> c_int,
    bind_number: unsafe extern "C" fn(Handle, c_int, i64) -> c_int,
    bind_text: unsafe extern "C" fn(Handle, c_int, *const c_char, c_int, isize) -> c_int,
    step: unsafe extern "C" fn(Handle) -> c_int,
    blob: unsafe extern "C" fn(Handle, c_int) -> *const c_void,
    bytes: unsafe extern "C" fn(Handle, c_int) -> c_int,
    finalize: unsafe extern "C" fn(Handle) -> c_int,
}

const READ_ONLY: c_int = 0x1;
const URI: c_int = 0x40;
const ROW: c_int = 100;
const DONE: c_int = 101;
/// What is bound may go as soon as the call is over: SQLite takes a copy.
const COPY: isize = -1;

impl Sql {
    fn get() -> Option<Sql> {
        static FOUND: OnceLock<Option<Sql>> = OnceLock::new();
        *FOUND.get_or_init(|| unsafe {
            let lib = LoadLibraryExW(super::shell::wide("winsqlite3.dll").as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if lib.is_null() {
                return None;
            }
            macro_rules! call {
                ($name:literal) => {
                    // Its shape is that of the field it goes into, as SQLite has it.
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, _>(GetProcAddress(lib, concat!($name, "\0").as_ptr())?)
                };
            }
            Some(Sql {
                open: call!("sqlite3_open_v2"),
                close: call!("sqlite3_close_v2"),
                prepare: call!("sqlite3_prepare_v2"),
                bind_number: call!("sqlite3_bind_int64"),
                bind_text: call!("sqlite3_bind_text"),
                step: call!("sqlite3_step"),
                blob: call!("sqlite3_column_blob"),
                bytes: call!("sqlite3_column_bytes"),
                finalize: call!("sqlite3_finalize"),
            })
        })
    }

    /// The first field of the first row. `Ok(None)` when there is no row.
    fn ask(&self, store: &Path, what: &str, number: i64, text: &str) -> Result<Option<Vec<u8>>, ()> {
        let (name, what) = (CString::new(uri(store)).map_err(|_| ())?, CString::new(what).map_err(|_| ())?);
        let (mut db, mut q) = (std::ptr::null_mut(), std::ptr::null_mut());
        unsafe {
            let mut found = Err(());
            if (self.open)(name.as_ptr(), &mut db, READ_ONLY | URI, std::ptr::null()) == 0
                && (self.prepare)(db, what.as_ptr(), -1, &mut q, std::ptr::null_mut()) == 0
                && (self.bind_number)(q, 1, number) == 0
                && (self.bind_text)(q, 2, text.as_ptr().cast(), text.len() as c_int, COPY) == 0
            {
                found = match (self.step)(q) {
                    ROW => {
                        let (at, len) = ((self.blob)(q, 0), (self.bytes)(q, 0));
                        Ok((!at.is_null() && len > 0).then(|| std::slice::from_raw_parts(at.cast::<u8>(), len as usize).to_vec()))
                    }
                    DONE => Ok(None),
                    _ => Err(()),
                };
            }
            // Both take nothing at all as well, which is what a call that failed leaves.
            (self.finalize)(q);
            (self.close)(db);
            found
        }
    }
}

/// A file as SQLite takes it to read it and leave no trace: no lock, and no files beside it.
fn uri(file: &Path) -> String {
    let path = file.to_string_lossy().replace('\\', "/").replace('%', "%25").replace('?', "%3f").replace('#', "%23");
    format!("file:///{path}?immutable=1")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "5d24ade8-b67c-470e-9368-2d14cb0d3e95";

    fn list(page: &str) -> String {
        serde_json::json!({ "taskbarTabs": [{ "id": "00000000-0000-0000-0000-000000000000", "startUrl": "https://other.test" }, { "id": ID, "startUrl": page }] }).to_string()
    }

    fn png(side: u32) -> Vec<u8> {
        crate::debug_link::png(side, side, &[200, 0, 0, 255].repeat((side * side) as usize))
    }

    #[test]
    fn only_ids_of_firefox_are_looked_for() {
        assert!(is_firefox_id(ID));
        for other in ["", "Chrome", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "5d24ade8-b67c-470e-9368-2d14cb0d3e9", "zd24ade8-b67c-470e-9368-2d14cb0d3e95", r"c:\a.exe"] {
            assert!(!is_firefox_id(other), "{other}");
        }
    }

    #[test]
    fn a_picture_that_was_missing_is_looked_for_until_it_is_there() {
        assert!(!missing("test-id"));
        note("test-id", true);
        assert!(missing("test-id") && !missing("other"));
        note("test-id", false);
        assert!(!missing("test-id"));
    }

    #[test]
    fn the_page_of_an_app_is_as_the_store_has_it() {
        let of = |page: &str| page_of(&list(page), &ID.to_uppercase());
        assert_eq!(of("https://www.youtube.com").as_deref(), Some("https://www.youtube.com/"));
        assert_eq!(of("https://a.test/?source=pwa").as_deref(), Some("https://a.test/?source=pwa"));
        assert_eq!(of("file:///C:/secret"), None);
        assert_eq!(page_of(&list("https://a.test"), "11111111-0000-0000-0000-000000000000"), None);
        assert_eq!((page_of("", ID), page_of("[]", ID), page_of(r#"{"taskbarTabs":{}}"#, ID)), (None, None, None));
    }

    #[test]
    fn a_path_with_signs_in_it_is_still_that_path() {
        assert_eq!(uri(Path::new(r"C:\a b\50%#1?\x.sqlite")), "file:///C:/a b/50%25%231%3f/x.sqlite?immutable=1");
    }

    /// A store as Firefox makes it, made with the same SQLite it is read with.
    #[test]
    fn the_largest_picture_of_the_page_is_taken_and_nothing_is_left_behind() {
        let Some(sql) = Sql::get() else { panic!("Windows has SQLite") };
        let dir = std::env::temp_dir().join(format!("ace-rig-webapp-{}", std::process::id()));
        let profile = dir.join("one #1.default");
        std::fs::create_dir_all(profile.join("taskbartabs")).unwrap();
        std::fs::create_dir_all(dir.join("empty")).unwrap();
        std::fs::write(profile.join(r"taskbartabs\taskbartabs.json"), list("https://www.site.test")).unwrap();
        // Without a store there is none, and that is no mistake.
        assert_eq!(picture_in(&dir, ID), None);

        let hex = |b: &[u8]| b.iter().map(|v| format!("{v:02x}")).collect::<String>();
        let page = |id: u32, url: &str| format!("INSERT INTO moz_pages_w_icons VALUES ({id}, '{url}', {})", page_number(url));
        let icon = |id: u32, width: u32, data: &[u8], of: u32| [format!("INSERT INTO moz_icons VALUES ({id}, {width}, x'{}')", hex(data)), format!("INSERT INTO moz_icons_to_pages VALUES ({of}, {id})")];
        let mut all = vec![
            "CREATE TABLE moz_icons (id INTEGER PRIMARY KEY, width INTEGER, data BLOB)".to_string(),
            "CREATE TABLE moz_pages_w_icons (id INTEGER PRIMARY KEY, page_url TEXT, page_url_hash INTEGER)".into(),
            "CREATE TABLE moz_icons_to_pages (page_id INTEGER, icon_id INTEGER)".into(),
            page(1, "https://www.site.test/"),
            page(2, "https://www.site.test/private"),
        ];
        all.extend(icon(1, 16, &png(16), 1));
        all.extend(icon(2, 96, &png(96), 1));
        all.extend(icon(3, 32, &png(32), 1));
        // A drawing instead of a picture, which Firefox gives the largest size there is, one that
        // says it is a picture and is none, and that of another page.
        all.extend(icon(4, 65_535, b"<svg/>", 1));
        all.extend(icon(5, 200, b"RIFFWEBP", 1));
        all.extend(icon(6, 192, &png(192), 2));
        let store = profile.join("favicons.sqlite");
        let name = CString::new(store.to_string_lossy().as_bytes()).unwrap();
        unsafe {
            let mut db = std::ptr::null_mut();
            assert_eq!((sql.open)(name.as_ptr(), &mut db, 0x2 | 0x4, std::ptr::null()), 0);
            for line in all {
                let (what, mut q) = (CString::new(line.clone()).unwrap(), std::ptr::null_mut());
                assert_eq!((sql.prepare)(db, what.as_ptr(), -1, &mut q, std::ptr::null_mut()), 0, "{line}");
                assert_eq!((sql.step)(q), DONE, "{line}");
                (sql.finalize)(q);
            }
            (sql.close)(db);
        }
        let before = std::fs::metadata(&store).unwrap().modified().unwrap();
        assert_eq!(picture_in(&dir, ID).map(|p| p.width), Some(96));
        assert_eq!(largest(&store, "https://www.nobody.test/"), None);
        assert_eq!(std::fs::metadata(&store).unwrap().modified().unwrap(), before);
        assert_eq!(std::fs::read_dir(&profile).unwrap().count(), 2, "no lock or journal beside it");
        // Not a store at all.
        std::fs::write(&store, b"nothing of the kind").unwrap();
        assert_eq!(picture_in(&dir, ID), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_page_has_the_number_firefox_gives_it() {
        // Read from a real store.
        assert_eq!(page_number("https://www.youtube.com/"), 47_360_296_250_519);
    }
}