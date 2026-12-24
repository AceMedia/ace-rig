# Research: Ace WSL to Ace Rig

Researched 24 December 2026. "Unverified" marks claims not confirmed on a primary source in this pass.

## 1. Starting point

`AceWSL.ps1` v0.1.0: one PowerShell + WinForms file, about 350 lines. Tray icon (green/grey), control panel with memory and CPU sliders writing `[wsl2] memory=` / `processors=` to `%USERPROFILE%\.wslconfig`, three presets, Start / Shut down, a game watch that polls process names every 4 seconds, and `hooks.stopBeforeShutdown` / `hooks.afterRestore`. Settings in `%LOCALAPPDATA%\AceWSL\config.json`. No distro awareness, no live per-distro usage, no install or update path.

## 2. Ace Media Kit visual style

Source: <https://kit.acemedia.ninja> and its generated `site.css` plus the shared plugin-site stylesheet.

- **Colour, dark (default):** background `#1a1b1e`, raised `#222327`, ink `#eeeef0`, muted `#a9aab2`, hairlines at ink 11% alpha, neutral accent `#dcdde6`, "hot" amber `#ffc23d`.
- **Colour, light:** background `#f1f1f3`, raised `#e6e6ea`, ink `#232429`, muted `#5d5f68`, accent `#3b3d47`, hot `#c98700`. Follows `prefers-color-scheme` with a manual toggle.
- **One accent per product**, never borrowed: arc `#f39510`, crawl `#b2e33a`, gate `#3fd0e8`, lens `#a98bff`, ledger `#2fd3bd`, grove `#f0c93a`, slot `#ff7a5c`, bouncer `#ff5470`, morph `#d58bf0`, nod `#93a2ff`, bounce `#4da3ff`, events `#4fdc7a`. Ace Rig needs its own.
- **Type:** Bricolage Grotesque for display and body, Press Start 2P for pixel labels and marks, system monospace for code.
- **Components:** chunky keycap buttons (face, highlight, shadow and "lip" layers with a near-black outline), square or 6 px corners, pixel glyph marks, "Live" / "Preview" status labels, charcoal cards.
- **Tone:** plain, first person, specific; says what is tested and what is not.

## 3. Ace OS, as found

Sources: <https://os.acemedia.ninja>, its feature pages, and public releases of `AceMedia/ace-os`. The local folder `C:\Users\Shane\aiov2_ctl` is empty; `Ace-Kit-Campaign` holds social launch plans for the WordPress tools only; `ace-blast` is an unrelated Godot game. None of the three describes Ace OS.

- Ace OS is a Linux desktop project (Debian console base is mentioned for the command-line flavour). Flavours: **Ace Full** (complete desktop), **Ace Lite** (launcher), **Command line**, plus Recovery and Diagnostics boot entries.
- **Ace Mini** is a 45 MiB x64 UEFI network installer image that fetches the live filesystem over Wi-Fi or Ethernet and checks its SHA-256.
- Latest public release `network-installer-preview-4` (4 Dec 2026, pre-release): `Ace-Network-Installer.img` 45 MB, `Ace-installer-preview.iso` 1.83 GB, `filesystem.squashfs` 1.65 GB, each with `.sha256`, plus `SHA256SUMS`.
- **Targets:** x86-64 UEFI only today (generic PC, Intel Surface, Steam Deck profile). Raspberry Pi, CM4 uConsole, Intel Mac and Apple silicon are planned; the site says no native Pi or uConsole image is supplied yet.
- **Ace Boot Studio already exists** (`boot-studio-preview-3`, 4 Dec 2026): Windows x64 exe, Linux x64 tarball, macOS arm64 and x86_64 zips, about 15 MB each, Python with Tk, unsigned. Five screens: Hardware, Flavour, Image sources, Destination, Create and verify. It composes and verifies an image, then **hands the physical write to Raspberry Pi Imager**.
- Repo licences today: `AceMedia/ace-os` has **no licence file**; `AceMedia/iga-browser` is **MIT**.

Consequence: the "disk writer" is the missing last step of Boot Studio, not a new product.

## 4. WSL tools

| Tool | Does well | Missing | Licence |
|---|---|---|---|
| Microsoft WSL Settings (ships with WSL) | Near-complete `.wslconfig` GUI, official | No `wsl.conf`, no distro management, no live usage, no tray, no automation | MIT (WSL) |
| Dev Home WSL extension | Listed and controlled distros | Unsupported since May 2025, repo archived | n/a |
| WSL Manager (bostrot) | Distro install/clone/move/backup, compact VHD, live CPU/memory, settings GUIs, remote WSL | No tray or port forwarding found (unverified absence); paid Pro tier | GPL-3.0, Flutter |
| WSL Dashboard (owu) | Tray, port forwarding with firewall rules, scheduler, usbipd, keep-alive | `.wslconfig` editing and live usage not mentioned | GPL-3.0, Rust + Slint |
| WSL UI (Octasoft) | Tray, both config editors, usage dashboard | No port forwarding or snapshots mentioned | GPL-3.0, Tauri |
| usbipd-win | USB passthrough to WSL 2 | CLI only; bind needs admin | GPL-3.0 |
| wsl-vpnkit, WSLHostPatcher | VPN connectivity; listen on all interfaces | Niche | MIT |

Sources: <https://learn.microsoft.com/en-us/windows/wsl/wsl-config>, <https://github.com/microsoft/WSL/tree/master/src/windows/wslsettings/Views/Settings>, <https://learn.microsoft.com/en-us/previous-versions/windows/dev-home/>, <https://github.com/bostrot/wsl2-distro-manager>, <https://github.com/owu/wsl-dashboard>, <https://github.com/octasoft-ltd/wsl-ui>, <https://github.com/dorssel/usbipd-win>, <https://github.com/sakai135/wsl-vpnkit>, <https://github.com/CzBiX/WSLHostPatcher>.

Facts the build depends on:

- **Config keys** (<https://learn.microsoft.com/en-us/windows/wsl/wsl-config>): `[wsl2]` memory, processors, swap, swapFile, networkingMode (none/nat/mirrored/consomme), firewall, dnsTunneling, dnsProxy, autoProxy, localhostForwarding, guiApplications, nestedVirtualization, vmIdleTimeout, defaultVhdSize, kernel, kernelCommandLine, safeMode, debugConsole and others; `[general]` instanceIdleTimeout, distributionInstallPath; `[experimental]` autoMemoryReclaim, sparseVhd, hostAddressLoopback, ignoredPorts and others. Per distro `/etc/wsl.conf`: `[boot]`, `[automount]`, `[network]`, `[interop]`, `[user]`, `[gpu]`, `[time]`.
- `.wslconfig` changes need `wsl --shutdown`; `wsl.conf` changes need that distro stopped.
- **`wsl.exe`** covers list, install (`--from-file`), export/import (`tar`, `tar.gz`, `tar.xz`, `vhd`), import-in-place, `--manage` (move, resize, set-sparse, set-default-user, compact), terminate, shutdown, unregister, mount, update (<https://learn.microsoft.com/en-us/windows/wsl/basic-commands>, <https://learn.microsoft.com/en-us/windows/wsl/disk-space>). No JSON output (unverified); distro paths are read from `HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss`.
- WSL is MIT since May 2025 (<https://github.com/microsoft/WSL>). WSL 3.0 adds `wslc.exe` containers, which `.wslconfig` does not govern (<https://github.com/microsoft/WSL/releases>).
- **LAN port forwarding** (<https://learn.microsoft.com/en-us/windows/wsl/networking>): NAT mode uses `netsh interface portproxy` and goes stale when the VM address changes; mirrored mode needs Hyper-V firewall rules. Both need admin (the netsh elevation is standard but not stated on that page).

**Gaps no existing tool fills:** tray-first live control with a safe restart flow; pending-versus-applied config state; profiles that switch on process, power or schedule; self-healing, mode-aware port forwards; scheduled versioned snapshots with rollback; one validated editor for the newer keys plus `wsl.conf`. Every serious competitor is GPL-3.0.

## 5. VM and container controllers

| Back-end | Platforms | Control surface | Licence | Limits change live? |
|---|---|---|---|---|
| Docker / Podman socket | all | Docker-compatible REST API (<https://docs.docker.com/reference/api/engine/>) | Docker Desktop is paid above 250 staff or $10M revenue; Podman Apache-2.0 | Yes |
| Lima / Colima | macOS, Linux, Windows (hcs driver from v2.3) | `limactl list --format json` (<https://lima-vm.io/docs/reference/limactl_list/>) | Apache-2.0 / MIT | Restart (unverified for Lima) |
| libvirt / QEMU | Linux | `virsh`, libvirt API | LGPL-2.1+ | Yes, within the configured maximum |
| Distrobox | Linux | Its boxes are Podman/Docker containers | GPL-3.0 | As containers |
| Multipass | all | `multipass list --format json` | GPL-3.0 | Stopped only |
| Incus | Linux | REST over socket | Apache-2.0 | Yes, with caveats |
| Apple `container` | macOS 26, Apple silicon | `container list --format json` | Apache-2.0 (unverified) | No |
| Hyper-V | Windows Pro and up | PowerShell, needs elevation | Proprietary | Memory yes |
| UTM, OrbStack | macOS | `utmctl` / `orb` | UTM open, OrbStack proprietary | Unverified |

Sources: <https://github.com/abiosoft/colima>, <https://github.com/libvirt/libvirt>, <https://gitlab.com/89luca89/distrobox>, <https://documentation.ubuntu.com/multipass/latest/reference/release-notes/1.16.0>, <https://github.com/lxc/incus>, <https://github.com/apple/container>, <https://learn.microsoft.com/virtualization/hyper-v-on-windows/quick-start/enable-hyper-v>, <https://docs.orbstack.dev/licensing>, <https://docs.getutm.app/advanced/remote-control/>.

**No app found unifies WSL, VMs and containers across Windows, macOS and Linux.** Podman Desktop and Rancher Desktop are cross-platform but containers only; the WSL managers are Windows only. Hyper-V is not worth an adapter: this PC runs Windows 11 Home, which cannot install it.

## 6. Disk imagers

| Tool | Does well | Reuse | Licence |
|---|---|---|---|
| Raspberry Pi Imager | Custom OS lists via `--repo` JSON, `--cli`, verify on by default, first-boot customisation | Ship an Ace OS list and launch the stock app; a fork must drop the name and logos | Apache-2.0, Qt/C++ |
| balenaEtcher | Simple flow, hides system drives via `drivelist` | Only sensible inside Electron | Apache-2.0 |
| Popsicle | Parallel multi-drive writes | Best Rust reference, Linux only | MIT |
| Caligula | Hash check, hides non-removable disks | Reference only | GPL-3.0 |
| USBImager | Tiny, cross-platform | Reference | MIT |
| Rufus, Ventoy | Windows boot media; multi-ISO boot | Not embeddable; Ventoy has an open binary-blob issue | GPL-3.0 |

Sources: <https://www.raspberrypi.com/news/how-to-add-your-own-images-to-imager/>, <https://www.raspberrypi.com/trademark-rules/>, <https://github.com/balena-io/etcher>, <https://github.com/pop-os/popsicle>, <https://github.com/ifd3f/caligula>, <https://gitlab.com/bztsrc/usbimager>, <https://github.com/ventoy/Ventoy/issues/2795>.

Writing mechanics: Windows opens `\\.\PhysicalDriveN` as admin after `FSCTL_LOCK_VOLUME` and `FSCTL_DISMOUNT_VOLUME` on every volume of that disk (<https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_lock_volume>); macOS uses `diskutil unmountDisk` then `/dev/rdiskN` through `authopen`; Linux uses `pkexec`. Drive listing with system/removable flags: `drivelist` (Node) or `bb-drivelist` (Rust, <https://docs.rs/bb-drivelist>).

Safety practice shared by these tools: hide system, internal and virtual drives by default; show model, size, bus and mount points; warn on unusually large targets; explicit confirmation; check the image SHA-256 before writing; read back and compare after writing.

## 7. App stack, signing and distribution

| Stack | For | Against |
|---|---|---|
| PowerShell + WinForms | No rewrite, no install | Windows only, hard to style, no update path |
| **Tauri 2** (chosen) | Web UI takes the Kit styling directly, small installer, Rust core suits CLIs and raw disk work, bundles for Store, DMG, deb, AppImage | Rewrite; Linux tray is menu-only (no click events, <https://v2.tauri.app/learn/system-tray/>); GNOME needs the AppIndicator extension |
| Electron | Most mature tray and updater | 100 MB+ installers |
| .NET + Avalonia | Native tray on three platforms | Kit styling redrawn in XAML |
| Flutter, Wails | Possible | Tray plugins in flux |

Size and memory comparisons come from self-published benchmarks and are directional only (<https://dev.to/gethopp/tauri-vs-electron-performance-bundle-size-and-the-real-trade-offs-1el4>).

Signing and channels:

- **SignPath Foundation:** free code signing for projects under an OSI licence with no proprietary parts; the publisher shows as "SignPath Foundation"; needs a public repo, a code-signing policy page, MFA and manual release approval (<https://signpath.org/terms>). MIT and GPL both qualify, so `iga-browser` already meets the licence test and `ace-os` needs a licence added.
- **Azure Artifact Signing** (was Trusted Signing): about $9.99/month; individuals only in the USA and Canada, organisations in the UK are eligible (<https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart>). Publisher shows as the organisation.
- **Microsoft Store:** individual registration free since September 2025, Win32 apps accepted, Store installs show no SmartScreen prompt (<https://blogs.windows.com/windowsdeveloper/2025/09/10/free-developer-registration-for-individual-developers-on-microsoft-store/>).
- **Apple Developer Program:** $99/year for Developer ID and notarisation; needed before macOS downloads open without a Gatekeeper warning (<https://developer.apple.com/support/compare-memberships>).
- A signature removes the "unknown publisher" label. Whether SmartScreen's download warning disappears at once depends on the reputation of the certificate and file; not verified for either service in this pass.
