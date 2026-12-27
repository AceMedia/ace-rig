# Plan: Ace Rig

Agreed with the owner on 24 December 2026. Findings and links are in [RESEARCH.md](RESEARCH.md).

**Focus:** Ace Rig is a control centre for the whole PC. It began as a WSL tool, and Linux is now one section of it. Decided by the owner on 24 December 2026; see "Windows first" below.

## Decisions

| Decision | Answer |
|---|---|
| Name | **Ace Rig** (replaces "Ace WSL" from the first Tauri release) |
| Technology | **Tauri 2**: Rust core, web UI |
| Platforms | **Windows first**; core written so macOS and Linux back-ends slot in later |
| Back-ends after WSL | Docker/Podman containers, Lima/Colima VMs, libvirt/QEMU VMs, Distrobox |
| First release | Parity with v0.1.0 plus Distros tab, full settings editor, live usage dashboard, profiles and rules |
| Second release | Port forwarding, snapshots, USB passthrough, WSL containers (`wslc`) |
| Tray | Glitch-glyph icon animated by WSL activity; two companion chart icons (CPU, memory), each switchable; popup menu styled like the app |
| Disk writer | Native writer, later phase, **built into Ace Boot Studio** and released on os.acemedia.ninja; Ace Rig opens it from a tab |
| Licence | **GPL-3.0** |
| Release | GitHub Releases with SHA-256 files, a site in the Kit family, built-in updater, **and Microsoft Store**; SignPath signing for direct downloads |
| Admin rights | Unelevated tray app; **optional background service** for features that need admin, with a per-action prompt when the service is not installed |

## Rules that hold throughout

- `AceWSL.ps1` v0.1.0 stays in the repo and keeps working until Ace Rig reaches parity. The owner's Startup shortcut points at `Start Ace WSL.vbs` in this folder; when Ace Rig takes over, either that file launches Ace Rig or the shortcut is updated in the same change.
- Ace Rig reads the existing `%LOCALAPPDATA%\AceWSL\config.json` on first run and carries over presets, game list and hooks.
- `.wslconfig` and `wsl.conf` edits change only the keys touched and keep every other line and comment.
- Nothing restarts WSL without saying what is running inside it first.
- The tray app never runs elevated.
- No code is copied from other projects unless its licence is compatible with GPL-3.0 and the source is credited.

## Design

- **Look:** Kit tokens from RESEARCH.md section 2: charcoal `#1a1b1e` / light `#f1f1f3`, Bricolage Grotesque, Press Start 2P for labels, keycap buttons, square corners, light and dark following the system with a manual switch.
- **Accent:** Ace Rig needs its own colour, not one already used by a Kit product. Open item; pick with the owner when the first screen exists.
- **Tray icon:** the glitch glyph already generated for the GitHub avatar (mix of the acemedia.host and Ace Media marks). Still while idle; the glitch plays while something is happening in WSL (start, shutdown, export, a rule firing, heavy load). Stopped state is a dimmed glyph. A PowerShell prototype exists as commit `64a65c9` in a scratch copy of this repo (one commit ahead of `main`, not merged here): pre-rendered glitch frames that play while WSL uses CPU or changes state, the two chart icons, and a dark themed menu. Use it as the behaviour reference. It draws a stand-in because the real glyph file was not found on this PC (it loads `assets\glyph.png` if present), and its navy and blue-to-orange colours are a guess: replace them with the Kit charcoal tokens above.
- **Companion icons:** two extra tray icons drawing WSL's share of the whole PC's CPU and memory as small charts. Each can be turned off in settings. Windows may place new icons in the overflow until the user pins them; say so on first run.
- **Tray menu:** a borderless Tauri window placed at the tray, styled like the app, because native tray menus cannot be styled. It must close on focus loss and Escape, and work by keyboard.
- **Own window chrome:** no default Windows title bar. A frameless window with a custom draggable title bar and its own minimise, maximise and close controls, in the way Discord does it. Must keep resize edges, snap layouts where the platform allows, and keyboard access to the window controls.
- **Buttons:** the keycap buttons from controls.acemedia.ninja are the app's button component. A separate session is packaging them as a kit for Windows apps; take the component from that kit when it lands, and use the published controls stylesheet until then.
- **Charts:** one chart per metric (CPU, memory, disk, network, and per distro where the data exists), stacked in the Overview. Each tray chart icon matches one of them.
- **Tray chart click:** clicking a tray chart icon opens a small detail popup for that metric (current value, history, top consumers), not the whole panel. Interpretation by the relaying session, to confirm with the owner in use.
- **Options:** expose far more settings in the app itself; nothing should need the settings file.
- **Window:** a sidebar in sections; see "Windows first" below for the pages. Pages for later phases (Network, Snapshots, Devices, Environments, Boot media) are not shown until they work.

## Architecture

- `core` (Rust): a `Backend` trait with list, start, stop, limits, usage and capabilities, so the UI asks what a back-end can do (for example "limits change live" or "needs restart") instead of knowing which one it is. First implementation: WSL, driving `wsl.exe` and reading the `Lxss` registry key.
- `config`: line-preserving readers and writers for `.wslconfig` and `wsl.conf`, with a schema of known keys, types, defaults and which keys need which restart.
- `rules`: triggers (process start/stop, power source, schedule) and actions (apply profile, shut down, run hook).
- `service` (optional, later): a small Windows service that accepts a fixed list of requests (add or remove a port proxy, firewall rule, USB bind) over a named pipe restricted to the installing user. It takes no free-form commands.
- `ui`: web front end; tray, popup and main window.
- The Microsoft Store build ships without the service and uses per-action prompts, since Store packaging restricts installing services. Confirm against Store policy before that build.

## Phases

### Phase 0: skeleton
Tauri project beside the existing script, GPL-3.0 licence file, Kit tokens, glyph tray icon, styled popup, CI build of an unsigned Windows installer.
**Done when:** the installer runs on this PC next to v0.1.0 and shows WSL running or stopped.

### Phase 1: first release (0.2.0)
1. **Parity:** memory and CPU limits, presets, start, shut down, game watch, hooks, config import from v0.1.0.
2. **Overview:** live CPU, memory and disk of WSL against the PC, short history, top processes per distro; feeds the two chart icons and the glitch animation.
3. **Distros:** list with state, version, default flag and disk size; start, stop, open a shell, set default, export, import, clone, move, resize, unregister. Unregister is destructive: typed confirmation of the distro name.
4. **Settings:** every documented `.wslconfig` key and per-distro `wsl.conf`, validated, with "pending until restart" against applied values and a restart flow listing what is running.
5. **Profiles and rules:** named profiles (Gaming, Balanced, Build and user-made) switched by process start, power source or schedule; the game watch becomes one rule type.
6. **Release:** GitHub pre-release with SHA-256, updater, v0.1.0 hand-over on this PC.

**Done when:** Ace Rig replaces the script on this PC for a week of normal use, including one game session and the SSH tunnel hooks, with no manual edits to `.wslconfig`.

### Phase 2: second release (0.3.0)
- **Network:** LAN port forwards that know NAT from mirrored mode and repair themselves when the WSL address changes; the optional service arrives here.
- **Snapshots:** scheduled, versioned exports with retention and one-click rollback. Rollback replaces a distro: confirmation plus an automatic snapshot of the current state first.
- **Devices:** USB attach and detach through `usbipd-win` when installed.
- **WSL containers:** list and control `wslc` containers.
- **Signing and Store:** SignPath application, Store listing.

### Phase 3: more back-ends
Docker/Podman socket adapter (all platforms), then the first non-Windows build: Linux with libvirt and Distrobox, macOS with Lima/Colima. macOS needs the Apple Developer Program for notarisation. Linux tray is menu-only, so every action must be reachable from the menu and window.

### Phase 4: Boot media
The native writer is added to **Ace Boot Studio** in `AceMedia/ace-os`, replacing the hand-off to Raspberry Pi Imager, and released on os.acemedia.ninja. Ace Rig's Boot media tab finds or downloads Boot Studio and opens it. This phase can run in parallel with Phases 1 to 3 since it lives in another repository.

## Disk writer safety requirements

These are requirements, not suggestions. The writer can destroy data.

1. **Drive selection is explicit.** No default target, no "last used" target.
2. **System and internal disks are excluded by default:** the disk holding Windows or the running OS, any non-removable disk, virtual disks, and any disk holding a mounted WSL VHD. Showing them needs a deliberate "show all drives" switch that resets every launch, and the system disk is never offered at all.
3. **Each candidate shows** model, capacity, bus, serial where available, and current volumes with labels.
4. **Size warning:** an extra warning above 128 GB (owner-adjustable), since large targets are more often backup drives than boot sticks.
5. **Confirmation step:** a summary of image, drive and what will be lost, then a deliberate action (hold-to-confirm or typing the drive's capacity). Never a single default button.
6. **Image check before writing:** SHA-256 against the published value; refuse on mismatch.
7. **Write** through a separate elevated helper that receives one disk identifier, re-checks that it still matches the confirmed model, capacity and serial, locks and dismounts its volumes, and refuses anything else.
8. **Verification after writing:** read back and compare; a failed verify is reported as a failed write.
9. **Log** every write: image, hash, drive identity, result.
10. **Testing** uses virtual disks (VHD or loop devices) first; no physical drive until that passes.

## Signing readiness for IGA Browser and Ace OS tools

Priority from the owner: installers that download and install without a warning.

- `AceMedia/iga-browser` is MIT, which already meets SignPath's open-source licence test; relicensing to GPL is not needed for signing. `AceMedia/ace-os` has no licence file and needs one before it can qualify.
- Routes: SignPath Foundation (free, publisher shows as SignPath Foundation), Azure Artifact Signing under the Ace Media organisation (about $9.99/month, publisher shows as Ace Media), Microsoft Store listing (free, no SmartScreen prompt for Store installs).
- A bundled Chromium is BSD-licensed and fine; any proprietary component bundled with IGA (for example a closed media codec or DRM module) would disqualify it from SignPath. Audit needed.
- macOS downloads need the Apple Developer Program ($99/year) to open without a Gatekeeper warning.
- Work in those two repositories is tracked in their own sessions, not here.

## Windows first

The interface leads with the PC, not with WSL (24 December 2026):

| Section | Pages |
|---|---|
| Home | Overview, This PC |
| Performance | Graphics, Power, Gaming |
| Windows | Taskbar, Window tools, Quick switches, Explorer and desktop, Startup apps |
| Linux | Distros, Limits, WSL settings; only when WSL is installed |
| Automation | Profiles and rules |
| Ace Rig | Options, About |

- "WSL" and "Linux" appear only where something is really about them. The Overview, title bar, tray tips and tray menu show the whole PC first and WSL as a share of it.
- In charts, WSL's share is always the accent colour and the PC a neutral line, in the window and on the tray icons. On a PC without WSL the whole-PC line takes the accent.
- New settings are sent by the core as `Control` values (`rig/src-tauri/src/controls.rs`) and drawn by one renderer, so a new setting needs no new screen.
- Rules still act on WSL only, and the page says so.

## Windows power tool scope

Added 24 December 2026: Ace Rig also becomes a general Windows monitor and control tool. The owner's answers:

| Decision | Answer |
|---|---|
| Repository | `AceMedia/ace-rig`, public from the start; work tracked as enhancement issues, in order |
| Sensors | No kernel driver. Windows counters plus what NVIDIA, AMD and Intel expose through their own APIs. CPU temperature and fan speed may be missing on some machines |
| Benchmarks | Built-in CPU, memory and disk; a built-in GPU test; WSL against Windows; launching known tools already installed |
| Windows control | Power and performance modes; startup apps and services; gaming switches; optional Windows features |
| Hardware control | GPU power limits through vendor APIs; fan curves |
| Overlay | Full in-game overlay (frame rate and frame times) |
| Layout | One sidebar in sections; see "Windows first" above |
| Order | Obvious set first (specs, GPU monitoring, power modes), then finish the WSL release, then the rest |

Constraints these answers run into, to settle before the affected work starts:

- **Fan curves need low-level hardware access**, which means a kernel driver. That conflicts with the no-driver choice for sensors. Fan control therefore waits for a decision: accept a driver for that feature only, or drive fans through another tool that is already installed.
- **A full in-game overlay must hook or capture games.** Anti-cheat systems can treat that as cheating. It needs its own research, an allow-list approach, and a clear off switch per game.
- **GPU power limits** are vendor specific (NVML for NVIDIA, ADLX for AMD, Intel's control library), may need admin, and must always restore the previous value. No overclocking or voltage changes.
- **Startup, services and optional features** change the system. Each change records the previous state and offers undo; anything needing admin goes through the same elevation route as port forwarding.
- **Benchmark scores** from the built-in tests are only comparable with other Ace Rig runs, and the app says so.

### Phase W1: the obvious set
- **Specs:** processor, memory, graphics cards, drives, displays, motherboard and Windows version, with copy-as-text.
- **GPU monitoring:** usage and dedicated memory per card for any vendor, from Windows performance counters, as a chart in Overview and an optional tray icon.
- **Power:** show and switch the Windows power plan; later tied into profiles.

### Phase W2: benchmarks
CPU single and multi-thread, memory, disk sequential and random, saved history and comparison; the same tests inside a WSL distro; then the GPU test; then detection and launch of installed benchmark tools.

### Phase W3: Windows control
Startup apps, scheduled tasks and services with undo; gaming switches (Game Mode, per-app GPU preference, GPU scheduling, priority rules); optional features with restart prompts.

### Phase W4: hardware control and overlay
Vendor sensor APIs (temperature, power draw), GPU power limits in profiles, then the fan and overlay work once their constraints above are settled.

Order across the whole plan: Phase W1, then Phase 1 (the WSL release), Phase 2, W2, W3, Phase 3, W4, with Phase 4 (Boot Studio writer) running alongside in its own repository.

### Decisions taken without a poll (24 December 2026)

- **Tray mark:** Options offers four marks (spliced A, combined glitch A, Ace Media A, AceMedia Host pixel A) and a colour, applied live. None is approved as final; each is one PNG in `rig/src-tauri/icons`.
- **Login start:** the old script keeps the Startup shortcut until Ace Rig can import its settings (issue 9). Ace Rig does not start at login yet, so the two never start together. Ace Rig already refuses a second copy of itself.
- **Button kit:** Ace Rig keeps its vendored Ace Controls CSS and takes the app kit's window-key rules and pixel glyphs. The full move to the kit's newer Buttons package is issue 5; its script sets cassettes up once at page load, and Ace Rig builds its cassettes later, so that needs care.
- **Codex review:** not run. No Codex CLI is installed in Windows or WSL.

## Open items

- Ace Rig accent colour.
- The real glitch glyph file (made for the GitHub avatar) needs supplying; it was not found on this PC.
- Repository rename from `ace-wsl` and whether the config folder moves from `AceWSL` to `AceRig`.
- "Ace Rig" has not been checked against trademarks or existing products.
- Whether SignPath or Azure signing gives an immediate clean SmartScreen result; test with a real signed build.
- Store policy on the optional service.
