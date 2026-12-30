//! The words of the song that plays, for the dashboard's Now playing tile, from LRCLIB.
//!
//! Nothing is asked before the user turned it on. What is sent is taken here from Windows' own
//! list of what plays, never from a page: the title, the artist, the album and the length. One
//! question at a time, half a second apart, and none at all for as long as the service says wait.
//! What it finds is kept in a folder of its own, so that a song is asked for once.
//!
//! The words come from outside. They are only ever handed on as text.

use crate::media::Player;
use crate::AppState;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, WebviewWindow};

/// LRCLIB asks for the name, the version and the page of the app that asks. Nothing else is in it.
pub const USER_AGENT: &str = concat!("Ace Rig/", env!("CARGO_PKG_VERSION"), " (https://github.com/AceMedia/ace-rig)");
const ADDRESS: &str = "https://lrclib.net/api/get";
/// Asked when the song is not there under the very names the player gives.
const SEARCH: &str = "https://lrclib.net/api/search";
/// How many of a search's results are looked at.
const MOST_RESULTS: usize = 20;
const CREDIT: &str = "Lyrics from LRCLIB (lrclib.net)";
const SENDS: &str = "The title, artist, album and length of what is playing are sent to lrclib.net to find its lyrics, with Ace Rig's name and version. Like any site, it sees this PC's internet address.";

/// Of an answer, in bytes.
const LARGEST: usize = 256 * 1024;
const MOST_LINES: usize = 2000;
const LONGEST_LINE: usize = 300;
/// How often one line of an LRC text may come back.
const MOST_STAMPS: usize = 16;
const LONGEST_NAME: usize = 200;
/// Between two questions.
const GAP: Duration = Duration::from_millis(500);
/// No wait the service asks for lasts longer than this.
const LONGEST_WAIT: u64 = 10 * 60;
/// How long a song is left alone after a question that got no proper answer.
const AFTER_FAILURE: Duration = Duration::from_secs(30);
/// A song that was not there may have been added since.
const NOT_FOUND_FOR: i64 = 7 * 24 * 3600;
/// The same when its length was not known yet, as at the start of a track.
const UNSURE_FOR: i64 = 10 * 60;
const MOST_BYTES: u64 = 8 * 1024 * 1024;
const MOST_FILES: usize = 2000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Line {
    pub ms: u32,
    /// Empty where the singing pauses.
    pub text: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Lyrics {
    pub found: bool,
    pub synced: Vec<Line>,
    pub plain: Vec<String>,
    /// "cache", "lrclib", or empty when nothing is known and nobody was asked.
    pub from: &'static str,
    /// The setting, not the connection.
    pub online: bool,
    /// Known, and it has no words.
    pub instrumental: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct LyricsState {
    pub online: bool,
    pub credit: &'static str,
    pub sends: &'static str,
    /// Songs in the folder, with those that were looked for and not found.
    pub kept: usize,
}

// ---------- the words ----------

fn clean(line: &str) -> String {
    let plain: String = line.chars().map(|c| if c == '\t' { ' ' } else { c }).filter(|c| !c.is_control() && *c != '\u{feff}').collect();
    plain.trim().chars().take(LONGEST_LINE).collect()
}

/// "mm:ss", "mm:ss.x", "mm:ss.xx" or "mm:ss.xxx", in milliseconds.
fn stamp(text: &str) -> Option<u32> {
    let digits = |s: &str, from: usize, to: usize| ((from..=to).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<u32>().ok()).flatten();
    let (minutes, rest) = text.split_once(':')?;
    let (seconds, part) = match rest.split_once('.') {
        Some((s, p)) => (s, digits(p, 1, 3)? * 10u32.pow(3 - p.len() as u32)),
        None => (rest, 0),
    };
    let seconds = digits(seconds, 2, 2).filter(|s| *s < 60)?;
    Some((digits(minutes, 1, 3)? * 60 + seconds) * 1000 + part)
}

/// The lines of an LRC text by time. A line without a time, such as "[ar:...]", is left out.
fn synced(text: &str) -> Vec<Line> {
    let mut all: Vec<Line> = Vec::new();
    for line in text.lines() {
        let mut rest = line.trim_start_matches('\u{feff}').trim_start();
        let mut times = Vec::new();
        while let Some((ms, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')).and_then(|(s, after)| Some((stamp(s.trim())?, after))) {
            // Those over the limit are taken off the text all the same.
            if times.len() < MOST_STAMPS {
                times.push(ms);
            }
            rest = after.trim_start();
        }
        if !times.is_empty() {
            let text = clean(rest);
            all.extend(times.into_iter().map(|ms| Line { ms, text: text.clone() }));
        }
    }
    // Lines of the same moment stay in the order they were written.
    all.sort_by_key(|l| l.ms);
    all.into_iter().skip_while(|l| l.text.is_empty()).take(MOST_LINES).collect()
}

fn plain(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text.lines().map(clean).skip_while(String::is_empty).take(MOST_LINES).collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

/// What is known of a song, as it is on the disk.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
struct Kept {
    /// When it was asked for, in seconds since 1970.
    at: i64,
    found: bool,
    /// Its length was known when it was asked for.
    whole: bool,
    instrumental: bool,
    synced: Vec<Line>,
    plain: Vec<String>,
}

impl Kept {
    fn shown(self, from: &'static str, online: bool) -> Lyrics {
        Lyrics { found: self.found, synced: self.synced, plain: self.plain, from, online, instrumental: self.instrumental }
    }

    /// A song that was found stays. The clock of the PC may have been set back since.
    fn holds(&self, now: i64) -> bool {
        self.found || (0..if self.whole { NOT_FOUND_FOR } else { UNSURE_FOR }).contains(&(now - self.at))
    }
}

/// What was done to find a song, for the owner to read on the dashboard. Nothing of it is written
/// down anywhere.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Why {
    /// The names that were asked for, tidied.
    pub title: String,
    pub artist: String,
    /// The length the player gives, if it gives one.
    pub seconds: Option<u32>,
    /// "exact", "names" or "search" for a song the service had, "kept" for one from the folder.
    pub how: &'static str,
    /// Why nothing was asked or nothing is known: "unnamed", "off", "wait" or "failed".
    pub trouble: &'static str,
}

impl Why {
    fn of(song: Option<&Song>, how: &'static str, trouble: &'static str) -> Why {
        let s = song.cloned().unwrap_or_default();
        Why { title: s.title, artist: s.artist, seconds: s.seconds, how, trouble }
    }
}

/// The words, and how they were come by.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Told {
    #[serde(flatten)]
    pub lyrics: Lyrics,
    pub why: Why,
}

// ---------- the question ----------

/// What is sent of a song, tidied.
#[derive(Clone, Debug, PartialEq, Default)]
struct Song {
    title: String,
    artist: String,
    album: String,
    seconds: Option<u32>,
}

impl Song {
    fn of(p: &Player) -> Song {
        let tidy = |s: &str| {
            let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).take(LONGEST_NAME).collect();
            one.trim().to_string()
        };
        let seconds = p.length_s.map(f64::round).filter(|s| (1.0..=3600.0).contains(s)).map(|s| s as u32);
        Song { title: tidy(&p.title), artist: tidy(&p.artist), album: tidy(&p.album), seconds }
    }

    fn named(&self) -> bool {
        !self.title.is_empty() && !self.artist.is_empty()
    }

    /// The name of its file, which does not tell the song.
    fn key(&self) -> String {
        let name = format!("{}\n{}", self.artist, self.title).to_lowercase();
        ring::digest::digest(&ring::digest::SHA256, name.as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect()
    }
}

// ---------- the names a player gives ----------
// A browser that plays a video names the song as the video is named: the artist with the name of
// a channel, the title with what kind of video it is. The service knows the song by its own name.

/// In brackets, or after the last dash, these say what kind of video it is and not which song.
const NOISE: [&str; 16] = ["official", "video", "audio", "lyric", "lyrics", "visualizer", "visualiser", "hd", "hq", "4k", "mv", "explicit", "feat", "ft", "featuring", "prod"];
/// Words that stand beside those and say nothing by themselves.
const FILLER: [&str; 4] = ["music", "full", "with", "new"];

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

/// A name as it is compared: its letters and digits, small.
fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn spaced(s: &str) -> String {
    let all = s.split_whitespace().collect::<Vec<_>>().join(" ");
    all.trim_matches(|c: char| c == '-' || c == '|' || c.is_whitespace()).to_string()
}

/// "Some Band - Topic" and "SomeBandVEVO" are channels of Some Band.
fn tidy_artist(artist: &str) -> String {
    let a = artist.trim();
    if a.len() >= 8 && a.is_char_boundary(a.len() - 8) && a[a.len() - 8..].eq_ignore_ascii_case(" - topic") {
        return spaced(&a[..a.len() - 8]);
    }
    if let Some(name) = a.strip_suffix("VEVO").or_else(|| a.strip_suffix("Vevo")).map(str::trim).filter(|n| !n.is_empty()) {
        if name.contains(' ') {
            return spaced(name);
        }
        // Written in one word, with a capital where each word starts.
        let mut out = String::new();
        let mut before = None::<char>;
        for c in name.chars() {
            if c.is_uppercase() && before.is_some_and(|b| b.is_lowercase() || b.is_ascii_digit()) {
                out.push(' ');
            }
            out.push(c);
            before = Some(c);
        }
        return out;
    }
    spaced(a)
}

/// The song's own name out of a video's: without "(Official Video)", "[Lyrics]", "ft. Someone",
/// "- Official Audio" or "| HD". A bracket that tells the song apart, as "(Live)", stays.
fn tidy_title(title: &str) -> String {
    let noisy = |s: &str| words(s).iter().any(|w| NOISE.contains(&w.as_str()));
    let only_noise = |s: &str| {
        let w = words(s);
        !w.is_empty() && w.iter().any(|w| NOISE.contains(&w.as_str())) && w.iter().all(|w| NOISE.contains(&w.as_str()) || FILLER.contains(&w.as_str()))
    };
    // Brackets of either kind, not one inside another.
    let mut out = String::new();
    let mut rest = title;
    while let Some(open) = rest.find(['(', '[']) {
        let close = if rest[open..].starts_with('(') { ')' } else { ']' };
        let Some(len) = rest[open + 1..].find(close) else { break };
        let inside = &rest[open + 1..open + 1 + len];
        out.push_str(&rest[..open]);
        if !noisy(inside) {
            out.push_str(&rest[open..open + len + 2]);
        }
        rest = &rest[open + len + 2..];
    }
    out.push_str(rest);
    // "Song ft. Someone", to the end.
    let lower = out.to_ascii_lowercase();
    if let Some(at) = [" ft. ", " ft ", " feat. ", " feat ", " featuring "].iter().filter_map(|m| lower.find(m)).min() {
        out.truncate(at);
    }
    // "Song - Official Video" and "Song | HD", from the end.
    let mut parts: Vec<&str> = out.split(" | ").flat_map(|p| p.split(" - ")).collect();
    let whole = parts.len();
    while parts.len() > 1 && parts.last().is_some_and(|p| only_noise(p)) {
        parts.pop();
    }
    let cut = if parts.len() < whole {
        // Up to where the last part that stays ends.
        let last = parts[parts.len() - 1];
        let end = last.as_ptr() as usize - out.as_ptr() as usize + last.len();
        out[..end].to_string()
    } else {
        out
    };
    let tidy = spaced(&cut);
    if tidy.is_empty() {
        spaced(title)
    } else {
        tidy
    }
}

impl Song {
    /// The songs this may be, likeliest first, two at most. A video is often named "Artist - Song"
    /// by a channel of another name.
    fn all(p: &Player) -> Vec<Song> {
        let raw = Song::of(p);
        let mut title = raw.title.clone();
        for end in [" - YouTube Music", " - YouTube"] {
            if let Some(t) = title.strip_suffix(end) {
                title = t.to_string();
            }
        }
        let artist = tidy_artist(&raw.artist);
        let as_named = Song { title: tidy_title(&title), artist: artist.clone(), ..raw.clone() };
        let split = [" - ", " \u{2013} ", " \u{2014} "].iter().find_map(|dash| title.split_once(dash));
        let Some((left, right)) = split.map(|(l, r)| (tidy_artist(l), tidy_title(r))).filter(|(l, r)| !l.is_empty() && !r.is_empty()) else {
            return vec![as_named];
        };
        let (a, l) = (norm(&artist), norm(&left));
        let in_title = Song { title: right, artist: left, ..raw.clone() };
        // The channel is the artist, or there is none: the title says it all.
        if a.is_empty() || a.contains(&l) || l.contains(&a) {
            return vec![in_title];
        }
        // The album of a video is not the song's.
        vec![as_named, Song { album: String::new(), ..in_title }]
    }
}

/// The address to ask, or none when nothing may be asked: the user has not turned it on, or there
/// is no title or no artist. No address is made anywhere but here and in `search`.
fn question(online: bool, song: &Song) -> Option<String> {
    if !online || !song.named() {
        return None;
    }
    let mut url = reqwest::Url::parse(ADDRESS).ok()?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("track_name", &song.title).append_pair("artist_name", &song.artist);
        if !song.album.is_empty() {
            q.append_pair("album_name", &song.album);
        }
        if let Some(s) = song.seconds {
            q.append_pair("duration", &s.to_string());
        }
    }
    Some(url.into())
}

/// The address that lists the songs of about these names, under the same conditions.
fn search(online: bool, song: &Song) -> Option<String> {
    if !online || !song.named() {
        return None;
    }
    let mut url = reqwest::Url::parse(SEARCH).ok()?;
    url.query_pairs_mut().append_pair("track_name", &song.title).append_pair("artist_name", &song.artist);
    Some(url.into())
}

/// Of the songs a search lists, the one that is this song: of the same title and artist, then
/// nearest in length, then with timed lines. None where no such one has words.
fn pick(body: &str, song: &Song) -> Option<Value> {
    let all: Vec<Value> = serde_json::from_str(body).ok()?;
    let (title, artist) = (norm(&song.title), norm(&song.artist));
    let mine = |v: &Value| {
        let (t, a) = (v["trackName"].as_str().unwrap_or_default(), norm(v["artistName"].as_str().unwrap_or_default()));
        let same_title = norm(t) == title || norm(&tidy_title(t)) == title;
        let has = v["instrumental"].as_bool().unwrap_or(false) || ["syncedLyrics", "plainLyrics"].iter().any(|k| v[*k].as_str().is_some_and(|s| !s.trim().is_empty()));
        same_title && !a.is_empty() && (a == artist || a.contains(&artist) || artist.contains(&a)) && has
    };
    let rank = |v: &Value| {
        let off = match (song.seconds, v["duration"].as_f64()) {
            (Some(s), Some(d)) => (d - f64::from(s)).abs().round() as u64,
            _ => 0,
        };
        (off > 3, v["syncedLyrics"].as_str().map_or(true, |s| s.trim().is_empty()), off)
    };
    all.into_iter().take(MOST_RESULTS).filter(|v| v.is_object() && mine(v)).min_by_key(rank)
}

/// An answer, as far as it matters here.
#[derive(Clone, Debug, Default)]
struct Answer {
    status: u16,
    retry: Option<String>,
    /// None when it was longer than `LARGEST`.
    body: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum Outcome {
    /// Found or not, and to be remembered.
    Known(Kept),
    /// The service asks to be left alone for this many seconds.
    Wait(u64),
    /// No proper answer. Nothing is known of the song.
    Failed,
}

/// What one song of the service says of itself.
fn kept_of(v: &Value, now: i64) -> Kept {
    let synced = synced(v["syncedLyrics"].as_str().unwrap_or_default());
    let mut plain = plain(v["plainLyrics"].as_str().unwrap_or_default());
    if plain.is_empty() {
        plain = synced.iter().map(|l| l.text.clone()).collect();
    }
    let instrumental = v["instrumental"].as_bool().unwrap_or(false);
    Kept { at: now, found: instrumental || !plain.is_empty(), whole: false, instrumental, synced, plain }
}

fn read(answer: &Answer, now: i64) -> Outcome {
    let missing = Outcome::Known(Kept { at: now, ..Kept::default() });
    match answer.status {
        200 => {
            let Some(body) = &answer.body else { return missing };
            let Some(v) = serde_json::from_str::<Value>(body).ok().filter(Value::is_object) else { return Outcome::Failed };
            Outcome::Known(kept_of(&v, now))
        }
        404 => missing,
        // In seconds. A time of the day is not worth reading: it gets the longest wait.
        429 | 503 => match answer.retry.as_deref().map(|r| r.trim().parse::<u64>()) {
            Some(Ok(s)) => Outcome::Wait(s.clamp(1, LONGEST_WAIT)),
            Some(Err(_)) => Outcome::Wait(LONGEST_WAIT),
            None => Outcome::Wait(60),
        },
        _ => Outcome::Failed,
    }
}

// ---------- the folder ----------

struct Shelf(PathBuf);

impl Shelf {
    fn file(&self, key: &str) -> PathBuf {
        self.0.join(format!("{key}.json"))
    }

    fn get(&self, key: &str, now: i64) -> Option<Kept> {
        let file = self.file(key);
        if std::fs::metadata(&file).ok()?.len() > MOST_BYTES {
            return None;
        }
        let kept: Kept = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
        kept.holds(now).then_some(kept)
    }

    fn put(&self, key: &str, kept: &Kept) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.0)?;
        // Whole or not at all.
        let part = self.0.join(format!("{key}.part"));
        let done = std::fs::write(&part, serde_json::to_string(kept)?).and_then(|_| std::fs::rename(&part, self.file(key)));
        if done.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        self.trim(&self.file(key), MOST_BYTES, MOST_FILES);
        done
    }

    /// The files with this ending. A folder that is not there has none.
    fn files(&self, ending: &str) -> Vec<PathBuf> {
        let all = std::fs::read_dir(&self.0).into_iter().flatten().flatten();
        all.filter(|e| e.file_type().is_ok_and(|t| t.is_file())).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == ending)).collect()
    }

    /// Drops the oldest until the rest fits, and never the one that was just written.
    fn trim(&self, newest: &Path, bytes: u64, files: usize) {
        let mut all: Vec<_> = self.files("json").into_iter().filter_map(|p| std::fs::metadata(&p).ok().map(|m| (m.modified().ok(), m.len(), p))).collect();
        all.sort();
        let (mut size, mut count) = (all.iter().map(|f| f.1).sum::<u64>(), all.len());
        for (_, len, path) in all {
            if size <= bytes && count <= files {
                break;
            }
            if path != newest && std::fs::remove_file(&path).is_ok() {
                (size, count) = (size - len, count - 1);
            }
        }
    }

    fn forget(&self) -> Result<usize, String> {
        self.files("part").iter().for_each(|p| drop(std::fs::remove_file(p)));
        let all = self.files("json");
        let gone = all.iter().filter(|p| std::fs::remove_file(p).is_ok()).count();
        if gone < all.len() {
            return Err("Some of the kept lyrics could not be deleted. Try again in a moment.".into());
        }
        Ok(gone)
    }
}

// ---------- asking ----------

/// Who is asked. A stand-in takes its place in the tests.
trait Source: Send + Sync {
    fn get(&self, url: &str) -> Result<Answer, String>;
}

#[derive(Default)]
struct Turn {
    /// When the last question was over.
    last: Option<Instant>,
    /// The service said wait: no question before this.
    hold: Option<Instant>,
    /// Songs whose question failed, and when.
    failed: Vec<(String, Instant)>,
}

struct Desk {
    shelf: Shelf,
    source: Box<dyn Source>,
    /// Held by whoever asks, so that there is one question at a time.
    turn: Mutex<Turn>,
    /// How often the folder was emptied: an answer to an earlier question is not put into it.
    emptied: AtomicU64,
}

fn locked(m: &Mutex<Turn>) -> MutexGuard<'_, Turn> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Desk {
    fn new(dir: PathBuf, source: Box<dyn Source>) -> Desk {
        Desk { shelf: Shelf(dir), source, turn: Mutex::default(), emptied: AtomicU64::new(0) }
    }

    /// The words of a song, from the folder or from the service. Takes as long as that takes. A
    /// second call for the same song waits for the first and then finds what that one learnt.
    fn look(&self, song: &Song, online: &dyn Fn() -> bool, now: i64) -> Lyrics {
        self.look_all(std::slice::from_ref(song), online, now).0
    }

    /// The same for a song that may go by one of several names, likeliest first, with what was
    /// done to find it. It is kept under the first of them.
    fn look_all(&self, songs: &[Song], online: &dyn Fn() -> bool, now: i64) -> (Lyrics, Why) {
        let nothing = || Lyrics { online: online(), ..Lyrics::default() };
        let Some(first) = songs.iter().find(|s| s.named()) else {
            return (nothing(), Why::of(songs.first(), "", "unnamed"));
        };
        let why = |how, trouble| Why::of(Some(first), how, trouble);
        let key = first.key();
        if let Some(k) = self.shelf.get(&key, now) {
            return (k.shown("cache", online()), why("kept", ""));
        }
        if !online() {
            return (nothing(), why("", "off"));
        }
        let mut turn = locked(&self.turn);
        if let Some(k) = self.shelf.get(&key, now) {
            return (k.shown("cache", online()), why("kept", ""));
        }
        turn.failed.retain(|f| f.1.elapsed() < AFTER_FAILURE);
        if turn.hold.is_some_and(|h| Instant::now() < h) {
            return (nothing(), why("", "wait"));
        }
        if turn.failed.iter().any(|f| f.0 == key) {
            return (nothing(), why("", "failed"));
        }
        let emptied = self.emptied.load(Ordering::SeqCst);
        let mut missing = Kept { at: now, ..Kept::default() };
        for song in songs.iter().filter(|s| s.named()).take(2) {
            let (outcome, how) = match self.find(&mut turn, song, online, now) {
                Some(found) => found,
                None => return (nothing(), why("", "off")),
            };
            match outcome {
                Outcome::Known(k) if !k.found => missing = k,
                Outcome::Known(mut k) => {
                    k.whole = first.seconds.is_some();
                    self.keep(&mut turn, key, &k, emptied);
                    return (k.shown("lrclib", online()), Why::of(Some(song), how, ""));
                }
                Outcome::Wait(s) => {
                    turn.hold = Some(Instant::now() + Duration::from_secs(s));
                    return (nothing(), why("", "wait"));
                }
                Outcome::Failed => {
                    turn.failed.push((key, Instant::now()));
                    return (nothing(), why("", "failed"));
                }
            }
        }
        missing.whole = first.seconds.is_some();
        self.keep(&mut turn, key, &missing, emptied);
        (missing.shown("lrclib", online()), why("", ""))
    }

    /// Puts it into the folder, unless that was emptied since the question went out.
    fn keep(&self, turn: &mut Turn, key: String, kept: &Kept, emptied: u64) {
        let unkept = self.emptied.load(Ordering::SeqCst) == emptied && self.shelf.put(&key, kept).is_err();
        if unkept {
            // Without a folder to keep it in, it is not asked for again and again.
            turn.failed.push((key, Instant::now()));
        }
    }

    /// One song under one pair of names: by all that is known of it, then by its names alone,
    /// then among the songs of about those names. With how it was found: "exact", "names" or
    /// "search". None when it may not be asked.
    fn find(&self, turn: &mut Turn, song: &Song, online: &dyn Fn() -> bool, now: i64) -> Option<(Outcome, &'static str)> {
        let mut how = "exact";
        let mut answer = self.ask(turn, &|| question(online(), song))?;
        // It finds a song only within two seconds of its length, and a player may say another
        // one, so a song that was not there is asked for once more by its names alone.
        if song.seconds.is_some() && answer.as_ref().is_ok_and(|a| a.status == 404) {
            let names = Song { album: String::new(), seconds: None, ..song.clone() };
            answer = self.ask(turn, &|| question(online(), &names))?;
            how = "names";
        }
        let outcome = answer.map_or(Outcome::Failed, |a| read(&a, now));
        if !matches!(&outcome, Outcome::Known(k) if !k.found) {
            return Some((outcome, how));
        }
        // Not there under these very names. It may be there under names written a little otherwise.
        let listed = self.ask(turn, &|| search(online(), song))?;
        Some(match listed {
            Ok(a) if a.status == 200 => match a.body.as_deref().and_then(|b| pick(b, song)) {
                Some(v) => (Outcome::Known(kept_of(&v, now)), "search"),
                None => (outcome, how),
            },
            Ok(a) if matches!(a.status, 429 | 503) => (read(&a, now), how),
            // The song is as little there as before, whatever became of the search.
            _ => (outcome, how),
        })
    }

    /// One question, once its time has come. None when it may not be asked.
    fn ask(&self, turn: &mut Turn, url: &dyn Fn() -> Option<String>) -> Option<Result<Answer, String>> {
        if let Some(rest) = turn.last.and_then(|l| GAP.checked_sub(l.elapsed())) {
            std::thread::sleep(rest);
        }
        // It may have been turned off while this one waited.
        let url = url()?;
        let answer = self.source.get(&url);
        turn.last = Some(Instant::now());
        Some(answer)
    }

    fn forget(&self) -> Result<usize, String> {
        self.emptied.fetch_add(1, Ordering::SeqCst);
        self.shelf.forget()
    }
}

/// LRCLIB itself, through the same parts that Ace Rig looks for its updates with.
struct Lrclib;

impl Source for Lrclib {
    fn get(&self, url: &str) -> Result<Answer, String> {
        // The same one that the updater sets, in case it has not run yet.
        #[allow(deprecated)]
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            let _ = rustls::crypto::ring::default_provider().install_default();
        }
        tauri::async_runtime::block_on(ask(url)).map_err(|e| e.to_string())
    }
}

async fn ask(url: &str) -> Result<Answer, reqwest::Error> {
    let client = reqwest::Client::builder().user_agent(USER_AGENT).https_only(true).redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(4)).timeout(Duration::from_secs(8)).build()?;
    let mut answer = client.get(url).send().await?;
    let retry = answer.headers().get("retry-after").and_then(|v| v.to_str().ok()).map(str::to_string);
    let status = answer.status().as_u16();
    let body = text_of(async || answer.chunk().await).await?;
    Ok(Answer { status, retry, body })
}

/// The text that comes in parts. None, and no further part is taken, once it is over `LARGEST`.
async fn text_of<P: AsRef<[u8]>, E>(mut next: impl AsyncFnMut() -> Result<Option<P>, E>) -> Result<Option<String>, E> {
    let mut body = Vec::new();
    while let Some(part) = next().await? {
        let part = part.as_ref();
        if body.len() + part.len() > LARGEST {
            return Ok(None);
        }
        body.extend_from_slice(part);
    }
    Ok(Some(String::from_utf8_lossy(&body).into_owned()))
}

/// One for all of Ace Rig.
fn desk() -> &'static Desk {
    static ONE: OnceLock<Desk> = OnceLock::new();
    ONE.get_or_init(|| Desk::new(crate::data_dir().join("lyrics"), Box::new(Lrclib)))
}

// ---------- commands ----------

/// The dashboard and the main window have a use for these, and no other window.
fn from_ours(label: &str) -> Result<(), String> {
    if ["main", crate::dash::LABEL].contains(&label) {
        Ok(())
    } else {
        Err("Not from this window.".into())
    }
}

fn online(app: &AppHandle) -> bool {
    app.state::<AppState>().settings.lock().unwrap_or_else(|e| e.into_inner()).lyrics_online
}

fn state(app: &AppHandle) -> LyricsState {
    LyricsState { online: online(app), credit: CREDIT, sends: SENDS, kept: desk().shelf.files("json").len() }
}

#[tauri::command(async)]
pub fn lyrics_state(app: AppHandle, window: WebviewWindow) -> Result<LyricsState, String> {
    from_ours(window.label())?;
    Ok(state(&app))
}

/// The user's yes or no to asking LRCLIB.
#[tauri::command(async)]
pub fn lyrics_online_set(app: AppHandle, window: WebviewWindow, on: bool) -> Result<LyricsState, String> {
    from_ours(window.label())?;
    {
        let st = app.state::<AppState>();
        let mut s = st.settings.lock().unwrap_or_else(|e| e.into_inner());
        let before = std::mem::replace(&mut s.lyrics_online, on);
        if let Err(e) = crate::store_settings(&s) {
            // A no counts even when it could not be written down.
            s.lyrics_online = before && on;
            return Err(e);
        }
    }
    Ok(state(&app))
}

/// The words of what the player with this id plays now. The page names the player and nothing of
/// the song.
#[tauri::command]
pub async fn lyrics_for(app: AppHandle, window: WebviewWindow, id: String) -> Result<Told, String> {
    from_ours(window.label())?;
    // It may wait for the service, so it has a thread of its own.
    let look = move || {
        let songs = crate::media::media_state().iter().find(|p| p.id == id).map(Song::all).unwrap_or_default();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let (lyrics, why) = desk().look_all(&songs, &|| online(&app), now);
        Told { lyrics, why }
    };
    tauri::async_runtime::spawn_blocking(look).await.map_err(|_| "The lyrics could not be looked up.".to_string())
}

/// Deletes all that was kept, and says how many songs that were.
#[tauri::command(async)]
pub fn lyrics_forget(window: WebviewWindow) -> Result<usize, String> {
    from_ours(window.label())?;
    desk().forget()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

    const NOW: i64 = 1_798_600_000;

    /// A folder of its own for a test, gone when the test is over.
    struct Temp(PathBuf);
    impl Temp {
        fn new(name: &str) -> Temp {
            let dir = std::env::temp_dir().join(format!("ace-rig-lyrics-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Temp(dir)
        }
        fn shelf(&self) -> Shelf {
            Shelf(self.0.clone())
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Answers with what it is given, and writes down what it was asked.
    #[derive(Clone)]
    struct Fake(Arc<Mutex<Vec<String>>>, Result<Answer, String>);
    impl Source for Fake {
        fn get(&self, url: &str) -> Result<Answer, String> {
            self.0.lock().unwrap().push(url.into());
            std::thread::sleep(Duration::from_millis(60));
            self.1.clone()
        }
    }
    impl Fake {
        fn new(answer: Result<Answer, String>) -> Fake {
            Fake(Arc::default(), answer)
        }
        fn asked(&self) -> usize {
            self.0.lock().unwrap().len()
        }
    }

    fn said(status: u16, body: &str) -> Answer {
        Answer { status, retry: None, body: Some(body.into()) }
    }

    fn song(title: &str) -> Song {
        Song { title: title.into(), artist: "The Teapots".into(), album: "Steam".into(), seconds: Some(185) }
    }

    fn kettle() -> Answer {
        said(200, &json!({ "id": 1, "instrumental": false, "plainLyrics": "The kettle sings at seven\nThe cups are on the shelf", "syncedLyrics": "[00:01.50] The kettle sings at seven\n[00:05.00] The cups are on the shelf" }).to_string())
    }

    fn known(a: &Answer) -> Kept {
        match read(a, NOW) {
            Outcome::Known(k) => k,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn reads_every_form_of_a_time() {
        for (text, ms) in [("00:07", 7000), ("01:02.5", 62_500), ("01:02.05", 62_050), ("01:02.005", 62_005), ("100:00", 6_000_000)] {
            assert_eq!(stamp(text), Some(ms), "{text}");
        }
        for bad in ["", "ar:Someone", "00:60", "00:7", "1:2:3", "00:01.", "00:01.1234", "-1:00", "+1:00", "00:+1", "offset:500"] {
            assert_eq!(stamp(bad), None, "{bad}");
        }
    }

    #[test]
    fn reads_an_lrc_text() {
        let text = "\u{feff}[ar:The Teapots]\r\n[length: 03:05]\r\n[00:00.00]\r\n[00:09.00] The milk is running low\r\n[00:01.50][00:20.25] The kettle sings at seven\r\n[00:12]\r\nno time on this one\r\n[00:15.1][Chorus] Pour\u{7} it\tout\u{1b}\r\n[00:30.00]";
        let lines = synced(text);
        let all: Vec<(u32, &str)> = lines.iter().map(|l| (l.ms, l.text.as_str())).collect();
        assert_eq!(all, [(1500, "The kettle sings at seven"), (9000, "The milk is running low"), (12_000, ""), (15_100, "[Chorus] Pour it out"), (20_250, "The kettle sings at seven"), (30_000, "")]);
        assert!(synced("[00:01.00]\n[00:02.00] \n[ti:Nothing]").is_empty());
        assert!(synced("").is_empty() && synced("[").is_empty() && synced("[00:01").is_empty());
    }

    #[test]
    fn long_texts_are_cut() {
        let many: String = (0..2500).map(|n| format!("[{:02}:{:02}] crumb {n}\n", n / 60, n % 60)).collect();
        let lines = synced(&many);
        assert_eq!((lines.len(), lines[1999].text.as_str()), (MOST_LINES, "crumb 1999"));
        assert_eq!(synced(&format!("[00:01]{}", "é".repeat(900)))[0].text.chars().count(), LONGEST_LINE);
        assert_eq!(plain(&"tea\n".repeat(2500)).len(), MOST_LINES);
        assert_eq!(plain("\n\nOne lump\u{0}\r\n\r\nor two\n\n"), ["One lump", "", "or two"]);
    }

    #[test]
    fn sends_the_four_things_and_nothing_else() {
        let p = Player { id: "secret.exe".into(), app: "Secret".into(), title: "  Salt &\n Pepper ".into(), artist: "Zoë = Zoé".into(), album: "A+B?#".into(), length_s: Some(184.6), position_s: Some(9.0), ..Player::default() };
        let url = question(true, &Song::of(&p)).unwrap();
        assert_eq!(url, "https://lrclib.net/api/get?track_name=Salt+%26+Pepper&artist_name=Zo%C3%AB+%3D+Zo%C3%A9&album_name=A%2BB%3F%23&duration=185");
        assert!(question(true, &song("Teatime")).unwrap().starts_with("https://lrclib.net/api/get?"));
        // Whatever a song is called, it is asked of the same host.
        let odd = reqwest::Url::parse(&question(true, &song("@elsewhere.example/../x")).unwrap()).unwrap();
        assert_eq!((odd.host_str(), odd.path()), (Some("lrclib.net"), "/api/get"));
        for (length, sent) in [(None, false), (Some(0.0), false), (Some(0.4), false), (Some(1.0), true), (Some(3600.0), true), (Some(3601.0), false), (Some(f64::NAN), false)] {
            let url = question(true, &Song::of(&Player { length_s: length, album: String::new(), ..p.clone() })).unwrap();
            assert_eq!((url.contains("duration="), url.contains("album_name")), (sent, false), "{length:?}");
        }
        assert_eq!(Song::of(&Player { title: "x".repeat(900), ..p }).title.len(), LONGEST_NAME);
        assert_eq!(USER_AGENT, format!("Ace Rig/{} (https://github.com/AceMedia/ace-rig)", env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn asks_nothing_when_it_is_off_or_has_no_name() {
        assert_eq!(question(false, &song("Teatime")), None);
        assert_eq!(question(true, &Song { artist: String::new(), ..song("Teatime") }), None);
        assert_eq!(question(true, &song("")), None);
        let (dir, fake) = (Temp::new("off"), Fake::new(Ok(kettle())));
        let desk = Desk::new(dir.0.clone(), Box::new(fake.clone()));
        assert_eq!(desk.look(&song("Teatime"), &|| false, NOW), Lyrics::default());
        assert_eq!(desk.look(&song(""), &|| true, NOW), Lyrics { online: true, ..Lyrics::default() });
        // Turned off between the first look and the question.
        let looks = AtomicU64::new(0);
        assert!(!desk.look(&song("Teatime"), &|| looks.fetch_add(1, Ordering::SeqCst) == 0, NOW).found);
        assert_eq!((fake.asked(), dir.0.exists()), (0, false));
        assert!(!crate::Settings::default().lyrics_online);
        assert!(!serde_json::from_str::<crate::Settings>("{}").unwrap().lyrics_online);
    }

    #[test]
    fn understands_the_answers() {
        let k = known(&kettle());
        assert!(k.found && !k.instrumental);
        assert_eq!((k.synced.len(), k.synced[1].ms, k.plain[0].as_str()), (2, 5000, "The kettle sings at seven"));
        let k = known(&said(200, r#"{"instrumental":false,"plainLyrics":"Only the spoon","syncedLyrics":null}"#));
        assert!(k.found && k.synced.is_empty() && k.plain == ["Only the spoon"]);
        let k = known(&said(200, r#"{"plainLyrics":null,"syncedLyrics":"[00:02.00] Only the spoon"}"#));
        assert!(k.found && k.plain == ["Only the spoon"]);
        let k = known(&said(200, r#"{"instrumental":true,"plainLyrics":null,"syncedLyrics":null}"#));
        assert!(k.found && k.instrumental && k.plain.is_empty());
        let missing = Kept { at: NOW, ..Kept::default() };
        assert_eq!(known(&said(200, r#"{"instrumental":false,"plainLyrics":"","syncedLyrics":7}"#)), missing);
        assert_eq!(known(&said(404, r#"{"code":404,"name":"TrackNotFound","message":"Failed to find specified track"}"#)), missing);
        assert_eq!(known(&Answer { status: 200, retry: None, body: None }), missing, "too long");
        for bad in [said(200, "<html>"), said(200, "[]"), said(200, ""), said(301, ""), said(400, "{}"), said(500, "{}")] {
            assert_eq!(read(&bad, NOW), Outcome::Failed, "{bad:?}");
        }
        for (retry, wait) in [(None, 60), (Some("7"), 7), (Some("0"), 1), (Some("86400"), 600), (Some("Fri, 25 Dec 2026 10:20:00 GMT"), 600)] {
            assert_eq!(read(&Answer { status: 429, retry: retry.map(Into::into), body: None }, NOW), Outcome::Wait(wait), "{retry:?}");
        }
    }

    #[test]
    fn the_page_gets_the_shape_it_was_promised() {
        let shown = serde_json::to_value(known(&said(200, r#"{"syncedLyrics":"[00:02.00] Stir"}"#)).shown("lrclib", true)).unwrap();
        assert_eq!(shown, json!({ "found": true, "synced": [{ "ms": 2000, "text": "Stir" }], "plain": ["Stir"], "from": "lrclib", "online": true, "instrumental": false }));
    }

    #[test]
    fn a_song_is_kept_and_one_that_was_not_found_only_for_a_week() {
        let dir = Temp::new("keep");
        let shelf = dir.shelf();
        let key = song("Teatime").key();
        assert!(key.len() == 64 && key.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(key, Song { title: "TEATIME".into(), album: String::new(), seconds: None, ..song("") }.key());
        assert_ne!(key, song("Teatimes").key());
        assert_eq!(shelf.get(&key, NOW), None);
        let found = known(&kettle());
        shelf.put(&key, &found).unwrap();
        assert_eq!(shelf.get(&key, NOW + 1000 * NOT_FOUND_FOR), Some(found));
        // Without its length it may be there after all.
        let unsure = Kept { at: NOW, ..Kept::default() };
        shelf.put(&key, &unsure).unwrap();
        assert_eq!((shelf.get(&key, NOW + UNSURE_FOR - 1), shelf.get(&key, NOW + UNSURE_FOR)), (Some(unsure), None));
        let none = Kept { at: NOW, whole: true, ..Kept::default() };
        shelf.put(&key, &none).unwrap();
        assert_eq!(shelf.get(&key, NOW + NOT_FOUND_FOR - 1), Some(none));
        assert_eq!((shelf.get(&key, NOW + NOT_FOUND_FOR), shelf.get(&key, NOW - 1)), (None, None));
        std::fs::write(shelf.file(&key), "{ half").unwrap();
        assert_eq!(shelf.get(&key, NOW), None);
        assert!(shelf.files("part").is_empty());
    }

    #[test]
    fn the_oldest_go_when_the_folder_is_full_and_all_go_when_told() {
        let dir = Temp::new("full");
        let shelf = dir.shelf();
        assert_eq!(shelf.forget(), Ok(0));
        std::fs::create_dir_all(&dir.0).unwrap();
        let fill = || {
            for n in 0..6u64 {
                let f = std::fs::File::create(shelf.file(&format!("s{n}"))).unwrap();
                f.set_len(100).unwrap();
                f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000 + n)).unwrap();
            }
        };
        let left = || {
            let mut all: Vec<String> = shelf.files("json").iter().map(|p| p.file_stem().unwrap().to_string_lossy().into_owned()).collect();
            all.sort();
            all
        };
        fill();
        shelf.trim(&shelf.file("s5"), 600, 6);
        assert_eq!(left().len(), 6);
        shelf.trim(&shelf.file("s5"), 600, 4);
        assert_eq!(left(), ["s2", "s3", "s4", "s5"]);
        shelf.trim(&shelf.file("s5"), 250, 6);
        assert_eq!(left(), ["s4", "s5"]);
        // The one just written stays, however old it looks.
        shelf.trim(&shelf.file("s4"), 100, 6);
        assert_eq!(left(), ["s4"]);
        fill();
        std::fs::write(dir.0.join("other.txt"), "not ours").unwrap();
        assert_eq!(shelf.forget(), Ok(6));
        assert!(left().is_empty() && dir.0.join("other.txt").exists());
    }

    #[test]
    fn asks_once_for_a_song_however_many_want_it() {
        let (dir, fake) = (Temp::new("once"), Fake::new(Ok(kettle())));
        let desk = Desk::new(dir.0.clone(), Box::new(fake.clone()));
        let all: Vec<Lyrics> = std::thread::scope(|s| (0..4).map(|_| s.spawn(|| desk.look(&song("Teatime"), &|| true, NOW))).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).collect());
        assert!(all.iter().all(|l| l.found && l.plain.len() == 2));
        assert_eq!((fake.asked(), all.iter().filter(|l| l.from == "lrclib").count()), (1, 1));
        // What was found before is there without the service too.
        let l = desk.look(&song("Teatime"), &|| false, NOW);
        assert_eq!((l.found, l.from, l.online), (true, "cache", false));
        // The next song waits its turn.
        let begun = Instant::now();
        assert!(desk.look(&song("Supper"), &|| true, NOW).found);
        assert!(begun.elapsed() >= Duration::from_millis(300), "{:?}", begun.elapsed());
        assert_eq!((fake.asked(), desk.forget()), (2, Ok(2)));
    }

    #[test]
    fn a_failure_is_not_kept_and_a_busy_service_is_left_alone() {
        for (name, answer) in [("fail", Err("no way there".to_string())), ("busy", Ok(Answer { status: 429, retry: Some("600".into()), body: None }))] {
            let (dir, fake) = (Temp::new(name), Fake::new(answer));
            let desk = Desk::new(dir.0.clone(), Box::new(fake.clone()));
            for _ in 0..3 {
                assert_eq!(desk.look(&song("Teatime"), &|| true, NOW), Lyrics { online: true, ..Lyrics::default() });
            }
            assert_eq!(fake.asked(), 1, "{name}");
            assert!(desk.shelf.files("json").is_empty());
            // Another song may be asked for after a failure, and not while the service is busy.
            desk.look(&song("Supper"), &|| true, NOW);
            assert_eq!(fake.asked(), if name == "busy" { 1 } else { 2 });
        }
    }

    /// Knows a song by its names alone, or not at all. The urls it was asked are kept.
    struct Picky(Arc<Mutex<Vec<String>>>, Answer);
    impl Source for Picky {
        fn get(&self, url: &str) -> Result<Answer, String> {
            self.0.lock().unwrap().push(url.into());
            Ok(if url.contains("duration=") || url.contains("album_name=") { said(404, "{}") } else { self.1.clone() })
        }
    }

    #[test]
    fn a_song_of_another_length_is_asked_for_once_more_by_its_names() {
        let look = |name: &str, answer: Answer, song: &Song| {
            let (dir, asked) = (Temp::new(name), Arc::new(Mutex::new(Vec::new())));
            let desk = Desk::new(dir.0.clone(), Box::new(Picky(asked.clone(), answer)));
            let begun = Instant::now();
            let found = desk.look(song, &|| true, NOW).found;
            let all = asked.lock().unwrap().clone();
            assert!(all.len() < 2 || begun.elapsed() >= GAP);
            (found, all, desk.shelf.get(&song.key(), NOW).map(|k| k.whole))
        };
        let (found, asked, kept) = look("names", kettle(), &song("Teatime"));
        assert_eq!((found, asked.len(), kept), (true, 2, Some(true)));
        assert_eq!(asked[1], "https://lrclib.net/api/get?track_name=Teatime&artist_name=The+Teapots");
        // Not there either way, which is kept for the week.
        let (found, asked, kept) = look("neither", said(404, "{}"), &song("Teatime"));
        assert_eq!((found, asked.len(), kept), (false, 3, Some(true)));
        assert_eq!(asked[2], "https://lrclib.net/api/search?track_name=Teatime&artist_name=The+Teapots");
        // The second question got no answer, so nothing is known.
        let (found, asked, kept) = look("half", said(500, ""), &song("Teatime"));
        assert_eq!((found, asked.len(), kept), (false, 2, None));
        // Without a length there is one question, and its answer is not kept for long.
        let (found, asked, kept) = look("early", kettle(), &Song { seconds: None, ..song("Teatime") });
        assert_eq!((found, asked.len(), kept), (false, 2, Some(false)));
    }

    #[test]
    fn a_channel_is_not_an_artist_and_a_kind_of_video_is_not_a_title() {
        for (given, artist) in [("The Teapots - Topic", "The Teapots"), ("The Teapots - topic", "The Teapots"), ("TheTeapotsVEVO", "The Teapots"), ("Teapots 2VEVO", "Teapots 2"), ("  The   Teapots ", "The Teapots"), ("Topic", "Topic"), ("VEVO", "VEVO"), ("Ünder - Topic", "Ünder"), ("é - Topi", "é - Topi")] {
            assert_eq!(tidy_artist(given), artist, "{given}");
        }
        for (given, title) in [
            ("Teatime (Official Video)", "Teatime"),
            ("Teatime [Official Music Video] HD", "Teatime HD"),
            ("Teatime (Lyric Video)", "Teatime"),
            ("Teatime (Lyrics)", "Teatime"),
            ("Teatime (Official Audio)", "Teatime"),
            ("Teatime (Visualizer)", "Teatime"),
            ("Teatime (feat. The Saucers)", "Teatime"),
            ("Teatime ft. The Saucers", "Teatime"),
            ("Teatime feat The Saucers (Official Video)", "Teatime"),
            ("Teatime - Official Video", "Teatime"),
            ("Teatime | Official Music Video", "Teatime"),
            ("Teatime | HD", "Teatime"),
            ("Teatime (4K)", "Teatime"),
            // What tells one song from another stays.
            ("Teatime (Live)", "Teatime (Live)"),
            ("Teatime (Acoustic) [Official Video]", "Teatime (Acoustic)"),
            ("Teatime - Part 2", "Teatime - Part 2"),
            ("Music Video", "Music Video"),
            ("(Official Video)", "(Official Video)"),
            ("Teatime (", "Teatime ("),
            ("Thé à cinq (Official Video)", "Thé à cinq"),
        ] {
            assert_eq!(tidy_title(given), title, "{given}");
        }
    }

    #[test]
    fn a_video_may_be_a_song_under_two_names() {
        let p = |title: &str, artist: &str| Player { title: title.into(), artist: artist.into(), album: "Steam".into(), length_s: Some(185.0), ..Player::default() };
        let names = |title: &str, artist: &str| -> Vec<(String, String)> { Song::all(&p(title, artist)).into_iter().map(|s| (s.artist, s.title)).collect() };
        let one = |artist: &str, title: &str| vec![(artist.to_string(), title.to_string())];
        assert_eq!(names("TEATIME", "The Teapots - Topic"), one("The Teapots", "TEATIME"));
        assert_eq!(names("Teatime (Official Video)", "TheTeapotsVEVO"), one("The Teapots", "Teatime"));
        // The title says it all where the channel is the artist or says nothing.
        assert_eq!(names("The Teapots - Teatime (Lyric Video)", "The Teapots"), one("The Teapots", "Teatime"));
        assert_eq!(names("The Teapots - Teatime", ""), one("The Teapots", "Teatime"));
        assert_eq!(names("The Teapots \u{2013} Teatime - YouTube", "TheTeapotsVEVO"), one("The Teapots", "Teatime"));
        // A channel of another name: as it is named first, then as the title has it.
        assert_eq!(names("The Teapots - Teatime (Live)", "Kitchen Radio"), [("Kitchen Radio".to_string(), "The Teapots - Teatime (Live)".to_string()), ("The Teapots".to_string(), "Teatime (Live)".to_string())]);
        let both = Song::all(&p("The Teapots - Teatime", "Kitchen Radio"));
        assert_eq!((both[0].album.as_str(), both[1].album.as_str(), both[1].seconds), ("Steam", "", Some(185)));
        assert_eq!(names("", "The Teapots"), one("The Teapots", ""));
        assert_eq!(names("Teatime", ""), one("", "Teatime"));
    }

    #[test]
    fn picks_the_song_of_these_names_and_nearest_this_length() {
        let listed = |all: &[(u32, &str, &str, f64, bool)]| json!(all.iter().map(|(id, t, a, d, timed)| json!({ "id": id, "trackName": t, "artistName": a, "duration": d, "plainLyrics": "Pour it out", "syncedLyrics": if *timed { "[00:01.00] Pour it out" } else { "" } })).collect::<Vec<_>>()).to_string();
        let id = |body: &str, s: &Song| pick(body, s).map(|v| v["id"].as_u64().unwrap());
        let all = listed(&[(1, "Teatime", "The Saucers", 185.0, true), (2, "Teatime", "The Teapots", 240.0, true), (3, "TEATIME (Official Video)", "the teapots", 186.4, false), (4, "Teatime", "The Teapots", 187.0, true), (5, "Teatimes", "The Teapots", 185.0, true)]);
        assert_eq!(id(&all, &song("Teatime")), Some(4));
        // Without a length, the first with timed lines.
        assert_eq!(id(&all, &Song { seconds: None, ..song("Teatime") }), Some(2));
        // Of another length altogether it is still the song: timed lines first, then the nearest.
        assert_eq!(id(&all, &Song { seconds: Some(600), ..song("Teatime") }), Some(2));
        assert_eq!(id(&all, &song("Supper")), None);
        assert_eq!(id(&all, &Song { artist: "The Cups".into(), ..song("Teatime") }), None);
        // One that has no words is no find, and one that is known to have none is.
        let empty = json!([{ "id": 6, "trackName": "Teatime", "artistName": "The Teapots", "duration": 185, "plainLyrics": " ", "syncedLyrics": null }, { "id": 7, "trackName": "Teatime", "artistName": "The Teapots", "duration": 300, "instrumental": true }]).to_string();
        assert_eq!(id(&empty, &song("Teatime")), Some(7));
        for bad in ["", "{}", "[1, \"x\", null]", "<html>"] {
            assert_eq!(pick(bad, &song("Teatime")), None, "{bad}");
        }
        let many = listed(&(0..40).map(|n| (n, if n == 30 { "Teatime" } else { "Supper" }, "The Teapots", 185.0, true)).collect::<Vec<_>>());
        assert_eq!(id(&many, &song("Teatime")), None);
    }

    /// Knows one song, under one pair of names, and lists it to whoever searches.
    struct Shop(Arc<Mutex<Vec<String>>>);
    impl Source for Shop {
        fn get(&self, url: &str) -> Result<Answer, String> {
            self.0.lock().unwrap().push(url.into());
            let named = url.contains("track_name=Teatime&artist_name=The+Teapots");
            Ok(if url.starts_with(SEARCH) {
                said(200, &json!(if url.contains("artist_name=The+Teapots") && url.contains("track_name=Tea+time") { json!([{ "trackName": "Teatime", "artistName": "The Teapots", "duration": 185, "plainLyrics": "Pour it out" }]) } else { json!([]) }).to_string())
            } else if named && !url.contains("duration=") {
                kettle()
            } else {
                said(404, "{}")
            })
        }
    }

    #[test]
    fn finds_a_video_by_its_cleaned_names_and_says_how() {
        let look = |name: &str, title: &str, artist: &str| {
            let (dir, asked) = (Temp::new(name), Arc::new(Mutex::new(Vec::new())));
            let desk = Desk::new(dir.0.clone(), Box::new(Shop(asked.clone())));
            let songs = Song::all(&Player { title: title.into(), artist: artist.into(), length_s: Some(185.0), ..Player::default() });
            let (lyrics, why) = desk.look_all(&songs, &|| true, NOW);
            let again = desk.look_all(&songs, &|| false, NOW);
            let all = asked.lock().unwrap().clone();
            (lyrics, why, again, all)
        };
        let teapots = |how| Why { title: "Teatime".into(), artist: "The Teapots".into(), seconds: Some(185), how, trouble: "" };
        // The channel's name and the kind of video are taken off before anything is asked.
        let (lyrics, why, again, asked) = look("topic", "Teatime (Official Video)", "The Teapots - Topic");
        assert_eq!((lyrics.found, lyrics.from, why, asked.len()), (true, "lrclib", teapots("names"), 2));
        assert!(asked.iter().all(|u| !u.contains("Topic") && !u.contains("Official")));
        assert_eq!((again.0.found, again.0.from, again.1.how), (true, "cache", "kept"));
        // Named in the title by a channel of another name: the second pair of names finds it.
        let (lyrics, why, _, asked) = look("radio", "The Teapots - Teatime", "Kitchen Radio");
        assert_eq!((lyrics.found, why, asked.len()), (true, teapots("names"), 5));
        // Written a little otherwise, it is found among the songs of about that name.
        let (lyrics, why, _, asked) = look("search", "Tea time", "The Teapots");
        assert_eq!((lyrics.found, lyrics.plain, why.how, asked.len()), (true, vec!["Pour it out".to_string()], "search", 3));
        assert!(asked[2].starts_with("https://lrclib.net/api/search?track_name=Tea+time&artist_name=The+Teapots"));
        // Not there under any name, which is said with the names that were asked for first.
        let (lyrics, why, again, asked) = look("none", "The Cups - Supper", "Kitchen Radio");
        assert_eq!((lyrics.found, lyrics.from, asked.len()), (false, "lrclib", 6));
        assert_eq!(why, Why { title: "The Cups - Supper".into(), artist: "Kitchen Radio".into(), seconds: Some(185), how: "", trouble: "" });
        assert_eq!((again.0.found, again.0.from), (false, "cache"));
    }

    #[test]
    fn says_why_nothing_was_asked() {
        let trouble = |name: &str, answer: Result<Answer, String>, songs: &[Song], on: bool| {
            let dir = Temp::new(name);
            let desk = Desk::new(dir.0.clone(), Box::new(Fake::new(answer)));
            desk.look_all(songs, &|| on, NOW);
            desk.look_all(songs, &|| on, NOW).1.trouble
        };
        let one = [song("Teatime")];
        assert_eq!(trouble("why-off", Ok(kettle()), &one, false), "off");
        assert_eq!(trouble("why-unnamed", Ok(kettle()), &[Song { artist: String::new(), ..song("Teatime") }], true), "unnamed");
        assert_eq!(trouble("why-none", Ok(kettle()), &[], true), "unnamed");
        assert_eq!(trouble("why-wait", Ok(Answer { status: 429, retry: Some("600".into()), body: None }), &one, true), "wait");
        assert_eq!(trouble("why-failed", Err("no way there".into()), &one, true), "failed");
        let told = serde_json::to_value(Told { lyrics: Lyrics::default(), why: Why::of(Some(&one[0]), "exact", "") }).unwrap();
        assert_eq!(told, json!({ "found": false, "synced": [], "plain": [], "from": "", "online": false, "instrumental": false, "why": { "title": "Teatime", "artist": "The Teapots", "seconds": 185, "how": "exact", "trouble": "" } }));
    }

    #[test]
    fn a_long_answer_is_not_read_to_its_end() {
        let read = |parts: usize, size: usize| {
            let mut taken = 0;
            let text = tauri::async_runtime::block_on(text_of(async || {
                taken += 1;
                Ok::<_, ()>((taken <= parts).then(|| vec![b'x'; size]))
            }));
            (text.unwrap().map(|t| t.len()), taken)
        };
        assert_eq!(read(4, LARGEST / 4), (Some(LARGEST), 5));
        assert_eq!(read(1000, LARGEST / 4), (None, 5));
        assert_eq!(read(1, LARGEST + 1), (None, 1));
        assert_eq!(read(0, 1), (Some(0), 1));
        assert!(tauri::async_runtime::block_on(text_of(async || Err::<Option<Vec<u8>>, _>("cut off"))).is_err());
    }

    #[test]
    fn a_line_comes_back_sixteen_times_at_most() {
        let lines = synced(&format!("{}Stir again", "[00:01.00]".repeat(20_000)));
        assert_eq!(lines.len(), MOST_STAMPS);
        assert!(lines.iter().all(|l| l.text == "Stir again"));
    }

    #[test]
    fn says_what_is_sent_and_seen() {
        for part in ["title, artist, album and length", "lrclib.net", "Ace Rig's name and version", "internet address"] {
            assert!(SENDS.contains(part), "{part}");
        }
        assert!(!SENDS.contains("Nothing else"));
    }

    #[test]
    fn an_answer_that_comes_after_all_was_forgotten_is_not_kept() {
        let (dir, fake) = (Temp::new("late"), Fake::new(Ok(kettle())));
        let desk = Desk::new(dir.0.clone(), Box::new(fake.clone()));
        std::thread::scope(|s| {
            let look = s.spawn(|| desk.look(&song("Teatime"), &|| true, NOW));
            while fake.asked() == 0 {
                std::thread::yield_now();
            }
            desk.forget().unwrap();
            assert!(look.join().unwrap().found);
        });
        assert!(desk.shelf.files("json").is_empty());
    }

    #[test]
    fn names_one_service_and_writes_nothing_down() {
        let text = include_str!("lyrics.rs");
        let code = text.split_once("#[cfg(test)]").unwrap().0;
        let links: Vec<&str> = code.match_indices("://").map(|(at, _)| {
            let from = code[..at].rfind(|c: char| !c.is_ascii_alphabetic()).map_or(0, |n| n + 1);
            let len = code[from..].find(['"', ')', ' ', '\r', '\n']).unwrap();
            &code[from..from + len]
        }).collect();
        assert_eq!(links, ["https://github.com/AceMedia/ace-rig", ADDRESS, SEARCH]);
        for word in ["println!", "eprintln!", "dbg!", "print!", "game::log", ".emit"] {
            assert!(!code.contains(word), "{word}");
        }
        assert!(code.contains(".https_only(true).redirect(reqwest::redirect::Policy::none())"));
        // Each command looks at who calls it first, and a page cannot say what is sent.
        for name in ["lyrics_state", "lyrics_online_set", "lyrics_for", "lyrics_forget"] {
            let f = code.split_once(&format!("fn {name}(")).unwrap().1;
            assert!(f.split_once('{').unwrap().1.trim_start().starts_with("from_ours(window.label())?;"), "{name}");
        }
        let head = code.split_once("fn lyrics_for(").unwrap().1.split_once(')').unwrap().0;
        assert_eq!(head, "app: AppHandle, window: WebviewWindow, id: String");
        assert!(from_ours("main").is_ok() && from_ours("dash").is_ok() && from_ours("popup").is_err() && from_ours("wallpaper").is_err());
        // A window that saves the other settings has an old copy of this one.
        let save = include_str!("lib.rs").split_once("fn save_settings(").unwrap().1;
        assert!(save[..save.find("store_settings(").unwrap()].contains("s.lyrics_online = now.lyrics_online;"));
    }
}
