//! Windows itself: hardware and system details, and power plans.

use serde::Serialize;
use std::path::PathBuf;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn system32(exe: &str) -> PathBuf {
    let root = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    PathBuf::from(root).join("System32").join(exe)
}

fn output(exe: PathBuf, args: &[&str]) -> Result<String, String> {
    let mut c = Command::new(&exe);
    c.args(args);
    #[cfg(windows)]
    c.creation_flags(CREATE_NO_WINDOW);
    let out = c.output().map_err(|e| format!("could not run {}: {e}", exe.display()))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        Ok(text)
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { text.trim().to_string() } else { err })
    }
}

/// Read-only inventory. No serial numbers: the result is meant to be copied and shared.
const SPECS_SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$cs = Get-CimInstance Win32_ComputerSystem; $os = Get-CimInstance Win32_OperatingSystem
$bb = Get-CimInstance Win32_BaseBoard; $bios = Get-CimInstance Win32_BIOS
[pscustomobject]@{
  system = @{ maker = "$($cs.Manufacturer)"; model = "$($cs.Model)" }
  os = @{ name = "$($os.Caption)"; version = "$($os.Version)"; arch = "$($os.OSArchitecture)" }
  board = @{ maker = "$($bb.Manufacturer)"; model = "$($bb.Product)"; bios = "$($bios.SMBIOSBIOSVersion)" }
  cpu = @(Get-CimInstance Win32_Processor | ForEach-Object { @{ name = "$($_.Name)".Trim(); cores = [int]$_.NumberOfCores; threads = [int]$_.NumberOfLogicalProcessors; mhz = [int]$_.MaxClockSpeed } })
  memory = @{ total = [uint64]$cs.TotalPhysicalMemory; sticks = @(Get-CimInstance Win32_PhysicalMemory | ForEach-Object { @{ size = [uint64]$_.Capacity; mhz = [int]$_.ConfiguredClockSpeed; maker = "$($_.Manufacturer)".Trim(); part = "$($_.PartNumber)".Trim() } }) }
  gpu = @(Get-CimInstance Win32_VideoController | ForEach-Object { @{ name = "$($_.Name)"; vendor = "$($_.AdapterCompatibility)"; driver = "$($_.DriverVersion)"; width = [int]$_.CurrentHorizontalResolution; height = [int]$_.CurrentVerticalResolution; hz = [int]$_.CurrentRefreshRate } })
  drives = @(Get-PhysicalDisk | ForEach-Object { @{ name = "$($_.FriendlyName)"; kind = "$($_.MediaType)"; bus = "$($_.BusType)"; size = [uint64]$_.Size; health = "$($_.HealthStatus)" } })
} | ConvertTo-Json -Depth 5 -Compress
"#;

pub fn specs() -> Result<serde_json::Value, String> {
    let exe = system32("WindowsPowerShell\\v1.0\\powershell.exe");
    let text = output(exe, &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", SPECS_SCRIPT])?;
    let start = text.find('{').ok_or("no details came back from Windows")?;
    serde_json::from_str(&text[start..]).map_err(|e| format!("could not read the details: {e}"))
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PowerPlan {
    pub guid: String,
    pub name: String,
    pub active: bool,
}

pub fn is_guid(s: &str) -> bool {
    s.len() == 36 && s.chars().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() })
}

/// Lines look like `Power Scheme GUID: 381b4222-...  (Balanced) *`; the label is localised,
/// so only the GUID, the bracketed name and the star are relied on.
pub fn parse_plans(text: &str) -> Vec<PowerPlan> {
    let mut plans = Vec::new();
    for line in text.lines() {
        let Some(guid) = line.split_whitespace().find(|w| is_guid(w)) else { continue };
        let (Some(a), Some(b)) = (line.find('('), line.rfind(')')) else { continue };
        if b <= a {
            continue;
        }
        plans.push(PowerPlan { guid: guid.to_lowercase(), name: plan_name(&line[a + 1..b]), active: line[b..].contains('*') });
    }
    plans
}

/// A plan's name as it is shown. powercfg writes to a pipe in the console's old code page, where
/// a trademark sign comes out as a plain T or a question mark: "AMD RyzenT Balanced". The sign
/// is left out, whichever way it arrived.
fn plan_name(raw: &str) -> String {
    let mut name = raw.trim().replace(['\u{2122}', '\u{ae}', '\u{fffd}'], "");
    for (bad, good) in [("RyzenT ", "Ryzen "), ("Ryzen? ", "Ryzen "), ("RyzenTM ", "Ryzen ")] {
        name = name.replace(bad, good);
    }
    name
}

pub fn power_plans() -> Result<Vec<PowerPlan>, String> {
    output(system32("powercfg.exe"), &["/list"]).map(|t| parse_plans(&t))
}

pub fn set_power_plan(guid: &str) -> Result<(), String> {
    if !is_guid(guid) {
        return Err("that is not a power plan".into());
    }
    output(system32("powercfg.exe"), &["/setactive", guid]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_powercfg_list() {
        let text = "\nExisting Power Schemes (* Active)\n-----------------------------------\nPower Scheme GUID: 381b4222-f694-41f0-9685-ff5bb260df2e  (Balanced) *\nPower Scheme GUID: 8C5E7FDA-E8BF-4A96-9A85-A6E23A8C635C  (High performance (custom))\n";
        let plans = parse_plans(text);
        assert_eq!(plans.len(), 2);
        assert_eq!(plans[0], PowerPlan { guid: "381b4222-f694-41f0-9685-ff5bb260df2e".into(), name: "Balanced".into(), active: true });
        assert_eq!(plans[1].name, "High performance (custom)");
        assert!(!plans[1].active);
        assert!(!is_guid("381b4222-f694-41f0-9685-ff5bb260df2e; calc"));
        assert_eq!(plan_name(" AMD RyzenT High Performance "), "AMD Ryzen High Performance");
        assert_eq!(plan_name("AMD Ryzen\u{2122} Balanced"), "AMD Ryzen Balanced");
        assert_eq!(plan_name("Ultimate Performance"), "Ultimate Performance");
    }
}
