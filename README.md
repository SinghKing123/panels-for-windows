<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/wordmark-dark.png">
    <img src="docs/wordmark-light.png" alt="Panels for Windows" width="420">
  </picture>
</p>

# Panels for Windows

A custom desktop shell for Windows 11, in liquid glass. Panels draws its own
top bar, Dock, Start menu, search, Alt+Tab switcher, Control Center, volume
pop-up and desktop over Windows, on every screen. Windows keeps running
underneath and nothing in it is patched or replaced: quit Panels and the
normal taskbar comes straight back.

Built with [Tauri 2](https://tauri.app) and Rust. The glass is a WebGL shader.

![Panels: the home screen with your apps in rows, the files bar and the Dock](docs/home.jpg)

| Start menu | Control Center |
| --- | --- |
| ![Start menu](docs/start.jpg) | ![Control Center](docs/control-center.jpg) |

| Window previews in the Dock | Alt+Tab |
| --- | --- |
| ![Live previews of two Edge windows above the Dock](docs/dock-previews.jpg) | ![Alt+Tab with live window previews](docs/alt-tab.jpg) |

## What's in it

- **Top bar**: Start button, the name of the app in front, your apps' tray
  icons (Discord, Steam, Bluetooth...), Wi-Fi, sound, battery and the clock.
  Right-click the app's name for its windows, Minimise, Close and Quit. A
  running timer counts down here too.
- **Dock**: pinned and open apps, as many as you like, with a Trash. Rest the
  pointer on an open app to see a live preview of each of its windows.
- **Start menu** on the Windows key: pinned apps, recent files, All apps,
  your name, and Lock / Sleep / Restart / Shut down / Sign out.
- **Search** (Win+S or Alt+Space): apps, settings, files, open windows (type
  part of a tab's or document's name to go to it), sums, unit conversions
  ("5 km in miles", "70f", "2 cups in ml"), timers ("timer 10 min") and the web.
- **Alt+Tab** with live previews of every window.
- **Control Center** (Win+A, or click Wi-Fi, sound or battery): Wi-Fi with a
  network list and password entry, Bluetooth, dark mode, Keep awake (no sleep,
  screen stays on), sound with a volume for each app, screen brightness,
  what's playing, wallpaper, power buttons.
- **Calendar** from the clock.
- **Volume pop-up** for the volume keys.
- **Home screen** on the desktop, in the style of Launchpad: every app from
  A to Z in rows on one glass sheet, with Windows' system tools and developer
  tools in two folders.
- **Files bar** to the left of the Dock: the folders you used lately, or the
  files, newest first.

## Installing

Download `panels.exe` and `install.ps1` into one folder (or build it, below),
then run:

```
powershell -ExecutionPolicy Bypass -File install.ps1
```

This copies Panels to `%LOCALAPPDATA%\Programs\Panels`, adds it to the Start
menu, sets it to start when you sign in, and starts it. No admin rights are
needed. To remove it:

```
powershell -ExecutionPolicy Bypass -File install.ps1 -Uninstall
```

## Using it

| Do this | To |
| --- | --- |
| **Windows key**, or the blue button in the bar or Dock | Open Start |
| **Win+S** or **Alt+Space** | Search |
| **Win+A**, or click Wi-Fi, sound or battery | Control Center |
| Click the clock | Calendar |
| **Alt+Tab** (hold Alt, tap Tab) | Switch windows; Shift+Tab goes back, arrows move, Delete closes the selected window, Esc cancels |
| Volume keys | Change the volume (2% a step) |
| Click / right-click a tray icon in the bar | The same as on the Windows taskbar |
| Right-click the app name in the bar | The app's windows, New window, Minimise, Close window, Quit |
| Type `timer 10 min` in search | Start a timer; it counts down in the bar and chimes at the end. Click it in the bar to add time or cancel |
| Click **Apps** on the Sound slider in Control Center | A volume slider for each app playing sound; click an app's icon to mute it |
| **Win+Shift+F11** | Switch between apps filling the screen and apps fitting between the bar and the Dock |
| Push the pointer against the bottom of the screen | Bring the Dock up over a full-screen app |
| Rest the pointer on an open app in the Dock | Live previews of its windows; click one to go to it, × or middle-click to close it |
| Click a dock icon | Open the app, bring it forward, or minimise it if it's already in front. With several windows open, show their previews |
| Middle-click a dock icon | Open a new window |
| Drag a dock icon sideways | Change the order |
| Right-click a dock icon | Keep in / remove from Dock, see its windows, close it |
| Right-click an app in Start or search | Pin it to Start, keep it in the Dock |
| Drop files on the Trash | Send them to the Recycle Bin |
| **Ctrl+Alt+Q** | Quit Panels immediately (emergency exit) |

In search: arrow keys move, Enter opens, Esc clears then closes. Type a sum
like `24*7`, `(3+4)^2` or `80*15%` and Enter copies the answer. Restart, Shut
down and Sign out ask you to confirm.

Other Windows shortcuts (Win+E, Win+L, Win+D, Win+arrows, Win+V and so on)
work as usual.

### The bar and Dock

There are two ways for them to work with a maximised app. **Win+Shift+F11**
switches between them, and the tour asks which you want. (Win+F11 on its own
is Windows' shortcut for Xbox mode, so Panels leaves it alone.)

**Fill the screen** (the default). The bar and Dock stay up until an app
window reaches under them: a maximised, fullscreen or snapped app, or a window
dragged up to the top. Then they slide away so the whole app can be used,
including its tabs and title bar. Push the pointer against the bottom edge to
call the Dock back over the app. The top bar doesn't come back that way; it
returns once the top of the screen is clear.

**Fit between the bars.** The bar and Dock never move. Maximised apps, and
apps snapped to one side, shrink to fit in the space between them. (Explorer
gives other bars no room while its own taskbar is hidden, so Panels sets the
usable screen area itself, and hands the whole screen back when it quits.)

### The tour

The first time Panels starts it shows a short tour: Start and search, the
Dock, full-screen apps, Control Center, and how to get the Windows taskbar
back. See it again from Control Center, under Panels settings.

### The home screen

When no app is in the way you see the home screen on the main screen: a glass
sheet with your apps in rows, like Launchpad on a Mac, every app from A to Z.
Windows' system utilities (Control Panel, Task Manager, Registry Editor and so
on) sit in a **Windows Tools** folder at the end, and programming tools in a
**Developer** folder. Help files, web links and uninstallers from the Start
menu are left out. Windows' own desktop icons are switched off while Panels
runs and come back when it quits; the files on your desktop are still in the
Desktop folder in File Explorer.

| Do this | To |
| --- | --- |
| Click an icon | Open it |
| Click a folder | Open it; Esc or the name at the top goes back |
| Start typing (or click Search) | Search your apps and desktop; Enter opens the first match, Esc clears |
| Scroll, swipe with two fingers, drag sideways, or click the dots | Change page |
| Arrow keys, Enter | Move between icons and open one |
| Right-click an app | Open, Keep in Dock, Pin to Start |
| Right-click empty space | Change Wallpaper, Display Settings |

### The files bar

Left of the Dock sits a glass bar with the folders you used lately: ones you
opened, and the ones holding files you opened. Flip the small switch at its
left end for your recent files instead. As many as fit are shown, up to six;
scroll over the bar, drag it sideways, or use the arrows at its ends for more.
Click one to open it; right-click to show it in File Explorer. The list comes
from Windows' own Recent items, leaving out app data and temporary files.
Turn the bar off in Control Center, under Panels settings.

### Settings

Control Center → **Panels settings** turns each part on or off: the Windows
key opening Panels' Start, Panels' Alt+Tab, the volume pop-up, tray icons in
the bar, hiding the Dock and bar automatically, the glass desktop, showing the
Windows taskbar, and starting with Windows.

### More than one screen

Every screen gets its own bar and Dock. Plug a screen in or take one out and
Panels sets itself up again a second or two later. Start, search and Control
Center open on the screen you're using.

## If anything goes wrong

Double-click **Restore taskbar.cmd**. It stops Panels, puts the taskbar, the
desktop icons and the Recycle Bin back, and restarts Explorer. Ctrl+Alt+Q does
the same without restarting Explorer. If Panels crashes it puts the taskbar
back by itself and writes what happened to
`%APPDATA%\app.panels.desktop\crash.log`.

## Screenshots without your details

Put a `demo.json` in `%APPDATA%\app.panels.desktop` and Panels shows sample
details instead of yours until you delete it:

```json
{ "user": "Sample Name", "wifi": "Home Wi-Fi", "files": false,
  "recent": ["C:\\Users\\Public\\Pictures\\photo.jpg"] }
```

`user` is the name in Start, `recent` the files listed in Start, `wifi` the
network name in Control Center, and `files: false` leaves files out of search.

## What Panels can't change

Some parts of Windows can't be redrawn by another program without patching
Windows itself, which Panels doesn't do:

- notification pop-ups and the notification list;
- the windows of apps themselves (File Explorer, Settings, Chrome...), their
  title bars and right-click menus;
- the lock screen and sign-in screen;
- Task View (Win+Tab) and the snap layouts menu;
- the brightness pop-up from the laptop's brightness keys;
- Windows' special desktop icons (This PC, Network, Control Panel).

Also: there's no airplane-mode button, because Windows gives other programs no
way to switch it (Wi-Fi and Bluetooth can be switched one by one). Things can
be dragged onto the Panels desktop but not off it into other apps.

## Building

Needs Windows 11, Rust, and the Visual Studio C++ build tools with a Windows
SDK. WebView2 is already part of Windows 11.

```
cd src-tauri
cargo build --release
```

The program is `src-tauri\target\release\panels.exe`; `install.ps1` finds it
there. The web side lives in `src/` (plain HTML, CSS and JavaScript, no
bundler) and is built into the exe, so rebuild after changing it.
`tools/wallpapers.py` makes the wallpapers (needs Python with numpy and
Pillow).

Switches for the exe: `--quit` closes a running Panels cleanly, `--restore` is
the emergency restore, `--cc` opens Control Center (`--cc=cal`, `--cc=wifi`,
`--cc=settings` for one page), `--start` opens Start, `--tour` shows the tour,
`--fit` does what Win+Shift+F11 does, `--rescan` looks at the
screens again.

Testing more than one screen with only one: in a debug build, set
`PANELS_FAKE_SCREEN` to a file containing `x y width height scale` (for example
`1160 560 720 420 1`) and run `panels.exe --rescan`.

## How it works

**The glass.** Each bar, dock and panel shape is drawn by a shader
(`src/js/glass.js`) that bends what is behind it at the edges, blurs it a
little, adds a coloured fringe and lights the rim. Shapes close together melt
into each other, which is what makes the Dock bulge under the pointer.
Windows doesn't let one app see the pixels behind its window, so the bar and
Dock use the wallpaper (nothing else sits there), and the pop-ups take one
picture of the screen as they open.

**Tray icons.** Apps add their tray icons by sending a message to the window
called `Shell_TrayWnd`. Panels makes a hidden window of that name, reads each
message, then passes it on to the real taskbar unchanged
(`src-tauri/src/tray.rs`). Clicks are sent back to the app the same way the
taskbar would send them.

**Keys.** A keyboard hook (`src-tauri/src/keys.rs`) watches only the Windows
key, Alt+Tab and the volume keys, and only while those settings are on.

**Alt+Tab previews** are live window thumbnails drawn by Windows' compositor
(DWM) into the switcher window.

## Licence

MIT. See [LICENSE](LICENSE).
