# Ace Rig's own dock and top bar

State: the core compiles and its tests pass, with the real windows on private desktops and stand-ins for the taskbar, the tray and the apps. **It has never run on a real desktop or inside Ace Rig.** What is proved and what is not is listed at the end.

Off by default. While it is off, Windows' taskbar and Ace Rig's hiding of it work as before.

## The model

- A **strip** lies on one screen edge, on the main screen, the others or all. There may be several.
- A **group** is a part of a strip with a background of its own, at the start, middle or end. It shows and hides by itself.
- A **piece** is what is in a group: apps, clock, tray icons, Start, a space, a divider. More kinds come in later stages.

"Side split" is one strip on the right edge with two groups. Touch the middle of the edge and the apps come; touch the bottom and the tray and clock come.

Saved in `settings.json` under `dock`; `rig/src-tauri/src/dock/model.rs` is the reference.

| What | Limits | Default |
|---|---|---|
| strips, groups in a strip, pieces in a group, pins | 12, 12, 40, 200 | the side split |
| `thickness`, `margin`, `ends`, `split` | 20-200, 0-80, 0-400, 0-400 px | 64, 8, 8, 12 |
| `icon`, `grow`, `reach` | 12 to the thickness, 100-250 %, 1-6 icons (saved times ten) | 44, 100, 2.5 |
| `show` | `hide`, `cover`, `always`; a group may differ from its strip | `hide` |
| `reserve` | windows maximise beside it; only with `always` | off |
| `radius`, `border`, `shadow`, `glow` | 0-200, 0-12, 0-60, 0-60 px | 0 |
| colours | as the shared picker writes them, or `accent` or `wallpaper` | clear |

Sizes are pixels at 100% scaling. Unreadable entries fall back on their own and do not lose the rest. A background at 0% opacity means no border, shadow or glow; `Skin::seen` is the one place for that rule. The wait, stay and slide times are the taskbar's own saved ones.

A background is drawn in this order: glass, colour or gradient, picture, grain, and then the border or the cassette's frame. With the cassette look the border and the corner radius do not count. A picture is any kind Windows has a preview for; it is taken at 2048 pixels at most, fills the shape and is cut to it. Its colours do not change the colour of text on it, which follows the background. `wallpaper` is the strongest hue in Windows' own wallpaper, looked for every 5 seconds while a look uses it; Ace Rig's live wallpaper is not seen by it.

A shared layout never holds pins, commands or paths. Pictures may only come from a local drive: a network path would make Windows sign in to someone else's computer.

## How it is drawn

Native windows from Rust, drawn with Windows' own compositor (Windows.UI.Composition, with Direct2D for pictures and text). Not WebView windows.

| | Native, compositor | WebView window |
|---|---|---|
| Resting cost | no drawing at rest; the pointer is looked at every 25 ms, as for the hidden taskbar | a page process for each window. Measured on this PC: 35 to 89 MB each, beside a shared graphics process of 209 MB. Ace Rig's own process is 19 MB |
| Growth | the compositor scales pictures it already has | layout and paint in the page |
| Blur | host backdrop, cut to any rounded shape | only the window's own corners, 8 px at most |
| Clicks beside the dock | go to what is below | the window's whole rectangle takes them |
| Accessibility | has to be written (stage 3) | comes with the page |
| Effort | more | less |

Measured on this PC (Radeon RX 7800 XT, 2560 x 1440 at 165 Hz), one strip with two groups, one minute each, in an unoptimised test build on a private desktop:

| | One processor core | Memory in use, beyond the process without it |
|---|---|---|
| Hidden | 0.5 % | 45 MB |
| Standing, nobody near | 0.7 % | 50 MB |
| Pointer going quickly up and down it | 13 % | 50 MB |
| After it was turned off | | 26 MB stays |

- Private memory of the whole test process: 34 to 41 MB, against 2 MB before. Most of it is the graphics driver's; with Windows' software drawing it was 10 to 14 MB.
- The drawing thread went round 142 times a second under a fast pointer. That counts its own rounds, not frames seen on the screen. Slower movement draws less often and costs less.
- Not measured: a release build, the cost to Windows' compositor (dwm), and the delay from pointer to picture.

### Windows and threads

Each strip has one window that is only drawn on and lets the pointer through. Each group in view has one that is nearly invisible and takes the pointer. Neither takes the keyboard. With nothing in view, both are hidden, so nothing lies over a game. A full-screen app on a screen removes the dock from it within about 0.1 seconds, also one that goes full screen where it stands. The rules for that are the hidden taskbar's own.

- `host.rs`, drawing thread: windows, input, frames. It never waits for another program.
- `host.rs`, worker: lists apps, reads icons, carries out clicks.
- `host.rs`, tray thread: talks to the tray source, whose answers may take a second.
- `host.rs`, one short thread for each app that is started, as that may wait for a network drive.
- `running.rs`, the keeper: watches the dock and has the emergency shortcut. It takes no lock that is held for long and asks no window anything. While the dock is off it sleeps.

Pure and tested without a screen: `model`, `layout`, `show`, `room`, `visit`, `apps`, `pieces`, `scene`, `pixels`, `live`, and the arranging in `preview`. Windows itself is in `shell`, `paint`, `host` and part of `preview`.

## Windows' own taskbar

It is tucked away by the code that already hides it, with the same guard process. If the guard cannot start, the taskbar stays.

It is away only while the dock has something to click on a screen that is there. So it comes back when the last group is removed, a screen is unplugged, or the pieces are empty or unknown. A hidden group counts, as a touch brings it.

### Ways back

- **Ctrl+Alt+Shift+D** turns the dock off and shows the taskbar. It stays so until the dock is turned on again. It needs neither the taskbar nor a window, and is there only while the dock is on. Three others can be chosen on the page. If another program has it, the page and both questions say so, and a dock that starts in the background gives one notice.
- **With the user's own hiding on**, "the taskbar is back" means here and below that it comes out when its edge is touched, as without a dock.
- **The first time**, turning the dock on names the shortcut and asks. Then "Keep this dock?" counts 20 seconds; without a yes the dock goes. If Ace Rig ends before the answer, the dock is off at the next start. After one yes neither is asked again.
- **A hang.** The keeper looks once a second. The drawing thread may be silent for 5 seconds and the worker for 15; two such looks in a row count, so waking from sleep does not. The taskbar comes back, and what the dock leaves on the screen is hidden and lets clicks through. No new dock starts while a thread of the old one still runs.
- **Falls.** After a fall it is tried again two seconds later. The third turns it off. Ten good minutes clear the count.
- **A crash of Ace Rig.** `dock-trying` in the data folder is written before a start and removed after 60 seconds, or when the dock is turned off. If it is there at the next start, the dock stays off and the page says why. Signing out, restarting or shutting Windows down removes it too. Losing power within that minute looks like a crash.
- **A lost graphics device** is looked for once a second, and everything is drawn anew.

Notifications that Ace Rig places keep clear of dock groups in view, as of the taskbar.

If Ace Rig runs as administrator, apps are started through Explorer without those rights, or not at all.

While tucked away it does not come out at a touch of its edge. It comes for Win+T and Win+B, for a visit to the tray, and with Start if the user wants that. Its size and look from inside Explorer are set aside, as with hiding. The dock never loads the part inside Explorer; it only changes one that is at work, so a dock at sign-in does not disturb a busy Explorer. If this Explorer has already had a size from Ace Rig, the taskbar cannot be hidden until the next sign-in, and the page says so. The dock works all the same until then. It does not move out of the taskbar's way: on the same edge a group lies over the taskbar while it shows, and the rest of the taskbar can be used. With groups that always show, that part of the taskbar stays covered.

**Room for windows.** An app bar is not used. Explorer would count its own tucked-away taskbar in and give it its strip back. The taskbar code already keeps the work area, so the dock's room is added there. What is taken is written to `dock-room.json` first, so the guard can give it back after a crash.

**Visits to the tray.** The tray source cannot open every menu itself. When it answers `ShowWindowsTray`:

1. Windows' taskbar comes out at once, on its own edge, over the windows. No window moves and no strip is taken.
2. A dock group in the same place slides away.
3. The pointer is put on the icon if it is more than 60 px away. It is left alone if the user has moved it or holds a button. The user then clicks there.
4. It stays while the pointer is on it or a menu or flyout is open, then goes after 0.7 seconds. If nothing is done it goes after 4 seconds.

The source is anything that implements `dock_tray::TraySource`, chosen in one place, `source` in `dock/running.rs`.

## Stages

1. **Core** (this work): model, layout, hiding, windows, apps, clock, Start, tray icons with the handover, previews, the page.
2. **Prove it**: done on private desktops. The live check below remains.
3. **Reach**: keyboard use and screen readers, dropping files on apps, a shortcut that shows all, moving pieces by dragging, app labels.
4. **Pieces**: search, overview, system controls, stats, now playing, weather, folders, Recycle Bin, desktops.
5. **Looks**: grain, pictures, cassette look and colours from the wallpaper are written, **not compiled or tested yet**. Left: light edge, light and dark by time.
6. **Icons**: own icons for pinned apps are written, not compiled yet. Left: packs, tint, labels, bounce, badges and progress.
7. **Rules**: layouts that switch by app, time or screen; a layout of its own for each screen.

Seams for that work: a new piece is a field in `pieces::Facts`, an arm in `pieces::put` and a `Target` in `host`. A new look is a field of `scene::Plate` and a layer in `Painter::plate`. A colour word is looked up in `Desk::build`; `wallpaper` shows a plain grey until its colour is known.

## What Windows makes hard, or does not allow

- Other apps' jump lists: there is no public way to read them. The menu has the app's windows, open another, keep or unpin, and close.
- Badges and progress are given to Explorer only. Some can be read from outside, not all.
- Windows of programs run as administrator may refuse to be minimised or closed.
- Blur turns into a plain colour when "Transparency effects" is off or on battery saver.
- Over a game in exclusive full screen nothing can be drawn, and the dock does not try.
- Windows' taskbar comes out only on its own edge, for a tray visit too.

## Proved on private desktops

With a pointer the tests move themselves, as a private desktop has none:

- Nothing lies over anything while hidden. Each group comes at its own part of the edge. Its touch window takes the pointer; the shadow beside it does not.
- A group can give way to a window while the other stays. A full-screen app has the screen to itself.
- Growth, previews, a press on a preview, a click on an app, and a click passed to the tray source.
- The strip is drawn in its click-through window: background, border, glow, icons and clock, read back with PrintWindow.
- `Host` reports a hang after 5 seconds and a fault at once, and its windows go. While it still hangs, its windows let clicks through.
- A dock with nothing to click says so, and says when there is something again.
- A worker that is stuck is noticed after 15 seconds; an app that starts slowly holds nothing up.
- A lost graphics device is replaced while nobody touches the dock. The loss is pretended.
- A window that goes full screen where it stands has the screen within 0.6 seconds, with the worker held up.

For these, and for the room and the notifications, the test was also run without the fix and failed.

- The taskbar code tucks a stand-in taskbar away and gives it back with the windows' room, also from the note alone, as after a crash.

## Not proved yet

1. **The blur.** The host backdrop is accepted, but the picture read back shows only the colour over it. Whether it blurs what is below can only be seen on a real desktop. If it fails, the blur gets a window of its own.
2. The whole way back in the running app: the keeper, the shortcut, the 20 seconds, the note at the start, and the guard after Ace Rig is ended. Their rules are tested, not the chain in `running.rs`.
   Starting apps through Explorer when Ace Rig is administrator has never run.
3. Start, search, quick settings, notifications, Win+number and Alt+Tab while the real taskbar is tucked away.
4. That Windows still tells where a tray icon is while its taskbar is hidden.
5. That the dock stays above a real taskbar which cannot be hidden yet; Explorer may raise its own.
6. That the preview pictures show the windows. Their place and their clicks are tested, not what is in them.
7. Several screens, and screens with different scaling.

One failure is unexplained: `quitting_midway_leaves_a_taskbar_in_its_place` failed once, when three test programs ran side by side, because the part inside Explorer was refused as "another build". The file times say the library had not changed. Each test program now has its own copy, which rules out a swap but does not prove that was the cause.

### Shortest live check

Only with the owner's yes, as it is his desktop. Save open work first. With his own hiding on, "the taskbar is back" means that it comes out when its edge is touched. Start with the page: if it says that another program has the shortcut, choose another there and use that one below.

1. Turn the dock on. The question must name Ctrl+Alt+Shift+D. Press "Turn it on", then leave "Keep this dock?" alone: after 20 seconds the dock is gone and the taskbar is back.
2. Turn it on again and, before answering, press Ctrl+Alt+Shift+D. The taskbar is back at once and the page says why.
3. Turn it on and press "Keep it".
4. Press Win, Win+1, Win+T, Alt+Tab, Win+A and Win+N. Right-click a tray icon. Start a full-screen video.
5. Remove all pieces of every group: the taskbar comes back. Choose the layout again: it goes.
6. Click into another app and press Ctrl+Alt+Shift+D there. Then turn the dock on once more; no question comes this time.
7. After more than a minute, end Ace Rig in Task Manager with End task, not End process tree, which would end the guard too. The taskbar has to be back within a few seconds.
8. Start Ace Rig: the dock comes. End it within a minute, again with End task, and start it again: the dock is off and the page says why.
9. Only if a restart suits him: with the dock on, restart Windows within a minute of its start. The dock has to be there after signing in.

If anything goes wrong: Ctrl+Alt+Shift+D, then End task on Ace Rig in Task Manager (Ctrl+Shift+Esc).
## Licences

No code was copied. The four layouts follow the general arrangement of macOS, KDE Plasma and GNOME. The growth formula, the shadow and the Start sign were made here.
