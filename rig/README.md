# Ace Rig

The Tauri rewrite of Ace WSL: a tray power tool for the Windows Subsystem for Linux. Early build, 0.2.0 alpha 1. The plan is in [../docs/PLAN.md](../docs/PLAN.md). The original script, `../AceWSL.ps1`, is untouched and still the one that starts with Windows.

## What this build does

- **Tray:** a glyph that glitches while WSL starts, stops or works hard, plus two chart icons for WSL's share of the PC's CPU and memory. Clicking the glyph opens a styled menu; clicking a chart opens the detail for that metric.
- **Window:** its own title bar and window keys, no Windows frame.
- **Overview:** one chart each for CPU, GPU, memory, disk and network, WSL against the whole PC. Click a chart for detail. GPU load and memory come from Windows counters, so NVIDIA, AMD and Intel all work with no driver.
- **Specs:** processor, graphics, memory, drives, board and Windows version, with copy-as-text. No serial numbers.
- **Power:** see and switch the Windows power plan.
- **Taskbar:** move the Windows taskbar to any edge, and hide it off the screen so windows maximise into all of it; touching the edge slides it back over them. The wait, stay and slide times can be set. The choice is remembered: the taskbar returns when Ace Rig quits and hides again when it starts. Size, dragging the edge to resize, alignment, and a bar or dock look need "Change the taskbar from inside Explorer", which is off by default. It loads a small library into Explorer; a fault there could restart the taskbar, so a guard turns it off if that happens and it stays off until you turn it on again. "Put everything back" undoes all of it.
- **Taskbar menu:** the same controls in a popup beside the taskbar, with Task Manager and the Windows taskbar settings. A right-click on an empty part of the taskbar opens it while the Explorer part is on; the Switches section of the tray menu opens it at any time.
- **Distros:** state, WSL version and disk size; open a shell, start, stop, make default.
- **Limits:** memory and processor sliders and presets, written to `.wslconfig`.
- **WSL settings:** the documented `.wslconfig` keys in groups. Only changed lines are rewritten.
- **Game watch:** when a game listed in `%LOCALAPPDATA%\AceWSL\config.json` starts while WSL is running, a prompt offers to shut WSL down, lower its memory limit and restart it, or leave it. The earlier limit is put back when the game closes. Same behaviour and hooks as the script. Ace Rig must be running for it to work; it does not start at login yet.
- **Live limits:** the tray menu has memory and processor sliders and the profile keys. A change is saved to `.wslconfig` for the next start and applied to the running WSL at once through Linux control groups: a processor-time quota (`cpu.max`) and a soft memory cap (`memory.high`) on the systemd slices. Going above what WSL started with, and the hard memory limit, still need a restart. Needs a distro running systemd with cgroup v2.
- **Profiles and rules:** profiles are named limits. A rule names a program and says what happens to WSL when it starts: ask, apply a profile without a restart, shut WSL down, or nothing. Whatever a rule changes is put back when the program closes. The game list from the Ace WSL script is copied in as "ask" rules the first time.
- **Installer:** `npx tauri build` writes a per-user NSIS installer to `src-tauri/target/release/bundle/nsis`. It is unsigned, so Windows SmartScreen warns.
- **Updates:** About shows the running version and a "Check for updates" key. It reads the latest GitHub release and, when a newer signed installer is there, offers to install it. Nothing is checked or downloaded until you ask. See [Releases and updates](#releases-and-updates).
- **Options:** theme, tray icons, glitch, refresh rate, close-to-tray, shutdown confirmation, Ace WSL hooks.

Not in this build: per-distro `wsl.conf`, export/import/clone/move/resize, port forwarding, snapshots, USB devices, boot media, code signing (Authenticode).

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

To try the game watch without touching WSL, set `ACE_RIG_TEST_GAME` to a harmless process name and `ACE_RIG_GAME_DRYRUN=1` before starting Ace Rig, then start that process. Choices are written to `%LOCALAPPDATA%\AceRig\rig.log` and nothing is shut down or rewritten. `ACE_RIG_TEST_CHOICE=lower` answers the prompt by itself after 8 seconds, in a dry run only.

## Releases and updates

`.github/workflows/rig.yml` runs on every pull request and push to `main`: it runs the tests, builds the installer on a Windows runner and keeps it as the `ace-rig-installer` workflow artifact. Pushing a tag `v<version>` (it must match `version` in `src-tauri/tauri.conf.json`, for example `v0.2.0-alpha.1`) also creates a **draft** GitHub release with the installer attached. Nothing is public until the draft is published by hand.

The updater in the app reads `https://github.com/AceMedia/ace-rig/releases/latest/download/latest.json`. GitHub's "latest" is the newest published release that is not marked as a pre-release, so a release ticked "pre-release" is never offered to installed copies.

Updates are verified with a signing key pair (minisign, separate from Windows code signing). Until it is set up, everything still builds and runs: the installer has no update signature, releases have no `latest.json`, and "Check for updates" answers that no update was found. To turn updates on, once:

1. Generate the key pair on your own PC, outside the repository. Give it a password when asked, and keep the private key file and password somewhere safe: if they are lost, installed copies can never be updated again.

   ```powershell
   npx tauri signer generate -w "$HOME\.tauri\ace-rig.key"
   ```

2. Put the content of `ace-rig.key.pub` (one long line) in `plugins.updater.pubkey` in `src-tauri/tauri.conf.json`, and commit that. The public key is not secret. A build with an empty `pubkey` can check for updates but refuses to install them.
3. On GitHub, under Settings, Secrets and variables, Actions, add two repository secrets:
   - `TAURI_SIGNING_PRIVATE_KEY`: the content of `ace-rig.key`.
   - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: the password from step 1.

From then on the workflow builds with `src-tauri/tauri.updater.conf.json`, which writes `-setup.exe.sig` beside the installer, and a tagged release also gets the signature and a `latest.json`. Pull requests from forks have no secrets and build unsigned. Never commit the private key.

To release: raise `version` in `tauri.conf.json`, `Cargo.toml` and `package.json`, merge, push the tag, then check and publish the draft. Only copies installed from a build that already has the public key can update themselves; earlier ones need the new installer run by hand once.

## The part inside Explorer

Windows 11 refuses to resize its taskbar from outside, so `taskbar-hook/dll` is loaded into Explorer to do it. `src-tauri/build.rs` builds it into `src-tauri/hook/`; Tauri puts it next to `ace-rig.exe` in `target/` and in the installer. Ace Rig loads a copy from `%LOCALAPPDATA%\AceRig\hook`, so an update can replace the installed file.

It only touches the real taskbar when a file named `ALLOW-LIVE` is in that folder. To take it out at any time, also with Ace Rig closed, make a file or folder named `OFF` there. A file named `NO-XAML` leaves only sizing and dragging. If Explorer dies or hangs soon after a load, or dies just after the library was taken out, a `tripped` file keeps it off until it is turned on again.

A right-click on an empty part is only watched for now: Ace Rig's menu opens, and so does Windows' own. A file named `TAKE-MENU` asks the taskbar not to open its own. That is proven on the stand-in only, so it is not the default yet.

Tests: `cargo test` in `taskbar-hook/host`. They use a stand-in taskbar, never the real one.

## Where things are

- `src-tauri/src/update.rs`: the update check and install commands.

- `src-tauri/src/lib.rs`: commands, tray, the sampling loop.
- `src-tauri/src/wsl.rs`: `wsl.exe`, the Lxss registry key, line-preserving `.wslconfig` edits.
- `src-tauri/src/bar.rs`: the taskbar settings, the commands behind the Taskbar page and menu, and docking the popup beside the taskbar.
- `src-tauri/src/taskbar.rs`: moving and hiding the taskbar.
- `src-tauri/src/hook.rs`: the Explorer part, seen from Ace Rig's side.
- `src-tauri/src/win.rs`: hardware details and power plans.
- `src-tauri/src/perf.rs`: GPU load and memory, and CPU time of the WSL virtual machine, from Windows performance counters (its process is protected, so a process handle cannot read it).
- `src-tauri/src/icons.rs`: tray glyph frames and chart icons, drawn in code.
- `ui/`: the window and popup. `ui/ace-controls-web` is the Ace Controls app kit (the site's own controls package, unmodified, plus `ace-app.css` and `ace-app.js`); buttons and form controls are native elements marked `data-ace`; `ui/vendor/fonts` are Bricolage Grotesque and Press Start 2P from the Kit sites.
- Settings: `%LOCALAPPDATA%\AceRig\settings.json`. Hooks are read from the existing `%LOCALAPPDATA%\AceWSL\config.json`.

## Artwork

- The mark (app icon and tray glyph) splices the Ace Pixel blackletter A with the acemedia.host block A in bands. `docs/make-logo.ps1` is the script that drew it; it reads the two source SVGs from a scratch folder, so adjust its paths before re-running. A `glyph.png` in `%LOCALAPPDATA%\AceRig` or beside the exe replaces the tray glyph.
- The "Ace Rig" wordmark in `ui/wordmark.js` is assembled from the Ace Pixel specimen artwork on font.acemedia.ninja ("Ace" from the brand mark; R, i and g cut from the specimens). Ace Pixel has no announced distribution licence, so settle that before a public release, and replace the wordmark with one set from the real font when it exists.
- The accent colour `#ff4fd8` is provisional.
