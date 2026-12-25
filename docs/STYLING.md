# Styling Windows: plan

People build their own mix of macOS, Windows, Linux and Ace Pixel looks. They start from a
ready-made look, then swap any single part, and can save and share the result as a theme file.

## Decided by the owner (25 December 2026)

- All window styling, all desktop pieces listed below.
- Ready-made looks first, then mix.
- Best look first: going inside Windows is allowed where it looks better.
- Window buttons stay at the top right in every style, traffic lights included.
- Every option sits on a page where people would look for it.

## Pages (a new "Style" group in the side bar)

| Page | Holds |
|---|---|
| Looks | macOS, Windows, Linux and Ace Pixel; save, load and share a mix; put everything back |
| Windows | Buttons, corners, outlines (active and other windows apart), shadows, title bars, glass |
| Dock and taskbar | What the Taskbar page has now, plus the dock's glass, tint, outline, shadow and spacing |
| Menu bar | The slim bar along the top and what it shows |
| Launcher | Search box and the view of all open windows, with their shortcuts |
| Icons and sounds | Folder icons, pointers, system sounds, fonts where Windows allows it |
| Control centre | Sound, network and brightness panel; later the Control Panel pages |

Each page shows a live preview. Each part can be left as Windows has it.

## Order

1. **Base:** the theme format, the Looks and Windows pages, outlines, and the corners, title bar
   colours and backdrops Windows itself offers. All from outside other programs.
2. **Buttons:** cassette, traffic light and Linux buttons at the top right. Ordinary title bars
   first, then programs that draw their own.
3. **Dock styling:** glass, tint, outline and shadow, after the dock has passed its live test.
4. **Menu bar, launcher, overview, control centre:** Ace Rig's own windows, so low risk.
5. **Icons, pointers and sounds.**
6. **Squircles, custom shadows and stronger glass:** a prototype first. These may need code in
   the Windows compositor (dwm.exe), which draws the whole screen.

## Rules for anything inside another program

- It asks once, in the app, and says what can go wrong. Nothing loads without that yes.
- An off switch that works without Ace Rig, and a guard that turns it off after a fault.
- It checks the Windows version it was tested with and stays off on others.
- Never in games, programs run as administrator, security software or password managers.
- An independent review, and a watched run on the real desktop, before it is switched on there.
- Turning it off, quitting, updating or uninstalling Ace Rig puts Windows back as it was.
- No file of Windows is replaced or patched.

## What the research settled (25 December 2026)

Read from Microsoft's documentation and the sources of existing tools. Nothing was tested here
yet, so each line still needs its own check.

- **Buttons:** start with click-through overlays above the real buttons, so snap layouts, hover
  and screen readers keep working. It is the only general route for Chrome, Edge, Office and
  Firefox. The hard part is covering the old icons over tabs, glass and browser themes. The
  overlay may trail in a fast drag; fade it until the window stops.
- **Buttons, deeper:** Windhawk's Caption Buttons Customizer (MIT) draws custom buttons from
  inside dwm.exe for ordinary title bars. Programs that draw their own are not changed.
- **Corners:** Windows offers square, small and round (8 px). Any other radius or shadow needs
  code in dwm.exe.
- **Squircles:** no tool was found that makes windows true squircles. It would be new work on the
  clip, border and shadow together. A squircle-shaped outline over the normal corner is possible
  from outside.
- **Glass:** the supported backdrops usually show only in the title bar, because programs paint
  over the rest.
- **dwm.exe:** a fault can blank the whole desktop, even at sign-in, and needs an administrator
  helper. Similar tools have crashed on this Windows build line (26300) since October.
- **Menu bar:** can show the clock, stats and switches. Most programs do not offer their menus,
  so a full macOS app menu would be patchy.
- **Fonts:** changing the system font everywhere is machine-wide and breaks layouts. Leave it out.

### Rules this adds

- Work in dwm.exe is developed in a virtual machine, never first on somebody's own PC.
- It loads only for exact tested versions of uDWM.dll, never at sign-in, and not again after one
  crash. Its off switch works without a visible screen, and Safe Mode steps are written down.
- It is off while a game with anti-cheat runs. Browsers are never loaded into.
- Original values are saved before the first change and restored from that copy.
- Code under the GPL, or with no clear licence, is not copied. MIT code keeps its notice.

### Order after the research

Base; overlay buttons on ordinary windows, then browsers and Office one by one; dock styling;
menu bar, launcher, overview and control centre; icons, pointers and sounds; the dwm.exe work,
with buttons and radius before shadows; true squircles last.
