# Ace Rig

A control centre for a Windows PC, in a window and the tray: performance, graphics, the taskbar and desktop, startup apps, and Linux through WSL as one section. It began as the Tauri rewrite of Ace WSL. Early build, 0.2.0 alpha 1. The plan is in [../docs/PLAN.md](../docs/PLAN.md). The original script, `../AceWSL.ps1`, is untouched and still the one that starts with Windows.

## What this build does

- **Tray:** the Ace mark, plus two chart icons for the PC's processor and memory with WSL's share picked out. Clicking the mark opens a styled menu with three sections: This PC (live charts), Switches, and WSL (limits, start and shut down). Clicking a chart opens the detail for it. The mark glitches while WSL starts, stops or works hard, and dims while WSL is stopped.
- **Window:** its own title bar and window keys, no Windows frame.
- **Sections:** Home, Performance, Windows, Linux, Automation and Ace Rig. The Linux section, the WSL part of the tray menu and the WSL options only appear when WSL is installed; About says how to add it.
- **Overview:** one chart each for processor, memory, graphics, disk and network, for the whole PC, with WSL's share drawn in when WSL is installed. Click a chart for detail. GPU load and memory come from Windows counters, so NVIDIA, AMD and Intel all work with no driver.
- **Computers:** other computers of yours, read over SSH. The Computers page lists the hosts your `~/.ssh/config` names; a chosen one is reached with the system's `ssh` in batch mode, with your own keys and never a password prompt, and nothing is installed there. One connection stays open and reads the host's processor, memory, disk and network every two seconds, shown as rows of bars on the page and in a Computer tile on the dashboard. Linux hosts only. `src-tauri/src/remote.rs` and `ui/remote.js`.
- **Dashboard:** pages of tiles over one screen that you choose: what is playing in every app that tells Windows (music and video players, a browser's tabs, web apps such as YouTube Music) with keys to play, pause and skip, the volume and a mixer with a slider and a mute key for each app that makes sound, keys of your own that open a program, file, folder or link or press a keyboard shortcut, a see-through background that shows the live wallpaper itself behind the tiles, with tiles as see-through as you choose, all together or one by one, single keys in any size from one cell to a slab, each with its own name, sign and colour, set up on the dashboard itself, that open a program with arguments, a file or a web address, press a shortcut or do one of Ace Rig's own things such as mute or a gaming mode and light up while that is on, the weather of a town chosen on the Dock page, a calendar of the month, a timer or stopwatch, a terminal that runs PowerShell, Command Prompt or WSL in a tile, Claude and ChatGPT tiles that show whether the app is open, bring it to the front and start a new chat from prompts of your own, notes written on the Dashboard page whose lines a tap ticks off, a clock, a chart for each of the five readings (with WSL's share drawn over the PC's, as a chart by itself, or left out), and the power mode, gaming mode, brightness, mute and lock keys. You arrange them on the Dashboard page: add, move, resize and remove tiles on a grid, set what each shows, and keep up to eight pages, turned by a swipe or by the arrows that come out when the left or right edge is touched; a thin strip along the bottom edge shows which page is up. A right-click on the dashboard, or a finger held still, opens a menu: on a tile for what it shows, its size and removing it, elsewhere for adding tiles, the pages and arranging. It has two looks, dithered with cut corners or plain, and colours of your own for what is lit, the panels and their edges. Off until you turn it on. It lies under your windows like a desktop, leaves the taskbar its room, and does not take the keyboard, so a click or a touch on it does not disturb a game. The one exception is a Terminal tile: press it and the dashboard has the keyboard until you press anything else, and the shell lives on while the dashboard is closed. It stays on its screen: while that is unplugged the dashboard is closed. Where the graphics card tells its temperature, fan speed and power without a driver of ours (AMD's do), the Graphics tile shows them. While a game from the Games list runs, the dashboard shows the game's own view in place of its pages: it asks whether to turn on a gaming mode, which then goes off again when the game closes, and has the graphics card's game settings beside it (AMD cards only for now). It shows the frame rate where an AMD card counts it, which is for a game in exclusive full screen only, and it knows only the games on that list. `src-tauri/src/dash.rs` and `ui/dash*`, with the terminal in `src-tauri/src/term.rs` and `ui/term.js`; a new kind of tile goes in `ui/dashkinds.js`, `ui/dash.js` and `KINDS` in `dash.rs`.
- **This PC:** processor, graphics, memory, drives, board and Windows version, with copy-as-text. No serial numbers.
- **Graphics:** live readings and charts for each graphics card, and the settings its driver offers, with a fan curve editor that works by mouse and keyboard. A reading the card does not give shows as not available. Risky changes undo themselves after 15 seconds unless you keep them.
- **Power:** see and switch the Windows power plan, and keep the PC awake.
- **Screens:** brightness, and contrast where the screen offers it, on the tray's Quick tab and under Quick switches; also as a pair of shortcuts and in the gaming modes. It uses DDC/CI for separate screens and Windows' own interface for a laptop's panel.
- **Mic mix:** hear yourself sing along with whatever is playing, under Quick switches. The microphone goes to the headphones through WASAPI in shared mode with the shortest periods the driver offers, through a gate, a compressor, an optional reverb (off by default) and a limiter that is always on. It is off until you start it, follows the default devices or ones you choose, and says so when Windows' own "Listen to this device" is playing the same microphone back, which makes an echo. It can turn other apps down while you sing (off by default) through their own volumes in Windows' mixer; what they were is kept in `mic-duck.json` until they are back, so a crash does not leave them low. A speakers mode starts lower, learns how much of the music reaches the microphone and always gates; a howl is turned down by half each time and stopped at the third within a minute. It is not echo cancellation: with speakers some of the room is always in it.
- **Gaming, Window tools, Explorer and desktop, Startup apps:** Windows settings, window shortcuts, the live wallpaper and what starts when you sign in. These pages, and Graphics, are drawn from lists the core sends; where a build lacks one, the page says so.
- **Taskbar:** move the Windows taskbar to any edge, and hide it off the screen so windows maximise into all of it; touching the edge slides it back over them. The wait, stay and slide times can be set. The choice is remembered: the taskbar returns when Ace Rig quits and hides again when it starts. Size, dragging the edge to resize, alignment, and a bar or dock look need "Change the taskbar from inside Explorer", which is off by default. It loads a small library into Explorer; a fault there could restart the taskbar, so a guard turns it off if that happens and it stays off until you turn it on again. Hiding and a size or look of its own exclude each other: while the taskbar hides, the saved size and look are set aside. "Put everything back" undoes all of it.
- **Taskbar menu:** the same controls in a popup beside the taskbar, with Task Manager and the Windows taskbar settings. A right-click on an empty part of the taskbar opens it while the Explorer part is on; the Switches section of the tray menu opens it at any time.
- **Distros:** state, WSL version and disk size; open a shell, start, stop, make default, back up, import, clone, move and resize.
- **Limits:** WSL's memory and processor sliders and presets, written to `.wslconfig`.
- **WSL settings:** the documented `.wslconfig` keys in groups. Only changed lines are rewritten.
- **Game watch:** when a game listed in `%LOCALAPPDATA%\AceWSL\config.json` starts while WSL is running, a prompt offers to shut WSL down, lower its memory limit and restart it, or leave it. The earlier limit is put back when the game closes. Same behaviour and hooks as the script. Ace Rig must be running for it to work; it does not start at login yet.
- **Live limits:** the WSL section of the tray menu has memory and processor sliders and the profile keys. A change is saved to `.wslconfig` for the next start and applied to the running WSL at once through Linux control groups: a processor-time quota (`cpu.max`) on the systemd slices and on `init.scope`, where programs started from a terminal live, and a soft memory cap (`memory.high`) on the slices only. Each group has the quota to itself, and terminal programs are held in memory only by the hard limit. Going above what WSL started with, and the hard memory limit, still need a restart. Needs a distro running systemd with cgroup v2.
- **Profiles and rules:** profiles are named limits. A rule names a program and says what happens to WSL when it starts: ask, apply a profile without a restart, shut WSL down, or nothing. Whatever a rule changes is put back when the program closes. The game list from the Ace WSL script is copied in as "ask" rules the first time.
- **Installer:** `npx tauri build --features installer` writes a per-user NSIS installer to `src-tauri/target/release/bundle/nsis`. It is unsigned, so Windows SmartScreen warns.
- **Updates:** About shows the running version and a "Check for updates" key. It reads the latest GitHub release and, when a newer signed installer is there, offers to install it. Nothing is checked or downloaded until you ask. See [Releases and updates](#releases-and-updates).
- **Options:** theme, corners (round or squircle, in every window of Ace Rig), background, tray icons, refresh rate, close-to-tray, and for WSL the shutdown question, the glitch and the helper programs (the hooks from the original Ace WSL script).

Not in this build: per-distro `wsl.conf`, port forwarding, snapshots, USB devices, boot media, code signing (Authenticode).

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

Without `--show` it starts in the tray only. `--tab distros` opens a given page (the ids are in `NAV` in `ui/app.js`); `--dash spare` (or `main`, or a number in Windows' order) shows the dashboard for that run without saving it; `--watch ace` watches that SSH host for that run without saving it; `--popup cpu --pin-popup` opens a tray popup and keeps it open, for checking it.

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

## Debug link

A coding tool on the same PC, such as Claude Code, can look into Ace Rig while it runs. It is off until you turn on **Options > Debug link**, or start Ace Rig with `--debug-link` for that run only.

`ace-rig.exe --mcp` is a Model Context Protocol server on its standard input and output. The `.mcp.json` at the top of this repository names the installed copy, so Claude Code offers it when it is opened here. For another tool, or a copy somewhere else, give it the program and the one argument:

```json
{ "mcpServers": { "ace-rig": { "command": "C:\\path\\to\\ace-rig.exe", "args": ["--mcp"] } } }
```

| Tool | What it gives |
|---|---|
| `status` | Version, build, program path, how long it has run, its windows, whether the dock and taskbar hiding are on, the latest readings |
| `log` | The end of `rig.log`, or only the lines with a word in them |
| `windows` | Every window of the process, also hidden ones: handle, class, title, place and size |
| `screenshot` | A PNG of one of Ace Rig's own windows: `main`, `popup`, `wallpaper`, `dock`, or a handle from `windows` |
| `show` | Opens the main window on a page, opens the tray menu in a mode, or hides both |
| `settings` | The settings as the running app holds them, whole or one part. Read only |

What it cannot do: change a setting, press anything, run anything, or take a picture of a window that is not Ace Rig's. A picture is Windows' own picture of the window, taken without bringing it to the front. If that comes back empty, as it does for a window inside the desktop layer, the window's place is copied from the screen, and then whatever lies over it is in the picture. The answer says which it was.

How it is kept to you: the running app listens on `127.0.0.1` only, on a port Windows picks, and writes the port and a 256-bit secret to `debug-link.json` in `%LOCALAPPDATA%\AceRig`, which other accounts cannot read. `--mcp` reads that file and passes each question on with the secret. A caller without the secret, a web page included, gets no answer at all. The file goes when the link is turned off or Ace Rig ends, and one left by a copy that was ended by force is removed at the next start.
## The part inside Explorer

Windows 11 refuses to resize its taskbar from outside, so `taskbar-hook/dll` is loaded into Explorer to do it. `src-tauri/build.rs` builds it into `src-tauri/hook/`; Tauri puts it next to `ace-rig.exe` in `target/` and in the installer. Ace Rig loads a copy from `%LOCALAPPDATA%\AceRig\hook`, so an update can replace the installed file.

Once Explorer has had a taskbar size of ours it goes back to that size, and takes the strip for it, for as long as it runs. So a taskbar that hides never gets one (`Bar::config`), and a library that gave it one stays in Explorer when it is turned off or Ace Rig ends: it holds Windows' own size and does nothing else. Until the user has signed out and in, hiding waits and no other library is loaded; the Taskbar page says so and has a button to sign out, which asks first. Ace Rig never restarts Explorer: on the first real use the old one could not be ended, and the taskbars of the next ones hung. A library that only aligned icons or watched for right-clicks lets go completely, but one Explorer gets one build of it and at most three loads that use the taskbar's contents (`proto::CONTENT_LOADS`). After an update or the third such load, the rest waits for the next sign-in.

It is loaded only once the user has said yes to the question that "Change the taskbar from inside Explorer" asks. The yes is kept in the settings (`taskbar.allowed`), and "Put everything back" forgets it. No test can have it: `LiveConsent` is only given to a program called `ace-rig.exe`, built with `--features installer` (or any other build of that with `ACE_RIG_DEV_EXPLORER=1` in its environment), and in the app's tests `hook::target` knows only the stand-in. To take the library out at any time, also with Ace Rig closed, make a file or folder named `OFF` in that folder. The Taskbar page then says so, and where it is; turning the switch on again tells the user about the file and removes it. A file named `NO-XAML` keeps it away from the taskbar's contents; size, shape and dragging are then off as well, because the contents could not follow, and the Taskbar page says so. If Explorer dies or hangs soon after a load, or dies just after the library was taken out, a `tripped` file keeps it off until it is turned on again.

A right-click on an empty part is only watched for now: Ace Rig's menu opens, and so does Windows' own. A file named `TAKE-MENU` asks the taskbar not to open its own. That is proven on the stand-in only, so it is not the default yet.

A taskbar that hides is left alone until it has answered steadily for five seconds, if its Explorer has run for less than a minute.

The dock preset sets no icon growth and no background strength: both work on the stand-in, but have not been tried on a real taskbar.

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
- `src-tauri/src/monitors.rs`: brightness and contrast, one thread for each screen.
- `src-tauri/src/icons.rs`: tray glyph frames and chart icons, drawn in code.
- `src-tauri/src/controls.rs`: the one shape every new setting has.
- `ui/`: the window and popup. `app.js` holds the sidebar and most pages, `pc.js` the pages about the PC and Windows, `controls.js` draws any setting the core describes and holds those pages' commands, `popup.js` the tray menu, `shared.js` the charts and helpers. `ui/ace-controls-web` is the Ace Controls app kit (the site's own controls package, unmodified, plus `ace-app.css` and `ace-app.js`); buttons and form controls are native elements marked `data-ace`; `ui/vendor/fonts` are Bricolage Grotesque and Press Start 2P from the Kit sites.
- Settings: `%LOCALAPPDATA%\AceRig\settings.json`. Hooks are read from the existing `%LOCALAPPDATA%\AceWSL\config.json`.

## Artwork

- The mark (app icon and tray glyph) splices the Ace Pixel blackletter A with the acemedia.host block A in bands. `docs/make-logo.ps1` is the script that drew it; it reads the two source SVGs from a scratch folder, so adjust its paths before re-running. `node docs/make-icons.mjs` makes every app icon from it: the mark alone, with no tile behind it and a thin dark line around it. A `glyph.png` in `%LOCALAPPDATA%\AceRig` or beside the exe replaces the tray glyph.
- The "Ace Rig" wordmark in `ui/wordmark.js` is assembled from the Ace Pixel specimen artwork on font.acemedia.ninja ("Ace" from the brand mark; R, i and g cut from the specimens). Ace Pixel has no announced distribution licence, so settle that before a public release, and replace the wordmark with one set from the real font when it exists.
- The accent colour `#ff4fd8` is provisional.


Weather on the dock: Data from MET Norway (CC BY 4.0). Town list from GeoNames (CC BY 4.0), shortened, with rounded positions.