//! The graphics cards in this PC as Windows lists them, with `adlx` behind the AMD ones.

use super::{adlx::Radeon, Adapter, Backend, Fault, Metrics};
use crate::perf;
use serde_json::Value;
use std::time::{Duration, Instant};
use windows_sys::Win32::Graphics::Gdi::{EnumDisplayDevicesW, DISPLAY_DEVICEW};
use winreg::enums::HKEY_LOCAL_MACHINE;
use winreg::RegKey;

const CLASS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";

/// A card as Windows knows it.
#[derive(Clone, Debug)]
struct Listed {
    name: String,
    device: String,
    driver: String,
    vram_mb: Option<f64>,
}

fn text(raw: &[u16]) -> String {
    String::from_utf16_lossy(&raw[..raw.iter().position(|c| *c == 0).unwrap_or(raw.len())])
}

/// Whether a full device id (`PCI\VEN_1002&DEV_747E&SUBSYS_..&REV_C8`, perhaps with an
/// instance after it) belongs to this shorter or equal one.
fn same_device(full: &str, short: &str) -> bool {
    !short.is_empty() && full.to_ascii_uppercase().starts_with(&short.to_ascii_uppercase())
}

fn listed() -> Vec<Listed> {
    let classes: Vec<RegKey> = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(CLASS)
        .map(|c| c.enum_keys().flatten().filter_map(|k| c.open_subkey(k).ok()).collect())
        .unwrap_or_default();
    let mut out: Vec<Listed> = Vec::new();
    let mut seen = Vec::new();
    for i in 0.. {
        // SAFETY: a zeroed DISPLAY_DEVICEW with its size filled in is what the call wants.
        let d = unsafe {
            let mut d: DISPLAY_DEVICEW = std::mem::zeroed();
            d.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
            if EnumDisplayDevicesW(std::ptr::null(), i, &mut d, 0) == 0 {
                break;
            }
            d
        };
        // One entry per output: the key without its last part is the card's own.
        let (device, key) = (text(&d.DeviceID), text(&d.DeviceKey));
        let card = key.rsplit_once('\\').map(|k| k.0.to_string()).unwrap_or(key);
        if !device.to_ascii_uppercase().starts_with("PCI\\") || seen.contains(&card) {
            continue;
        }
        seen.push(card);
        let class = classes.iter().find(|k| k.get_value::<String, _>("MatchingDeviceId").is_ok_and(|m| same_device(&device, &m)));
        out.push(Listed {
            name: text(&d.DeviceString),
            driver: class.and_then(|k| k.get_value("DriverVersion").ok()).unwrap_or_default(),
            vram_mb: class.and_then(|k| k.get_value::<u64, _>("HardwareInformation.qwMemorySize").ok()).filter(|b| *b > 0).map(|b| (b / 1_048_576) as f64),
            device,
        });
    }
    out
}

fn vendor(device: &str) -> &'static str {
    let d = device.to_ascii_uppercase();
    [("VEN_1002", "AMD"), ("VEN_10DE", "NVIDIA"), ("VEN_8086", "Intel")].iter().find(|(v, _)| d.contains(v)).map_or("Other", |(_, n)| n)
}

/// Why a card shows less than an AMD one with its driver does.
fn limits(vendor: &str, sole: bool) -> String {
    let load = if sole { "Load and memory use come from Windows." } else { "With more than one card, Ace Rig cannot tell whose load and memory use is whose." };
    if vendor == "AMD" {
        return load.into();
    }
    let who = if vendor == "Other" { "this make of" } else { vendor };
    format!("{load} Temperature, power, fan speed and controls are not available: Ace Rig has not been built and tested on {who} cards. Use the maker's own app for those.")
}

/// Gives each device an id that is the same after a restart; a second equal card gets "#2".
fn number(devices: &[String]) -> Vec<String> {
    devices
        .iter()
        .enumerate()
        .map(|(i, d)| match devices[..i].iter().filter(|e| *e == d).count() {
            0 => d.clone(),
            n => format!("{d}#{}", n + 1),
        })
        .collect()
}

/// A connection that may be lost at any moment, as when Windows restarts a stuck driver.
/// After a loss nothing is asked of the driver for a while, and longer each time, so Ace Rig
/// does not lean on a driver that is trying to recover.
struct Link<T> {
    open: fn() -> Result<T, Fault>,
    to: Option<T>,
    lost: Option<(Instant, String)>,
    losses: u32,
}

impl<T> Link<T> {
    fn new(open: fn() -> Result<T, Fault>) -> Self {
        Link { open, to: None, lost: None, losses: 0 }
    }
    /// 5 seconds, then 10, 20, 40 and at most 60.
    fn pause(&self) -> Duration {
        Duration::from_secs((5u64 << self.losses.saturating_sub(1).min(4)).min(60))
    }
    fn lose(&mut self, why: String, now: Instant) {
        self.to = None;
        self.losses += 1;
        self.lost = Some((now, why));
    }
    fn with<R>(&mut self, now: Instant, f: impl FnOnce(&T) -> Result<R, Fault>) -> Result<R, Fault> {
        if self.to.is_none() {
            if let Some((_, why)) = self.lost.as_ref().filter(|(at, _)| now.saturating_duration_since(*at) < self.pause()) {
                return Err(Fault::Refused(why.clone()));
            }
            match (self.open)() {
                Ok(t) => self.to = Some(t),
                Err(e) => {
                    self.lose(e.text(), now);
                    return Err(e);
                }
            }
        }
        let Some(t) = &self.to else { return Err(Fault::Gone(String::new())) };
        let r = f(t);
        match &r {
            Err(Fault::Gone(why)) => {
                let why = why.clone();
                self.lose(why, now);
            }
            // Only an answer shows it is well again; opening alone does not.
            Ok(_) => self.losses = 0,
            Err(Fault::Refused(_)) => {}
        }
        r
    }
}

pub struct Pc {
    radeon: Link<Radeon>,
    cards: Vec<Listed>,
    counters: Option<(perf::Gpu, Instant)>,
}

impl Pc {
    pub fn new() -> Self {
        Pc { radeon: Link::new(Radeon::open), cards: listed(), counters: None }
    }

    fn with<R>(&mut self, f: impl FnOnce(&Radeon) -> Result<R, Fault>) -> Result<R, Fault> {
        self.radeon.with(Instant::now(), f)
    }

    fn ids(&self) -> Vec<String> {
        number(&self.cards.iter().map(|c| c.device.to_ascii_uppercase()).collect::<Vec<_>>())
    }

    /// Which of ADLX's cards each of Windows' cards is.
    fn pairs(&mut self) -> Result<Vec<Option<usize>>, Fault> {
        let cards = self.cards.clone();
        self.with(|r| {
            let mut left: Vec<(usize, String)> = r.device_ids().map(String::from).enumerate().collect();
            Ok(cards
                .iter()
                .map(|c| {
                    let at = left.iter().position(|(_, pnp)| same_device(pnp, &c.device) || same_device(&c.device, pnp))?;
                    Some(left.remove(at).0)
                })
                .collect())
        })
    }

    fn find(&mut self, adapter: &str) -> Result<usize, Fault> {
        let at = self.ids().iter().position(|i| i == adapter).ok_or_else(|| Fault::Refused("That graphics card is not here now.".into()))?;
        self.pairs()?[at].ok_or_else(|| Fault::Refused("This card has no controls here.".into()))
    }

    /// What Windows' own counters say, which is only this card's when it is the only one.
    fn counted(&mut self, card: &Listed) -> Metrics {
        let mut m = Metrics { vram_total_mb: card.vram_mb, ..Metrics::default() };
        if self.cards.len() != 1 {
            return m;
        }
        if self.counters.is_none() {
            self.counters = perf::Gpu::new().map(|g| (g, Instant::now()));
        }
        // The counters say how busy it was between two looks, so the first needs a moment.
        if let Some((load, used)) = self.counters.as_ref().filter(|(_, at)| at.elapsed() > Duration::from_millis(500)).and_then(|(g, _)| g.sample()) {
            m.load = Some(f64::from(load) * 100.0);
            m.vram_used_mb = Some(used as f64 / 1_048_576.0);
        }
        m
    }

    fn any_amd(&self) -> bool {
        self.cards.iter().any(|c| vendor(&c.device) == "AMD")
    }
}

impl Backend for Pc {
    fn adapters(&mut self) -> Vec<Adapter> {
        self.cards = listed();
        let pairs = if self.any_amd() { self.pairs() } else { Ok(Vec::new()) };
        let (cards, ids) = (self.cards.clone(), self.ids());
        let sole = cards.len() == 1;
        let mut out = Vec::new();
        for (i, (card, id)) in cards.iter().zip(ids).enumerate() {
            let vendor = vendor(&card.device);
            let blank = Adapter {
                id,
                name: card.name.clone(),
                vendor: vendor.into(),
                driver: card.driver.clone(),
                metrics: Metrics::default(),
                controls: Vec::new(),
                note: None,
            };
            let got = match &pairs {
                Ok(p) => match p.get(i).copied().flatten() {
                    Some(at) => self.with(|r| {
                        let mut a = blank.clone();
                        r.describe(at, &mut a).map(|_| a)
                    }),
                    None => Err(Fault::Refused("The AMD driver does not list this card for control.".into())),
                },
                Err(e) => Err(Fault::Refused(e.text())),
            };
            out.push(got.unwrap_or_else(|e| Adapter {
                metrics: self.counted(card),
                note: Some(if vendor == "AMD" { format!("{} {}", e.text(), limits(vendor, sole)) } else { limits(vendor, sole) }),
                ..blank
            }));
        }
        out
    }

    fn metrics(&mut self) -> Vec<(String, Metrics)> {
        let pairs = if self.any_amd() { self.pairs().unwrap_or_default() } else { Vec::new() };
        let cards = self.cards.clone();
        let ids = self.ids();
        ids.into_iter()
            .zip(cards)
            .enumerate()
            .map(|(i, (id, card))| {
                let own = pairs.get(i).copied().flatten().and_then(|at| self.with(|r| r.metrics(at)).ok());
                (id, own.unwrap_or_else(|| self.counted(&card)))
            })
            .collect()
    }

    fn write(&mut self, adapter: &str, id: &str, value: &Value) -> Result<(), String> {
        let at = self.find(adapter).map_err(|e| e.text())?;
        self.with(|r| r.write(at, id, value)).map_err(|e| e.text())
    }

    fn reset(&mut self, adapter: &str) -> Result<(), String> {
        let at = self.find(adapter).map_err(|e| e.text())?;
        self.with(|r| r.reset(at)).map_err(|e| e.text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn cards_are_told_apart() {
        assert!(same_device(r"PCI\VEN_1002&DEV_747E&SUBSYS_05FD1043&REV_C8\6&1b&0", r"pci\ven_1002&dev_747e&subsys_05fd1043&rev_c8"));
        assert!(!same_device(r"PCI\VEN_1002&DEV_747E", ""));
        assert_eq!(number(&["A".into(), "B".into(), "A".into()]), ["A", "B", "A#2"]);
        assert_eq!(vendor(r"PCI\VEN_10DE&DEV_2684"), "NVIDIA");
        assert_eq!(vendor(r"pci\ven_8086&dev_56a0"), "Intel");
        assert!(limits("NVIDIA", true).contains("not available"));
    }

    #[test]
    fn a_driver_that_restarts_is_left_alone_and_then_found_again() {
        static OPENED: AtomicU32 = AtomicU32::new(0);
        let mut link = Link::new(|| {
            OPENED.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        let t = Instant::now();
        let s = Duration::from_secs;
        let gone = |_: &()| Err::<i32, _>(Fault::Gone("Gone.".into()));
        assert_eq!(link.with(t, |_| Ok(1)).unwrap(), 1);
        assert!(matches!(link.with(t, gone), Err(Fault::Gone(_))));
        // Not asked again during the pause, and the reason is still given.
        assert_eq!(link.with(t + s(4), |_| Ok(1)).unwrap_err().text(), "Gone.");
        assert_eq!(OPENED.load(Ordering::SeqCst), 1);
        assert!(link.with(t + s(5), gone).is_err());
        assert_eq!(OPENED.load(Ordering::SeqCst), 2);
        // The second pause is longer.
        assert!(link.with(t + s(14), |_| Ok(1)).is_err());
        assert_eq!(link.with(t + s(15), |_| Ok(2)).unwrap(), 2);
        assert_eq!(link.losses, 0);
        link.losses = 40;
        assert_eq!(link.pause(), s(60));
    }

    /// Reads this PC's cards through the real driver and prints them. Changes nothing:
    /// `Radeon` refuses to in tests. It also needs a word in the environment, so that
    /// running every ignored test does not touch the driver:
    /// `$env:ACERIG_GPU_LIVE='read'; cargo test --lib show_this_pc -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn show_this_pc() {
        if std::env::var("ACERIG_GPU_LIVE").as_deref() != Ok("read") {
            println!("skipped: ACERIG_GPU_LIVE is not set to read");
            return;
        }
        let mut pc = Pc::new();
        let start = Instant::now();
        let all = pc.adapters();
        println!("first full read {:?}", start.elapsed());
        println!("{}", serde_json::to_string_pretty(&all).unwrap());
        for _ in 0..3 {
            std::thread::sleep(Duration::from_secs(1));
            let start = Instant::now();
            let m = pc.metrics();
            println!("metrics in {:?}: {m:?}", start.elapsed());
        }
        let start = Instant::now();
        let again = pc.adapters();
        println!("second full read {:?}", start.elapsed());
        let steady = |a: &[Adapter]| a.iter().flat_map(|a| a.controls.clone()).collect::<Vec<_>>();
        assert_eq!(steady(&all), steady(&again));
    }
}
