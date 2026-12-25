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
| Hidden | 0.3 % | 40 MB |
| Standing, nobody near | 0.7 % | 46 MB |
| Pointer going quickly up and down it | 18 % | 45 MB |
| After it was turned off | | 26 MB stays |

- Private memory of the whole test process: 34 to 41 MB, against 2 MB before. Most of it is the graphics driver's; with Windows' software drawing it was 10 to 14 MB.
- The drawing thread went round 143 times a second under a fast pointer. That counts its own rounds, not frames seen on the screen. Slower movement draws less often and costs less.
- Not measured: a release build, the cost to Windows' compositor (dwm), and the delay from pointer to picture.

### Windows and threads

Each strip has one window that is only drawn on and lets the pointer through. Each group in view has one that is nearly invisible and takes the pointer. Neither takes the keyboard. With nothing in view, both are hidden, so nothing lies over a game. A full-screen app on a screen removes the dock from it at once.

- `host.rs`, drawing thread: windows, input, frames. It never waits for another program.
- `host.rs`, worker: lists apps, reads icons, carries out clicks.
- `host.rs`, tray thread: talks to the tray source, whose answers may take a second.

Pure and tested without a screen: `model`, `layout`, `show`, `room`, `visit`, `apps`, `pieces`, `scene`, `pixels`, and the arranging in `preview`. Windows itself is in `shell`, `paint`, `host` and part of `preview`.

## Windows' own taskbar

It is tucked away by the code that already hides it, with the same guard process. The order is fixed: it goes only when the dock is there, and comes back when the dock ends for any reason. If the drawing thread does not go round for 5 seconds, the taskbar comes back too. After three such ends the dock stays off until it is turned on again.

While tucked away it does not come out at a touch of its edge. It comes for Win+T and Win+B, for a visit to the tray, and with Start if the user wants that. Its size and look from inside Explorer are set aside, as with hiding. If this Explorer has already had a size from Ace Rig, the taskbar cannot be hidden until the next sign-in, and the page says so. The dock works all the same until then. It does not move out of the taskbar's way: on the same edge a group lies over the taskbar while it shows, and the rest of the taskbar can be used. With groups that always show, that part of the taskbar stays covered.

**Room for windows.** An app bar is not used. Explorer would count its own tucked-away taskbar in and give it its strip back. The taskbar code already keeps the work area, so the dock's room is added there. What is taken is written to `dock-room.json` first, so the guard can give it back after a crash.

**Visits to the tray.** The tray source cannot open every menu itself. When it answers `ShowWindowsTray`:

1. Windows' taskbar comes out at once, on its own edge, over the windows. No window moves and no strip is taken.
2. A dock group in the same place slides away.
3. The pointer is put on the icon if it is more than 60 px away. It is left alone if the user has moved it or holds a button. The user then clicks there.
4. It stays while the pointer is on it or a menu or flyout is open, then goes after 0.7 seconds. If nothing is done it goes after 4 seconds.

The source is anything that implements `dock_tray::TraySource`, chosen in one place, `running::source` in `dock/mod.rs`.

## Stages

1. **Core** (this work): model, layout, hiding, windows, apps, clock, Start, tray icons with the handover, previews, the page.
2. **Prove it**: done on private desktops. The live check below remains.
3. **Reach**: keyboard use and screen readers, dropping files on apps, a shortcut that shows all, moving pieces by dragging, app labels.
4. **Pieces**: search, overview, system controls, stats, now playing, weather, folders, Recycle Bin, desktops.
5. **Looks**: noise, light edge, pictures, cassette look, colours from the wallpaper, light and dark by time.
6. **Icons**: packs, own icons on the page, tint, bounce, badges and progress.
7. **Rules**: layouts that switch by app, time or screen; a layout of its own for each screen.

Seams for that work: a new piece is a field in `pieces::Facts`, an arm in `pieces::put` and a `Target` in `host`. A new look is a field of `scene::Plate` and a layer in `Painter::plate`. A colour word is looked up in `Desk::build`; `wallpaper` shows a plain grey until then.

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
- `Host` reports a hang after 5 seconds and a fault at once, and its windows go.
- The taskbar code tucks a stand-in taskbar away and gives it back with the windows' room, also from the note alone, as after a crash.

## Not proved yet

1. **The blur.** The host backdrop is accepted, but the picture read back shows only the colour over it. Whether it blurs what is below can only be seen on a real desktop. If it fails, the blur gets a window of its own.
2. The whole way back in the running app: `dock::check` and `fell` calling `bar::dock_changed` after a hang or a fault, and the guard after Ace Rig is ended. Their parts are tested, not the chain.
3. Start, search, quick settings, notifications, Win+number and Alt+Tab while the real taskbar is tucked away.
4. That Windows still tells where a tray icon is while its taskbar is hidden.
5. That the dock stays above a real taskbar which cannot be hidden yet; Explorer may raise its own.
6. That the preview pictures show the windows. Their place and their clicks are tested, not what is in them.
7. Several screens, and screens with different scaling.

One failure is unexplained: `quitting_midway_leaves_a_taskbar_in_its_place` failed once, when three test programs ran side by side, because the part inside Explorer was refused as "another build". The library had not changed. It passed in the nine other runs, one of them the whole program alone.
### Shortest live check

Only with the owner's yes, as it is his desktop. Turn the dock on; press Win, Win+1, Win+T, Alt+Tab, Win+A and Win+N; right-click a tray icon; start a full-screen video; end Ace Rig in Task Manager. The taskbar has to be back within a few seconds.

## Licences

No code was copied. The four layouts follow the general arrangement of macOS, KDE Plasma and GNOME. The growth formula, the shadow and the Start sign were made here.
