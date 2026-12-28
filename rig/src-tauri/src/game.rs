//! The game watch carried over from Ace WSL 0.1.0: when a listed game starts while WSL is
//! running, ask whether to shut WSL down, lower its memory limit, or leave it, and put the
//! limit back when the game closes. The list lives in the script's own config file so both
//! tools agree.

use std::io::Write;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub struct GameConfig {
    pub prompt: bool,
    pub processes: Vec<String>,
    pub low_gb: u32,
}

impl Default for GameConfig {
    fn default() -> Self {
        GameConfig { prompt: true, processes: vec!["vodka".into(), "larp".into(), "game_scarlett_master".into()], low_gb: 8 }
    }
}

pub fn parse_config(text: &str) -> GameConfig {
    let mut cfg = GameConfig::default();
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')) else { return cfg };
    if let Some(b) = v["promptOnGame"].as_bool() {
        cfg.prompt = b;
    }
    if let Some(a) = v["gameProcesses"].as_array() {
        cfg.processes = a.iter().filter_map(|x| x.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    }
    if let Some(n) = v["gamingMemoryGb"].as_u64() {
        if n >= 1 {
            cfg.low_gb = n as u32;
        }
    }
    cfg
}

/// The Ace WSL script's own settings: the prompt switch, the gaming memory, and the game list
/// that Ace Rig copies into its rules the first time it runs.
pub fn config_file() -> GameConfig {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let text = std::fs::read_to_string(PathBuf::from(base).join("AceWSL").join("config.json")).unwrap_or_default();
    parse_config(&text)
}

pub fn config() -> GameConfig {
    config_file()
}

/// With `ACE_RIG_GAME_DRYRUN` set, choices are logged but WSL and its settings are left alone.
pub fn dry_run() -> bool {
    std::env::var("ACE_RIG_GAME_DRYRUN").map(|v| !v.is_empty() && v != "0").unwrap_or(false)
}

/// The first listed game among the running process names. Names match as Windows shows them,
/// with or without `.exe`, ignoring case.
pub fn find<'a>(running: impl Iterator<Item = &'a str>, list: &[String]) -> Option<String> {
    let want: Vec<String> = list.iter().map(|s| s.to_lowercase().trim_end_matches(".exe").to_string()).collect();
    for name in running {
        let n = name.to_lowercase();
        let n = n.trim_end_matches(".exe");
        if let Some(i) = want.iter().position(|w| w == n) {
            return Some(list[i].clone());
        }
    }
    None
}

/// The listed game that runs, as of the last look at the processes.
static RUNNING: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Whether that is a change from the last look.
pub fn set_running(game: Option<String>) -> bool {
    let mut now = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    let changed = *now != game;
    *now = game;
    changed
}

pub fn running() -> Option<String> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn log(dir: &std::path::Path, msg: &str) {
    let _ = std::fs::create_dir_all(dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("rig.log")) {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "{secs} {msg}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_script_config() {
        let cfg = parse_config("\u{feff}{\"promptOnGame\":false,\"gameProcesses\":[\"vodka\",\" larp \",\"\"],\"gamingMemoryGb\":6}");
        assert_eq!(cfg, GameConfig { prompt: false, processes: vec!["vodka".into(), "larp".into()], low_gb: 6 });
        assert_eq!(parse_config("not json"), GameConfig::default());
        assert_eq!(parse_config("{}").low_gb, 8);
    }

    #[test]
    fn says_when_the_running_game_changes() {
        set_running(None);
        assert!(set_running(Some("vodka".into())));
        assert!(!set_running(Some("vodka".into())));
        assert_eq!(running(), Some("vodka".into()));
        assert!(set_running(None));
        assert!(!set_running(None));
    }

    #[test]
    fn matches_process_names() {
        let list = vec!["vodka".to_string(), "Game_Scarlett_Master.exe".to_string()];
        assert_eq!(find(["explorer.exe", "VODKA.exe"].into_iter(), &list), Some("vodka".into()));
        assert_eq!(find(["game_scarlett_master"].into_iter(), &list), Some("Game_Scarlett_Master.exe".into()));
        assert_eq!(find(["vodkashot.exe", "larp.exe"].into_iter(), &list), None);
    }
}
