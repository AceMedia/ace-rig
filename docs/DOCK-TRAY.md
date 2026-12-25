# Tray icons on our own dock

How `rig/src-tauri/src/dock_tray.rs` gets other programs' notification area icons, and why it
does not stand in for Windows' tray. Looked at on 25 December 2026, Windows 11 build 26300, with
read-only questions to the real tray. Points marked "not tried" are not proven.

## The ways compared

| | 1. Our own Shell_TrayWnd window | 2. UI Automation | 3. What Windows saves | 4. The mix (chosen) |
|---|---|---|---|---|
| Icons | All that register or update after we start | Shown ones only | Every icon ever seen, running or not | All that Windows has saved, shown and hidden, plus shown strangers |
| Names | Live | Live, shown ones only | The first tooltip, often empty | Live when shown, else last known |
| Pictures | Live | None | A saved PNG | The saved PNG |
| Left click | Yes | Yes by its Invoke pattern (not tried) | No | Shown icons |
| Menu | Yes, with a place | Perhaps (not tried) | No | Windows' own tray, unless the trial switch is on |
| Double, middle, hover, scroll | Yes | No | No | Windows' own tray, or not possible |
| Balloons | Yes | No | No | No: Windows shows them itself |
| Danger to the owner's tray | Real | None found | None | None found |
| Cost here | Every tray message of every program goes through us | 29 to 36 ms a look | Small | See below |

### 1. Standing in

`Shell_NotifyIcon` sends a message to the window it finds by the class `Shell_TrayWnd`. A window
of ours with that class, kept above Explorer's, gets it instead and must pass it on.
[ManagedShell](https://github.com/cairoshell/ManagedShell) (Apache-2.0) and
[systray-util](https://docs.rs/crate/systray-util/0.2.0) (MIT, made for Zebar) work this way.
Neither was copied. The risks:

- **Icons from before we start.** They are only learnt by broadcasting `TaskbarCreated`, which
  tells every program that the taskbar is new and
  [its icons are gone](https://learn.microsoft.com/en-us/windows/win32/shell/taskbar). Programs
  that ignore it stay invisible to us, as
  [YASB's guide](https://github-wiki-see.page/m/thesleepingsage/yasb-wiki/wiki/(Widget)-Systray)
  warns. Others do their whole start-up work again.
- **Staying in front.** ManagedShell checks ten times a second that its window is still the one
  found first.
- **Losing messages.** If we hang, every program that touches its icon waits on us. If we crash
  between receiving and passing on, that change is lost to Explorer. ManagedShell broadcasts
  `TaskbarCreated` again when it closes, which a crash never does.
- **Elevated programs.** Windows filters messages from lower to higher programs, not the other
  way, so theirs reach us. Our clicks sent back to them can be blocked.
- **Programs that look for the taskbar.** They would find ours. So would our own hiding code:
  `taskbar.rs` takes every `Shell_TrayWnd` for a taskbar to hide, slide and restore, and the hook
  works in the process that owns it.

### 2. UI Automation

The taskbar lists each shown icon as a button with the id `NotifyItemIcon`, its name and place,
and an Invoke pattern. Hidden icons have no button until their list is open, which
[Microsoft's Raymond Chen confirms](https://devblogs.microsoft.com/oldnewthing/20250929-00/?p=111637);
he also says there is no supported object model for these icons and this is the best there is.
Whether the buttons can still be read while Ace Rig hides the bar is not tried: the owner's bar
was showing. The window of the hidden icons, itself hidden, gave no buttons.

### 3. What Windows saves

`HKCU\Control Panel\NotifyIconSettings` has a key for each icon: program, number or GUID, first
tooltip, a PNG (`IconSnapshot`) and whether it was moved out of the hidden list (`IsPromoted`).
Not documented. It keeps icons of programs long gone, so alone it says nothing about now.

### 4. The mix

[`Shell_NotifyIconGetRect`](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shell_notifyicongetrect)
is documented and says where an icon is, or fails if there is no such icon. For each saved icon
whose program is running we ask it about that program's windows. That finds hidden icons too:
Windows answers with the place of the arrow. Here it found WhatsApp, ChatGPT and Windows Security
in the hidden list. UI Automation then adds live names, and Invoke for clicks.

The first look asked 386 questions in 180 ms. After that only new windows and known icons are
asked about, every two seconds, and everything again every 30 seconds.

## The choice

The mix, reading only. No stand-in was built, not even behind a switch: the owner's tray is worth
more than a menu that opens in the right place. A test checks that the file has no code to
register a window class, broadcast, or add and remove icons. When Ace Rig quits or crashes there
is nothing to put back.

What it cannot do:

- Menus, double and middle clicks, and anything on a hidden icon: `act` answers
  `ShowWindowsTray` and the dock must bring out Windows' taskbar for the user to click there.
  For hidden icons `open_hidden` opens Windows' own list.
- Choose where a menu opens. Programs use the pointer or the icon's place on Windows' taskbar.
- Hover, scroll, balloons.
- Pictures that change, such as a meter: the saved one is shown.
- An icon Windows has not saved yet is listed without program or picture, as `unknown-1`. If it
  is hidden as well, it is not listed.
- A hidden icon added by a program that was already running takes up to 30 seconds to appear.
- If Ace Rig's own icons are not wanted on the dock, the dock leaves out those of its own path.

If Windows changes, each source fails alone. No answer from Explorer keeps the last list and
reports `NotAnswering`. No readable buttons keeps the icons and reports `NoNames`, and clicks ask
for Windows' tray. If the saved list goes, shown icons remain by name.

`Options::menus` asks for a menu through UI Automation's
[ShowContextMenu](https://learn.microsoft.com/en-us/windows/win32/api/uiautomationclient/nf-uiautomationclient-iuiautomationelement3-showcontextmenu).
Microsoft notes it may open the menu of the element's parent instead, here the taskbar's own, so
it is off until tried.

If more is wanted one day, a stand-in must be a separate process, off by default, that never
broadcasts, and passes each message on before looking at it.

## For the dock

`TraySource`: `icons`, `health`, `watch` (a full list first, then changes), `act(id, action, at)`
and `open_hidden`. `TrayReader::start(Options::default())` is the source; dropping it stops it.
Calls can take about a second: not on the drawing thread.

## Network, sound, battery, language, quick settings, notifications

| | State | Open |
|---|---|---|
| Network | `GetNetworkConnectivityHint`: none, local, sign-in, internet | `ms-settings:network-status` |
| Sound | `IAudioEndpointVolume`: percent, muted | `ms-settings:sound` |
| Battery | `GetSystemPowerStatus` | `ms-settings:powersleep` |
| Input language | `GetKeyboardLayout` of the window in front | Win+Space for the next one |
| Quick settings | | Win+A |
| Notifications and calendar | No count is published | Win+N |

The [pages](https://learn.microsoft.com/en-us/windows/apps/develop/launch/launch-settings) and
[shortcuts](https://support.microsoft.com/en-us/windows/keyboard-shortcuts-in-windows-dcc61a57-8ff0-cffe-9796-cb9706c75eec)
are published by Microsoft. `ms-actioncenter:`, `ms-controlcenter:` and `ms-availablenetworks:`
are registered on this PC, but no documentation was found, so they are not used. The shortcuts
are sent as key presses, and the panels open where Windows puts them. The network state does not
tell Wi-Fi from cable, nor its strength.

## Shortest live check

With the taskbar showing, then again with Ace Rig hiding it:

1. `cargo test --offline reads_the_real_tray -- --ignored --nocapture`: compare with the tray. It
   only reads.
2. From the dock, left click one shown icon.
3. With `Options::menus` on, right click it: its own menu, or the taskbar's?
4. Press the arrow (`open_hidden`), Win+A and Win+N.
