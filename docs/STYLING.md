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

## Settled by the research

To be filled in: what works from outside on current Windows, per kind of program; what squircles
and shadows need; how existing tools do it, and their licences.
