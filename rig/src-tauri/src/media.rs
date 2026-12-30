//! What plays on this PC, whichever app plays it: Windows keeps one list for every app that
//! tells it (music players, video players, a browser's tabs, web apps such as YouTube Music),
//! and this reads all of it, not only the one in front. The dashboard's Now playing tile shows
//! it and sends presses back. An app that tells Windows nothing is not on the list.

use serde::Serialize;
use tauri::{AppHandle, Emitter, WebviewWindow};

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Player {
    /// Windows' name for the app, which a press is sent back with.
    pub id: String,
    pub app: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    /// The one Windows' own media keys would go to.
    pub current: bool,
    pub can_toggle: bool,
    pub can_back: bool,
    pub can_next: bool,
    /// Seconds, where the app says. A browser often does not. While it plays, this has moved on
    /// from what the app last said by the time since.
    pub position_s: Option<f64>,
    pub length_s: Option<f64>,
    /// The place the app itself last said, and when that was while it plays, in whole seconds.
    #[serde(skip)]
    pub told: Option<(i64, i64)>,
}

/// Windows counts time in these.
const TICKS: f64 = 1e7;

/// Where a track is now, from where it was at `told`. Both times are Windows' own. An app that
/// says no time, or one that cannot be right, leaves the place as it is.
fn moved(at: f64, told: i64, now: i64, length: f64) -> f64 {
    let since = now.saturating_sub(told) as f64 / TICKS;
    let since = if (0.0..=6.0 * 3600.0).contains(&since) { since } else { 0.0 };
    (at + since).clamp(0.0, length)
}

/// A name for an app that Windows has none for, from its id: `chrome.exe` or a path to one.
/// A web app's id is its site and a code, of which the site is kept.
pub fn name_from_id(id: &str) -> String {
    let leaf = id.rsplit(['\\', '/']).next().unwrap_or(id);
    let stem = leaf.strip_suffix(".exe").or_else(|| leaf.strip_suffix(".EXE")).unwrap_or(leaf);
    let stem = stem.split('!').next().unwrap_or(stem);
    match stem.to_lowercase().as_str() {
        "chrome" => return "Google Chrome".into(),
        "msedge" => return "Microsoft Edge".into(),
        "firefox" => return "Firefox".into(),
        "spotify" => return "Spotify".into(),
        "vlc" => return "VLC".into(),
        // What WSL's apps play through.
        "msrdc" => return "WSL".into(),
        "" => return "An app".into(),
        _ => {}
    }
    // "music.youtube.com-1A2B3C" and the like.
    let site = stem.rsplit_once('-').filter(|(a, b)| a.contains('.') && b.len() >= 4 && b.chars().all(|c| c.is_ascii_alphanumeric())).map_or(stem, |(a, _)| a);
    let mut out = String::new();
    for (i, c) in site.chars().enumerate() {
        out.extend(if i == 0 { c.to_uppercase().collect::<Vec<_>>() } else { vec![c] });
    }
    out
}

/// The current one first, then those that play, then the rest, each group as Windows had it.
/// One with nothing to say and nothing playing is left out.
pub fn in_order(mut all: Vec<Player>) -> Vec<Player> {
    all.retain(|p| p.playing || !p.title.is_empty());
    all.sort_by_key(|p| (!p.current, !p.playing));
    all
}

/// What to compare to tell whether anything a tile shows has changed. The place in a track
/// moves all the time, so only what the app itself says of it counts: `told`.
fn seen(all: &[Player]) -> Vec<Player> {
    all.iter().map(|p| Player { position_s: None, ..p.clone() }).collect()
}

#[cfg(windows)]
mod os {
    use super::*;
    use crate::dock::lanes::Asker;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::OnceLock;
    use std::time::Duration;
    use windows::Media::Control::{GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Sessions, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status};

    fn sessions() -> windows::core::Result<Sessions> {
        crate::dock::shell::keep_com()?;
        Sessions::RequestAsync()?.join()
    }

    fn id_of(s: &Session) -> String {
        s.SourceAppUserModelId().map(|i| i.to_string()).unwrap_or_default()
    }

    /// The time as Windows counts it, from the year 1601.
    fn now_ticks() -> i64 {
        const TO_1970: u64 = 11_644_473_600;
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| ((d.as_secs_f64() + TO_1970 as f64) * TICKS) as i64)
    }

    /// An app that hangs holds up only the thread that asks, and there is one of those.
    pub fn players() -> Vec<Player> {
        static ONE: OnceLock<Asker<Option<Vec<Player>>>> = OnceLock::new();
        let one = ONE.get_or_init(|| {
            let mut kept: Option<Sessions> = None;
            let mut names: HashMap<String, String> = HashMap::new();
            Asker::new("media-look", move || {
                kept = kept.take().or_else(|| sessions().ok());
                let now = kept.as_ref().and_then(|all| look(all, &mut names).ok());
                if now.is_none() {
                    // The service behind it may have started anew.
                    kept = None;
                }
                now
            })
        });
        one.get(Duration::from_millis(400), Duration::from_secs(5)).flatten().unwrap_or_default()
    }

    fn look(all: &Sessions, names: &mut HashMap<String, String>) -> windows::core::Result<Vec<Player>> {
        let front = all.GetCurrentSession().ok().map(|s| id_of(&s));
        let mut out = Vec::new();
        for s in all.GetSessions()? {
            let id = id_of(&s);
            let app = names.entry(id.clone()).or_insert_with(|| crate::dock::shell::name(&id).unwrap_or_else(|| name_from_id(&id))).clone();
            let mut p = Player { current: front.as_deref() == Some(id.as_str()), id, app, ..Player::default() };
            // One app that will not say is no reason to lose the others.
            if let Ok(about) = s.TryGetMediaPropertiesAsync().and_then(|a| a.join()) {
                p.title = about.Title().map(|t| t.to_string()).unwrap_or_default();
                p.artist = about.Artist().map(|t| t.to_string()).unwrap_or_default();
                p.album = about.AlbumTitle().map(|t| t.to_string()).unwrap_or_default();
            }
            if let Ok(now) = s.GetPlaybackInfo() {
                p.playing = now.PlaybackStatus().is_ok_and(|v| v == Status::Playing);
                if let Ok(can) = now.Controls() {
                    p.can_toggle = can.IsPlayPauseToggleEnabled().unwrap_or(false) || can.IsPlayEnabled().unwrap_or(false) || can.IsPauseEnabled().unwrap_or(false);
                    p.can_back = can.IsPreviousEnabled().unwrap_or(false);
                    p.can_next = can.IsNextEnabled().unwrap_or(false);
                }
            }
            if let Ok(t) = s.GetTimelineProperties() {
                let secs = |v: windows::core::Result<windows::Foundation::TimeSpan>| v.ok().map(|v| v.Duration as f64 / 1e7);
                if let (Some(from), Some(to), Some(at)) = (secs(t.StartTime()), secs(t.EndTime()), secs(t.Position())) {
                    if to - from > 0.0 {
                        let (at, length) = ((at - from).clamp(0.0, to - from), to - from);
                        let told = t.LastUpdatedTime().map_or(0, |d| d.UniversalTime);
                        p.length_s = Some(length);
                        p.position_s = Some(if p.playing { moved(at, told, now_ticks(), length) } else { at });
                        p.told = Some((at as i64, if p.playing { told / TICKS as i64 } else { 0 }));
                    }
                }
            }
            out.push(p);
        }
        Ok(in_order(out))
    }

    /// Not by way of the thread that looks, which may be stuck. One press at a time, so that a
    /// player that hangs holds one thread and no more.
    pub fn press(id: String, what: String) -> Result<(), String> {
        static PRESSING: AtomicBool = AtomicBool::new(false);
        const SILENT: &str = "The app that plays does not answer.";
        if PRESSING.swap(true, Ordering::SeqCst) {
            return Err(SILENT.into());
        }
        let (tell, told) = std::sync::mpsc::channel();
        let made = std::thread::Builder::new().name("media-press".into()).spawn(move || {
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            }
            let play = || -> windows::core::Result<Option<bool>> {
                let Some(s) = sessions()?.GetSessions()?.into_iter().find(|s| id_of(s) == id) else { return Ok(None) };
                match what.as_str() {
                    "back" => s.TrySkipPreviousAsync()?.join(),
                    "next" => s.TrySkipNextAsync()?.join(),
                    _ => s.TryTogglePlayPauseAsync()?.join(),
                }
                .map(Some)
            };
            let done = play();
            PRESSING.store(false, Ordering::SeqCst);
            let _ = tell.send(done.ok().flatten());
        });
        if made.is_err() {
            PRESSING.store(false, Ordering::SeqCst);
        }
        match told.recv_timeout(Duration::from_secs(3)) {
            Ok(Some(true)) => Ok(()),
            Ok(Some(false)) => Err("The app that plays did not take that.".into()),
            Ok(None) => Err("That app is no longer playing anything.".into()),
            Err(_) => Err(SILENT.into()),
        }
    }
}

#[cfg(not(windows))]
mod os {
    use super::*;
    pub fn players() -> Vec<Player> {
        Vec::new()
    }
    pub fn press(_id: String, _what: String) -> Result<(), String> {
        Err("Only on Windows.".into())
    }
}

#[tauri::command(async)]
pub fn media_state() -> Vec<Player> {
    os::players()
}

/// `what` is "toggle", "back" or "next", for the app with this id.
#[tauri::command(async)]
pub fn media_press(app: AppHandle, window: WebviewWindow, id: String, what: String) -> Result<Vec<Player>, String> {
    crate::quick::from_our_controls(window.label())?;
    if !["toggle", "back", "next"].contains(&what.as_str()) {
        return Err("Not a press this knows.".into());
    }
    os::press(id, what)?;
    // The app takes a moment to say what it did.
    std::thread::sleep(std::time::Duration::from_millis(250));
    let now = os::players();
    let _ = app.emit("media", &now);
    Ok(now)
}

/// Looks each second and tells the windows when what plays has changed.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    let _ = std::thread::Builder::new().name("media".into()).spawn(move || {
        let mut last: Vec<Player> = Vec::new();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let now = os::players();
            if seen(&now) != seen(&last) {
                let _ = app.emit("media", &now);
                last = now;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_an_app_from_its_id() {
        assert_eq!(name_from_id("chrome.exe"), "Google Chrome");
        assert_eq!(name_from_id(r"C:\Program Files\VideoLAN\VLC\vlc.exe"), "VLC");
        assert_eq!(name_from_id("MSEdge"), "Microsoft Edge");
        assert_eq!(name_from_id("music.youtube.com-1A2B3C4D"), "Music.youtube.com");
        assert_eq!(name_from_id("foobar2000.exe"), "Foobar2000");
        assert_eq!(name_from_id("Some.Package_abc123!App"), "Some.Package_abc123");
        assert_eq!(name_from_id("well-known"), "Well-known");
        assert_eq!(name_from_id(""), "An app");
    }

    /// By hand, on a PC where something plays: `cargo test --lib media -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn shows_what_plays_here() {
        for p in os::players() {
            println!("{p:?}");
        }
    }

    fn p(id: &str, title: &str, playing: bool, current: bool) -> Player {
        Player { id: id.into(), title: title.into(), playing, current, ..Player::default() }
    }

    #[test]
    fn the_current_player_comes_first_and_silent_ones_go() {
        let all = in_order(vec![p("a", "Paused song", false, false), p("b", "", false, false), p("c", "Video", true, false), p("d", "Song", true, true), p("e", "", true, false)]);
        assert_eq!(all.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["d", "c", "e", "a"]);
    }

    #[test]
    fn a_track_moving_on_is_no_change_until_the_app_says_so() {
        let at = |s: f64, told: (i64, i64)| vec![Player { position_s: Some(s), length_s: Some(200.0), told: Some(told), ..p("a", "Song", true, true) }];
        assert_eq!(seen(&at(12.1, (10, 500))), seen(&at(47.0, (10, 500))));
        assert_ne!(seen(&at(12.1, (10, 500))), seen(&at(12.1, (90, 502))), "it was moved");
        assert_ne!(seen(&at(12.1, (0, 500))), seen(&at(0.0, (0, 700))), "it began again");
        // What the app said is for the comparison only.
        assert!(!serde_json::to_string(&at(1.0, (1, 1))).unwrap().contains("told"));
    }

    #[test]
    fn a_place_said_long_ago_has_moved_on() {
        let second = TICKS as i64;
        let told = 13_000_000_000 * second;
        assert_eq!(moved(10.0, told, told + 25 * second + second / 2, 200.0), 35.5);
        assert_eq!(moved(190.0, told, told + 25 * second, 200.0), 200.0);
        // No time, one in the future, and one from before the PC was put to sleep.
        for bad in [0, told + 60 * second, told - 7 * 3600 * second] {
            assert_eq!(moved(10.0, bad, told, 200.0), 10.0);
        }
    }
}
