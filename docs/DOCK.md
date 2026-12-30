# Ace Rig's own dock and top bar

State: the core compiles and its tests pass, with the real windows on private desktops and stand-ins for the taskbar, the tray and the apps. It is installed on one PC, switched off, and **has never been turned on there**. What is proved and what is not is listed at the end.

Off by default. While it is off, Windows' taskbar and Ace Rig's hiding of it work as before.

## The model

- A **strip** lies on one screen edge, on the main screen, the others or all. There may be several.
- A **group** is a part of a strip with a background of its own, at the start, middle or end. It shows and hides by itself.
- A **piece** is what is in a group: apps, clock, tray icons, Start, search, overview, system controls, live stats, now playing, virtual desktops, a folder, the Recycle Bin, show desktop, text, a space, a divider, the weather.

"Side split" is one strip on the right edge with two groups. Touch the middle of the edge and the apps come; touch the bottom and the tray and clock come.

Saved in `settings.json` under `dock`; `rig/src-tauri/src/dock/model.rs` is the reference.

| What | Limits | Default |
|---|---|---|
| strips, groups in a strip, pieces in a group, pins | 12, 12, 40, 200 | the side split |
| `thickness`, `margin`, `ends`, `split` | 20-200, 0-80, 0-400, 0-400 px | 64, 8, 8, 12 |
| `icon`, `grow`, `reach` | 12 to the thickness less 12 (room for the dots of open windows), 100-250 %, 1-6 icons (saved times ten) | 44, 100, 2.5 |
| `grow_in_ms`, `grow_out_ms` | 0-1000 ms each; 0 is at once | 90, 260 |
| `show` | `hide`, `cover`, `always`; a group may differ from its strip | `hide` |
| `reserve` | windows maximise beside it; only with `always` | off |
| `radius`, `border`, `shadow`, `glow` | 0-200, 0-12, 0-60, 0-60 px | 0 |
| `squircle` | corners that ease into the sides; only with a `radius`, and not with the cassette look | off |
| colours | as the shared picker writes them, or `accent` or `wallpaper` | clear |

Sizes are pixels at 100% scaling. Unreadable entries fall back on their own and do not lose the rest. A background at 0% opacity means no border, shadow or glow; `Skin::seen` is the one place for that rule. On the Dock page every skin, of a strip, a group or a piece, begins with two switches. **Background** off writes a clear background, and **Border** off a width of 0; on again, each brings back what was there, or `#1a1b1ecc` and 1 px. Nothing more is saved for them: they read the same two entries as the colour picker and the width slider. A strip has a skin of its own behind its groups, so a rectangle seen around a rounded group is the strip's background, and its Background switch takes it away.

A squircle is the rounded rectangle of Apple's devices: the corner begins to turn about 1.53 times the radius from the corner of the rectangle, and is three curves long (`dock/squircle.rs`). On a side shorter than that twice over the radius is made smaller, so the two corners just meet. `paint.rs` cuts the background and runs the border along that outline as a path, made anew when the size changes; a round corner stays Windows' own rounded rectangle. Shadow and glow keep their round shape, which is not told apart under their softness. The preview on the page draws it with CSS (`corner-shape: squircle`), which is a little fuller in the corner than the dock's. The wait, stay and slide times are the taskbar's own saved ones.

A background is drawn in this order: glass, colour or gradient, picture, grain, and then the border or the cassette's frame. With the cassette look the border and the corner radius do not count. A picture is any kind Windows has a preview for; it is taken at 2048 pixels at most, fills the shape and is cut to it. Text and signs are black or white, whichever has more contrast with what is under that very text, picture included, as it is cut and scaled there. What is behind the dock is not known, so black and white are both reckoned with. Where a picture leaves neither at 4.5 to 1, the text gets a soft shade behind it. Over a plain colour or gradient there is no shade: that is the user's own choice. `wallpaper` is the strongest hue in Windows' own wallpaper, looked for every 5 seconds while a look uses it; Ace Rig's live wallpaper is not seen by it.

### Growth under the pointer

An icon grows by the sum of a density around the pointer over its own resting place (`Strip::swell`), and each size goes towards that over time (`dock/grow.rs`): in `grow_in_ms` on the way up and `grow_out_ms` on the way down, so a trail of larger icons follows the pointer. After the whole of its time a size has gone 95% of its way, and within a quarter of a pixel it is there, so every move ends and nothing runs at rest. With animations off in Windows sizes change at once. Both times are on the Dock page beside the growth, while growth is on.

- **Where the pointer is** is measured against the places the icons rest in (`Strip::over`), never against what is drawn, so growth cannot move the thing it is measured from. That place reaches as far from the screen edge as an icon can grow, so the pointer does not fall off between two grown icons. Clicks and names go by what is drawn.
- **Where the row lies.** What is under the pointer stays about under it, reckoned over one icon and one gap around the pointer (`Strip::swollen`). Before, it was held at the very point, and as gaps do not grow the whole row went to and fro each time the pointer crossed one: 3 px at 160% with icons of 32 and gaps of 6. Now icons out of reach move by about half a pixel, and what the pointer is on is drawn within 2 px of it in a row of icons, and within 5 px at the ends of a row and beside something that does not grow.
- A pointer that leaves and comes back elsewhere before all is small again takes the row on from where it is drawn.
- Icons grow away from the screen edge. Their side towards the edge never moves.

A shared layout never holds pins, commands, paths or towns, and whatever of these is in a file is dropped when it is opened. A folder piece opens its path only if it is a folder. A PNG of more than 64 million points is not unpacked. Pictures may only come from a local drive: a network path would make Windows sign in to someone else's computer.

## How it is drawn

Native windows from Rust, drawn with Windows' own compositor (Windows.UI.Composition, with Direct2D for pictures and text). Not WebView windows.

| | Native, compositor | WebView window |
|---|---|---|
| Resting cost | no drawing at rest; the pointer is looked at every 25 ms, as for the hidden taskbar | a page process for each window. Measured on this PC: 35 to 89 MB each, beside a shared graphics process of 209 MB. Ace Rig's own process is 19 MB |
| Growth | the compositor scales pictures it already has, made anew every 8 px | layout and paint in the page |
| Blur | host backdrop, cut to any rounded shape | only the window's own corners, 8 px at most |
| Clicks beside the dock | go to what is below | the window's whole rectangle takes them |
| Accessibility | has to be written (stage 3) | comes with the page |
| Effort | more | less |

Measured on this PC (Radeon RX 7800 XT, 2560 x 1440 at 165 Hz), one strip with two groups, one minute each, in an unoptimised test build on a private desktop:

| | One processor core | Memory in use, beyond the process without it |
|---|---|---|
| Hidden | 0.4 % | 41 MB |
| Standing, nobody near | 0.8 % | 47 MB |
| Standing, with now playing and the volume asked for each second | 0.9 % | 53 MB |
| Standing, with all stats, every number new each second | 1.2 % | 54 MB |
| Pointer going quickly up and down it | 18 % | 55 MB |
| After it was turned off | | 29 MB stays |

The numbers of the stats were made up: in Ace Rig the page's own readings are taken, which are made anyway. Windows was really asked what plays; nothing did, so a stand-in's title was shown. Before the new pieces the fast pointer cost 13 %.

- Private memory of the whole test process: 34 to 41 MB, against 2 MB before. Most of it is the graphics driver's; with Windows' software drawing it was 10 to 14 MB.
- The drawing thread went round 142 times a second under a fast pointer. That counts its own rounds, not frames seen on the screen. Slower movement draws less often and costs less.
- Not measured: a release build, the cost to Windows' compositor (dwm), and the delay from pointer to picture.

### Windows and threads

Each strip has one window that is only drawn on and lets the pointer through. Each group in view has one that is nearly invisible and takes the pointer. Neither takes the keyboard, except after the shortcut to the dock. With nothing in view, both are hidden, so nothing lies over a game. A full-screen app on a screen removes the dock from it within about 0.1 seconds, also one that goes full screen where it stands. The rules for that are the hidden taskbar's own.

- `host.rs`, drawing thread: windows, input, frames. It never waits for another program.
- `host.rs`, worker: lists apps, reads icons, carries out clicks.
- `host.rs`, tray thread: talks to the tray source, whose answers may take a second.
- `host.rs`, `dock-facts`: volume, network, stats, what plays and so on, once a second, and only what the pieces in view show. With none in view it waits without a clock. The Recycle Bin is looked at every 10 seconds.
- `host.rs`, one short thread for each app that is started, as that may wait for a network drive.
- `lanes.rs`: threads for what may never answer, one of each for all of Ace Rig, so a dock that starts anew leaves none behind. Pictures from drives in this PC, pictures from other drives and the wallpaper, and the question what plays. A press on a player has a thread of its own, one at a time, and gives up after 3 seconds.
- `running.rs`, the keeper: watches the dock and has the emergency shortcut. It takes no lock that is held for long and asks no window anything. While the dock is off it sleeps.

Pure and tested without a screen: `model`, `layout`, `grow`, `show`, `room`, `visit`, `apps`, `pieces`, `signs`, `ink`, `keys`, `scene`, `pixels`, `live`, and the arranging in `preview`. Windows itself is in `shell`, `paint`, `host`, `reader` and part of `pc`, `preview` and `weather`.

## The pieces

They ask the parts of Ace Rig that already know: `pc::Real` calls `dock_tray`, `power`, `modes`, `monitors`, `quick` and the page's own readings.

| Piece | Shows | Left, right, middle, wheel |
|---|---|---|
| Volume | sign, percentage if wanted | quick settings, sound settings, mute, 2 % a notch |
| Network, battery | sign; no battery, no sign | quick settings, their settings |
| Brightness | sign | brighter and darker, for the wheel too |
| Power mode, gaming mode | sign; the name under the pointer | a menu; the wheel for the power mode |
| WSL | pale while it is stopped | its page in Ace Rig. Pausing is not offered |
| Stats | processor, memory, graphics, disk, network | Task Manager, the overview page |
| Now playing | back, play, next, title | those. A pale note while nothing plays |
| Desktops | a number or name for each | go there, new and close; the wheel goes along |
| Folder | the folder's own picture | a list of 40, newest first or by name; right opens it |
| Recycle Bin | full or empty | open; the menu empties it, and Windows asks |
| Search, overview, show desktop | sign | Win+S, Win+Tab, Win+D |
| Space | nothing: a gap of `size` px, 1-400, 12 unless told | nothing |
| Weather | drawing, temperature, high and low | a menu: choose the town, MET Norway's page |

Search, overview and desktops work by Windows' own shortcuts, sent as keys: there is no public way. They are not sent while the user holds Ctrl, Alt, Shift or the Windows key. The list of desktops is read from Explorer's notes in the registry, which are not documented; without them the piece is one button for the overview.

**The Start key** has three options, all words in its `options`:

| Option | Words, the first unless told | |
|---|---|---|
| `back` | `none`, `windows`, `accent` | a tile behind the sign: Windows' four colours (#F25022, #7FBA00, #FFB900, #00A4EF, one in each corner) or the accent colour |
| `motion` | `slow`, `still`, `lively` | the four colours go round the corners once in 16 or in 5 seconds. Only with `windows` |
| `contrast` | `auto`, `light`, `dark` | the tone of the sign |

The tile is as large as the icon and grows with it. Its corners have the radius of the piece's own look, or a quarter of its size at 0; the page shows that slider only while the piece has a background of its own. It is two blends on each other, one from the top left to the bottom right and one between the other two corners that is clear in its middle (`Painter::tile`). The compositor takes the colours round: each stop of a blend has a `ColorKeyFrameAnimation` that runs for ever, so no code of Ace Rig runs in any frame. It stands still when animations are off in Windows. When a strip goes out of view, or the group with the tile does, the tile is let go of and made anew when it comes back (`Canvas::rest`).

With `auto` the sign is light or dark by what is behind it: on a tile whichever has the better contrast with the worst of the tile's colours (dark on Windows' four, as white is weak on the yellow), and without a tile as the text of that place is, by the backgrounds of the strip, the group and the piece. What is behind a dock with no background is not known, so there it is light. Either way each square has a thin line of the other tone around it that ends softly, so the sign is also seen where the guess was wrong. An older dock has no options and gets `none` and `auto`: the sign it had, with that line added.

**The Recycle Bin** is a can with nothing behind it, and the colours of the Start key go round in the can itself. The options are the same words. Its first word for `back` is `windows`, and it has one more, `plain`: Windows' own picture of the bin. With `none` it is of one tone, light or dark by what is behind it, as the Start sign is.

It is drawn in `bin.rs`, anew for every size with its rims and sides on whole pixels, and with less on it the smaller it is: no ribs or handles under 20 px. In colour it is three pictures on each other: a thin line around it, the colours seen through its shape (a mask brush, so that the compositor still does all of the turning), and white and black over that for rims, ribs and paper. When the bin fills or grows only the shape is changed, and the colours go on. The line is of the tone that stands out from the bin's own colours, dark for Windows' four. So on a background that is as bright as they are the bin still has an edge. `contrast` overrules it. A dock from before this has no options for its bin and so gets the new one.

**Pictures of apps** are always asked of Windows at 256 px and made smaller here (`sharp.rs`), as Windows itself takes the next smaller icon of a program and stretches it. They are kept at twice the size they grow to, and each is brought to the very size it is shown at. Three things are put right on the way:

- Most icons come from Windows with colours that are not multiplied by their alpha (`Pixels::from_windows`). Taken as they are, soft edges shine and get steps.
- For a program that only has small icons Windows draws the small one in the middle of a large thin frame. The icon is taken out of it (`unframed`).
- Firefox makes the icon of a web app by stretching the picture of its tab, often from 16 px. When what Windows shows has less in it than its size says (`detail`), the site's own larger picture is taken from `favicons.sqlite` in the Firefox profile (`webapp.rs`), with the SQLite in Windows. Only for an id in Firefox's own list of web apps, and only the picture of the page that app opens. The file is opened to read, without a lock, and nothing is asked of the internet. What Firefox has only in the file beside its store (`-wal`) is not seen, so an app without a picture is looked up again every ten minutes.

There is no store of icons on the disk, so nothing old can come back after an update.

**A gap in place of a divider** is the Space piece (`spacer`): a divider takes one pixel and draws a line, a space takes its `size` and draws nothing. Neither grows, takes a click or has a name. A space is kept where it is put, also at the end of a group.

**After an update a kept dock looks as before.** A dock saved by an older version loses the pieces that version did not draw, and its apps do not begin to jump or carry numbers. New things come when the user picks a layout again or adds them. `SAVED` in `model.rs` is the number behind it.

### Weather

From MET Norway, `locationforecast/2.0/compact`, data under CC BY 4.0. The piece shows a sign, the temperature, today's high and low, the chance of rain if the forecast has it (the compact one has not), and the wind if wanted. Under the pointer are six hours, two apart, and five days. A click offers the town's choice and the link "Data from MET Norway". Yr's name, logo and symbols are not used; the drawings are made in `weather.rs`.

- **Nothing is asked** before the user has added the piece, chosen a town and agreed to a text that says what goes to whom (`Dock::weather`). Nor while no weather piece is in view, or without the internet.
- **What is sent:** the town's position with two decimals, and `AceRig/<version> https://rig.acemedia.ninja`. Never where the PC is. A shared layout never holds a town, and one that is opened never brings one.
- **How often:** never before the answer's `Expires`, reckoned by the service's own clock, plus 1 to 10 minutes by chance, and with `If-Modified-Since`. The answer and that time are kept in `weather.json` in the data folder, so a restart does not ask sooner. A town that is taken away is dropped from it at once, and all of them when the agreement is. After 429 no town is asked for during 15 minutes, doubling up to 6 hours, or as long as `Retry-After` says, in seconds or as a time. When nothing comes, 5 minutes up to an hour. After 403 this version never asks again and says so.
- **Times** are by the clock of this PC, also for a town far away. "Today" is too.
- **Towns:** `data/towns.tsv.gz`, 1 MB, 64,789 towns, from GeoNames `cities5000` of 25 December 2026, CC BY 4.0, changed: fewer fields, two decimals, no parts of towns. It is unpacked for a search and let go of after; about 0.5 seconds in an unoptimised build. What is typed stays in Ace Rig. Made by the test `makes_the_town_list` in `towns.rs`, with `GEONAMES_FILE` naming the unpacked download.
- Asked once for Oslo by hand on 25 December 2026: the answer was read as it should be. All other tests use a made-up forecast.
- No new crates: `reqwest`, `rustls` and `flate2` were there for the updater and for pictures.

**Ace Rig's own tray icons.** Windows hands out only the last picture it saved of a tray icon. So the processor and memory charts are left off the dock (the stats piece shows them live), and the mark is drawn from the program's own icon, not from one frame of its glitch.

**Names, jumps, numbers and progress.** The name of an app is under the pointer, beside its icon or off. Icons jump while an app starts and three times when it wants attention, not with animations off. Numbers and progress come from window titles, "(3) Chat" and "45% complete": Windows gives the real ones to Explorer only. A percentage counts once it has moved.

## Without a mouse

A dock saved before this shortcut existed has none until the user picks one. New docks have the first.

**Ctrl+Alt+Home**, or another or none, brings every part out and gives it the keyboard. Arrows, Home, End and letters move, Tab goes to the next group, Enter opens, the menu key or Shift+F10 shows the menu, Escape or the shortcut goes back. For an app with several windows Enter opens the menu, which lists them. A full-screen app keeps the screen.

**Screen readers** find a toolbar for each group in view, with a button for each item: "Mail, 2 windows, wants attention". They can press it too. `reader.rs` answers from a copy that is only made once something has asked.

**Files dropped on an app** open with it, 100 at most. Windows lets nothing from Explorer through to a program that runs as administrator, so with Ace Rig as administrator this does not work; the rule was not weakened. Windows do not open while a file is held over their icon.

## Windows' own taskbar

It is tucked away by the code that already hides it, with the same guard process. If the guard cannot start, the taskbar stays.

It is away only while the dock has an Apps or a Start piece on a screen that is there. So it comes back when the last of them is removed or a screen is unplugged. A hidden group counts, as a touch brings it, and so does an Apps piece with no app to show right now.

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
3. **Reach**: done, but the keyboard, Narrator and dropped files are not tried on a real desktop. Left: moving pieces by dragging.
4. **Pieces**: done.
5. **Looks**: grain, pictures, cassette look and colours from the wallpaper are done. Left: light edge, light and dark by time.
6. **Icons**: own icons for pinned apps, names, jumps, numbers and progress are done. Left: packs and tint.
7. **Rules**: layouts that switch by app, time or screen; a layout of its own for each screen.

Seams for that work: a new piece is a field in `pc::Known` with its bit in `need`, an arm in `pieces::put`, a `Target` and an arm in `pieces::tap`. A new look is a field of `scene::Plate` and a layer in `Painter::plate`. A colour word is looked up in `Desk::build`; `wallpaper` shows a plain grey until its colour is known.

## What Windows makes hard, or does not allow

- Other apps' jump lists: there is no public way to read them. The menu has the app's windows, open another, keep or unpin, and close.
- Badges and progress are given to Explorer only, so numbers and progress show for apps that write them in their titles.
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

- The Start key on Windows' colours beside a space, apps, a divider and the bin, on a strip with no background: read back with PrintWindow twice, 2.5 seconds apart, and the corners of the tile had other colours the second time (`draws_the_start_key_on_windows_colours_with_a_space_beside_it`, run by hand).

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
8. The keyboard after the shortcut, Narrator, a file from Explorer, the shortcuts that pieces send, and a player.
9. How growth feels under a real pointer. Its sizes, times and places are tested as numbers, and the tests move a pointer of their own on a private desktop; nobody has watched it on a real one.
10. What the turning colours of the Start key cost Windows' compositor while a strip always shows, and that they stop for a strip that is covered rather than hidden.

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

No code was copied. The four layouts follow the general arrangement of macOS, KDE Plasma and GNOME. The growth formula, the shadow, the Start sign and the drawings of the weather were made here. Weather: Data from MET Norway, CC BY 4.0. Town list from GeoNames, CC BY 4.0, changed as said above. Both are credited on the Dock page and on the About page.
