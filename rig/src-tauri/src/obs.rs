//! OBS Studio on this PC, through the WebSocket server it has of its own (obs-websocket, version
//! 5 of what it speaks). The dashboard shows what OBS does and its keys tell OBS what to do.
//!
//! One thread, started when it is first needed, has the connection and does all the talking.
//! What it knows is copied to `Shared`, which is locked only to read or write it. It is
//! connected only while something shows it or a key was just pressed.
//!
//! - The password OBS made is read from OBS's own file when connecting, used for that and let go
//!   of. It is in no setting, no error and nothing a page gets.
//! - Going live and ending a stream take two presses: see `arm`. A press that could not be sent
//!   in time is never sent later.

mod ws;

use ring::digest;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use ws::{Msg, No, Ws};

const ABSENT: &str = "OBS is not open.";
const OFF: &str = "OBS does not let other programs in. In OBS, open Tools, WebSocket Server Settings and turn the server on.";
const REFUSED: &str = "OBS did not accept its own password. Close OBS and open it again.";
const SILENT: &str = "OBS did not answer. Look at OBS before pressing again.";
const LIVE: &str = "You are already live.";
const NOT_LIVE: &str = "You are not live.";
const KICKED: &str = "OBS closed the link. Press a key to connect again.";
const CHANGED: &str = "Something changed in OBS between the two presses, so nothing was sent. Press again.";
const STARTING: &str = "OBS is starting the stream.";
const STOPPING: &str = "OBS is ending the stream.";

/// How long a press may take. After that it is not sent any more.
const PRESS: Duration = Duration::from_secs(3);
/// How long connecting and reading everything may take when nobody pressed anything.
const CONNECTING: Duration = Duration::from_secs(5);
const ANSWER: Duration = Duration::from_secs(3);
/// How long OBS is wanted after a page asked about it, and how much longer it stays connected.
const WANTED: Duration = Duration::from_secs(6);
const LINGER: Duration = Duration::from_secs(15);
const LISTEN: Duration = Duration::from_millis(50);
/// The waits after connecting failed once, twice and so on.
const WAITS: [Duration; 4] = [Duration::from_secs(3), Duration::from_secs(6), Duration::from_secs(12), Duration::from_secs(30)];
/// The wait after OBS did not accept its own password, when its file stays as it is.
const WAIT_REFUSED: Duration = Duration::from_secs(30);
/// The wait before the scenes and inputs are asked for again when OBS was not ready to say.
const WAIT_LISTS: Duration = Duration::from_secs(2);
/// The longest a stream counts as starting or stopping without a word from OBS.
const CHANGING: Duration = Duration::from_secs(30);
const POLL_BUSY: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_secs(5);

/// General, Config, Scenes, Inputs and Outputs, as obs-websocket numbers its kinds of event.
const EVENTS: u32 = 1 | 2 | 4 | 8 | 64;

// What a key says.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Turn {
    Start,
    Stop,
    Toggle,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Stream(Turn),
    Record(Turn),
    Camera(Turn),
    SaveReplay,
    Open,
    Scene(String),
    Mute(String),
    Unmute(String),
    MuteOtherWay(String),
}

/// What an "obs" key does, from its text: `stream:toggle`, `scene:Desk`, `open` and so on.
pub fn parse(what: &str) -> Result<Do, String> {
    let name = |n: &str| {
        let fine = (1..=200).contains(&n.chars().count()) && n.trim() == n && !n.chars().any(char::is_control);
        if fine {
            Ok(n.to_string())
        } else {
            Err("A scene or a sound input is written as its name in OBS, of 200 characters at most.".to_string())
        }
    };
    const UNKNOWN: &str = "That is not something OBS does from a key.";
    let turn = |t: &str| match t {
        "start" => Ok(Turn::Start),
        "stop" => Ok(Turn::Stop),
        "toggle" => Ok(Turn::Toggle),
        _ => Err(UNKNOWN.to_string()),
    };
    match what.split_once(':') {
        None if what == "open" => Ok(Do::Open),
        Some(("stream", t)) => turn(t).map(Do::Stream),
        Some(("record", t)) => turn(t).map(Do::Record),
        Some(("camera", t)) => turn(t).map(Do::Camera),
        Some(("replay", "save")) => Ok(Do::SaveReplay),
        Some(("scene", n)) => name(n).map(Do::Scene),
        Some(("mute", n)) => name(n).map(Do::Mute),
        Some(("unmute", n)) => name(n).map(Do::Unmute),
        Some(("mutetoggle", n)) => name(n).map(Do::MuteOtherWay),
        _ => Err(UNKNOWN.into()),
    }
}

// What the page gets.

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Stream {
    pub on: bool,
    pub reconnecting: bool,
    /// "starting" or "stopping" while it is on its way there, and otherwise empty.
    pub changing: &'static str,
    pub ms: u64,
    pub kbps: Option<u64>,
    pub dropped: u64,
    pub frames: u64,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Record {
    pub on: bool,
    pub paused: bool,
    pub ms: u64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Input {
    pub name: String,
    pub muted: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ArmedKey {
    pub key: String,
    pub doing: &'static str,
    pub left_ms: u64,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct State {
    /// "closed", "connecting", "open", "off", "refused", "kicked" or "trouble". Unless it is
    /// "open" there is nothing below but `why`.
    pub link: &'static str,
    pub why: &'static str,
    pub stream: Option<Stream>,
    pub record: Option<Record>,
    pub camera: Option<bool>,
    /// None where the replay buffer is not set up in OBS.
    pub replay: Option<bool>,
    pub scene: String,
    /// From the top down, as OBS shows them.
    pub scenes: Vec<String>,
    /// The inputs that have sound.
    pub inputs: Vec<Input>,
    pub armed: Option<ArmedKey>,
}

impl State {
    fn shut(link: &'static str, why: &'static str) -> State {
        State { link, why, ..State::default() }
    }

    /// Without what only counts up, for telling whether anything changed worth hearing of.
    fn still(mut self) -> State {
        if let Some(s) = &mut self.stream {
            *s = Stream { on: s.on, reconnecting: s.reconnecting, changing: s.changing, ..Stream::default() };
        }
        if let Some(r) = &mut self.record {
            r.ms = 0;
        }
        if let Some(a) = &mut self.armed {
            a.left_ms = 0;
        }
        self
    }
}

// Two presses to go live.

/// Longer than the slowest double click that Windows can be set to take.
const SOONEST: Duration = Duration::from_millis(700);
const LATEST: Duration = Duration::from_millis(4000);

/// The first press of a key that starts or ends a stream.
#[derive(Clone, Debug, PartialEq)]
struct Arm {
    key: String,
    window: String,
    what: String,
    live: bool,
    at: Instant,
}

/// What a first press answers: press again within `left_ms`, and it is done.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Armed {
    /// "start" or "stop".
    pub doing: &'static str,
    pub left_ms: u64,
}

#[derive(Debug, PartialEq)]
enum Arming {
    /// Nothing is sent. The same key again does it.
    Wait(Armed),
    /// The second press: start the stream, or else stop it.
    Go(Turn),
    No(&'static str),
}

impl Arm {
    fn doing(&self) -> &'static str {
        if self.live {
            "stop"
        } else {
            "start"
        }
    }
    fn left(&self, now: Instant) -> Option<u64> {
        LATEST.checked_sub(now.saturating_duration_since(self.at)).map(|d| d.as_millis() as u64)
    }
}

/// A press of the key `key` in `window`, which does `what`, while the stream is on or not. Only
/// the same key, seen in the same window and saying the same, counts as the second press, not
/// at once and not long after, and only if the stream is still as it was.
fn arm(slot: &mut Option<Arm>, key: &str, window: &str, what: &str, live: bool, now: Instant) -> Arming {
    let start = match what {
        "stream:start" => true,
        "stream:stop" => false,
        _ => !live,
    };
    if start == live {
        *slot = None;
        return Arming::No(if live { LIVE } else { NOT_LIVE });
    }
    let next = Arm { key: key.into(), window: window.into(), what: what.into(), live, at: now };
    if let Some(a) = slot.as_ref() {
        if (Arm { at: a.at, ..next.clone() }) == *a {
            if now.saturating_duration_since(a.at) < SOONEST {
                return Arming::Wait(Armed { doing: a.doing(), left_ms: a.left(now).unwrap_or(0) });
            }
            if a.left(now).is_some() {
                *slot = None;
                return Arming::Go(if start { Turn::Start } else { Turn::Stop });
            }
        }
    }
    let first = Armed { doing: next.doing(), left_ms: LATEST.as_millis() as u64 };
    *slot = Some(next);
    Arming::Wait(first)
}

/// Why the stream cannot be told anything just now. While it starts it can still be stopped, by
/// a key that says so and once OBS counts it as on.
fn under_way(s: &Stream, to_stop: bool) -> Option<&'static str> {
    match s.changing {
        "starting" if !(to_stop && s.on) => Some(STARTING),
        "stopping" => Some(STOPPING),
        _ => None,
    }
}

// OBS's own settings for its server.

/// Has no `Debug` and no `Serialize`, so that the password cannot be written out by accident.
struct Config {
    port: u16,
    password: Option<String>,
}

/// Why there is no connection.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fail {
    Absent,
    Off,
    Refused,
    /// Somebody ended the connection in OBS. It must not be made again on its own.
    Kicked,
    Silent,
}

impl Fail {
    fn state(self) -> State {
        match self {
            Fail::Absent => State::shut("closed", ABSENT),
            Fail::Off => State::shut("off", OFF),
            Fail::Refused => State::shut("refused", REFUSED),
            Fail::Kicked => State::shut("kicked", KICKED),
            Fail::Silent => State::shut("trouble", SILENT),
        }
    }

    /// What the code a connection ended with means. 4009 is a password that is not right, and
    /// 4011 the Kick button in OBS.
    fn of(code: u16) -> Fail {
        match code {
            4009 => Fail::Refused,
            4011 => Fail::Kicked,
            1000 | 1001 | 1005 | ws::GONE => Fail::Absent,
            _ => Fail::Silent,
        }
    }
}

/// Where OBS keeps them for this user.
fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA").filter(|a| !a.is_empty())?;
    Some(Path::new(&base).join("obs-studio").join("plugin_config").join("obs-websocket").join("config.json"))
}

fn read_config(path: &Path) -> Result<Config, Fail> {
    const LONGEST: u64 = 64 * 1024;
    // OBS writes it the first time it runs.
    let file = std::fs::File::open(path).map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { Fail::Absent } else { Fail::Silent })?;
    let mut text = Vec::new();
    file.take(LONGEST + 1).read_to_end(&mut text).map_err(|_| Fail::Silent)?;
    if text.len() as u64 > LONGEST {
        return Err(Fail::Silent);
    }
    let v: Value = serde_json::from_slice(&text).map_err(|_| Fail::Silent)?;
    if !v.is_object() {
        return Err(Fail::Silent);
    }
    // What is missing is as OBS has it from the start.
    if !v["server_enabled"].as_bool().unwrap_or(false) {
        return Err(Fail::Off);
    }
    let port = match &v["server_port"] {
        Value::Null => 4455,
        p => p.as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p != 0).ok_or(Fail::Silent)?,
    };
    let password = v["auth_required"].as_bool().unwrap_or(true).then(|| v["server_password"].as_str().map(String::from)).flatten();
    Ok(Config { port, password })
}

/// What proves that we know the password, without saying it.
fn auth(password: &str, salt: &str, challenge: &str) -> String {
    let hash = |t: String| crate::dash::base64(digest::digest(&digest::SHA256, t.as_bytes()).as_ref());
    hash(hash(format!("{password}{salt}")) + challenge)
}

// The connection.

fn num(v: &Value) -> u64 {
    v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)).unwrap_or(0)
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn names(v: &Value, field: &str) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x[field].as_str().map(String::from)).collect()).unwrap_or_default()
}

/// The scenes from the top down. OBS counts them from the bottom.
fn scenes(v: &Value) -> Vec<String> {
    let mut all: Vec<(Option<i64>, String)> = v.as_array().into_iter().flatten().filter_map(|s| Some((s["sceneIndex"].as_i64(), s["sceneName"].as_str()?.to_string()))).collect();
    if all.iter().all(|s| s.0.is_some()) {
        all.sort_by_key(|s| std::cmp::Reverse(s.0));
    } else {
        all.reverse();
    }
    all.into_iter().map(|s| s.1).collect()
}

/// How fast a stream goes out, from what OBS counted over about the last three seconds.
#[derive(Default)]
struct Rate(VecDeque<(u64, u64)>);

impl Rate {
    /// `bytes` sent in all and `ms` streamed in all. None until there are two to compare.
    fn kbps(&mut self, bytes: u64, ms: u64) -> Option<u64> {
        if self.0.back().is_some_and(|(b, m)| bytes < *b || ms < *m) {
            self.0.clear();
        }
        self.0.push_back((bytes, ms));
        while self.0.len() > 2 && ms - self.0[1].1 >= 3000 {
            self.0.pop_front();
        }
        let (b, m) = self.0[0];
        // Bits in a millisecond are kilobits in a second.
        (ms > m).then(|| (bytes - b).saturating_mul(8) / (ms - m))
    }
}

/// Whether an output is on after this event. OBS says "outputActive": false of one that is paused
/// or reconnecting, so its state counts first. None while it is on its way there.
fn output_on(data: &Value) -> Option<bool> {
    match data["outputState"].as_str().map(|s| s.trim_start_matches("OBS_WEBSOCKET_OUTPUT_")) {
        Some("STARTED" | "RESUMED" | "PAUSED" | "RECONNECTING" | "RECONNECTED") => Some(true),
        Some("STOPPED") => Some(false),
        Some(_) => None,
        None => data["outputActive"].as_bool(),
    }
}

struct Answer {
    ok: bool,
    code: u64,
    data: Value,
}

struct Conn {
    ws: Ws,
    asked: u64,
    facts: State,
    rate: Rate,
    /// When to ask what goes on again.
    due: Instant,
    /// The scenes or the inputs changed at this time and are to be read again.
    lists: Option<Instant>,
    /// OBS was not ready to say all of them. When to ask once more.
    lists_again: Option<Instant>,
    /// What was muted or not while the inputs were being read.
    mutes: Vec<(String, bool)>,
    /// What the stream is on its way to, and since when.
    changing: Option<(&'static str, Instant)>,
    leaving: bool,
}

/// One message of OBS's, or None when none came by `until`.
fn hear(ws: &mut Ws, until: Instant) -> Result<Option<Value>, Fail> {
    match ws.read(until.saturating_duration_since(Instant::now())) {
        None => Ok(None),
        Some(Msg::Text(t)) => serde_json::from_str(&t).map(Some).map_err(|_| Fail::Silent),
        Some(Msg::Closed(code)) => Err(Fail::of(code)),
    }
}

impl Conn {
    /// Says who we are and reads all there is to know.
    fn greet(mut ws: Ws, password: Option<String>, until: Instant) -> Result<Conn, Fail> {
        // One that hangs up before it has let us in is there, and is not well.
        let early = |f: Fail| if f == Fail::Absent { Fail::Silent } else { f };
        let wait = |ws: &mut Ws, op: u64| match hear(ws, until).map_err(early)? {
            Some(v) if v["op"] == op => Ok(v),
            _ => Err(Fail::Silent),
        };
        let hello = wait(&mut ws, 0)?;
        let mut me = json!({ "rpcVersion": 1, "eventSubscriptions": EVENTS });
        if let Some(a) = hello["d"].get("authentication").filter(|a| !a.is_null()) {
            let (Some(salt), Some(challenge)) = (a["salt"].as_str(), a["challenge"].as_str()) else { return Err(Fail::Silent) };
            me["authentication"] = auth(&password.ok_or(Fail::Refused)?, salt, challenge).into();
        }
        ws.text(&json!({ "op": 1, "d": me }).to_string()).map_err(|c| early(Fail::of(c)))?;
        wait(&mut ws, 2)?;
        let mut conn = Conn { ws, asked: 0, facts: State::shut("open", ""), rate: Rate::default(), due: Instant::now(), lists: None, lists_again: None, mutes: Vec::new(), changing: None, leaving: false };
        conn.read_status(until)?;
        conn.read_lists(until)?;
        Ok(conn)
    }

    /// Asks one thing and waits for its answer. What else is heard meanwhile is taken in.
    fn ask(&mut self, what: &str, data: Value, until: Instant) -> Result<Answer, Fail> {
        if Instant::now() >= until {
            return Err(Fail::Silent);
        }
        self.asked += 1;
        let id = format!("ace-{}", self.asked);
        let mut d = json!({ "requestType": what, "requestId": id });
        if !data.is_null() {
            d["requestData"] = data;
        }
        self.ws.text(&json!({ "op": 6, "d": d }).to_string()).map_err(Fail::of)?;
        loop {
            let mut v = hear(&mut self.ws, until)?.ok_or(Fail::Silent)?;
            if v["op"] == 7 && v["d"]["requestId"] == id.as_str() {
                let status = &v["d"]["requestStatus"];
                return Ok(Answer { ok: status["result"] == true, code: num(&status["code"]), data: v["d"]["responseData"].take() });
            }
            self.take_in(&v);
            if Instant::now() >= until {
                return Err(Fail::Silent);
            }
        }
    }

    /// The stream is "starting" or "stopping" from now on, or with nothing it has settled.
    fn change(&mut self, to: &'static str) {
        self.changing = (!to.is_empty()).then(|| (to, Instant::now()));
        if let Some(s) = &mut self.facts.stream {
            s.changing = to;
        }
    }

    /// False when OBS did not say.
    fn read_stream(&mut self, until: Instant) -> Result<bool, Fail> {
        let s = self.ask("GetStreamStatus", Value::Null, until)?;
        if s.ok {
            let mut now = Stream { on: s.data["outputActive"] == true, reconnecting: s.data["outputReconnecting"] == true, changing: self.changing.map_or("", |c| c.0), ..Stream::default() };
            if now.on {
                (now.ms, now.dropped, now.frames) = (num(&s.data["outputDuration"]), num(&s.data["outputSkippedFrames"]), num(&s.data["outputTotalFrames"]));
            }
            if now.on && !now.reconnecting {
                now.kbps = self.rate.kbps(num(&s.data["outputBytes"]), now.ms);
            } else {
                self.rate = Rate::default();
            }
            self.facts.stream = Some(now);
        }
        Ok(s.ok)
    }

    fn read_status(&mut self, until: Instant) -> Result<(), Fail> {
        self.read_stream(until)?;
        let r = self.ask("GetRecordStatus", Value::Null, until)?;
        if r.ok {
            let on = r.data["outputActive"] == true;
            self.facts.record = Some(Record { on, paused: on && r.data["outputPaused"] == true, ms: if on { num(&r.data["outputDuration"]) } else { 0 } });
        }
        let on = |a: Answer| a.data["outputActive"].as_bool().filter(|_| a.ok);
        self.facts.camera = on(self.ask("GetVirtualCamStatus", Value::Null, until)?);
        self.facts.replay = on(self.ask("GetReplayBufferStatus", Value::Null, until)?);
        let busy = self.facts.stream.as_ref().is_some_and(|s| s.on) || self.facts.record.as_ref().is_some_and(|r| r.on);
        self.due = Instant::now() + if busy { POLL_BUSY } else { POLL };
        Ok(())
    }

    fn read_lists(&mut self, until: Instant) -> Result<(), Fail> {
        (self.lists, self.lists_again) = (None, None);
        self.mutes.clear();
        let s = self.ask("GetSceneList", Value::Null, until)?;
        if s.ok {
            self.facts.scene = text(&s.data["currentProgramSceneName"]);
            self.facts.scenes = scenes(&s.data["scenes"]);
        }
        let i = self.ask("GetInputList", Value::Null, until)?;
        let mut whole = s.ok && i.ok;
        if i.ok {
            let mut inputs = Vec::new();
            for name in names(&i.data["inputs"], "inputName") {
                // One without sound does not have this. 207 is that OBS is not ready.
                let m = self.ask("GetInputMute", json!({ "inputName": name }), until)?;
                whole &= m.code != 207;
                if let Some(muted) = m.data["inputMuted"].as_bool().filter(|_| m.ok) {
                    inputs.push(Input { name, muted });
                }
            }
            for (name, muted) in std::mem::take(&mut self.mutes) {
                if let Some(i) = inputs.iter_mut().find(|i| i.name == name) {
                    i.muted = muted;
                }
            }
            self.facts.inputs = inputs;
        }
        if !whole {
            self.lists_again = Some(Instant::now() + WAIT_LISTS);
        }
        Ok(())
    }

    fn take_in(&mut self, v: &Value) {
        if v["op"] != 5 {
            return;
        }
        let data = &v["d"]["eventData"];
        let soon = |c: &mut Conn| c.due = Instant::now();
        match v["d"]["eventType"].as_str().unwrap_or("") {
            "StreamStateChanged" => {
                if let (Some(on), Some(s)) = (output_on(data), &mut self.facts.stream) {
                    s.on = on;
                    s.reconnecting = data["outputState"] == "OBS_WEBSOCKET_OUTPUT_RECONNECTING";
                }
                match data["outputState"].as_str() {
                    Some("OBS_WEBSOCKET_OUTPUT_STARTING") => self.change("starting"),
                    Some("OBS_WEBSOCKET_OUTPUT_STOPPING") => self.change("stopping"),
                    Some("OBS_WEBSOCKET_OUTPUT_STARTED" | "OBS_WEBSOCKET_OUTPUT_STOPPED") | None => self.change(""),
                    _ => {}
                }
                soon(self);
            }
            "RecordStateChanged" => {
                if let (Some(on), Some(r)) = (output_on(data), &mut self.facts.record) {
                    r.on = on;
                    r.paused = data["outputState"] == "OBS_WEBSOCKET_OUTPUT_PAUSED";
                }
                soon(self);
            }
            "VirtualcamStateChanged" => {
                self.facts.camera = output_on(data).or(self.facts.camera);
                soon(self);
            }
            "ReplayBufferStateChanged" => {
                self.facts.replay = output_on(data).or(self.facts.replay);
                soon(self);
            }
            "CurrentProgramSceneChanged" => self.facts.scene = text(&data["sceneName"]),
            "InputMuteStateChanged" => {
                if let (Some(name), Some(muted)) = (data["inputName"].as_str(), data["inputMuted"].as_bool()) {
                    if let Some(i) = self.facts.inputs.iter_mut().find(|i| i.name == name) {
                        i.muted = muted;
                    }
                    self.mutes.push((name.into(), muted));
                }
            }
            "SceneListChanged" | "SceneNameChanged" | "InputCreated" | "InputRemoved" | "InputNameChanged" | "CurrentSceneCollectionChanged" => {
                self.lists.get_or_insert_with(Instant::now);
            }
            "ExitStarted" => self.leaving = true,
            _ => {}
        }
    }

    /// Hears what OBS has to say for a moment, and asks again what is due.
    fn tend(&mut self) -> Result<(), Fail> {
        let heard = hear(&mut self.ws, Instant::now() + LISTEN)?;
        // Only what comes while the inputs are read is of use.
        self.mutes.clear();
        if let Some(v) = &heard {
            self.take_in(v);
        }
        if self.leaving {
            return Err(Fail::Absent);
        }
        if self.changing.is_some_and(|(_, since)| since.elapsed() > CHANGING) {
            self.change("");
        }
        // They often change several at a time.
        let changed = self.lists.is_some_and(|at| heard.is_none() || at.elapsed() > Duration::from_millis(500));
        if changed || self.lists_again.is_some_and(|at| Instant::now() >= at) {
            self.read_lists(Instant::now() + ANSWER)?;
        }
        if Instant::now() >= self.due {
            self.read_status(Instant::now() + ANSWER)?;
        }
        Ok(())
    }

    /// The request that does this, as things are now. A stream, a recording and the camera are
    /// always told which way to go.
    fn request(&self, what: &Do) -> Result<(&'static str, Value), String> {
        let start = |turn: &Turn, on: Option<bool>| match turn {
            Turn::Start => Ok(true),
            Turn::Stop => Ok(false),
            Turn::Toggle => on.map(|on| !on).ok_or("OBS does not say whether that is on.".to_string()),
        };
        Ok(match what {
            Do::Stream(t) => (if start(t, self.facts.stream.as_ref().map(|s| s.on))? { "StartStream" } else { "StopStream" }, Value::Null),
            Do::Record(t) => (if start(t, self.facts.record.as_ref().map(|r| r.on))? { "StartRecord" } else { "StopRecord" }, Value::Null),
            Do::Camera(t) => (if start(t, self.facts.camera)? { "StartVirtualCam" } else { "StopVirtualCam" }, Value::Null),
            Do::SaveReplay => ("SaveReplayBuffer", Value::Null),
            Do::Scene(n) => ("SetCurrentProgramScene", json!({ "sceneName": n })),
            Do::Mute(n) => ("SetInputMute", json!({ "inputName": n, "inputMuted": true })),
            Do::Unmute(n) => ("SetInputMute", json!({ "inputName": n, "inputMuted": false })),
            Do::MuteOtherWay(n) => ("ToggleInputMute", json!({ "inputName": n })),
            Do::Open => return Err("That is not something OBS is asked.".into()),
        })
    }
}

/// What to say of an answer. 500 is "already running" and 501 "not running".
fn verdict(what: &Do, request: &str, a: &Answer) -> Result<(), String> {
    match (what, a.code) {
        _ if a.ok => Ok(()),
        (Do::Stream(_) | Do::Record(_) | Do::Camera(_), 500) if request.starts_with("Start") => Ok(()),
        (Do::Stream(_) | Do::Record(_) | Do::Camera(_), 501) if request.starts_with("Stop") => Ok(()),
        (Do::Scene(n), 600) => Err(format!("OBS has no scene called {n}.")),
        (Do::Mute(n) | Do::Unmute(n) | Do::MuteOtherWay(n), 600) => Err(format!("OBS has no sound input called {n}.")),
        (Do::SaveReplay, 501 | 604) => Err("The replay buffer is not on in OBS.".into()),
        (_, code) => Err(format!("OBS did not do that ({code}).")),
    }
}

// The thread that has the connection.

/// What a second press was about: the connection, by its number, and whether the stream was on.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tie {
    conn: u64,
    live: bool,
}

#[derive(Default)]
struct Shared {
    state: State,
    /// The number of the connection that `state` is from.
    conn: u64,
    wanted_until: Option<Instant>,
    armed: Option<Arm>,
}

impl Shared {
    fn state(&self, now: Instant) -> State {
        let armed = self.armed.as_ref().filter(|_| self.state.link == "open").and_then(|a| Some(ArmedKey { key: a.key.clone(), doing: a.doing(), left_ms: a.left(now)? }));
        let link = if self.state.link.is_empty() { "closed" } else { self.state.link };
        State { armed, link, ..self.state.clone() }
    }
    fn want(&mut self) {
        self.wanted_until = Some(Instant::now() + WANTED);
        // As it is at first, and after nobody looked for a while.
        if self.state.link.is_empty() {
            self.state = State::shut("connecting", "");
        }
    }
}

type Reply = Sender<Result<(), String>>;

enum Job {
    /// Look again whether OBS is wanted, and what changed.
    Wake,
    /// OBS was just started, or somebody wanted it to be, so it is worth trying again soon.
    Started,
    /// Without anything to do it only makes sure of the connection.
    /// A stream is only started or stopped with a `Tie`.
    Do { what: Option<Do>, tie: Option<Tie>, deadline: Instant, reply: Reply },
}

fn lock(s: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy)]
struct Waits {
    failed: [Duration; 4],
    refused: Duration,
}

struct Worker {
    shared: Arc<Mutex<Shared>>,
    jobs: Receiver<Job>,
    path: Box<dyn Fn() -> Option<PathBuf> + Send>,
    tell: Box<dyn Fn(&State) + Send>,
    waits: Waits,
    conn: Option<Conn>,
    /// The number of the connection, or of the last one.
    number: u64,
    /// How often connecting failed since it last worked.
    failed: usize,
    /// None where time alone is no reason to try again.
    next_try: Option<Instant>,
    /// OBS's file was from this time when it let nobody in. Once it changes it is worth trying
    /// again at once.
    held: Option<Option<SystemTime>>,
    told: Option<(State, Option<Instant>)>,
}

impl Worker {
    fn new(shared: Arc<Mutex<Shared>>, jobs: Receiver<Job>, path: Box<dyn Fn() -> Option<PathBuf> + Send>, tell: Box<dyn Fn(&State) + Send>, waits: Waits) -> Worker {
        Worker { shared, jobs, path, tell, waits, conn: None, number: 0, failed: 0, next_try: Some(Instant::now()), held: None, told: None }
    }

    fn run(mut self) {
        while self.turn() {}
    }

    /// Copies what is known to where it is read, and tells the page if it is worth hearing.
    fn publish(&mut self, without: Option<State>) {
        let (now, at) = {
            let mut s = lock(&self.shared);
            match (&self.conn, without) {
                (Some(c), _) => (s.state, s.conn) = (c.facts.clone(), self.number),
                (None, Some(shut)) => {
                    s.state = shut;
                    s.armed = None;
                }
                (None, None) => {}
            }
            let now = s.state(Instant::now());
            let at = s.armed.as_ref().filter(|_| now.armed.is_some()).map(|a| a.at);
            (now, at)
        };
        let still = (now.clone().still(), at);
        if self.told.as_ref() != Some(&still) {
            self.told = Some(still);
            (self.tell)(&now);
        }
    }

    fn stamp(&self) -> Option<SystemTime> {
        std::fs::metadata((self.path)()?).ok()?.modified().ok()
    }

    fn connect(&mut self, until: Instant) -> Result<(), Fail> {
        let stamp = self.stamp();
        let made = self.open(until);
        match made {
            Ok(c) => {
                self.conn = Some(c);
                self.number += 1;
                (self.failed, self.held) = (0, None);
                self.publish(None);
                Ok(())
            }
            Err(f) => {
                self.lost(f, stamp);
                Err(f)
            }
        }
    }

    fn open(&mut self, until: Instant) -> Result<Conn, Fail> {
        let config = read_config(&(self.path)().ok_or(Fail::Absent)?)?;
        let ws = Ws::connect(config.port, until).map_err(|n| if n == No::Absent { Fail::Absent } else { Fail::Silent })?;
        if lock(&self.shared).state.link == "closed" {
            self.publish(Some(State::shut("connecting", "")));
        }
        Conn::greet(ws, config.password, until)
    }

    /// There is no connection now, and for this reason. `stamp` is when OBS wrote its file.
    fn lost(&mut self, why: Fail, stamp: Option<SystemTime>) {
        self.conn = None;
        self.held = [Fail::Off, Fail::Refused, Fail::Kicked].contains(&why).then_some(stamp);
        let waits = &self.waits.failed;
        let wait = match why {
            Fail::Kicked => None,
            Fail::Off | Fail::Refused => Some(self.waits.refused),
            Fail::Absent | Fail::Silent => Some(waits[self.failed.min(waits.len() - 1)]),
        };
        self.next_try = wait.map(|w| Instant::now() + w);
        self.failed += 1;
        self.publish(Some(why.state()));
    }

    /// One round: a job, or what is due. False when nobody can ask anything any more.
    fn turn(&mut self) -> bool {
        let until = lock(&self.shared).wanted_until;
        let wanted = until.is_some_and(|u| u > Instant::now());
        let mut job = if self.conn.is_some() {
            match self.jobs.try_recv() {
                Ok(j) => Some(j),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return false,
            }
        } else if wanted {
            let second = Duration::from_secs(1);
            let nap = self.next_try.map_or(second, |t| t.saturating_duration_since(Instant::now()).min(second));
            match self.jobs.recv_timeout(nap) {
                Ok(j) => Some(j),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return false,
            }
        } else {
            match self.jobs.recv() {
                Ok(j) => Some(j),
                Err(_) => return false,
            }
        };
        // Pages ask often. What they ask must not keep a press waiting behind it.
        while matches!(job, Some(Job::Wake)) {
            job = self.jobs.try_recv().ok();
        }
        match job {
            Some(Job::Do { what, tie, deadline, reply }) => {
                let done = self.act(what, tie, deadline);
                self.publish(None);
                let _ = reply.send(done);
                return true;
            }
            Some(Job::Started) => (self.failed, self.next_try, self.held) = (0, Some(Instant::now() + self.waits.failed[0]), None),
            Some(Job::Wake) | None => {}
        }
        let until = lock(&self.shared).wanted_until;
        let now = Instant::now();
        if let Some(c) = &mut self.conn {
            if until.is_none_or(|u| now > u + LINGER) {
                // Not wanted any more. The next one to look finds it as it was at first.
                self.conn = None;
                self.next_try = Some(now);
                self.publish(Some(State::default()));
            } else if let Err(f) = c.tend() {
                self.failed = 0;
                self.lost(f, self.stamp());
            } else {
                self.publish(None);
            }
        } else if until.is_some_and(|u| u > now) {
            let may = self.next_try.is_some_and(|t| now >= t) ||self.held.is_some_and(|stamp| self.stamp() != stamp);
            if may {
                let _ = self.connect(now + CONNECTING);
            } else {
                self.publish(None);
            }
        }
        true
    }

    /// Does what a key says, now or not at all: whatever goes wrong, it is not tried again.
    fn act(&mut self, what: Option<Do>, tie: Option<Tie>, deadline: Instant) -> Result<(), String> {
        if Instant::now() >= deadline {
            return Err(SILENT.into());
        }
        if let Some(Do::Stream(turn)) = &what {
            // What the first press was about has to be as it was, and OBS is asked once more.
            let (Some(tie), Some(c)) = (tie.filter(|t| t.conn == self.number), &mut self.conn) else { return Err(CHANGED.into()) };
            match c.read_stream(deadline) {
                Ok(true) => {
                    let now = c.facts.stream.clone().unwrap_or_default();
                    if let Some(why) = under_way(&now, *turn == Turn::Stop) {
                        return Err(why.into());
                    }
                    if c.leaving || now.on != tie.live {
                        return Err(CHANGED.into());
                    }
                }
                Ok(false) => return Err(SILENT.into()),
                Err(f) => {
                    self.failed = 0;
                    self.lost(f, self.stamp());
                    return Err(SILENT.into());
                }
            }
        } else if self.conn.is_none() {
            self.connect(deadline).map_err(|f| f.state().why.to_string())?;
        }
        let (Some(what), Some(c)) = (what, &mut self.conn) else { return Ok(()) };
        let (request, data) = c.request(&what)?;
        if Instant::now() >= deadline {
            return Err(SILENT.into());
        }
        // Before it is sent: OBS may say that it is done before it answers. Nobody is told until then.
        match request {
            "StartStream" => c.change("starting"),
            "StopStream" => c.change("stopping"),
            _ => {}
        }
        match c.ask(request, data, deadline) {
            Ok(a) => {
                c.due = Instant::now();
                if !a.ok && matches!(what, Do::Stream(_)) {
                    c.change("");
                }
                verdict(&what, request, &a)
            }
            Err(f) => {
                self.failed = 0;
                self.lost(f, self.stamp());
                Err(SILENT.into())
            }
        }
    }
}

/// The way to the thread, for the commands.
struct Link {
    shared: Arc<Mutex<Shared>>,
    jobs: Sender<Job>,
}

impl Link {
    fn start(path: Box<dyn Fn() -> Option<PathBuf> + Send>, tell: Box<dyn Fn(&State) + Send>, waits: Waits) -> Link {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (jobs, inbox) = channel();
        let worker = Worker::new(shared.clone(), inbox, path, tell, waits);
        let _ = std::thread::Builder::new().name("obs".into()).spawn(move || worker.run());
        Link { shared, jobs }
    }

    /// What is known now. Asking keeps OBS connected for a while.
    fn state(&self) -> State {
        let now = {
            let mut s = lock(&self.shared);
            s.want();
            s.state(Instant::now())
        };
        let _ = self.jobs.send(Job::Wake);
        now
    }

    fn ask(&self, what: Option<Do>, tie: Option<Tie>) -> Result<(), String> {
        let (reply, answer) = channel();
        let _ = self.jobs.send(Job::Do { what, tie, deadline: Instant::now() + PRESS, reply });
        // The thread gives up at the deadline itself. This is for one that hangs.
        answer.recv_timeout(PRESS + Duration::from_millis(500)).unwrap_or_else(|_| Err(SILENT.into()))
    }

    fn press(&self, key: &str, window: &str, what: &str) -> Result<Option<Armed>, String> {
        let what_to_do = parse(what)?;
        let open = {
            let mut s = lock(&self.shared);
            s.want();
            s.state.link == "open"
        };
        if !matches!(what_to_do, Do::Stream(_)) {
            return self.ask(Some(what_to_do), None).map(|()| None);
        }
        if !open {
            self.ask(None, None)?;
        }
        let (arming, tie) = {
            let mut s = lock(&self.shared);
            let stream = s.state.stream.as_ref().ok_or(SILENT)?;
            let (live, busy) = (stream.on, under_way(stream, what_to_do == Do::Stream(Turn::Stop)));
            if let Some(why) = busy {
                s.armed = None;
                return Err(why.into());
            }
            let tie = Tie { conn: s.conn, live };
            (arm(&mut s.armed, key, window, what, live, Instant::now()), tie)
        };
        let _ = self.jobs.send(Job::Wake);
        match arming {
            Arming::Wait(a) => Ok(Some(a)),
            Arming::Go(turn) => self.ask(Some(Do::Stream(turn)), Some(tie)).map(|()| None),
            Arming::No(why) => Err(why.into()),
        }
    }
}

fn link(app: &AppHandle) -> &'static Link {
    static ONE: OnceLock<Link> = OnceLock::new();
    ONE.get_or_init(|| {
        let app = app.clone();
        let tell = move |s: &State| {
            let _ = app.emit_to(crate::dash::LABEL, "obs", s);
        };
        Link::start(Box::new(config_path), Box::new(tell), Waits { failed: WAITS, refused: WAIT_REFUSED })
    })
}

/// A key that does `what` was pressed in `window`. For the first of the two presses that a stream
/// takes it answers what a second one will do.
pub fn press(app: &AppHandle, key: &str, window: &str, what: &str) -> Result<Option<Armed>, String> {
    if parse(what)? == Do::Open {
        return open(app).map(|()| None);
    }
    link(app).press(key, window, what)
}

// OBS itself.

/// Where OBS is: where its installer says, or else where it usually goes.
#[cfg_attr(not(windows), allow(dead_code))]
fn program(r: &dyn crate::reg::Reg, usual: Option<&str>, there: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let said = [r"SOFTWARE\OBS Studio", r"SOFTWARE\WOW6432Node\OBS Studio"].into_iter().filter_map(|k| r.get(crate::reg::Root::Machine, k, "")?.text().map(PathBuf::from));
    let all = said.filter(|p| p.is_absolute()).chain(usual.map(|u| Path::new(u).join("obs-studio")));
    all.map(|p| p.join("bin").join("64bit").join("obs64.exe")).find(|p| there(p))
}

#[cfg_attr(not(windows), allow(dead_code))]
fn running() -> bool {
    let mut all = sysinfo::System::new();
    all.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing());
    let found = all.processes().values().any(|p| p.name().eq_ignore_ascii_case("obs64.exe"));
    found
}

/// Starts it unless it runs, one at a time, so that two presses at once do not start two. Whether
/// it did.
#[cfg_attr(not(windows), allow(dead_code))]
fn start_once(running: impl Fn() -> bool, start: impl FnOnce() -> Result<(), String>) -> Result<bool, String> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if running() {
        return Ok(false);
    }
    start().map(|()| true)
}

#[cfg(windows)]
fn open(app: &AppHandle) -> Result<(), String> {
    start_once(running, || {
        let usual = std::env::var("ProgramFiles").ok();
        let exe = program(&crate::reg::Windows, usual.as_deref(), Path::is_file).ok_or("Ace Rig cannot find OBS on this PC.")?;
        // It looks for its own files from the folder it is started in.
        crate::deck::launch(&exe.to_string_lossy(), &[]).map_err(|_| "Ace Rig could not start OBS.".to_string())
    })?;
    // Where it runs already this is still a press of a key, after which it may be connected again.
    let _ = link(app).jobs.send(Job::Started);
    Ok(())
}

#[cfg(not(windows))]
fn open(_app: &AppHandle) -> Result<(), String> {
    Err("Only on Windows.".into())
}

/// What OBS does now, at once and from memory. The connection is kept while this is asked.
#[tauri::command(async)]
pub fn obs_state(window: WebviewWindow) -> Result<State, String> {
    crate::quick::from_our_controls(window.label())?;
    Ok(link(window.app_handle()).state())
}

/// Starts OBS, unless it runs already.
#[tauri::command(async)]
pub fn obs_open(window: WebviewWindow) -> Result<(), String> {
    crate::quick::from_our_controls(window.label())?;
    open(window.app_handle())
}

#[cfg(test)]
mod tests {
    use super::ws::fake::{self, Peer};
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread::{sleep, spawn};

    const PASSWORD: &str = "only-for-tests-8c1f";
    const SALT: &str = "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=";
    const CHALLENGE: &str = "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY=";
    const FAST: Waits = Waits { failed: [Duration::from_millis(20); 4], refused: Duration::from_secs(30) };
    const LONG: Duration = Duration::from_secs(5);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// A file of OBS's settings that is not OBS's.
    struct File(PathBuf);
    impl File {
        fn new(text: &str) -> File {
            static N: AtomicUsize = AtomicUsize::new(0);
            let f = File(std::env::temp_dir().join(format!("ace-rig-obs-{}-{}.json", std::process::id(), N.fetch_add(1, Ordering::SeqCst))));
            std::fs::write(&f.0, text).unwrap();
            f
        }
        fn server(port: u16, password: Option<&str>) -> File {
            File::new(&json!({ "alerts_enabled": false, "auth_required": password.is_some(), "server_enabled": true, "server_password": password.unwrap_or("left over"), "server_port": port }).to_string())
        }
    }
    impl Drop for File {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// What the stand-in does with a request instead of answering it as OBS would.
    enum Odd {
        /// First says this, and then answers.
        Say(Value),
        Code(u64),
        HangUp,
        HalfAFrame,
        Nothing,
        /// Says yes, and nothing comes of it yet.
        Slow,
        Close(u16),
        /// Says other things without end.
        Flood,
    }

    type Log = Arc<Mutex<Vec<(usize, Value)>>>;

    /// Stands in for OBS on a port of its own. `log` is all it was sent, by connection.
    struct Fake {
        port: u16,
        log: Log,
        say: Arc<Mutex<Vec<Value>>>,
        live: Arc<Mutex<bool>>,
    }

    fn event(kind: &str, data: Value) -> Value {
        json!({ "op": 5, "d": { "eventType": kind, "eventIntent": 1, "eventData": data } })
    }

    impl Fake {
        fn new(password: Option<&'static str>, odd: impl Fn(usize, &str) -> Option<Odd> + Send + Sync + 'static) -> Fake {
            let (l, port) = fake::listen();
            let f = Fake { port, log: Log::default(), say: Arc::default(), live: Arc::default() };
            let (log, say, live, odd) = (f.log.clone(), f.say.clone(), f.live.clone(), Arc::new(odd));
            spawn(move || {
                for (n, s) in l.incoming().enumerate() {
                    let (log, say, live, odd) = (log.clone(), say.clone(), live.clone(), odd.clone());
                    spawn(move || serve(fake::greet(s.unwrap(), fake::good), n, password, &log, &say, &live, &*odd));
                }
            });
            f
        }
        /// The kinds of request it got, without those that only ask.
        fn did(&self) -> Vec<String> {
            self.log.lock().unwrap().iter().filter_map(|(_, v)| v["d"]["requestType"].as_str()).filter(|t| !t.starts_with("Get")).map(String::from).collect()
        }
        fn connections(&self) -> usize {
            self.log.lock().unwrap().iter().filter(|(_, v)| v["op"] == 1).count()
        }
        fn event(&self, kind: &str, data: Value) {
            self.say.lock().unwrap().push(event(kind, data));
        }
    }

    fn serve(mut p: Peer, n: usize, password: Option<&str>, log: &Log, say: &Mutex<Vec<Value>>, live: &Mutex<bool>, odd: &dyn Fn(usize, &str) -> Option<Odd>) {
        if matches!(odd(n, "Hello"), Some(Odd::HangUp)) {
            return;
        }
        let mut hello = json!({ "op": 0, "d": { "obsWebSocketVersion": "5.5.0", "rpcVersion": 1 } });
        if password.is_some() {
            hello["d"]["authentication"] = json!({ "challenge": CHALLENGE, "salt": SALT });
        }
        p.text(&hello.to_string());
        let read = |p: &mut Peer| -> Option<Value> {
            loop {
                match p.read()? {
                    (1, t) => {
                        let v: Value = serde_json::from_slice(&t).unwrap();
                        log.lock().unwrap().push((n, v.clone()));
                        return Some(v);
                    }
                    (8, _) => return None,
                    _ => {}
                }
            }
        };
        let Some(me) = read(&mut p) else { return };
        if password.is_some_and(|w| me["d"]["authentication"] != auth(w, SALT, CHALLENGE).as_str()) {
            p.close(4009);
            return;
        }
        p.text(&json!({ "op": 2, "d": { "negotiatedRpcVersion": 1 } }).to_string());
        // Events go out on their own, whatever is asked.
        let waiting = p.s.try_clone().unwrap();
        waiting.set_read_timeout(Some(ms(10))).unwrap();
        loop {
            for v in std::mem::take(&mut *say.lock().unwrap()) {
                p.text(&v.to_string());
            }
            let mut one = [0u8; 1];
            match waiting.peek(&mut one) {
                Ok(0) => return,
                Ok(_) => {}
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
                Err(_) => return,
            }
            waiting.set_read_timeout(None).unwrap();
            let Some(v) = read(&mut p) else { return };
            waiting.set_read_timeout(Some(ms(10))).unwrap();
            let kind = v["d"]["requestType"].as_str().unwrap().to_string();
            let (mut code, mut slow) = (100, false);
            match odd(n, &kind) {
                Some(Odd::Slow) => slow = true,
                Some(Odd::Close(c)) => {
                    p.close(c);
                    return;
                }
                Some(Odd::HangUp) => return,
                Some(Odd::HalfAFrame) => {
                    p.raw(&fake::frame(0x81, b"{\"op\":7,\"d\":{}}")[..6]);
                    return;
                }
                Some(Odd::Nothing) => continue,
                Some(Odd::Flood) => {
                    let other = fake::frame(0x81, event("Other", Value::Null).to_string().as_bytes()).repeat(50);
                    while std::io::Write::write_all(&mut p.s, &other).is_ok() {}
                    return;
                }
                Some(Odd::Say(v)) => p.text(&v.to_string()),
                Some(Odd::Code(c)) => code = c,
                None => {}
            }
            let on = *live.lock().unwrap();
            let data = match kind.as_str() {
                "GetStreamStatus" => json!({ "outputActive": on, "outputReconnecting": false, "outputDuration": 61_000, "outputBytes": 9_000_000, "outputSkippedFrames": 7, "outputTotalFrames": 3660 }),
                "GetRecordStatus" => json!({ "outputActive": true, "outputPaused": true, "outputDuration": 5000 }),
                "GetVirtualCamStatus" => json!({ "outputActive": false }),
                "GetReplayBufferStatus" => {
                    code = 604;
                    Value::Null
                }
                "GetSceneList" => json!({ "currentProgramSceneName": "Desk", "scenes": [{ "sceneIndex": 0, "sceneName": "Ending" }, { "sceneIndex": 1, "sceneName": "Desk" }] }),
                "GetInputList" => json!({ "inputs": [{ "inputName": "Mic" }, { "inputName": "Webcam" }, { "inputName": "Desktop: Audio" }] }),
                "GetInputMute" if v["d"]["requestData"]["inputName"] == "Webcam" => {
                    code = 604;
                    Value::Null
                }
                "GetInputMute" => json!({ "inputMuted": v["d"]["requestData"]["inputName"] == "Mic" }),
                "StartStream" | "StopStream" if !slow => {
                    *live.lock().unwrap() = kind == "StartStream";
                    say.lock().unwrap().push(event("StreamStateChanged", json!({ "outputActive": kind == "StartStream", "outputState": if kind == "StartStream" { "OBS_WEBSOCKET_OUTPUT_STARTED" } else { "OBS_WEBSOCKET_OUTPUT_STOPPED" } })));
                    Value::Null
                }
                _ => Value::Null,
            };
            p.text(&json!({ "op": 7, "d": { "requestType": kind, "requestId": v["d"]["requestId"], "requestStatus": { "result": code == 100, "code": code, "comment": "in English" }, "responseData": data } }).to_string());
        }
    }

    type Told = Arc<Mutex<Vec<State>>>;

    fn start(f: &File) -> (Link, Told) {
        start_with(f, FAST)
    }

    fn start_with(f: &File, waits: Waits) -> (Link, Told) {
        let (path, told) = (f.0.clone(), Told::default());
        let to = told.clone();
        (Link::start(Box::new(move || Some(path.clone())), Box::new(move |s| to.lock().unwrap().push(s.clone())), waits), told)
    }

    fn until(what: &str, mut is: impl FnMut() -> bool) {
        let before = Instant::now();
        while !is() {
            assert!(before.elapsed() < LONG, "never came: {what}");
            sleep(ms(5));
        }
    }

    fn opened(link: &Link) -> State {
        until("open", || link.state().link == "open");
        link.state()
    }

    #[test]
    fn proves_the_password_as_obs_wants_it() {
        assert_eq!(auth("supersecretpassword", SALT, CHALLENGE), "1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4=");
    }

    #[test]
    fn reads_what_a_key_says() {
        let long = "n".repeat(200);
        for (text, is) in [
            ("stream:start", Do::Stream(Turn::Start)),
            ("stream:stop", Do::Stream(Turn::Stop)),
            ("stream:toggle", Do::Stream(Turn::Toggle)),
            ("record:toggle", Do::Record(Turn::Toggle)),
            ("camera:stop", Do::Camera(Turn::Stop)),
            ("replay:save", Do::SaveReplay),
            ("open", Do::Open),
            ("scene:Desk: close \u{e9}\"}", Do::Scene("Desk: close \u{e9}\"}".into())),
            ("mute:Mic", Do::Mute("Mic".into())),
            ("unmute:Mic", Do::Unmute("Mic".into())),
            ("mutetoggle:Mic", Do::MuteOtherWay("Mic".into())),
            (&format!("scene:{long}"), Do::Scene(long.clone())),
        ] {
            assert_eq!(parse(text), Ok(is), "{text}");
        }
        for bad in ["", "stream", "stream:", "stream:Start", "stream:start:now", "record:pause", "replay:start", "replay", "open:", "Open", "scene", "scene:", "scene: Desk", "scene:Desk ", "scene:a\u{7}b", "mute:", "volume:Mic", "ToggleRecord", " open", &format!("scene:{long}n")] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_stream_takes_the_same_key_twice_in_time() {
        let t = Instant::now();
        let first = |doing| Arming::Wait(Armed { doing, left_ms: 4000 });
        let twice = |second: (&str, &str, &str, bool), after: Duration| {
            let mut slot = None;
            assert_eq!(arm(&mut slot, "k", "dash", "stream:toggle", false, t), first("start"));
            let got = arm(&mut slot, second.0, second.1, second.2, second.3, t + after);
            (got, slot)
        };
        let same = ("k", "dash", "stream:toggle", false);
        // Too soon changes nothing, and the time still runs from the first press.
        let (got, slot) = twice(same, ms(699));
        assert_eq!((got, slot.unwrap().at), (Arming::Wait(Armed { doing: "start", left_ms: 3301 }), t));
        for after in [700, 4000] {
            assert_eq!(twice(same, ms(after)), (Arming::Go(Turn::Start), None), "{after}");
        }
        // Too late, or anything that is not the same, is a first press of its own.
        for (second, after) in [(same, 4001), (("k2", "dash", "stream:toggle", false), 1000), (("k", "main", "stream:toggle", false), 1000), (("k", "dash", "stream:start", false), 1000)] {
            let (got, slot) = twice(second, ms(after));
            assert_eq!((got, slot.unwrap().at), (first("start"), t + ms(after)), "{second:?}");
        }
        // The stream began or ended in between.
        let (got, slot) = twice(("k", "dash", "stream:toggle", true), ms(1000));
        assert_eq!((got, slot.unwrap().live), (first("stop"), true));
        let mut slot = None;
        assert_eq!(arm(&mut slot, "k", "dash", "stream:stop", true, t), first("stop"));
        assert_eq!(arm(&mut slot, "k", "dash", "stream:stop", true, t + ms(900)), Arming::Go(Turn::Stop));
        assert_eq!(arm(&mut slot, "k", "dash", "stream:stop", true, t), first("stop"));
        assert_eq!((arm(&mut slot, "k", "dash", "stream:stop", false, t + ms(900)), slot.take()), (Arming::No("You are not live."), None));
        assert_eq!(arm(&mut slot, "k", "dash", "stream:start", true, t), Arming::No("You are already live."));
    }

    #[test]
    fn the_bitrate_is_of_the_last_three_seconds() {
        let mut r = Rate::default();
        assert_eq!(r.kbps(1_000_000, 10_000), None);
        assert_eq!(r.kbps(1_000_000, 10_000), None);
        assert_eq!(r.kbps(1_750_000, 11_000), Some(6000));
        assert_eq!((r.kbps(2_500_000, 12_000), r.kbps(3_250_000, 13_000)), (Some(6000), Some(6000)));
        // Nothing goes out any more, and after three seconds that is all there is to see.
        assert_eq!((r.kbps(3_250_000, 14_000), r.kbps(3_250_000, 15_000), r.kbps(3_250_000, 16_000)), (Some(4000), Some(2000), Some(0)));
        // A new stream counts from the start again.
        assert_eq!((r.kbps(500, 17_000), r.kbps(250_500, 18_000), r.kbps(300_000, 100)), (None, Some(2000), None));
    }

    #[test]
    fn reads_the_settings_obs_has_for_its_server() {
        let read = |t: &str| {
            let f = File::new(t);
            read_config(&f.0).map(|c| (c.port, c.password)).map_err(|f| f.state().link)
        };
        assert_eq!(read(r#"{ "server_enabled": true, "server_port": 4460, "auth_required": true, "server_password": "p" }"#), Ok((4460, Some("p".into()))));
        assert_eq!(read(r#"{ "server_enabled": true, "server_port": 4460, "auth_required": false, "server_password": "p" }"#), Ok((4460, None)));
        assert_eq!(read(r#"{ "server_enabled": true }"#), Ok((4455, None)));
        assert_eq!(read(r#"{ "server_enabled": false, "server_port": 4460 }"#), Err("off"));
        assert_eq!(read("{}"), Err("off"));
        for broken in ["", "[]", "{ \"server_enabled\": tr", r#"{ "server_enabled": true, "server_port": 0 }"#, r#"{ "server_enabled": true, "server_port": 70000 }"#, r#"{ "server_enabled": true, "server_port": "4455" }"#, &format!("{{ \"server_enabled\": true, \"x\": \"{}\" }}", "x".repeat(64 * 1024))] {
            assert_eq!(read(broken), Err("trouble"), "{}", &broken[..broken.len().min(60)]);
        }
        assert_eq!(read_config(Path::new("no such folder/no such file.json")).map(|c| c.port), Err(Fail::Absent));
    }

    #[test]
    fn says_who_it_is_and_reads_what_goes_on() {
        for password in [None, Some(PASSWORD)] {
            let obs = Fake::new(password, |_, _| None);
            let file = File::server(obs.port, password);
            let (link, told) = start(&file);
            assert_eq!(link.state(), State::shut("connecting", ""));
            let s = opened(&link);
            let all = json!({
                "link": "open", "why": "",
                "stream": { "on": false, "reconnecting": false, "changing": "", "ms": 0, "kbps": null, "dropped": 0, "frames": 0 },
                "record": { "on": true, "paused": true, "ms": 5000 },
                "camera": false, "replay": null, "scene": "Desk", "scenes": ["Desk", "Ending"],
                "inputs": [{ "name": "Mic", "muted": true }, { "name": "Desktop: Audio", "muted": false }],
                "armed": null
            });
            assert_eq!(serde_json::to_value(&s).unwrap(), all);
            let log = obs.log.lock().unwrap().clone();
            let me = match password {
                None => json!({ "op": 1, "d": { "rpcVersion": 1, "eventSubscriptions": 79 } }),
                Some(p) => json!({ "op": 1, "d": { "rpcVersion": 1, "eventSubscriptions": 79, "authentication": auth(p, SALT, CHALLENGE) } }),
            };
            assert_eq!(log[0].1, me);
            assert_eq!(log[1].1, json!({ "op": 6, "d": { "requestType": "GetStreamStatus", "requestId": "ace-1" } }));
            // Nothing that is told, sent or shown has the password in it.
            let sent: String = log.iter().map(|(_, v)| v.to_string()).collect();
            let shown = serde_json::to_string(&*told.lock().unwrap()).unwrap() + &format!("{s:?}");
            assert!(!sent.contains(PASSWORD) && !shown.contains(PASSWORD));
            assert_eq!(told.lock().unwrap().iter().map(|s| s.link).collect::<Vec<_>>().last(), Some(&"open"));
        }
    }

    #[test]
    fn asks_exactly_for_what_a_key_says() {
        let obs = Fake::new(None, |_, kind| match kind {
            // Something else is said between the request and its answer.
            "SetCurrentProgramScene" => Some(Odd::Say(event("CurrentProgramSceneChanged", json!({ "sceneName": "Ending" })))),
            "StopRecord" => Some(Odd::Code(501)),
            "StartVirtualCam" => Some(Odd::Code(500)),
            "ToggleInputMute" => Some(Odd::Code(600)),
            "SaveReplayBuffer" => Some(Odd::Code(501)),
            "StartRecord" => Some(Odd::Code(500)),
            _ => None,
        });
        let file = File::server(obs.port, None);
        let (link, _) = start(&file);
        // The first one connects on its own.
        let odd = "En\"d}: x";
        assert_eq!(link.press("a", "main", &format!("scene:{odd}")), Ok(None));
        assert_eq!(link.state().scene, "Ending");
        assert_eq!(link.press("a", "main", "mute:Mic"), Ok(None));
        assert_eq!(link.press("a", "main", "unmute:Mic"), Ok(None));
        assert_eq!(link.press("a", "main", "mutetoggle:Gone").unwrap_err(), "OBS has no sound input called Gone.");
        assert_eq!(link.press("a", "main", "record:toggle"), Ok(None));
        assert_eq!(link.press("a", "main", "record:start"), Ok(None));
        assert_eq!(link.press("a", "main", "camera:toggle"), Ok(None));
        assert_eq!(link.press("a", "main", "replay:save").unwrap_err(), "The replay buffer is not on in OBS.");
        let log = obs.log.lock().unwrap().clone();
        let did: Vec<(String, Value)> = log.iter().map(|(_, v)| &v["d"]).filter(|d| d["requestType"].as_str().is_some_and(|t| !t.starts_with("Get"))).map(|d| (text(&d["requestType"]), d["requestData"].clone())).collect();
        let want = [
            ("SetCurrentProgramScene", json!({ "sceneName": odd })),
            ("SetInputMute", json!({ "inputName": "Mic", "inputMuted": true })),
            ("SetInputMute", json!({ "inputName": "Mic", "inputMuted": false })),
            ("ToggleInputMute", json!({ "inputName": "Gone" })),
            ("StopRecord", Value::Null),
            ("StartRecord", Value::Null),
            ("StartVirtualCam", Value::Null),
            ("SaveReplayBuffer", Value::Null),
        ];
        assert_eq!(did, want.map(|(t, d)| (t.to_string(), d)));
        // Every request has an id of its own.
        let mut ids: Vec<String> = log.iter().skip(1).map(|(_, v)| text(&v["d"]["requestId"])).collect();
        let all = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), all);
        assert_eq!(verdict(&Do::Scene("X".into()), "SetCurrentProgramScene", &Answer { ok: false, code: 600, data: Value::Null }).unwrap_err(), "OBS has no scene called X.");
        // Already running is no success for a stop, nor the other way about.
        assert!(verdict(&Do::Record(Turn::Stop), "StopRecord", &Answer { ok: false, code: 500, data: Value::Null }).is_err());
    }

    #[test]
    fn hears_what_changes_and_tells_only_what_matters() {
        let obs = Fake::new(None, |_, _| None);
        let file = File::server(obs.port, None);
        let (link, told) = start(&file);
        opened(&link);
        obs.event("InputMuteStateChanged", json!({ "inputName": "Mic", "inputMuted": false }));
        until("the sound", || link.state().inputs[0] == Input { name: "Mic".into(), muted: false });
        obs.event("CurrentProgramSceneChanged", json!({ "sceneName": "Ending" }));
        until("the scene", || link.state().scene == "Ending");
        // Read anew, and the stand-in still says it is the other one.
        obs.event("SceneListChanged", json!({ "scenes": [] }));
        until("the list", || link.state().scene == "Desk");
        *obs.live.lock().unwrap() = true;
        obs.event("StreamStateChanged", json!({ "outputActive": true, "outputState": "OBS_WEBSOCKET_OUTPUT_STARTED" }));
        until("the stream", || link.state().stream.is_some_and(|s| s.on && (s.ms, s.dropped, s.frames) == (61_000, 7, 3660)));
        let n = told.lock().unwrap().len();
        sleep(ms(1300));
        assert_eq!(told.lock().unwrap().len(), n, "time alone is not told");
        obs.event("ExitStarted", Value::Null);
        until("the end", || told.lock().unwrap().iter().any(|s| s.link == "closed" && s.why == ABSENT && s.stream.is_none()));
    }

    #[test]
    fn a_paused_or_reconnecting_output_is_still_on() {
        let on = |state: &str| output_on(&json!({ "outputActive": false, "outputState": format!("OBS_WEBSOCKET_OUTPUT_{state}") }));
        assert_eq!((on("PAUSED"), on("RECONNECTING"), on("STOPPED"), on("STARTING"), on("STOPPING")), (Some(true), Some(true), Some(false), None, None));
        assert_eq!((output_on(&json!({ "outputActive": true })), output_on(&json!({}))), (Some(true), None));
    }

    #[test]
    fn a_wrong_password_is_tried_once_until_obs_writes_its_file_or_a_key_is_pressed() {
        let obs = Fake::new(Some("another"), |_, _| None);
        let file = File::server(obs.port, Some(PASSWORD));
        let (link, told) = start(&file);
        until("no", || link.state().link == "refused");
        for _ in 0..30 {
            assert_eq!(link.state(), State::shut("refused", REFUSED));
            sleep(ms(10));
        }
        assert_eq!(obs.connections(), 1);
        let said = link.press("a", "main", "mute:Mic").unwrap_err();
        assert_eq!((said.as_str(), obs.connections()), (REFUSED, 2));
        assert!(!said.contains(PASSWORD) && !serde_json::to_string(&*told.lock().unwrap()).unwrap().contains(PASSWORD));
        sleep(ms(50));
        std::fs::write(&file.0, json!({ "auth_required": true, "server_enabled": true, "server_password": "another", "server_port": obs.port }).to_string()).unwrap();
        opened(&link);
        assert_eq!(obs.connections(), 3);
    }

    #[test]
    fn says_so_when_the_server_is_off_or_obs_is_not_there() {
        let file = File::new(r#"{ "server_enabled": false }"#);
        let (link, _) = start(&file);
        until("off", || link.state() == State::shut("off", OFF));
        assert_eq!(link.press("a", "main", "stream:start").unwrap_err(), OFF);
        let (l, port) = fake::listen();
        drop(l);
        let file = File::server(port, None);
        let (link, _) = start(&file);
        until("closed", || link.state() == State::shut("closed", ABSENT));
        assert_eq!(link.press("a", "main", "record:start").unwrap_err(), ABSENT);
    }

    #[test]
    fn one_that_hangs_up_before_it_said_hello_is_tried_again() {
        let obs = Fake::new(None, |n, kind| (n < 2 && kind == "Hello").then_some(Odd::HangUp));
        let file = File::server(obs.port, None);
        let (link, told) = start(&file);
        opened(&link);
        assert!(told.lock().unwrap().iter().any(|s| *s == State::shut("trouble", SILENT)));
    }

    #[test]
    fn nothing_is_sent_again_after_the_connection_went() {
        for half in [false, true] {
            let obs = Fake::new(None, move |_, kind| (kind == "SetCurrentProgramScene").then_some(if half { Odd::HalfAFrame } else { Odd::HangUp }));
            let file = File::server(obs.port, None);
            let (link, _) = start(&file);
            opened(&link);
            assert_eq!(link.press("a", "main", "scene:Ending").unwrap_err(), SILENT);
            until("another connection", || obs.connections() == 2);
            opened(&link);
            sleep(ms(200));
            assert_eq!(obs.did(), ["SetCurrentProgramScene"]);
        }
    }

    #[test]
    fn a_press_that_is_too_late_is_never_sent() {
        let obs = Fake::new(None, |_, kind| (kind == "SaveReplayBuffer").then_some(Odd::Nothing));
        let file = File::server(obs.port, None);
        let (link, _) = start(&file);
        opened(&link);
        let send = |what: Do, deadline: Instant| {
            let (reply, answer) = channel();
            link.jobs.send(Job::Do { what: Some(what), tie: None, deadline, reply }).unwrap();
            answer
        };
        // The first holds everything up until its own time is over, and by then so is the second's.
        let first = send(Do::SaveReplay, Instant::now() + ms(400));
        let second = send(Do::Mute("Mic".into()), Instant::now() + ms(200));
        assert_eq!((first.recv_timeout(LONG).unwrap(), second.recv_timeout(LONG).unwrap()), (Err(SILENT.into()), Err(SILENT.into())));
        opened(&link);
        sleep(ms(100));
        assert_eq!(obs.did(), ["SaveReplayBuffer"]);
    }

    #[test]
    fn one_press_sends_nothing_and_two_go_live_once() {
        let obs = Fake::new(None, |_, _| None);
        let file = File::server(obs.port, None);
        let (link, told) = start(&file);
        let first = link.press("k1", "dash", "stream:toggle").unwrap().unwrap();
        assert_eq!(serde_json::to_value(&first).unwrap(), json!({ "doing": "start", "left_ms": 4000 }));
        let armed = link.state().armed.unwrap();
        assert!(armed.key == "k1" && armed.doing == "start" && (3000..=4000).contains(&armed.left_ms));
        // A finger that bounces, and another key, are no second press.
        assert_eq!(link.press("k1", "dash", "stream:toggle").unwrap().unwrap().doing, "start");
        assert_eq!(link.press("k2", "dash", "stream:toggle").unwrap().unwrap().left_ms, 4000);
        until("it is told", || told.lock().unwrap().iter().any(|s| s.armed.as_ref().is_some_and(|a| a.key == "k2")));
        assert!(obs.did().is_empty());
        sleep(ms(750));
        assert_eq!(link.press("k2", "dash", "stream:toggle"), Ok(None));
        assert_eq!(obs.did(), ["StartStream"]);
        until("live", || link.state().stream.is_some_and(|s| s.on));
        assert_eq!(link.state().armed, None);
        assert_eq!(link.press("k3", "dash", "stream:start").unwrap_err(), "You are already live.");
        assert_eq!(link.press("k2", "dash", "stream:toggle").unwrap().unwrap(), Armed { doing: "stop", left_ms: 4000 });
        assert_eq!(obs.did(), ["StartStream"]);
    }

    #[test]
    fn a_first_press_does_not_outlive_the_connection() {
        let obs = Fake::new(None, |_, _| None);
        let file = File::server(obs.port, None);
        let (link, _) = start(&file);
        opened(&link);
        link.press("k", "dash", "stream:start").unwrap().unwrap();
        obs.event("ExitStarted", Value::Null);
        until("it went", || obs.connections() == 2);
        opened(&link);
        sleep(ms(700));
        assert_eq!(link.press("k", "dash", "stream:start").unwrap().unwrap().left_ms, 4000);
        assert!(obs.did().is_empty());
        // And a stream is not started on a connection that has to be made first.
        let (_jobs, inbox) = channel();
        let path = file.0.clone();
        let mut w = Worker::new(Arc::default(), inbox, Box::new(move || Some(path.clone())), Box::new(|_| {}), FAST);
        assert_eq!(w.act(Some(Do::Stream(Turn::Start)), Some(Tie { conn: 0, live: false }), Instant::now() + LONG).unwrap_err(), CHANGED);
        assert!(obs.did().is_empty() && w.conn.is_none());
    }

    #[test]
    fn a_second_press_is_only_for_the_stream_the_first_was_about() {
        let obs = Fake::new(None, |_, _| None);
        let file = File::server(obs.port, None);
        let (path, (_jobs, inbox)) = (file.0.clone(), channel());
        let mut w = Worker::new(Arc::default(), inbox, Box::new(move || Some(path.clone())), Box::new(|_| {}), FAST);
        let soon = || Instant::now() + LONG;
        w.connect(soon()).unwrap();
        let old = Tie { conn: lock(&w.shared).conn, live: false };
        // Another connection since then.
        w.lost(Fail::Absent, None);
        w.connect(soon()).unwrap();
        let tie = Tie { conn: lock(&w.shared).conn, live: false };
        assert_ne!(old, tie);
        let go = |w: &mut Worker, tie| w.act(Some(Do::Stream(Turn::Start)), tie, soon());
        assert_eq!((go(&mut w, Some(old)), go(&mut w, None)), (Err(CHANGED.into()), Err(CHANGED.into())));
        // It went live some other way, which nobody has told us yet.
        *obs.live.lock().unwrap() = true;
        assert_eq!(go(&mut w, Some(tie)), Err(CHANGED.into()));
        assert!(obs.did().is_empty());
        *obs.live.lock().unwrap() = false;
        // Somebody pressed the button in OBS a moment ago.
        w.conn.as_mut().unwrap().change("starting");
        assert_eq!(go(&mut w, Some(tie)), Err(STARTING.into()));
        assert!(obs.did().is_empty());
        w.conn.as_mut().unwrap().change("");
        assert_eq!(go(&mut w, Some(tie)), Ok(()));
        assert_eq!(obs.did(), ["StartStream"]);
    }

    #[test]
    fn a_stream_on_its_way_is_left_alone() {
        let obs = Fake::new(None, |_, kind| ["StartStream", "StopStream"].contains(&kind).then_some(Odd::Slow));
        let file = File::server(obs.port, None);
        let (link, told) = start(&file);
        let changing = || link.state().stream.map(|s| s.changing);
        let state = |on: bool, to: &str| {
            *obs.live.lock().unwrap() = on;
            obs.event("StreamStateChanged", json!({ "outputActive": to == "STARTED", "outputState": format!("OBS_WEBSOCKET_OUTPUT_{to}") }));
        };
        let refused = |what: &str| link.press("k", "dash", what).unwrap_err();
        let twice = |what: &str| {
            link.press("k", "dash", what).unwrap().unwrap();
            sleep(ms(750));
            link.press("k", "dash", what)
        };
        // As soon as OBS said yes, before anything came of it.
        assert_eq!((twice("stream:toggle"), changing()), (Ok(None), Some("starting")));
        assert_eq!((refused("stream:start"), refused("stream:toggle"), refused("stream:stop")), (STARTING.into(), STARTING.into(), STARTING.to_string()));
        assert!(link.state().armed.is_none());
        state(false, "STARTING");
        sleep(ms(150));
        assert_eq!(changing(), Some("starting"));
        state(true, "STARTED");
        until("it is live", || link.state().stream.is_some_and(|s| s.on && s.changing.is_empty()));
        assert_eq!((twice("stream:stop"), changing()), (Ok(None), Some("stopping")));
        assert_eq!((refused("stream:start"), refused("stream:toggle"), refused("stream:stop")), (STOPPING.into(), STOPPING.into(), STOPPING.to_string()));
        state(false, "STOPPED");
        until("it ended", || link.state().stream.is_some_and(|s| !s.on && s.changing.is_empty()));
        // From OBS itself, between two presses.
        link.press("k", "dash", "stream:start").unwrap().unwrap();
        state(false, "STARTING");
        until("it starts", || changing() == Some("starting"));
        assert_eq!(refused("stream:start"), STARTING);
        assert_eq!(obs.did(), ["StartStream", "StopStream"]);
        let mut seen: Vec<&str> = told.lock().unwrap().iter().filter_map(|s| s.stream.as_ref().map(|s| s.changing)).collect();
        seen.dedup();
        assert_eq!(seen, ["", "starting", "", "stopping", "", "starting"]);
        // A connection of its own knows nothing of it.
        obs.event("ExitStarted", Value::Null);
        until("another connection", || obs.connections() == 2);
        assert_eq!(opened(&link).stream.unwrap().changing, "");
    }

    #[test]
    fn a_stream_does_not_stay_on_its_way_for_ever() {
        let obs = Fake::new(None, |_, kind| (kind == "StartStream").then_some(Odd::Code(500)));
        let file = File::server(obs.port, None);
        let (path, (_jobs, inbox)) = (file.0.clone(), channel());
        let mut w = Worker::new(Arc::default(), inbox, Box::new(move || Some(path.clone())), Box::new(|_| {}), FAST);
        w.connect(Instant::now() + LONG).unwrap();
        let tie = Tie { conn: 1, live: false };
        // One that OBS did not start is not starting.
        assert_eq!(w.act(Some(Do::Stream(Turn::Start)), Some(tie), Instant::now() + LONG), Ok(()));
        let c = w.conn.as_mut().unwrap();
        assert_eq!((c.changing, c.facts.stream.as_ref().unwrap().changing), (None, ""));
        // The stand-in still tells of a start, which has to be out of the way.
        c.tend().unwrap();
        let now = Instant::now();
        c.changing = now.checked_sub(CHANGING - ms(5000)).map(|t| ("starting", t));
        c.due = now;
        c.tend().unwrap();
        assert_eq!(c.facts.stream.as_ref().unwrap().changing, "starting");
        c.changing = now.checked_sub(CHANGING + ms(1)).map(|t| ("starting", t));
        c.tend().unwrap();
        assert_eq!(c.facts.stream.as_ref().unwrap().changing, "");
    }

    #[test]
    fn one_that_was_kicked_out_stays_out_until_a_key_or_the_file_says_otherwise() {
        let obs = Fake::new(None, |n, kind| (n < 2 && kind == "ToggleInputMute").then_some(Odd::Close(4011)));
        let file = File::server(obs.port, None);
        let (link, _) = start_with(&file, Waits { refused: ms(20), ..FAST });
        opened(&link);
        for n in 1..=2 {
            assert_eq!(link.press("a", "main", "mutetoggle:Mic").unwrap_err(), SILENT);
            for _ in 0..30 {
                assert_eq!(link.state(), State::shut("kicked", KICKED));
                sleep(ms(10));
            }
            assert_eq!(obs.connections(), n);
            if n == 1 {
                assert_eq!(link.press("a", "main", "mute:Mic"), Ok(None));
            }
        }
        // It wrote its file again.
        let text = std::fs::read(&file.0).unwrap();
        std::fs::write(&file.0, text).unwrap();
        opened(&link);
        assert_eq!(obs.connections(), 3);
    }

    #[test]
    fn one_that_talks_without_end_does_not_hold_up_a_press() {
        let obs = Fake::new(None, |n, kind| (n == 0 && kind == "SaveReplayBuffer").then_some(Odd::Flood));
        let file = File::server(obs.port, None);
        let (link, _) = start(&file);
        opened(&link);
        let ((reply, answer), before) = (channel(), Instant::now());
        link.jobs.send(Job::Do { what: Some(Do::SaveReplay), tie: None, deadline: before + ms(300), reply }).unwrap();
        assert_eq!(answer.recv_timeout(LONG).unwrap(), Err(SILENT.into()));
        assert!(before.elapsed() < ms(1500), "{:?}", before.elapsed());
        until("another connection", || obs.connections() == 2);
        opened(&link);
    }

    #[test]
    fn a_press_does_not_wait_behind_pages_that_look() {
        let obs = Fake::new(None, |_, _| None);
        let file = File::server(obs.port, None);
        let (link, _) = start(&file);
        opened(&link);
        for _ in 0..200 {
            link.state();
        }
        assert_eq!(link.press("a", "main", "mute:Mic"), Ok(None));
    }

    #[test]
    fn lists_that_obs_was_not_ready_for_are_asked_for_again() {
        for early in ["GetSceneList", "GetInputList", "GetInputMute"] {
            let asked = AtomicUsize::new(0);
            let obs = Fake::new(None, move |_, kind| (kind == early && asked.fetch_add(1, Ordering::SeqCst) == 0).then_some(Odd::Code(207)));
            let file = File::server(obs.port, None);
            let (link, _) = start(&file);
            let s = opened(&link);
            assert!(s.scenes.len() + s.inputs.len() < 4, "{early}");
            until("all of them", || {
                let s = link.state();
                s.scenes == ["Desk", "Ending"] && s.inputs.len() == 2
            });
        }
    }

    #[test]
    fn a_mute_while_the_inputs_are_read_is_not_lost() {
        let asked = AtomicUsize::new(0);
        // The third is asked about when the first has already answered.
        let obs = Fake::new(None, move |_, kind| (kind == "GetInputMute" && asked.fetch_add(1, Ordering::SeqCst) == 2).then(|| Odd::Say(event("InputMuteStateChanged", json!({ "inputName": "Mic", "inputMuted": false })))));
        let file = File::server(obs.port, None);
        let (link, _) = start(&file);
        assert_eq!(opened(&link).inputs[0], Input { name: "Mic".into(), muted: false });
    }

    #[test]
    fn scenes_go_from_the_top_down() {
        assert_eq!(scenes(&json!([{ "sceneIndex": 1, "sceneName": "b" }, { "sceneIndex": 2, "sceneName": "c" }, { "sceneIndex": 0, "sceneName": "a" }])), ["c", "b", "a"]);
        assert_eq!(scenes(&json!([{ "sceneIndex": 1, "sceneName": "b" }, { "sceneName": "c" }, { "sceneIndex": 0, "sceneName": "a" }])), ["a", "c", "b"]);
        assert!(scenes(&Value::Null).is_empty());
    }

    #[test]
    fn a_refused_password_is_tried_again_after_a_while() {
        let obs = Fake::new(Some("another"), |_, _| None);
        let file = File::server(obs.port, Some(PASSWORD));
        let (link, _) = start_with(&file, Waits { refused: ms(100), ..FAST });
        let before = Instant::now();
        until("three tries", || {
            link.state();
            obs.connections() == 3
        });
        assert!(before.elapsed() >= ms(200));
    }

    #[test]
    fn two_at_once_start_it_once() {
        let started = Arc::new(AtomicUsize::new(0));
        let both: Vec<_> = (0..2)
            .map(|_| {
                let n = started.clone();
                spawn(move || {
                    start_once(|| n.load(Ordering::SeqCst) > 0, || {
                        sleep(ms(100));
                        n.fetch_add(1, Ordering::SeqCst);
                        Ok(())
                    })
                })
            })
            .collect();
        let mut did: Vec<bool> = both.into_iter().map(|t| t.join().unwrap().unwrap()).collect();
        did.sort();
        assert_eq!((did, started.load(Ordering::SeqCst)), (vec![false, true], 1));
    }

    #[test]
    fn it_hangs_up_when_nobody_looks_any_more() {
        let obs = Fake::new(None, |_, _| None);
        let file = File::server(obs.port, None);
        let path = file.0.clone();
        let (jobs, inbox) = channel();
        let shared: Arc<Mutex<Shared>> = Arc::default();
        let mut w = Worker::new(shared.clone(), inbox, Box::new(move || Some(path.clone())), Box::new(|_| {}), FAST);
        lock(&shared).want();
        assert!(w.turn() && w.conn.is_some());
        let now = Instant::now();
        lock(&shared).wanted_until = now.checked_sub(LINGER - ms(1000));
        assert!(w.turn() && w.conn.is_some());
        lock(&shared).wanted_until = now.checked_sub(LINGER + ms(1));
        assert!(w.turn() && w.conn.is_none());
        assert_eq!(lock(&shared).state(Instant::now()), State::shut("closed", ""));
        drop(jobs);
        assert!(!w.turn());
    }

    #[test]
    fn finds_obs_where_its_installer_put_it() {
        use crate::reg::{fake::Fake as Reg, Data, Root};
        let r = Reg::default();
        let exe = |folder: &str| Path::new(folder).join("bin").join("64bit").join("obs64.exe");
        assert_eq!(program(&r, Some(r"C:\Programs"), |_| true), Some(exe(r"C:\Programs\obs-studio")));
        assert_eq!((program(&r, None, |_| true), program(&r, Some(r"C:\Programs"), |_| false)), (None, None));
        r.put(Root::Machine, r"SOFTWARE\OBS Studio", "", Data::Text(r"D:\OBS".into()));
        assert_eq!(program(&r, Some(r"C:\Programs"), |_| true), Some(exe(r"D:\OBS")));
        // An entry left behind by one that is gone.
        assert_eq!(program(&r, Some(r"C:\Programs"), |p| p.starts_with(r"C:\")), Some(exe(r"C:\Programs\obs-studio")));
    }

    #[test]
    fn talks_to_this_pc_only_and_writes_nothing_out() {
        let files = [("obs.rs", include_str!("obs.rs")), ("ws.rs", include_str!("obs/ws.rs"))];
        for (file, text) in files {
            let to: Vec<&str> = text.split(concat!("SocketAddr", "::from(")).skip(1).map(|t| &t[..18]).collect();
            assert!(to.iter().all(|t| t.starts_with("([127, 0, 0, 1], ")), "{file}: {to:?}");
            // Four numbers with dots between them, or a name.
            let numbers = text.split(|c: char| !c.is_ascii_digit() && c != '.').any(|w| w.split('.').filter(|p| !p.is_empty()).count() == 4);
            assert!(!numbers, "{file}");
            for no in [concat!("local", "host"), concat!("::", "1]"), concat!("http", ":"), concat!("https", ":"), concat!("print", "ln!"), concat!("dbg", "!"), concat!("Lookup", "Host"), concat!("ToSocket", "Addrs")] {
                assert!(!text.contains(no), "{no} in {file}");
            }
        }
        // The one request that could end a stream when it was meant to begin one.
        for text in [files[0].1, files[1].1, include_str!("deck.rs")] {
            assert!(!text.contains(concat!("Toggle", "Stream")));
        }
        assert!(files[1].1.matches(concat!("Tcp", "Stream::connect")).count() == 1 && !files[0].1.contains(concat!("Tcp", "Stream")));
        // The password is in nothing that can be written out.
        let config = files[0].1.split_once("struct Config {").unwrap().0;
        assert!(!config[config.rfind("/// Has no").unwrap()..].contains("derive"));
    }

    #[test]
    fn nothing_an_assistant_or_a_terminal_says_reaches_obs() {
        for (file, text) in [("chat.rs", include_str!("chat.rs")), ("assist.rs", include_str!("assist.rs")), ("term.rs", include_str!("term.rs"))] {
            assert!(!text.contains(concat!("obs", "::")), "{file}");
        }
    }

    #[test]
    fn only_our_own_windows_ask() {
        let text = include_str!("obs.rs");
        for (name, then) in [("obs_state", "link("), ("obs_open", "open(")] {
            let body = text.split_once(&format!("pub fn {name}(")).unwrap().1.split_once('{').unwrap().1;
            assert!(body[..body.find(then).unwrap()].contains("from_our_controls(window.label())?;"), "{name}");
        }
    }
}