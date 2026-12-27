//! The towns one can choose for the weather. They are in the app, so what is typed never leaves
//! the PC. The list is unpacked for a search and let go of right after.
//!
//! From GeoNames (cities5000, https://download.geonames.org/export/dump/), CC BY 4.0, changed:
//! fewer fields, rounded positions, parts of towns left out. `makes_the_town_list` below makes it.

use super::model::Piece;
use serde::{Deserialize, Serialize};
use std::io::Read;

pub const CREDIT: &str = "Town list from GeoNames, CC BY 4.0";
/// The largest come first.
const LIST: &[u8] = include_bytes!("../../data/towns.tsv.gz");
/// Unpacked it is about 3 MB. No more than this is ever read.
const LARGEST: u64 = 8 * 1024 * 1024;

/// A town and where it is, in hundredths of a degree: about a kilometre.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Town {
    pub name: String,
    /// Two letters.
    pub country: String,
    /// What tells it from another town of that name. Often empty.
    pub region: String,
    pub lat: i32,
    pub lon: i32,
}

impl Town {
    /// The one a weather piece has been given, if it is one.
    pub fn of(p: &Piece) -> Option<Town> {
        let text = |k: &str| p.options.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let number = |k: &str| p.options.get(k).and_then(|v| v.as_i64()).and_then(|n| i32::try_from(n).ok());
        let town = Town { name: text("town"), country: text("country"), region: text("region"), lat: number("lat")?, lon: number("lon")? };
        (p.kind == "weather" && town.fits()).then_some(town)
    }

    pub fn fits(&self) -> bool {
        let short = |t: &str, most: usize| t.chars().count() <= most && !t.chars().any(char::is_control);
        !self.name.is_empty() && short(&self.name, 80) && short(&self.region, 80) && self.country.len() == 2 && self.country.bytes().all(|b| b.is_ascii_uppercase()) && self.lat.abs() <= 9000 && self.lon.abs() <= 18000
    }
}

pub trait Towns {
    /// Towns of that name, those that begin with it and those that have it as a word, in this order
    /// and the largest first in each.
    fn find(&self, typed: &str, most: usize) -> Vec<Town>;
}

/// Text as it is compared: small letters without marks, "Malmö" as "malmo".
pub fn plain(text: &str) -> String {
    let mut out = String::new();
    for c in apart(&text.to_lowercase()).chars() {
        match c {
            '\u{300}'..='\u{36f}' => {}
            'ß' => out.push_str("ss"),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            'ø' => out.push('o'),
            'đ' | 'ð' => out.push('d'),
            'ł' => out.push('l'),
            'ı' => out.push('i'),
            'þ' => out.push_str("th"),
            '-' | '\'' | '’' | '‘' | 'ʻ' | '.' | ',' | ' ' => {
                if !out.ends_with(' ') && !out.is_empty() {
                    out.push(' ');
                }
            }
            c => out.push(c),
        }
    }
    out.truncate(out.trim_end().len());
    out
}

/// Letters and their marks as signs of their own.
#[cfg(windows)]
fn apart(text: &str) -> String {
    use windows_sys::Win32::Globalization::{FoldStringW, MAP_COMPOSITE};
    let from: Vec<u16> = text.encode_utf16().collect();
    if from.is_empty() {
        return String::new();
    }
    let mut to = vec![0u16; from.len() * 4];
    let n = unsafe { FoldStringW(MAP_COMPOSITE, from.as_ptr(), from.len() as i32, to.as_mut_ptr(), to.len() as i32) };
    if n <= 0 { text.into() } else { String::from_utf16_lossy(&to[..n as usize]) }
}

#[cfg(not(windows))]
fn apart(text: &str) -> String {
    text.into()
}

/// A line: name, country, region, latitude, longitude, and other names as they are compared, which
/// is empty when that is only the name itself.
fn read(line: &str) -> Option<(Town, &str)> {
    let mut f = line.split('\t');
    let mut next = || f.next();
    let town = Town { name: next()?.into(), country: next()?.into(), region: next()?.into(), lat: next()?.parse().ok()?, lon: next()?.parse().ok()? };
    let others = next()?;
    town.fits().then_some((town, others))
}

fn search(list: &str, typed: &str, most: usize) -> Vec<Town> {
    // "Paris, France" is looked for as Paris: the country is shown beside each.
    let want = plain(typed.split(',').next().unwrap_or(""));
    if want.chars().count() < 2 || want.len() > 100 {
        return Vec::new();
    }
    // The very name, then names that begin with it, then those with a word that does.
    let (mut same, mut first, mut later) = (Vec::new(), Vec::new(), Vec::new());
    for line in list.lines() {
        let Some((town, others)) = read(line) else { continue };
        let own = if others.is_empty() { town.name.to_lowercase() } else { String::new() };
        let names = || others.split('|').chain([own.as_str()]).filter(|n| !n.is_empty());
        if same.len() < most && names().any(|n| n == want) {
            same.push(town);
        } else if first.len() < most && names().any(|n| n.starts_with(&want)) {
            first.push(town);
        } else if later.len() < most && names().any(|n| n.split(' ').skip(1).any(|w| w.starts_with(&want))) {
            later.push(town);
        }
    }
    same.extend(first);
    same.extend(later);
    same.truncate(most);
    same
}

/// The list in the app.
pub struct Listed;

impl Towns for Listed {
    fn find(&self, typed: &str, most: usize) -> Vec<Town> {
        let mut list = String::new();
        if flate2::read::GzDecoder::new(LIST).take(LARGEST).read_to_string(&mut list).is_err() {
            return Vec::new();
        }
        search(&list, typed, most)
    }
}

#[cfg(test)]
pub struct Few;

#[cfg(test)]
impl Towns for Few {
    fn find(&self, typed: &str, most: usize) -> Vec<Town> {
        search("Paris\tFR\t\t4885\t235\t\nMalmö\tSE\t\t5561\t1300\tmalmo\nParis\tUS\tTX\t3366\t-9556\t\nNew Paris\tUS\tOH\t3986\t-8479\t\nbroken\tline\n", typed, most)
    }
}

/// The small file from GeoNames' own. That is data from elsewhere: a line that does not fit is
/// left out.
#[cfg(test)]
fn make(geonames: &str) -> String {
    use std::collections::HashMap;
    struct Row<'a> {
        name: &'a str,
        ascii: &'a str,
        others: &'a str,
        lat: f64,
        lon: f64,
        country: &'a str,
        code: &'a str,
        people: u64,
    }
    let mut rows: Vec<Row> = geonames
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            // Parts of a town, and places that are no longer there.
            if f.len() != 19 || f[6] != "P" || matches!(f[7], "PPLX" | "PPLH" | "PPLQ" | "PPLW" | "PPLCH") {
                return None;
            }
            let (lat, lon) = (f[4].parse::<f64>().ok()?, f[5].parse::<f64>().ok()?);
            (lat.is_finite() && lon.is_finite()).then_some(Row { name: f[1], ascii: f[2], others: f[3], lat, lon, country: f[8], code: f[10], people: f[14].parse().unwrap_or(0) })
        })
        .collect();
    rows.sort_by(|a, b| b.people.cmp(&a.people).then(a.name.cmp(b.name)).then(a.lat.total_cmp(&b.lat)));
    let km = |a: &Row, b: &Row| ((a.lat - b.lat).powi(2) + ((a.lon - b.lon) * a.lat.to_radians().cos()).powi(2)).sqrt() * 111.0;
    // A town and its district of the same name are one, and the larger stays.
    let mut same: HashMap<(String, &str), Vec<usize>> = HashMap::new();
    let mut once = vec![true; rows.len()];
    for (n, r) in rows.iter().enumerate() {
        let of = same.entry((plain(r.name), r.country)).or_default();
        once[n] = of.iter().all(|o| km(&rows[*o], r) > 8.0);
        if once[n] {
            of.push(n);
        }
    }
    let large: Vec<&Row> = rows.iter().take_while(|r| r.people >= 50_000).collect();
    let mut out = String::new();
    for r in rows.iter().zip(once).filter_map(|(r, once)| once.then_some(r)) {
        let own = plain(r.name);
        let others = &same[&(own.clone(), r.country)];
        let near = || large.iter().filter(|o| o.country == r.country && plain(o.name) != own && km(o, r) < 150.0).min_by(|a, b| km(a, r).total_cmp(&km(b, r))).map(|o| format!("near {}", o.name));
        let part = match (r.country, r.code) {
            ("GB", "ENG") => "England",
            ("GB", "SCT") => "Scotland",
            ("GB", "WLS") => "Wales",
            ("GB", "NIR") => "Northern Ireland",
            ("US", code) if code.bytes().all(|b| b.is_ascii_uppercase()) => code,
            // The numbers GeoNames has for other regions say nothing. A large town nearby does.
            _ => "",
        };
        let region = if others.len() < 2 {
            String::new()
        } else if part.is_empty() || others.iter().filter(|o| rows[**o].code == r.code).count() > 1 {
            [(!part.is_empty()).then(|| part.to_string()), near()].into_iter().flatten().collect::<Vec<_>>().join(", ")
        } else {
            part.into()
        };
        let mut names = vec![own.clone()];
        let mut also = |n: String| {
            if n.chars().count() > 1 && n.is_ascii() && !n.contains('|') && !names.contains(&n) {
                names.push(n);
            }
        };
        also(plain(r.ascii));
        // Large towns have names in other languages, such as München for Munich.
        if r.people >= 200_000 {
            r.others.split(',').filter(|n| n.chars().next().is_some_and(char::is_uppercase)).map(plain).filter(|n| n.len() <= 24).for_each(&mut also);
            names.truncate(100);
        }
        let others = if names.len() == 1 && own == r.name.to_lowercase() { String::new() } else { names.join("|") };
        let town = Town { name: r.name.into(), country: r.country.into(), region, lat: (r.lat * 100.0).round() as i32, lon: (r.lon * 100.0).round() as i32 };
        if town.fits() {
            out += &format!("{}\t{}\t{}\t{}\t{}\t{others}\n", town.name, town.country, town.region, town.lat, town.lon);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_largest_first_and_by_plain_letters() {
        let names = |typed: &str| Few.find(typed, 5).into_iter().map(|t| format!("{} {}{}", t.name, t.country, t.region)).collect::<Vec<_>>();
        assert_eq!(names("paris"), ["Paris FR", "Paris USTX", "New Paris USOH"]);
        assert_eq!(names("Paris, France").len(), 3);
        assert_eq!(names("MALMÖ"), ["Malmö SE"]);
        assert_eq!(names("malmo"), ["Malmö SE"]);
        assert!(names("p").is_empty() && names("").is_empty() && names("line").is_empty());
        assert_eq!(plain("Saint-Étienne-du-Rouvray"), "saint etienne du rouvray");
        assert_eq!(plain("Łódź"), "lodz");
    }

    #[test]
    fn the_list_in_the_app_can_be_searched() {
        let begun = std::time::Instant::now();
        let oslo = &Listed.find("oslo", 8)[0];
        println!("TOWNS one search {:?}, {} KB", begun.elapsed(), LIST.len() / 1024);
        assert_eq!((oslo.name.as_str(), oslo.country.as_str(), oslo.lat, oslo.lon), ("Oslo", "NO", 5991, 1075));
        assert_eq!(Listed.find("münchen", 1)[0].country, "DE");
        assert_eq!(Listed.find("bath", 1)[0].country, "GB");
        // Two of a name in one country can be told apart.
        let mut all: Vec<_> = Listed.find("springfield", 8).into_iter().map(|t| (t.country, t.region)).collect();
        let n = all.len();
        all.sort();
        all.dedup();
        assert!(n >= 5 && all.len() == n);
        assert!(LIST.len() < 2_000_000);
    }

    #[test]
    fn lines_that_do_not_fit_are_left_out() {
        let line = |name: &str, lat: &str, kind: &str, code: &str| ["1", name, name, "", lat, "10.756", "P", kind, code, "", "", "", "", "", "900", "", "", "", ""].join("\t");
        let made = make(&[line("Good", "59.914", "PPL", "NO"), line("Pole", "95", "PPL", "NO"), line("Part", "59", "PPLX", "NO"), line("Land", "59", "PPL", "Norge"), "x\ty".into()].join("\n"));
        assert_eq!(made, "Good\tNO\t\t5991\t1076\t\n");
    }

    /// Makes `data/towns.tsv.gz` anew. Run by hand, with GEONAMES_FILE naming cities5000.txt.
    #[test]
    #[ignore]
    fn makes_the_town_list() {
        let from = std::fs::read_to_string(std::env::var("GEONAMES_FILE").unwrap()).unwrap();
        let made = make(&from);
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        std::io::Write::write_all(&mut z, made.as_bytes()).unwrap();
        let z = z.finish().unwrap();
        println!("TOWNS {} lines, {} KB, {} KB packed", made.lines().count(), made.len() / 1024, z.len() / 1024);
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/data/towns.tsv.gz"), z).unwrap();
    }
}