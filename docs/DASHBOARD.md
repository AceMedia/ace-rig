# Research: a dashboard for a spare screen

Researched 27 December 2026. Nothing here is built. "Not checked" marks what I did not confirm on a source or in the code.

The question was whether the Windows app "Xenon", a dashboard for an additional monitor, has functions worth bringing into Ace Rig. This PC has four screens, and the 1920 x 720 one is the likely place for it.

## 1. Which product

Two things carry the name:

- **Xenon** by Marcello Mastroeni (`marcimastro98/Xenon`, site xenon-app.com). A free dashboard of widgets, built for Corsair's Xeneon Edge touchscreen but made to run on any screen. This is the one I took: the name matches as it was said, it is a Windows app, and "a dashboard for an additional monitor" is how it describes itself.
- **Corsair Xeneon Edge** with the widgets in Corsair's own iCUE software. The Edge is a 14.5 inch, 2560 x 720, 60 Hz touchscreen that Windows sees as an ordinary monitor. iCUE's widgets are the dashboard Xenon set out to replace. I read about it as well, because it shows what such a screen is used for.

If the owner meant iCUE's own dashboard, the proposals below hold all the same: the two overlap almost wholly in what matters here.

## 2. Xenon

Version 5.5.0 came out on 25 December 2026. 158 stars, four open issues, several releases a month.

**How it is made.** A local Node.js server on `127.0.0.1:3030` serves the dashboard as a web page. A native shell (WebView2 on Windows) shows it full screen on a chosen display, with a tray icon. The same page opens in any browser, in an iCUE iFrame widget, or on a phone or tablet paired over the home network. "Complete setup" brings helpers along: Node.js, FFmpeg, LibreHardwareMonitor with the PawnIO kernel driver for processor and disk temperatures, PresentMon for frame rates, NirCmd and SoundVolumeView. It asks for administrator rights, adds a scheduled task, adds the user to the Performance Log Users group and, on touchscreen PCs, turns Windows' edge swipes off.

**What it shows.** The site says 50 widgets and a community catalogue. Those I could confirm:

| Group | Widgets |
|---|---|
| The PC | processor, graphics, memory, disks, network, ping, temperatures, fans, batteries, disk space, sensor history |
| Games | frame rate with 1 % and 0.1 % lows and frame times, read from Windows without touching the game; a one-line reason when frames drop; averages kept for each game |
| Media and sound | now playing from any app, Spotify, lyrics (paid), volume, a mixer for each app, microphone mute |
| Keys | "Deck": touch keys that open apps, files and sites, run scripts and macros, lock the PC, press media keys |
| Day to day | clock, calendar (Google, Outlook, .ics), weather, timers, tasks, notes, mirrored Windows notifications, news, stocks, football |
| Windows | app switcher, file search, a live browser tile, a "second screen" tile showing a virtual monitor |
| Other programs | Discord, OBS, Twitch, YouTube, Steam, Home Assistant, Streamer.bot, lighting of several makes, Claude Code and Codex sessions |
| Further off | an assistant with voice, instant replay and recording, remote control of the PC, pictures on pump screens, a store of themes and widgets |

**Layout.** Widgets are dragged about and resized in an edit mode, over several pages that are swiped. The same widgets arrange themselves anew for each shape of screen. Themes, presets and layouts that can be shared. "Ambient scenes" are its screen saver, and a game mode pauses effects while a game runs. The grid's exact rules were not checked: `FEATURES.md` and the widgets page were not read.

**Touch.** The native window has "game-safe touch": a tap on the dashboard does not take the keyboard from a running game. Inside iCUE, its README says, touch only moves the mouse pointer.

**Licence.** A custom non-commercial licence. Personal use and private changes are allowed; republishing or repackaging under another name is not, and the name is kept back. It is not an open source licence and does not sit with GPL-3.0. **So nothing of it can come into Ace Rig: no code, no artwork, no theme.** Only the ideas, which are general ones.

**What people say.** Little yet. AlternativeTo has one like and no reviews. The open issues are faults in the game performance widget, a swipe direction on Linux, a wish for AIDA64 as a source, and a wish for a lighter Windows install with optional parts. Its own README spends much room on antivirus false alarms, Smart App Control, port 3030 being taken and Node.js not being found. I read that as the cost of many helpers and a local server.

## 3. iCUE's widgets, for comparison

- **Widgets:** sensor list, two sensors, sensor chart, frame rate, Windows notifications, media, volume for each source, clock, calendar, weather (ten days, sunrise, wind), stopwatch, app launcher, image, video and slideshow, web page and iFrame, YouTube, Twitch chat, a Stream Deck grid of 4 x 8 keys over ten pages. Custom widgets are HTML in a folder with a manifest.
- **Layout:** pages, swiped or chosen by dots; widgets in set sizes, dragged into place. A small launcher holds three apps, a medium one nine.
- **The screen itself:** Windows treats it as a monitor, and touch is bound to it in Windows' "Set up touchscreen", so a touch lands there and not on the main screen. Without iCUE it is still a monitor; only the widgets need iCUE.
- **Liked:** Overclock3D called iCUE the best screen software it had used. PC Gamer found it decent as long as the parts to be watched are known to iCUE.
- **Complaints:** igor'sLAB found the widget settings oddly arranged, some sensor values not always there, and touches that sometimes caused focus trouble in Windows 11. Readers found the price high and iCUE heavy. Widgets run only on Corsair's own devices.

The PC Gamer page gave me only its menu, so its points above come from a search summary and are not checked against the text.

## 4. What Ace Rig has already

| A dashboard wants | Ace Rig today |
|---|---|
| Live processor, memory, graphics, disk, network | Ready. The `snapshot` event, once a second, and the charts in `ui/shared.js`, which already serve three pages and the tray menu |
| Graphics temperature, fan, power | AMD only, through ADLX, on the Graphics page. Not in `snapshot`; `gpu::sample()` is written for the one-second loop and has no caller. This PC's card is AMD |
| Processor temperature, fans | None. The plan says no kernel driver |
| Frame rate | None. The overlay in phase W4 would need the same source |
| Clock | A dock piece. In a page it is a few lines |
| Now playing | A dock piece, from Windows' media session: title, artist, back, play, next. No picture, no position. Not reachable from a page |
| Volume | Dock piece and tray. Mute is a command; setting a level is not |
| Brightness, power mode, gaming mode | Ready as commands, for the main window and tray menu only |
| Weather | A dock piece, MET Norway, with consent and careful asking. Not reachable from a page |
| App keys | The dock's pins and its way of starting them. No command |
| A window on a chosen screen | None. Three WebView windows exist (`main`, `popup`, `wallpaper`), none full screen. The dock picks "main, others, all", never a named screen |
| A list of screens with names and places | Halves of it. `monitors.rs` has names and lasting ids but no rectangles; `dock/shell.rs` has rectangles but no names |
| Touch | Nothing is laid out for fingers. The dock handles no touch input of its own |
| Pages, edit mode, themes | The dock has a model of strips, groups and pieces with looks; the pages have none |

Two things that look like a start and are not:

- **The live wallpaper** is one window behind the desktop icons, on the main screen only. It takes no input and the core refuses commands from it. It is the wrong base for something to be touched. Its scenes (`backdrop.js`) would do as a background.
- **The dock** draws natively and cheaply, but a strip is a line of small pieces on an edge. A full screen of charts and keys would mean writing a second layout and paint system in it.

So the dashboard is best a fourth WebView window. The cost is known from `docs/DOCK.md`: a page process of 35 to 89 MB. That is fair for something the owner chooses to keep on a screen, and it stays off unless turned on.

## 5. What to bring in, in order

Sizes: small is a day or less, medium a few days, large a week or more.

| # | Piece | What it is | Builds on | What Windows makes hard | Size |
|---|---|---|---|---|---|
| 1 | **The board** | A borderless window that fills one chosen screen, off by default. First content: clock and date, the five charts, power mode, gaming mode, brightness and mute | `snapshot`, `shared.js`, `quick`, `modes`, `monitors`; the screen rectangles in `dock/shell.rs` joined to the names in `monitors.rs` | See below | Medium |
| 2 | **Graphics readings in the feed** | Temperature, fan and power of the card on the board and the Overview | `gpu::sample()` into `Snapshot` | Only AMD gives them without a driver. Others show "not available", as the Graphics page does | Small |
| 3 | **Now playing, volume and weather on the board** | The dock's facts sent to the page as one small event; a volume slider | `dock/pc.rs` (`Pc::look`), `dock/weather.rs`, `dock_tray::system_state` | Album art means reading the session's thumbnail stream and passing it as a data picture. The weather's town list is shared with the dock and must be merged, and the credit shown | Small to medium |
| 4 | **Keys** | Large touch keys: the dock's pins, a folder, lock, sleep, media keys, a mode, a page of Ace Rig | `Pin`, `shell::start`, the pieces' own actions | The page must only name a pin by its id, never a path or command, so a fault in the page cannot run anything. Starting apps from an elevated Ace Rig goes through Explorer, as in the dock | Small to medium |
| 5 | **Pages and an edit mode** | Several pages, swiped; tiles in set sizes on a grid; a layout for each screen shape | New work in the page; the dock's limits and sharing rules as a model | Little from Windows. Much of the work is the editing itself, by touch and by keyboard | Medium to large |
| 6 | **Mixer** | A level for each app that makes sound | New: Windows' audio sessions, which are public | Sessions come and go, and some apps hold several | Medium |
| 7 | **Rest and dimming** | After a while with no touch: a quiet scene, or the screen dimmed; nothing drawn while a full-screen app has that screen | `backdrop.js`, `monitors` brightness, the dock's full-screen rule | DDC/CI is slow and not every screen obeys it | Small |
| 8 | **Frame rate** | Frames a second, lows and frame times of the game in front, without touching the game | New: Windows' own event tracing, as PresentMon reads it. Shared with the overlay of phase W4 | Needs administrator rights or membership of Performance Log Users. It hooks nothing, so anti-cheat should not mind; not checked for each one | Large |
| 9 | **Notifications** | Windows' notifications listed on the board | New | The listener for other apps' notifications wants a packaged app, as far as I know. That would fit the Store build and not the plain installer. Not checked | Medium, after a check |

Not proposed: the assistant, the store, phone pairing, replay and recording, lighting, the virtual second monitor (it needs a display driver), Discord, OBS and the like. They are products of their own, or need drivers or accounts the plan rules out. Processor temperature stays out for as long as the no-driver rule stands.

### What Windows makes hard for the board itself

- **Focus.** A touch or click on a normal window takes the keyboard from the game. The window needs the no-activate style, as the dock's windows and the wallpaper have, and a way to take the keyboard only when asked.
- **Touch on a second screen** acts as the mouse unless the screen is bound in Windows' "Set up touchscreen". That is the user's one-time step, and the page should say so. Ace Rig cannot do it for them. The 1920 x 720 screen here may not be a touchscreen at all (not checked), so everything must also work by mouse.
- **Which screen.** Windows' numbers change. The choice has to be saved by the monitor's lasting id, and the board must hide when that screen goes and come back with it, never land on the main screen instead.
- **Other windows** can still be dragged onto that screen and lie over the board, or under it if it stays on top. A choice: on top, or below like a desktop. I would start below and not on top, so nothing is ever trapped behind it.
- **A full-screen app on that screen** has it to itself, by the dock's rule.
- **Scaling** differs for each screen, and 720 pixels of height is little. Tiles need a layout made for a wide, low screen, not the Overview squeezed.
- **Cost.** The page should draw once a second and no more, and stop while its screen is off or covered.

### The first piece

**The board (1), with the graphics readings (2) in the same change.** It is the smallest thing that is useful by itself on the 1920 x 720 screen, it uses data and charts that are already there, and every later piece needs its window and its screen choice. It also settles the two real unknowns early, on a real screen: focus, and how touch behaves.

It is medium, not small, so I have not started it. Piece 2 alone is small and would improve the Overview too.

## 6. Found on the way

Not fixed here, and not checked by running anything:

- `ui/wallpaper.js` and `ui/app.js` appear to divide `host_cpu` by 100 for the scene's load, though it already runs from 0 to 1. If so, the live wallpaper barely reacts to load.
- The wallpaper window is placed at 0,0 of the desktop window with the main screen's size. With a screen to the left of or above the main one, that corner may not be the main screen's.

## Sources

- Xenon: <https://github.com/marcimastro98/Xenon> (README, licence, releases, issues), <https://xenon-app.com/>, <https://alternativeto.net/software/xenon-dashboard/about/>. `marcimastro98.github.io/Xenon` only redirects to the site.
- Corsair: <https://www.corsair.com/eu/en/explorer/diy-builder/accessories/xeneon-edge-widgets-explained/>, <https://www.corsair.com/ww/en/explorer/gamer/monitors/what-can-i-use-the-xeneon-edge-for/>.
- Reviews: <https://www.igorslab.de/corsair-xeneon-edge-im-test-der-unterschied-zwischen-benoetigen-brauchen-und-haben-wollen-ist-kleiner-als-man-denkt/4/> (German, my paraphrase), <https://overclock3d.net/reviews/gpu_displays/corsair-xeneon-edge-review/3/> and <https://www.pcgamer.com/hardware/gaming-monitors/corsair-xeneon-edge-review> (both from search summaries only; the PC Gamer page gave no article text to an automated fetch).

No code, artwork or wording was taken from any of them.
