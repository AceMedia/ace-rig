# Ace Rig

A control centre for your Windows PC: monitor, tune and control your rig, with Linux through WSL as one part of it. Ace Rig is the Tauri app in [rig/](rig/README.md), in early alpha; the roadmap is in [docs/PLAN.md](docs/PLAN.md) and the work is tracked in this repository's issues. Licensed GPL-3.0-or-later.

It grows out of Ace WSL, the single-file PowerShell tray script below, which stays here and keeps working until Ace Rig replaces it.

---
# Ace WSL

A small Windows tray app to see and control the Windows Subsystem for Linux (WSL 2).

- **Tray icon**: green while WSL is running, grey while it is stopped. Hover for memory in use.
- **Control panel** (left-click the icon): sliders for WSL's memory and CPU limits, plus Apply and Shut down.
- **Presets** (right-click): Gaming, Balanced and Build, sized from the PC's own RAM and CPU count.
- **Game watch**: when a listed game starts while WSL is running, Ace WSL asks whether to shut WSL down, lower its memory limit, or leave it. The previous limit is put back when the game closes.

One PowerShell file, no install, no admin rights, nothing to compile. Needs Windows 10 or 11 with WSL 2.

## Run

Double-click `Start Ace WSL.vbs`, or:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File AceWSL.ps1
```

To check it can read your setup without opening the tray icon:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File AceWSL.ps1 -SelfTest
```

## How limits work

The sliders write `memory=` and `processors=` in the `[wsl2]` section of `%USERPROFILE%\.wslconfig`. Other lines in that file are left as they are.

WSL reads that file only when it starts, so a new limit applies from the next start. Ace WSL offers to restart WSL for you; a restart stops everything running inside it.

## Settings

`%LOCALAPPDATA%\AceWSL\config.json`, created on first run (right-click the icon, "Open settings file"). Restart Ace WSL after editing.

| Key | Meaning |
|---|---|
| `promptOnGame` | Ask when a game starts. |
| `gameProcesses` | Process names (no `.exe`) that count as a game. |
| `gamingMemoryGb` | The limit the "Lower" button sets. |
| `presets` | Name, `memoryGb` and `processors` for each preset. |
| `hooks.stopBeforeShutdown` | Text matched against command lines; matching programs are stopped before WSL is shut down. Use it for anything that keeps WSL alive, such as an SSH tunnel script, or WSL starts again at once. |
| `hooks.afterRestore` | Commands run after WSL is started again or a game closes, for example to bring a tunnel back. |

Log: `%LOCALAPPDATA%\AceWSL\acewsl.log`.

## Limits of this version

- Memory and CPU limits cannot change while WSL is running; that is how WSL works.
- The game watch looks for process names every 4 seconds. It does not detect games by full-screen state.
- It does not start with Windows unless you add a shortcut to `shell:startup` yourself.
