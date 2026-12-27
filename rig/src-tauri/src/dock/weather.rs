//! The weather, from MET Norway (https://api.met.no, data under CC BY 4.0).
//!
//! Its rules, and where they are kept: an own name in every request (`USER_AGENT`); never before
//! the last answer runs out, also after a restart (`Kept::until`, on the disk); at random and not
//! at the same moment as everyone else (`SPREAD`); less and less often when it is busy; not at all
//! after it said no. The town's position goes out with two decimals, about a kilometre, and never
//! where the PC is.
//!
//! Nothing is asked before the user agreed on the Dock page and chose a town, nor while no weather
//! piece is in view.

use super::pixels::Pixels;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

pub const USER_AGENT: &str = concat!("AceRig/", env!("CARGO_PKG_VERSION"), " https://rig.acemedia.ninja");
const ADDRESS: &str = "https://api.met.no/weatherapi/locationforecast/2.0/compact";
pub const CREDIT: &str = "Data from MET Norway";
/// Pages the user may open from the piece or the Dock page. No other address is ever opened.
pub const LINKS: [(&str, &str); 3] = [("met", "https://www.met.no/en"), ("geonames", "https://www.geonames.org/"), ("licence", "https://creativecommons.org/licenses/by/4.0/")];

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// An answer is kept at least this long, whatever it says, and at most a day.
const SHORTEST: i64 = 10 * MINUTE;
/// Up to this much later than needed, by chance.
const SPREAD: i64 = 10 * MINUTE;
/// No plan reaches further than this. If one does, the clock of the PC was changed.
const FURTHEST: i64 = 2 * DAY;
/// Towns that are asked for, and none beside them is remembered.
const MOST: usize = 12;
const LARGEST: usize = 2 * 1024 * 1024;

/// Hundredths of a degree.
pub type Place = (i32, i32);

// ---------- time, without a crate for it ----------

/// Days since 1970 of a date.
fn day_number(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let of_era = y - era * 400;
    let of_year = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

fn seconds(date: (i64, i64, i64), time: (i64, i64, i64)) -> Option<i64> {
    let ok = (1970..=9999).contains(&date.0) && (1..=12).contains(&date.1) && (1..=31).contains(&date.2) && (0..24).contains(&time.0) && (0..60).contains(&time.1) && (0..=60).contains(&time.2);
    ok.then(|| day_number(date.0, date.1, date.2) * DAY + time.0 * HOUR + time.1 * MINUTE + time.2)
}

fn numbers(text: &str, by: char) -> Option<(i64, i64, i64)> {
    let mut n = text.split(by).map(|p| p.parse::<i64>().ok());
    let all = (n.next()??, n.next()??, n.next()??);
    n.next().is_none().then_some(all)
}

/// "2026-12-25T05:00:00Z"
fn iso(text: &str) -> Option<i64> {
    let (date, time) = text.strip_suffix('Z')?.split_once('T')?;
    seconds(numbers(date, '-')?, numbers(time, ':')?)
}

/// "Fri, 25 Dec 2026 05:39:12 GMT"
fn http_date(text: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let p: Vec<&str> = text.split_whitespace().collect();
    if p.len() != 6 || p[5] != "GMT" {
        return None;
    }
    let month = MONTHS.iter().position(|m| *m == p[2])? as i64 + 1;
    seconds((p[3].parse().ok()?, month, p[1].parse().ok()?), numbers(p[4], ':')?)
}

pub fn weekday(day: i64) -> &'static str {
    // The first of January 1970 was a Thursday.
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][day.rem_euclid(7) as usize]
}

// ---------- what the sky looks like ----------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Clear,
    Fair,
    Partly,
    Cloudy,
    Fog,
    Rain,
    Sleet,
    Snow,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sky {
    pub kind: Kind,
    /// 0 light, 1 normal, 2 heavy.
    pub weight: u8,
    pub showers: bool,
    pub thunder: bool,
    pub night: bool,
}

impl Sky {
    /// From MET Norway's name for it, such as "lightrainshowers_day". Their two names that start
    /// with "lightss" are misspelt and stay so.
    fn read(code: &str) -> Option<Sky> {
        let (name, when) = code.split_once('_').unwrap_or((code, ""));
        let (name, thunder) = name.strip_suffix("andthunder").map_or((name, false), |n| (n, true));
        let name = name.strip_prefix("lightss").map_or(name.to_string(), |n| format!("lights{n}"));
        let (name, showers) = name.strip_suffix("showers").map_or((name.as_str(), false), |n| (n, true));
        let (name, weight) = match (name.strip_prefix("light"), name.strip_prefix("heavy")) {
            (Some(n), _) => (n, 0),
            (_, Some(n)) => (n, 2),
            _ => (name, 1),
        };
        let kind = match name {
            "clearsky" => Kind::Clear,
            "fair" => Kind::Fair,
            "partlycloudy" => Kind::Partly,
            "cloudy" => Kind::Cloudy,
            "fog" => Kind::Fog,
            "rain" => Kind::Rain,
            "sleet" => Kind::Sleet,
            "snow" => Kind::Snow,
            _ => return None,
        };
        Some(Sky { kind, weight, showers, thunder, night: matches!(when, "night" | "polartwilight") })
    }

    pub fn words(&self) -> String {
        let what = match self.kind {
            Kind::Clear => "Clear sky",
            Kind::Fair => "Fair",
            Kind::Partly => "Partly cloudy",
            Kind::Cloudy => "Cloudy",
            Kind::Fog => "Fog",
            Kind::Rain => "rain",
            Kind::Sleet => "sleet",
            Kind::Snow => "snow",
        };
        if !self.falls() {
            return what.into();
        }
        let all = format!("{}{what}{}{}", ["light ", "", "heavy "][self.weight.min(2) as usize], if self.showers { " showers" } else { "" }, if self.thunder { " and thunder" } else { "" });
        all[..1].to_uppercase() + &all[1..]
    }

    fn falls(&self) -> bool {
        matches!(self.kind, Kind::Rain | Kind::Sleet | Kind::Snow)
    }

    /// The name its drawing goes by.
    pub fn picture(&self) -> String {
        format!("sky:{:?}{}{}{}{}", self.kind, self.weight, self.showers as u8, self.thunder as u8, self.night as u8)
    }

    /// Our own drawing of it. Middle tones, since the dock may be light or dark.
    pub fn draw(&self, side: u32) -> Pixels {
        const FINE: u32 = 4;
        let mut data = Vec::with_capacity((side * side * 4) as usize);
        for y in 0..side {
            for x in 0..side {
                let mut sum = [0u32; 4];
                for n in 0..FINE * FINE {
                    let at = |v: u32, n: u32| (v as f32 + (n as f32 + 0.5) / FINE as f32) / side as f32;
                    if let Some(c) = self.colour_at(at(x, n % FINE), at(y, n / FINE)) {
                        // The compositor wants blue first.
                        for (s, c) in sum.iter_mut().zip([c[2], c[1], c[0], 255]) {
                            *s += c as u32;
                        }
                    }
                }
                data.extend(sum.map(|s| (s / (FINE * FINE)) as u8));
            }
        }
        Pixels { width: side, height: side, data }
    }

    /// What is seen at a point of a square from 0 to 1, the front first.
    fn colour_at(&self, x: f32, y: f32) -> Option<[u8; 3]> {
        const SUN: [u8; 3] = [0xf5, 0xb8, 0x2e];
        const MOON: [u8; 3] = [0xc3, 0xce, 0xe4];
        const CLOUD: [u8; 3] = [0xb4, 0xc0, 0xcf];
        const DARK: [u8; 3] = [0x8b, 0x99, 0xab];
        const DROP: [u8; 3] = [0x45, 0x9d, 0xf5];
        const FLAKE: [u8; 3] = [0x9f, 0xd2, 0xf5];
        const FLASH: [u8; 3] = [0xff, 0xc8, 0x3d];
        let round = |cx: f32, cy: f32, r: f32| (x - cx).powi(2) + (y - cy).powi(2) <= r * r;
        // A line with round ends.
        let line = |a: (f32, f32), b: (f32, f32), r: f32| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let t = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            round(a.0 + t * dx, a.1 + t * dy, r)
        };
        let corner = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| {
            let side = |p: (f32, f32), q: (f32, f32)| (q.0 - p.0) * (y - p.1) - (q.1 - p.1) * (x - p.0) >= 0.0;
            let all = [side(a, b), side(b, c), side(c, a)];
            all == [true; 3] || all == [false; 3]
        };
        if self.thunder && (corner((0.54, 0.52), (0.40, 0.76), (0.53, 0.74)) || corner((0.47, 0.70), (0.60, 0.68), (0.44, 0.95))) {
            return Some(FLASH);
        }
        if self.falls() {
            let columns: &[f32] = match self.weight {
                0 => &[0.38, 0.62],
                1 => &[0.30, 0.50, 0.70],
                _ => &[0.24, 0.41, 0.58, 0.75],
            };
            for (n, cx) in columns.iter().enumerate() {
                let low = if n % 2 == 0 { 0.0 } else { 0.06 };
                if self.kind == Kind::Snow || self.kind == Kind::Sleet && n % 2 == 1 {
                    if round(*cx, 0.76 + low, 0.045) || round(cx - 0.05, 0.90 + low * 0.5, 0.045) {
                        return Some(FLAKE);
                    }
                } else if line((cx + 0.03, 0.73 + low), (cx - 0.03, 0.87 + low), 0.028) {
                    return Some(DROP);
                }
            }
        }
        if self.kind == Kind::Fog {
            let all = [(0.22, 0.70, 0.30), (0.14, 0.86, 0.46), (0.28, 0.78, 0.62), (0.20, 0.64, 0.78)];
            return all.iter().any(|l| line((l.0, l.2), (l.1, l.2), 0.04)).then_some(CLOUD);
        }
        let alone = matches!(self.kind, Kind::Clear | Kind::Fair);
        if self.kind != Kind::Clear {
            let up = if self.falls() { 0.12 } else { 0.0 };
            // Small and low in a fair sky.
            let (by, ox, oy) = if self.kind == Kind::Fair { (0.6, 0.36, 0.34) } else { (1.0, 0.0, -up) };
            let (cx, cy) = ((x - ox) / by, (y - oy) / by);
            let ball = |a: f32, b: f32, r: f32| (cx - a).powi(2) + (cy - b).powi(2) <= r * r;
            if ball(0.29, 0.63, 0.15) || ball(0.50, 0.50, 0.22) || ball(0.73, 0.62, 0.16) || (0.29..=0.73).contains(&cx) && (0.55..=0.78).contains(&cy) {
                return Some(if self.weight == 2 || self.thunder { DARK } else { CLOUD });
            }
        }
        if !alone && self.kind != Kind::Partly && !self.showers {
            return None;
        }
        // The sun or the moon, behind a cloud up on the right.
        let (cx, cy, r) = if alone { (0.5, 0.5, 0.21) } else { (0.68, 0.32, 0.16) };
        if self.night {
            let r = r * 1.5;
            return (round(cx, cy, r) && !round(cx + r * 0.5, cy - r * 0.35, r * 0.85)).then_some(MOON);
        }
        let ray = (0..8).any(|n| {
            let (s, c) = (n as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
            line((cx + c * r * 1.45, cy + s * r * 1.45), (cx + c * r * 1.85, cy + s * r * 1.85), r * 0.14)
        });
        (ray || round(cx, cy, r)).then_some(SUN)
    }
}

// ---------- what the service says ----------

/// One moment of the forecast. Tenths of a degree, of a metre a second and of a millimetre.
#[derive(Clone, Debug, PartialEq)]
struct Moment {
    at: i64,
    temp: i32,
    wind: i32,
    /// Where the wind comes from, in degrees.
    from: Option<i32>,
    sky: Option<Sky>,
    /// The next hour and the next six.
    rain: [Option<i32>; 2],
    chance: Option<u8>,
}

fn read(body: &str) -> Option<Vec<Moment>> {
    let v: Value = serde_json::from_str(body).ok()?;
    let number = |v: &Value, low: f64, high: f64| v.as_f64().filter(|n| n.is_finite()).map(|n| n.clamp(low, high));
    let tenths = |v: &Value, low: f64, high: f64| number(v, low, high).map(|n| (n * 10.0).round() as i32);
    let mut all: Vec<Moment> = v["properties"]["timeseries"]
        .as_array()?
        .iter()
        .take(500)
        .filter_map(|m| {
            let (data, now) = (&m["data"], &m["data"]["instant"]["details"]);
            let next = ["next_1_hours", "next_6_hours", "next_12_hours"].map(|k| &data[k]);
            Some(Moment {
                at: iso(m["time"].as_str()?)?,
                temp: tenths(&now["air_temperature"], -100.0, 100.0)?,
                wind: tenths(&now["wind_speed"], 0.0, 200.0).unwrap_or(0),
                from: number(&now["wind_from_direction"], 0.0, 360.0).map(|n| n as i32),
                sky: next.iter().find_map(|n| Sky::read(n["summary"]["symbol_code"].as_str()?)),
                rain: [0, 1].map(|n| tenths(&next[n]["details"]["precipitation_amount"], 0.0, 2000.0)),
                chance: next[..2].iter().find_map(|n| number(&n["details"]["probability_of_precipitation"], 0.0, 100.0)).map(|n| n.round() as u8),
            })
        })
        .collect();
    all.sort_by_key(|m| m.at);
    (!all.is_empty()).then_some(all)
}

/// The weather at one time, or over one day. Times are as the clock of this PC has them.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub at: i64,
    pub temp: i32,
    pub sky: Option<Sky>,
    pub wind: i32,
    pub from: Option<i32>,
    pub chance: Option<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Whole {
    pub day: i64,
    pub low: i32,
    pub high: i32,
    pub sky: Option<Sky>,
    /// None when it does not say.
    pub rain: Option<i32>,
}

/// What a piece shows of one town.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub place: Place,
    pub now: Option<Slot>,
    pub hours: Vec<Slot>,
    /// Today first.
    pub days: Vec<Whole>,
    /// When it was asked for, once that is long ago.
    pub old: Option<i64>,
    pub trouble: String,
}

fn whole(all: &[Moment], day: i64, offset: i64) -> Option<Whole> {
    let of: Vec<&Moment> = all.iter().filter(|m| (m.at + offset).div_euclid(DAY) == day).collect();
    let noon = day * DAY + 12 * HOUR - offset;
    let (mut rain, mut told) = (None, i64::MIN);
    for m in &of {
        // Hour by hour at first, later six at a time. None is counted twice.
        if m.at < told {
            continue;
        }
        if let Some((n, hours)) = m.rain[0].map(|n| (n, 1)).or(m.rain[1].map(|n| (n, 6))) {
            rain = Some(rain.unwrap_or(0) + n);
            told = m.at + hours * HOUR;
        }
    }
    Some(Whole { day, low: of.iter().map(|m| m.temp).min()?, high: of.iter().map(|m| m.temp).max()?, sky: of.iter().filter(|m| m.sky.is_some()).min_by_key(|m| (m.at - noon).abs()).and_then(|m| m.sky), rain })
}

// ---------- when to ask ----------

/// What is known of a town, as it is on the disk.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
struct Kept {
    place: Place,
    /// Not to be asked for again before this.
    until: i64,
    /// When the last good answer came.
    got: i64,
    /// Answers that were none, one after another.
    fails: u32,
    modified: String,
    body: String,
    /// The coldest and the warmest of a day so far, since a new forecast starts at this hour.
    day: (i64, i32, i32),
    #[serde(skip)]
    all: Vec<Moment>,
    #[serde(skip)]
    trouble: String,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct State {
    towns: Vec<Kept>,
    /// The version of Ace Rig that was told not to ask any more. A later one may.
    refused: String,
    /// The service is busy: no town is asked for before this.
    hold: i64,
    /// How often it said so, one after another.
    busy: u32,
    #[serde(skip)]
    read: bool,
    #[serde(skip)]
    wanted: Vec<Place>,
    #[serde(skip)]
    asking: bool,
}

/// An answer, as far as it matters here.
#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub status: u16,
    pub expires: Option<String>,
    pub date: Option<String>,
    pub modified: Option<String>,
    pub retry: Option<String>,
    pub body: String,
}

/// Who is asked. A stand-in takes its place in the tests.
pub trait Source: Send + Sync {
    fn get(&self, url: &str, since: Option<&str>) -> Result<Answer, String>;
}

pub fn address(p: Place) -> String {
    let part = |v: i32| format!("{}{}.{:02}", if v < 0 { "-" } else { "" }, v.abs() / 100, v.abs() % 100);
    format!("{ADDRESS}?lat={}&lon={}", part(p.0), part(p.1))
}

const REFUSED: &str = "MET Norway does not take requests from this version of Ace Rig, so it has stopped asking. A later version may work again.";

impl State {
    /// The next town to ask for, if there is one.
    fn due(&self, now: i64) -> Option<(Place, Option<String>)> {
        let held = now < self.hold && self.hold - now <= FURTHEST;
        if self.asking || held || self.refused == env!("CARGO_PKG_VERSION") {
            return None;
        }
        self.wanted.iter().find_map(|p| match self.towns.iter().find(|t| t.place == *p) {
            None => Some((*p, None)),
            Some(t) if now < t.until && t.until - now <= FURTHEST => None,
            // Only if there still is what would not have changed.
            Some(t) => Some((*p, (!t.all.is_empty() && !t.modified.is_empty()).then(|| t.modified.clone()))),
        })
    }

    /// Plans the next request after an answer. `chance` is any number.
    fn answered(&mut self, place: Place, answer: Result<Answer, String>, now: i64, offset: i64, chance: u64) {
        let n = self.towns.iter().position(|t| t.place == place).unwrap_or_else(|| {
            self.towns.push(Kept { place, ..Kept::default() });
            self.towns.len() - 1
        });
        let t = &mut self.towns[n];
        let spread = MINUTE + (chance % (SPREAD - MINUTE) as u64) as i64;
        let longer = |first: i64, most: i64, fails: u32| (first << fails.min(8)).min(most);
        let answer = answer.unwrap_or_default();
        // By its own clock, since the one of the PC may be wrong.
        let date = answer.date.as_deref().and_then(http_date).unwrap_or(now);
        // In seconds, or as a time.
        let retry = answer.retry.as_deref().and_then(|r| r.trim().parse::<i64>().ok().or_else(|| Some(http_date(r)? - date))).unwrap_or(0).clamp(0, DAY);
        let new = if matches!(answer.status, 200 | 203) { read(&answer.body) } else { None };
        let wait = match answer.status {
            200 | 203 | 304 if new.is_some() || answer.status == 304 && !t.all.is_empty() => {
                if let Some(all) = new {
                    t.remember(offset);
                    (t.all, t.body, t.modified) = (all, answer.body, answer.modified.unwrap_or_default());
                }
                (t.got, t.fails, t.trouble) = (now, 0, String::new());
                (self.hold, self.busy) = (0, 0);
                answer.expires.as_deref().and_then(http_date).map_or(HOUR, |e| e - date).clamp(SHORTEST, DAY)
            }
            403 => {
                self.refused = env!("CARGO_PKG_VERSION").into();
                (t.fails, t.trouble) = (t.fails + 1, REFUSED.into());
                DAY
            }
            status => {
                let (wait, why) = match status {
                    429 => (longer(15 * MINUTE, 6 * HOUR, self.busy).max(retry), "MET Norway is busy. Ace Rig asks again later."),
                    400..=499 => (6 * HOUR, "MET Norway has no forecast for this town now."),
                    _ => (longer(5 * MINUTE, HOUR, t.fails).max(retry), "The forecast did not come. Ace Rig tries again later."),
                };
                if status == 304 {
                    t.modified.clear();
                }
                (t.fails, t.trouble) = (t.fails + 1, why.into());
                // The limit is for all of Ace Rig, so another town would not do either.
                if status == 429 || retry > 0 {
                    (self.hold, self.busy) = (now + wait + spread, self.busy.saturating_add(1));
                }
                wait
            }
        };
        t.until = now + wait + spread;
        // It was taken away while the answer was on its way.
        self.forget();
    }

    /// Only the towns on the dock are remembered. True when there were others.
    fn forget(&mut self) -> bool {
        let before = self.towns.len();
        let wanted = &self.wanted;
        self.towns.retain(|t| wanted.contains(&t.place));
        self.towns.len() != before
    }
    fn reports(&mut self, now: i64, offset: i64) -> Vec<Report> {
        let refused = self.refused == env!("CARGO_PKG_VERSION");
        let wanted = self.wanted.clone();
        wanted.into_iter().map(|p| self.towns.iter_mut().find(|t| t.place == p).map_or(Report { place: p, ..Report::default() }, |t| t.report(now, offset))).map(|r| if refused { Report { trouble: REFUSED.into(), ..r } } else { r }).collect()
    }
}

impl Kept {
    /// The coldest and warmest that this forecast had for the day it was made on.
    fn remember(&mut self, offset: i64) {
        let day = (self.got + offset).div_euclid(DAY);
        if let Some(w) = whole(&self.all, day, offset) {
            self.day = if self.day.0 == day { (day, self.day.1.min(w.low), self.day.2.max(w.high)) } else { (day, w.low, w.high) };
        }
    }

    fn report(&self, now: i64, offset: i64) -> Report {
        let slot = |m: &Moment| Slot { at: m.at + offset, temp: m.temp, sky: m.sky, wind: m.wind, from: m.from, chance: m.chance };
        // The hour we are in, or the first if that has not begun yet.
        let here = self.all.iter().rposition(|m| m.at <= now).or((self.all.first().is_some_and(|m| m.at - now < HOUR)).then_some(0)).filter(|n| now - self.all[*n].at < 6 * HOUR);
        let today = (now + offset).div_euclid(DAY);
        let mut days: Vec<Whole> = if here.is_some() { (today..today + 5).filter_map(|d| whole(&self.all, d, offset)).collect() } else { Vec::new() };
        if let Some(d) = days.first_mut().filter(|d| d.day == today && d.day == self.day.0) {
            (d.low, d.high) = (d.low.min(self.day.1), d.high.max(self.day.2));
        }
        Report {
            place: self.place,
            now: here.map(|n| slot(&self.all[n])),
            hours: here.map_or(Vec::new(), |n| self.all[n + 1..].iter().take(12).step_by(2).map(slot).collect()),
            days,
            old: (self.got > 0 && now - self.got > 3 * HOUR).then_some(self.got + offset),
            trouble: self.trouble.clone(),
        }
    }
}

/// Knows the weather of the towns on the dock, and asks for it when it may.
pub struct Station {
    state: Arc<Mutex<State>>,
    source: Arc<dyn Source>,
    file: Option<PathBuf>,
}

fn locked(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Any number, a new one each time.
fn chance() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish()
}

/// With no town, nothing the service said has to outlast this, unless it said no or wait.
fn save(file: &Option<PathBuf>, s: &State) {
    let Some(f) = file else { return };
    if s.towns.is_empty() && s.refused.is_empty() && s.hold == 0 {
        let _ = std::fs::remove_file(f);
    } else if let Ok(text) = serde_json::to_string(s) {
        if std::fs::write(f, text).is_err() && s.towns.is_empty() {
            // Better nothing than a town that was taken away.
            let _ = std::fs::remove_file(f);
        }
    }
}

impl Station {
    pub fn new(source: Arc<dyn Source>, file: Option<PathBuf>) -> Station {
        Station { state: Arc::default(), source, file }
    }

    /// The towns on the dock now, which is none unless the user agreed. All others are forgotten,
    /// on the disk too.
    pub fn want(&self, mut places: Vec<Place>) {
        places.truncate(MOST);
        let mut s = locked(&self.state);
        s.wanted = places;
        self.read(&mut s);
        if s.forget() {
            save(&self.file, &s);
        }
    }

    fn read(&self, s: &mut State) {
        if std::mem::replace(&mut s.read, true) {
            return;
        }
        let kept: Option<State> = self.file.as_ref().and_then(|f| serde_json::from_str(&std::fs::read_to_string(f).ok()?).ok());
        if let Some(mut k) = kept {
            k.towns.truncate(MOST);
            k.towns.iter_mut().for_each(|t| t.all = read(&t.body).unwrap_or_default());
            (s.towns, s.refused, s.hold, s.busy) = (k.towns, k.refused, k.hold, k.busy);
        }
    }

    /// What is known. Also asks for one town whose time has come, on a thread of its own: what it
    /// finds is in a later look. Call it only while a piece with weather is in view.
    pub fn look(&self, now: i64, offset: i64, online: &dyn Fn() -> bool) -> Vec<Report> {
        let mut s = locked(&self.state);
        self.read(&mut s);
        if let Some((place, since)) = s.due(now).filter(|_| online()) {
            s.asking = true;
            let (state, source, file) = (self.state.clone(), self.source.clone(), self.file.clone());
            let ask = move || {
                let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| source.get(&address(place), since.as_deref()))).unwrap_or(Err(String::new()));
                let mut s = locked(&state);
                s.answered(place, answer, now, offset, chance());
                s.asking = false;
                save(&file, &s);
            };
            if std::thread::Builder::new().name("dock-weather".into()).spawn(ask).is_err() {
                s.asking = false;
            }
        }
        s.reports(now, offset)
    }
}

#[cfg(windows)]
pub use os::{clock_text, now, offset, station};

#[cfg(not(windows))]
pub fn clock_text(at: i64) -> String {
    format!("{:02}:{:02}", at.rem_euclid(DAY) / HOUR, at.rem_euclid(HOUR) / MINUTE)
}

#[cfg(windows)]
mod os {
    use super::*;
    use std::sync::OnceLock;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::Globalization::{GetTimeFormatEx, TIME_NOSECONDS};
    use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};

    pub fn now() -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
    }

    /// How far the clock of this PC is from the time in Greenwich, in seconds.
    pub fn offset() -> i64 {
        let read = |f: unsafe extern "system" fn(*mut SYSTEMTIME)| unsafe {
            let mut t = std::mem::zeroed();
            f(&mut t);
            seconds((t.wYear as i64, t.wMonth as i64, t.wDay as i64), (t.wHour as i64, t.wMinute as i64, t.wSecond as i64)).unwrap_or(0)
        };
        let away = read(GetLocalTime) - read(GetSystemTime);
        (away as f64 / (15 * MINUTE) as f64).round() as i64 * 15 * MINUTE
    }

    /// A time of the day as the user has Windows write it.
    pub fn clock_text(at: i64) -> String {
        let of_day = at.rem_euclid(DAY);
        let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
        (t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute) = (2000, 1, 1, (of_day / HOUR) as u16, (of_day % HOUR / MINUTE) as u16);
        let mut b = [0u16; 40];
        let n = unsafe { GetTimeFormatEx(std::ptr::null(), TIME_NOSECONDS, &t, std::ptr::null(), b.as_mut_ptr(), b.len() as i32) };
        String::from_utf16_lossy(&b[..(n.max(1) - 1) as usize])
    }

    /// One for all of Ace Rig, so that a dock that is turned off and on does not ask again.
    pub fn station() -> &'static Station {
        static ONE: OnceLock<Station> = OnceLock::new();
        ONE.get_or_init(|| Station::new(Arc::new(Met), Some(crate::data_dir().join("weather.json"))))
    }

    /// MET Norway itself, through the same parts that Ace Rig looks for its updates with.
    pub struct Met;

    impl Source for Met {
        fn get(&self, url: &str, since: Option<&str>) -> Result<Answer, String> {
            // The same one that the updater sets, in case it has not run yet.
            #[allow(deprecated)]
            if rustls::crypto::CryptoProvider::get_default().is_none() {
                let _ = rustls::crypto::ring::default_provider().install_default();
            }
            tauri::async_runtime::block_on(ask(url, since)).map_err(|e| e.to_string())
        }
    }

    async fn ask(url: &str, since: Option<&str>) -> Result<Answer, Box<dyn std::error::Error>> {
        let client = reqwest::Client::builder().user_agent(USER_AGENT).https_only(true).redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(30)).build()?;
        let mut question = client.get(url).header("Accept", "application/json").header("Accept-Encoding", "gzip");
        if let Some(s) = since {
            question = question.header("If-Modified-Since", s);
        }
        let mut answer = question.send().await?;
        let head = |name: &str| answer.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
        let packed = head("content-encoding").is_some_and(|e| e.eq_ignore_ascii_case("gzip"));
        let mut a = Answer { status: answer.status().as_u16(), expires: head("expires"), date: head("date"), modified: head("last-modified"), retry: head("retry-after"), body: String::new() };
        let mut body = Vec::new();
        while let Some(part) = answer.chunk().await? {
            body.extend_from_slice(&part);
            if body.len() > LARGEST {
                return Err("The answer is too long.".into());
            }
        }
        a.body = text_of(&body, packed)?;
        Ok(a)
    }

    pub(super) fn text_of(body: &[u8], packed: bool) -> std::io::Result<String> {
        use std::io::Read;
        let mut text = String::new();
        if packed {
            flate2::read::GzDecoder::new(body).take(LARGEST as u64 * 4).read_to_string(&mut text)?;
        } else {
            let mut body = body;
            body.read_to_string(&mut text)?;
        }
        Ok(text)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    /// 25 December 2026, 10:20 in Greenwich.
    pub const NOW: i64 = 1_798_194_000;
    const OSLO: Place = (5991, 1075);

    /// A forecast as MET Norway writes it: 60 hours one by one, and then six at a time.
    pub fn forecast(from: i64, chance: bool) -> String {
        let moment = |at: i64, hourly: bool| {
            let (day, s) = (at.div_euclid(DAY), at.rem_euclid(DAY));
            let (y, m, d) = (1970..).flat_map(|y| (1..=12).flat_map(move |m| (1..=31).map(move |d| (y, m, d)))).find(|(y, m, d)| day_number(*y, *m, *d) == day).unwrap();
            let hour = s / HOUR;
            let mut next = json!({ "summary": { "symbol_code": if hour < 12 { "lightsnow" } else { "partlycloudy_night" } }, "details": { "precipitation_amount": 0.2 } });
            if chance {
                next["details"]["probability_of_precipitation"] = json!(34.6);
            }
            let mut data = json!({ "instant": { "details": { "air_temperature": -5.0 + hour as f64 * 0.5, "wind_speed": 4.26, "wind_from_direction": 317.0 } }, "next_6_hours": next });
            if hourly {
                data["next_1_hours"] = data["next_6_hours"].clone();
            }
            json!({ "time": format!("{y}-{m:02}-{d:02}T{hour:02}:00:00Z"), "data": data })
        };
        let first = from.div_euclid(HOUR) * HOUR;
        let all: Vec<Value> = (0..60).map(|h| moment(first + h * HOUR, true)).chain((0..20).map(|n| moment(first + (60 + n * 6) * HOUR, false))).collect();
        json!({ "type": "Feature", "properties": { "meta": {}, "timeseries": all } }).to_string()
    }

    /// How often the stand-in below was asked.
    pub static ASKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// A station that never goes out: its forecast is made up.
    #[cfg(windows)]
    pub fn stand_in() -> Station {
        struct Made;
        impl Source for Made {
            fn get(&self, _: &str, _: Option<&str>) -> Result<Answer, String> {
                ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(good(&forecast(now(), true)))
            }
        }
        Station::new(Arc::new(Made), None)
    }

    fn good(body: &str) -> Answer {
        Answer { status: 200, date: Some("Fri, 25 Dec 2026 11:20:00 GMT".into()), expires: Some("Fri, 25 Dec 2026 11:51:00 GMT".into()), modified: Some("Fri, 25 Dec 2026 11:18:00 GMT".into()), body: body.into(), ..Answer::default() }
    }

    fn wants() -> State {
        State { wanted: vec![OSLO], ..State::default() }
    }

    #[test]
    fn reads_the_times_it_is_given() {
        assert_eq!(iso("2026-12-25T10:20:00Z"), Some(NOW));
        assert_eq!(http_date("Fri, 25 Dec 2026 10:20:00 GMT"), Some(NOW));
        assert_eq!(iso("2024-02-29T00:00:00Z").unwrap() - iso("2024-02-28T00:00:00Z").unwrap(), DAY);
        assert_eq!(weekday(NOW / DAY), "Fri");
        for bad in ["", "2026-13-25T10:20:00Z", "2026-12-25 10:20:00", "2026-12-25T10:20Z", "x-y-zT1:2:3Z"] {
            assert_eq!(iso(bad), None, "{bad}");
        }
        assert_eq!(http_date("tomorrow"), None);
    }

    #[test]
    fn only_two_decimals_go_out() {
        assert_eq!(address(OSLO), "https://api.met.no/weatherapi/locationforecast/2.0/compact?lat=59.91&lon=10.75");
        assert!(address((-5, -1234)).ends_with("?lat=-0.05&lon=-12.34"));
        assert!(USER_AGENT.starts_with("AceRig/") && USER_AGENT.ends_with(" https://rig.acemedia.ninja"));
    }

    #[test]
    fn knows_the_names_of_the_sky() {
        let words = |c: &str| Sky::read(c).unwrap().words();
        assert_eq!(words("clearsky_day"), "Clear sky");
        assert_eq!(words("lightssleetshowersandthunder_night"), "Light sleet showers and thunder");
        assert_eq!(words("lightssnowshowersandthunder_day"), "Light snow showers and thunder");
        assert_eq!(words("heavyrain"), "Heavy rain");
        assert_eq!(words("snowshowers_polartwilight"), "Snow showers");
        assert_eq!(Sky::read("frogs_day"), None);
        assert!(Sky::read("fair_night").unwrap().night);
    }

    #[test]
    fn makes_a_report_of_a_forecast() {
        let mut s = wants();
        s.answered(OSLO, Ok(good(&forecast(NOW, false))), NOW, HOUR, 0);
        let r = s.reports(NOW, HOUR).remove(0);
        let now = r.now.unwrap();
        assert_eq!((now.temp, now.wind, now.from, now.chance), (0, 43, Some(317), None));
        assert_eq!(now.sky.unwrap().words(), "Light snow");
        assert_eq!((r.hours.len(), r.hours[0].at - now.at), (6, HOUR));
        assert_eq!(r.days.len(), 5);
        // From 11:00 to 23:00 by the clock of the PC, which is an hour on.
        assert_eq!((r.days[0].low, r.days[0].high, r.days[0].rain), (0, 60, Some(26)));
        assert_eq!((r.days[1].low, r.days[1].high, r.days[1].rain), (-50, 65, Some(48)));
        // Six hours at a time, none of them twice.
        assert_eq!(r.days[3].rain, Some(8));
        assert_eq!((r.old, r.trouble.as_str()), (None, ""));
        // With what it says about the chance of rain.
        s.answered(OSLO, Ok(good(&forecast(NOW, true))), NOW, HOUR, 0);
        assert_eq!(s.reports(NOW, HOUR)[0].now.as_ref().unwrap().chance, Some(35));
    }

    #[test]
    fn a_day_keeps_its_coldest_hour_when_the_forecast_goes_on() {
        let mut s = wants();
        s.answered(OSLO, Ok(good(&forecast(NOW, false))), NOW, 0, 0);
        let later = NOW + 5 * HOUR;
        s.answered(OSLO, Ok(good(&forecast(later, false))), later, 0, 0);
        assert_eq!(s.reports(later, 0)[0].days[0].low, 0);
        // The next morning it is a day like any other.
        let next = NOW + DAY;
        assert_eq!(s.reports(next, 0)[0].days[0].low, -50);
    }

    #[test]
    fn never_asks_before_the_answer_runs_out() {
        let mut s = wants();
        assert_eq!(s.due(NOW), Some((OSLO, None)));
        // The clock of the PC is an hour behind the one of the service, which has said 31 minutes.
        s.answered(OSLO, Ok(good(&forecast(NOW, false))), NOW, 0, 0);
        assert_eq!(s.due(NOW + 31 * MINUTE), None);
        assert_eq!(s.due(NOW + 32 * MINUTE), Some((OSLO, Some("Fri, 25 Dec 2026 11:18:00 GMT".into()))));
        // Later by chance, and never by more than ten minutes.
        s.answered(OSLO, Ok(Answer { body: String::new(), status: 304, ..good("") }), NOW, 0, u64::MAX);
        let until = s.towns[0].until;
        assert!((32 * MINUTE..=41 * MINUTE).contains(&(until - NOW)), "{}", until - NOW);
        assert!(s.reports(NOW, 0)[0].now.is_some(), "what has not changed stays");
        // An answer that ran out before it came.
        s.answered(OSLO, Ok(Answer { expires: Some("Fri, 25 Dec 2026 01:00:00 GMT".into()), ..good(&forecast(NOW, false)) }), NOW, 0, 0);
        assert!(s.towns[0].until >= NOW + SHORTEST);
        // One that says nothing of it.
        s.answered(OSLO, Ok(Answer { expires: None, ..good(&forecast(NOW, false)) }), NOW, 0, 0);
        assert!(s.towns[0].until >= NOW + HOUR);
        // A clock that was set back by a week does not stop it for a week.
        assert!(s.due(NOW - 7 * DAY).is_some());
    }

    #[test]
    fn asks_less_when_it_is_busy_and_not_at_all_after_a_no() {
        let mut s = wants();
        s.answered(OSLO, Ok(good(&forecast(NOW, false))), NOW, 0, 0);
        let mut waits = Vec::new();
        for _ in 0..8 {
            s.answered(OSLO, Ok(Answer { status: 429, ..Answer::default() }), NOW, 0, 0);
            waits.push((s.towns[0].until - NOW) / MINUTE);
        }
        assert_eq!(waits, [16, 31, 61, 121, 241, 361, 361, 361]);
        s.answered(OSLO, Ok(Answer { status: 429, retry: Some("40000".into()), ..Answer::default() }), NOW, 0, 0);
        assert!(s.towns[0].until >= NOW + 40000);
        let r = s.reports(NOW, 0).remove(0);
        assert!(r.now.is_some() && r.trouble.contains("busy"), "the last forecast is still shown");
        s.answered(OSLO, Err("no way there".into()), NOW, 0, 0);
        assert!(s.towns[0].until - NOW <= HOUR + SPREAD);
        s.answered(OSLO, Ok(good("<html>")), NOW, 0, 0);
        assert!(s.reports(NOW, 0)[0].now.is_some() && !s.reports(NOW, 0)[0].trouble.is_empty());
        s.answered(OSLO, Ok(Answer { status: 403, ..Answer::default() }), NOW, 0, 0);
        assert_eq!(s.due(NOW + 30 * DAY), None);
        s.wanted.push((0, 0));
        assert_eq!(s.due(NOW + 30 * DAY), None, "for no other town either");
        assert_eq!(s.reports(NOW, 0)[1].trouble, REFUSED);
        s.refused = "0.0.1".into();
        assert!(s.due(NOW + 30 * DAY).is_some(), "a later version may");
    }

    #[test]
    fn a_busy_service_is_left_alone_for_every_town() {
        let mut s = State { wanted: vec![OSLO, (0, 0)], ..State::default() };
        let busy = |retry: Option<&str>| Ok(Answer { status: 429, date: Some("Fri, 25 Dec 2026 11:20:00 GMT".into()), retry: retry.map(Into::into), ..Answer::default() });
        s.answered(OSLO, busy(None), NOW, 0, 0);
        assert_eq!((s.due(NOW + 15 * MINUTE), s.due(NOW + 16 * MINUTE).is_some()), (None, true));
        // The next town that hears it waits twice as long, since it is the same service.
        s.answered((0, 0), busy(None), NOW, 0, 0);
        assert_eq!((s.due(NOW + 30 * MINUTE), s.due(NOW + 31 * MINUTE).is_some()), (None, true));
        // As a time, by the clock of the service, which is an hour ahead of this PC's.
        s.answered(OSLO, busy(Some("Fri, 25 Dec 2026 14:20:00 GMT")), NOW, 0, 0);
        assert_eq!((s.due(NOW + 3 * HOUR), s.due(NOW + 3 * HOUR + MINUTE).is_some()), (None, true));
        s.answered(OSLO, busy(Some("some day")), NOW, 0, 0);
        assert!(s.hold > NOW);
        // It lasts over a restart, and no wrong clock makes it last for ever.
        let again: State = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(again.hold, s.hold);
        assert!(s.due(NOW - 7 * DAY).is_some());
        s.answered(OSLO, Ok(good(&forecast(NOW, false))), NOW, 0, 0);
        assert_eq!((s.hold, s.busy), (0, 0));
        // One that was taken away in the meantime is not remembered.
        s.wanted = vec![OSLO];
        s.answered((0, 0), Ok(good(&forecast(NOW, false))), NOW, 0, 0);
        assert_eq!(s.towns.len(), 1);
    }

    #[test]
    fn what_is_too_old_is_not_shown() {
        let mut s = wants();
        assert_eq!(s.reports(NOW, 0), [Report { place: OSLO, ..Report::default() }]);
        s.answered(OSLO, Ok(good(&forecast(NOW, false))), NOW, 0, 0);
        assert_eq!(s.reports(NOW + 5 * HOUR, HOUR)[0].old, Some(NOW + HOUR));
        let r = s.reports(NOW + 30 * DAY, 0).remove(0);
        assert!(r.now.is_none() && r.days.is_empty() && r.hours.is_empty());
    }

    #[derive(Default)]
    struct Fake(Mutex<Vec<(String, Option<String>)>>);

    impl Source for Fake {
        fn get(&self, url: &str, since: Option<&str>) -> Result<Answer, String> {
            self.0.lock().unwrap().push((url.into(), since.map(Into::into)));
            Ok(good(&forecast(NOW, false)))
        }
    }

    #[test]
    fn asks_once_and_remembers_it_over_a_restart() {
        let file = std::env::temp_dir().join(format!("ace-rig-weather-{}.json", std::process::id()));
        let fake = Arc::new(Fake::default());
        let new = || Station::new(fake.clone(), Some(file.clone()));
        let asked = || fake.0.lock().unwrap().len();
        let one = new();
        one.look(NOW, 0, &|| panic!("nothing is wanted, so nobody asks whether it is online"));
        one.want(vec![OSLO]);
        one.look(NOW, 0, &|| false);
        assert_eq!(asked(), 0, "not without the internet");
        let begun = std::time::Instant::now();
        while one.look(NOW, 0, &|| true)[0].now.is_none() || locked(&one.state).asking {
            assert!(begun.elapsed().as_secs() < 8);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(asked(), 1);
        while !file.is_file() {
            assert!(begun.elapsed().as_secs() < 8);
        }
        let two = new();
        two.want(vec![OSLO]);
        assert!(two.look(NOW + 20 * MINUTE, 0, &|| true)[0].now.is_some());
        assert_eq!(asked(), 1, "it still knows, also when it may ask again");
        two.look(NOW + 2 * HOUR, 0, &|| true);
        while asked() < 2 {
            assert!(begun.elapsed().as_secs() < 8);
        }
        assert!(fake.0.lock().unwrap()[1].1.is_some(), "and only for what is new");
        while locked(&two.state).asking {}
        // Taken away, a town leaves nothing behind. A new start knows of the change as well.
        assert!(std::fs::read_to_string(&file).unwrap().contains("5991"));
        two.want(vec![]);
        assert!(!file.exists() && locked(&two.state).towns.is_empty());
        locked(&two.state).wanted = vec![OSLO, (0, 0)];
        locked(&two.state).answered(OSLO, Ok(good(&forecast(NOW, false))), NOW, 0, 0);
        locked(&two.state).answered((0, 0), Ok(good(&forecast(NOW, false))), NOW, 0, 0);
        save(&two.file, &locked(&two.state));
        let three = new();
        three.want(vec![(0, 0)]);
        assert!(!std::fs::read_to_string(&file).unwrap().contains("5991"));
        three.want(vec![]);
        assert!(!file.exists());
    }

    #[cfg(windows)]
    #[test]
    fn opens_a_packed_answer() {
        use std::io::Write;
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all("{\"a\":1}".as_bytes()).unwrap();
        assert_eq!(os::text_of(&z.finish().unwrap(), true).unwrap(), "{\"a\":1}");
        assert_eq!(os::text_of(b"{}", false).unwrap(), "{}");
        assert!(os::text_of(b"{}", true).is_err() && offset().abs() <= 14 * HOUR && offset() % (15 * MINUTE) == 0);
        assert!(clock_text(NOW).contains("20"));
    }

    #[test]
    fn each_sky_has_a_drawing_of_its_own() {
        let mut seen: Vec<Pixels> = Vec::new();
        for code in ["clearsky_day", "clearsky_night", "fair_day", "partlycloudy_day", "partlycloudy_night", "cloudy", "fog", "lightrain", "rain", "heavyrain", "rainshowers_day", "rainandthunder", "sleet", "snow"] {
            let p = Sky::read(code).unwrap().draw(48);
            assert_eq!(p.data.len(), 48 * 48 * 4);
            assert!(p.data.chunks_exact(4).filter(|c| c[3] > 0).count() > 300, "{code}");
            assert!(p.data.chunks_exact(4).all(|c| c[..3].iter().all(|v| *v <= c[3])));
            assert!(!seen.contains(&p), "{code}");
            seen.push(p);
        }
        // To look at them: 48 wide, below each other, blue first.
        if let Ok(to) = std::env::var("SKY_PICTURE") {
            std::fs::write(to, seen.iter().flat_map(|p| p.data.clone()).collect::<Vec<u8>>()).unwrap();
        }
    }

    /// Asks MET Norway itself, once, for Oslo. Run by hand only: it goes out to the internet.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn asks_met_norway_for_oslo() {
        let a = os::Met.get(&address(OSLO), None).unwrap();
        println!("MET status {}, date {:?}, expires {:?}, changed {:?}, {} characters", a.status, a.date, a.expires, a.modified, a.body.len());
        if let Ok(to) = std::env::var("WEATHER_ANSWER") {
            std::fs::write(to, &a.body).unwrap();
        }
        let mut s = wants();
        s.answered(OSLO, Ok(a), now(), offset(), chance());
        println!("MET next in {} minutes, {:#?}", (s.towns[0].until - now()) / 60, s.reports(now(), offset()));
        assert!(s.reports(now(), offset())[0].now.is_some());
    }
}