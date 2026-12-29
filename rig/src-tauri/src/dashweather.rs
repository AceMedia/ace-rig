//! The weather for the dashboard. It is the dock's weather (dock/weather.rs), shown again: the
//! same towns, chosen on the Dock page for its weather pieces, and towns of the dashboard's own,
//! chosen in a weather tile (dock/mod.rs has the two commands for that). Nothing is asked before
//! the user agreed, and nothing here sends anything of its own.

use crate::dock::model::Dock;
use crate::dock::towns::Town;
use crate::dock::weather::{self, Report, Sky};
use serde::Serialize;

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct SkyNow {
    pub words: String,
    /// A square drawing: red, green, blue, alpha for each point, row by row.
    pub side: u32,
    pub picture: Vec<u8>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Day {
    /// "Today", or the day of the week.
    pub name: String,
    /// Tenths of a degree Celsius, as all temperatures here.
    pub low: i32,
    pub high: i32,
    pub words: String,
    /// Tenths of a millimetre, where it says.
    pub rain: Option<i32>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct TownNow {
    /// Its place, which a tile is set to.
    pub id: String,
    /// It is a town of the dashboard's own, which a weather tile can take away again.
    pub own: bool,
    pub name: String,
    pub region: String,
    pub country: String,
    pub temp: Option<i32>,
    pub sky: Option<SkyNow>,
    /// Tenths of a metre a second.
    pub wind: Option<i32>,
    /// Chance of rain in percent, where it says.
    pub chance: Option<u8>,
    pub days: Vec<Day>,
    /// When it was asked for, once that is long ago.
    pub old: Option<String>,
    pub trouble: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Weather {
    /// Whether the user agreed, on the Dock page, to the weather being asked for.
    pub agreed: bool,
    pub towns: Vec<TownNow>,
    pub credit: &'static str,
}

pub const SIDE: u32 = 40;

/// The dock's drawing of a sky as a page takes it: the dock has blue first and the colours
/// multiplied by the alpha, a page has red first and the colours as they are.
pub fn picture(sky: &Sky, side: u32) -> Vec<u8> {
    let mut out = sky.draw(side).data;
    for p in out.chunks_exact_mut(4) {
        let a = p[3] as u32;
        let plain = |c: u8| if a == 0 { 0 } else { ((c as u32 * 255 + a / 2) / a).min(255) as u8 };
        (p[0], p[1], p[2]) = (plain(p[2]), plain(p[1]), plain(p[0]));
    }
    out
}

/// The towns of the dock's weather pieces, each once, in the order they are on the dock.
pub fn towns(d: &Dock) -> Vec<Town> {
    let mut all: Vec<Town> = Vec::new();
    for t in d.strips.iter().flat_map(|s| &s.groups).flat_map(|g| &g.pieces).filter_map(Town::of) {
        if !all.iter().any(|o| (o.lat, o.lon) == (t.lat, t.lon)) {
            all.push(t);
        }
    }
    // Then the dashboard's own, chosen in a weather tile.
    for t in &d.dash_towns {
        if !all.iter().any(|o| (o.lat, o.lon) == (t.lat, t.lon)) {
            all.push(t.clone());
        }
    }
    all
}

/// What the dashboard shows: nothing of any town unless the user agreed.
pub fn shown(d: &Dock, reports: &[Report], clock: &dyn Fn(i64) -> String) -> Weather {
    if !d.weather {
        return Weather { agreed: false, towns: Vec::new(), credit: weather::CREDIT };
    }
    let towns = towns(d)
        .into_iter()
        .map(|t| {
            let r = reports.iter().find(|r| r.place == (t.lat, t.lon));
            let now = r.and_then(|r| r.now.as_ref());
            let today = now.map(|n| n.at.div_euclid(24 * 3600));
            TownNow {
                own: d.dash_towns.iter().any(|o| (o.lat, o.lon) == (t.lat, t.lon)),
                id: format!("{},{}", t.lat, t.lon),
                name: t.name,
                region: t.region,
                country: t.country,
                temp: now.map(|n| n.temp),
                sky: now.and_then(|n| n.sky).map(|s| SkyNow { words: s.words(), side: SIDE, picture: picture(&s, SIDE) }),
                wind: now.map(|n| n.wind),
                chance: now.and_then(|n| n.chance),
                days: r.map(|r| r.days.iter().take(5).map(|d| Day { name: if Some(d.day) == today { "Today".into() } else { weather::weekday(d.day).into() }, low: d.low, high: d.high, words: d.sky.map(|s| s.words()).unwrap_or_default(), rain: d.rain }).collect()).unwrap_or_default(),
                old: r.and_then(|r| r.old).map(clock),
                trouble: r.map(|r| r.trouble.clone()).unwrap_or_default(),
            }
        })
        .collect();
    Weather { agreed: true, towns, credit: weather::CREDIT }
}

/// The dashboard asks this while a weather tile is in view, and only then: asking is what lets
/// the dock's station fetch a town whose time has come.
#[cfg(windows)]
#[tauri::command(async)]
pub fn dash_weather(app: tauri::AppHandle) -> Weather {
    use tauri::Manager;
    let dock = app.state::<crate::AppState>().settings.lock().unwrap().dock.clone();
    if !dock.weather || towns(&dock).is_empty() {
        return shown(&dock, &[], &weather::clock_text);
    }
    let online = || crate::dock_tray::system_state().network == Some(crate::dock_tray::Network::Internet);
    let reports = weather::station().look(weather::now(), weather::offset(), &online);
    shown(&dock, &reports, &weather::clock_text)
}

/// The towns a weather tile can be set to, as [place, name]. Asks for no weather.
#[tauri::command]
pub fn dash_towns(app: tauri::AppHandle) -> Vec<(String, String)> {
    use tauri::Manager;
    let dock = app.state::<crate::AppState>().settings.lock().unwrap().dock.clone();
    towns(&dock).into_iter().filter(|_| dock.weather).map(|t| (format!("{},{}", t.lat, t.lon), t.name)).collect()
}

#[cfg(not(windows))]
#[tauri::command(async)]
pub fn dash_weather() -> Weather {
    Weather::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dock::model::Piece;
    use crate::dock::weather::{Kind, Slot, Whole};

    fn dock(agreed: bool) -> Dock {
        let town = |name: &str, lat: i32| {
            let mut p = Piece::of("weather");
            for (k, v) in [("town", serde_json::Value::from(name)), ("country", "NO".into()), ("lat", lat.into()), ("lon", 1075.into())] {
                p.options.insert(k.into(), v);
            }
            p
        };
        let mut d = Dock::default();
        d.weather = agreed;
        d.strips[0].groups[0].pieces.extend([town("Oslo", 5991), town("Oslo", 5991), Piece::of("weather"), town("Bergen", 6039)]);
        d
    }

    #[test]
    fn shows_no_town_before_the_user_agreed() {
        let w = shown(&dock(false), &[], &|_| String::new());
        assert!(!w.agreed && w.towns.is_empty());
    }

    #[test]
    fn shows_each_town_of_the_dock_once_with_what_is_known() {
        let sky = Sky { kind: Kind::Rain, weight: 0, showers: true, thunder: false, night: false };
        let day = 20_000;
        let report = Report { place: (5991, 1075), now: Some(Slot { at: day * 86_400 + 3600, temp: -35, sky: Some(sky), wind: 42, from: None, chance: Some(60) }), hours: Vec::new(), days: vec![Whole { day, low: -60, high: -10, sky: Some(sky), rain: Some(12) }, Whole { day: day + 1, low: 0, high: 30, sky: None, rain: None }], old: Some(7), trouble: String::new() };
        let w = shown(&dock(true), &[report], &|at| format!("at {at}"));
        assert_eq!(w.towns.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Oslo", "Bergen"]);
        let oslo = &w.towns[0];
        assert_eq!((oslo.id.as_str(), oslo.temp, oslo.wind, oslo.chance, oslo.old.as_deref()), ("5991,1075", Some(-35), Some(42), Some(60), Some("at 7")));
        assert_eq!(oslo.sky.as_ref().unwrap().words, "Light rain showers");
        assert_eq!(oslo.days.iter().map(|d| (d.name.as_str(), d.low, d.high)).collect::<Vec<_>>(), [("Today", -60, -10), (weather::weekday(day + 1), 0, 30)]);
        // Nothing is known of the other yet.
        assert_eq!((w.towns[1].temp, w.towns[1].days.len()), (None, 0));
    }

    #[test]
    fn a_drawing_is_as_a_page_takes_it() {
        let sky = Sky { kind: Kind::Clear, weight: 1, showers: false, thunder: false, night: false };
        let (ours, theirs) = (picture(&sky, 16), sky.draw(16).data);
        assert_eq!(ours.len(), 16 * 16 * 4);
        let at = theirs.chunks_exact(4).position(|p| p[3] == 255 && p[0] != p[2]).expect("a solid point with some colour");
        let (o, t) = (&ours[at * 4..at * 4 + 4], &theirs[at * 4..at * 4 + 4]);
        assert_eq!((o[0], o[1], o[2], o[3]), (t[2], t[1], t[0], 255));
        assert!(ours.chunks_exact(4).filter(|p| p[3] == 0).all(|p| p[..3] == [0, 0, 0]));
    }
}
