# Ace Rig

The Tauri rewrite of Ace WSL: a tray power tool for the Windows Subsystem for Linux. Early build, 0.2.0 alpha 1. The plan is in [../docs/PLAN.md](../docs/PLAN.md). The original script, `../AceWSL.ps1`, is untouched and still the one that starts with Windows.

## What this build does

- **Tray:** a glyph that glitches while WSL starts, stops or works hard, plus two chart icons for WSL's share of the PC's CPU and memory. Clicking the glyph opens a styled menu; clicking a chart opens the detail for that metric.
- **Window:** its own title bar and window keys, no Windows frame.
- **Overview:** one chart each for CPU, memory, disk and network, WSL against the whole PC. Click a chart for detail.
- **Distros:** state, WSL version and disk size; open a shell, start, stop, make default.
- **Limits:** memory and processor sliders and presets, written to `.wslconfig`.
- **WSL settings:** the documented `.wslconfig` keys in groups. Only changed lines are rewritten.
- **Options:** theme, tray icons, glitch, refresh rate, close-to-tray, shutdown confirmation, Ace WSL hooks.

Not in this build: profiles and rules (including the game watch), per-distro `wsl.conf`, export/import/clone/move/resize, port forwarding, snapshots, USB devices, boot media, installer, updater, signing.

## Build and run

Needs Rust, Node.js and the WebView2 runtime (part of Windows 11).

```powershell
npm install
```

```powershell
npx tauri build --no-bundle
```

```powershell
.\src-tauri\target\release\ace-rig.exe --show
```

Without `--show` it starts in the tray only. `--tab distros` opens a given tab; `--popup cpu --pin-popup` opens a tray popup and keeps it open, for checking it.

Tests: `cargo test --lib` in `src-tauri`.

## Where things are

- `src-tauri/src/lib.rs`: commands, tray, the sampling loop.
- `src-tauri/src/wsl.rs`: `wsl.exe`, the Lxss registry key, line-preserving `.wslconfig` edits.
- `src-tauri/src/perf.rs`: CPU time of the WSL virtual machine from Windows performance counters (its process is protected, so a process handle cannot read it).
- `src-tauri/src/icons.rs`: tray glyph frames and chart icons, drawn in code.
- `ui/`: the window and popup. `ui/vendor/ace-controls` is the published Ace Controls CSS; `ui/vendor/fonts` are Bricolage Grotesque and Press Start 2P from the Kit sites.
- Settings: `%LOCALAPPDATA%\AceRig\settings.json`. Hooks are read from the existing `%LOCALAPPDATA%\AceWSL\config.json`.

## Artwork

- The tray glyph is `src-tauri/icons/glyph.png`, a stand-in. A `glyph.png` in `%LOCALAPPDATA%\AceRig` or beside the exe replaces it.
- The "Ace Rig" wordmark in `ui/wordmark.js` is assembled from the Ace Pixel specimen artwork on font.acemedia.ninja ("Ace" from the brand mark; R, i and g cut from the specimens). Ace Pixel has no announced distribution licence, so settle that before a public release, and replace the wordmark with one set from the real font when it exists.
- The accent colour `#ff4fd8` is provisional.
