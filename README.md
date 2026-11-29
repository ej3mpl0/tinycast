<h1 align="center">
  <img src="assets/icon.png" alt="Tinycast app icon" width="112" height="112"><br>
  Tinycast for Windows
</h1>

<p align="center">
  <b>A fast, keyboard-first launcher for Windows, and a home for your Raycast extensions.</b><br>
  <a href="https://github.com/ej3mpl0/tinycast/releases/latest"><b>Download</b></a> ·
  <a href="#features">Features</a> · <a href="#settings">Settings</a> · <a href="#build">Build</a>
</p>

A native Windows port of [Tinycast](https://github.com/abue-ammar/tinycast) (the macOS original by
Abu Ammar), written in Rust on Win32 + [egui](https://github.com/emilk/egui): one ~8 MB
executable, no Electron, no WebView, no telemetry, and next to no memory while it waits for
<kbd>Alt</kbd>+<kbd>Space</kbd>.

> **En español:** Tinycast para Windows es un lanzador nativo escrito en Rust. Pulsa
> <kbd>Alt</kbd>+<kbd>Space</kbd> para abrirlo, escribe para buscar apps, comandos, ajustes del
> sistema, archivos, emojis o tu historial del portapapeles, y pulsa <kbd>Enter</kbd>. Toda la
> configuración vive en `%APPDATA%\Tinycast\config.toml` (se recarga sola al guardar). Pon
> `language = "es"` en `[general]` para ver la interfaz en español.

## Features

| Feature | What it does |
| --- | --- |
| **App launcher** | Every app in the Start menu (desktop and Store/MSIX apps) with their real icons. Upstream's fuzzy scorer and comparator, ported verbatim: word starts, CamelCase humps, learned ranking (frecency with a 10-day half-life plus the queries you used), aliases, favorites. Accent-insensitive: `camara` finds "Cámara". |
| **Calculator** | Inline answer card while you type: arithmetic, functions, percentages, unit conversions, number bases and currencies (daily rates from the CC0 exchange-api feed). <kbd>Enter</kbd> copies, <kbd>Ctrl</kbd>+<kbd>Enter</kbd> pastes. |
| **Clipboard history** | Text, links, colours, images and files, grouped by day with pins and a preview pane. Ignores copies flagged by password managers (`ExcludeClipboardContentFromMonitorProcessing`) and apps you list. <kbd>Enter</kbd> pastes into the window you came from. |
| **Emoji & symbols** | Full colour emoji grid (rendered by DirectWrite) with search by name and shortcode, plus frequently used. |
| **Search files** | Background index of Desktop, Documents, Downloads, Pictures, Music, Videos and OneDrive (configurable). |
| **Switch windows** | Every Alt+Tab window, searchable; switch or close. |
| **Window management** | 40 commands from upstream (halves, quarters, thirds, fourths, maximize, almost maximize, reasonable size, center, larger/smaller, nudges, edges, next/previous display, restore) with the same gap and cycling rules, plus virtual desktops and minimize. Bind any of them to a global shortcut. |
| **System actions** | Lock, sleep, hibernate, restart, shut down, sign out, empty/open the recycle bin, toggle dark mode, mute/volume/media keys, microphone mute, show desktop, Task Manager, restart Explorer, screenshot, turn off display, toggle hidden files, terminal… Destructive ones ask for a second <kbd>Enter</kbd>. |
| **Windows Settings** | ~60 `ms-settings:` pages (Display, Bluetooth, Wi-Fi, Sound, Installed apps…) searchable in English and Spanish. |
| **Quicklinks** | URL templates with a keyword: type `yt lofi` and press <kbd>Enter</kbd>. They also act as fallbacks ("Use "x" with…"). |
| **Snippets** | Text with `{date}`, `{time}`, `{datetime}`, `{clipboard}` placeholders. Paste from the palette, or type the keyword anywhere (`;date`) and it expands. |
| **Raycast extensions** | The extensions Raycast for Windows installed run unchanged: their commands appear in root search, rendered natively (List, Grid with animated GIFs, Detail with Markdown and metadata, Form, action panels, toasts, confirmations). Needs Node.js 20+. |
| **Everything else** | Compact bar mode, actions menu (<kbd>Ctrl</kbd>+<kbd>K</kbd>), tray icon, launch at login, light/dark theme, Windows 11 acrylic/mica backdrop (Windows 10 blur fallback), English/Spanish UI. |

Not ported (yet): AI chat, notes, calendar, dictation, MCP, iCloud sync, the settings window, and
the extension Store (install extensions with Raycast first, or copy them in by hand). The macOS
original lives at [abue-ammar/tinycast](https://github.com/abue-ammar/tinycast).

### Raycast extensions

On first run Tinycast copies every Windows-capable extension from Raycast's folder
(`%USERPROFILE%\.config\raycast\extensions`) into `%APPDATA%\Tinycast\extensions`, so they keep
working after Raycast is uninstalled; **Import Raycast Extensions** repeats it (that is also how an
update made in Raycast reaches Tinycast). Each command runs in its own `node` process with
Tinycast's `@raycast/api` runtime (`runtime/`, embedded in the exe) and is stopped when you leave it.

Preferences are asked for when a required one is missing, and can be changed any time with
<kbd>Ctrl</kbd>+<kbd>,</kbd> (*Configure Extension*) on a command. Raycast keeps its own copies
encrypted, so API keys have to be entered again once. LocalStorage, Cache and the support folder
live in `%APPDATA%\Tinycast\extension-data\<extension>`. Not supported yet: AI, OAuth sign-in,
background refresh, menu-bar extras outside the palette (a menu-bar command opens as a list), and
`Action.PickDate`.

## Install

From the [releases](https://github.com/ej3mpl0/tinycast/releases) page, either:

- **`Tinycast-Setup-<version>.exe`** (recommended): a per-user installer, no admin rights needed.
  It installs to `%LOCALAPPDATA%\Programs\Tinycast`, adds Tinycast to the Start menu and to
  *Settings › Apps › Installed apps*, where it can be uninstalled (the uninstaller asks whether to
  keep your settings and history). Running a newer setup updates in place.
- **`Tinycast-windows-x64.zip`**: the portable exe. Put `Tinycast.exe` anywhere and run it.

Then press <kbd>Alt</kbd>+<kbd>Space</kbd>. Neither is code-signed, so SmartScreen may ask:
*More info → Run anyway*.

The first run writes a commented settings file and registers Tinycast to start with Windows (turn
that off with `launch_at_login = false`, the tray menu, or the *Toggle Launch at Login* command).

If another launcher (Raycast, PowerToys Run, Command Palette) already owns
<kbd>Alt</kbd>+<kbd>Space</kbd>, Tinycast tells you the shortcut could not be registered: quit
that launcher, or pick another shortcut in `[general] hotkey`.

## Keyboard

| Keys | Action |
| --- | --- |
| <kbd>Alt</kbd>+<kbd>Space</kbd> | Open / close the palette |
| <kbd>↑</kbd> <kbd>↓</kbd>, <kbd>PgUp</kbd> <kbd>PgDn</kbd> | Move the selection |
| <kbd>Enter</kbd> | Primary action |
| <kbd>Ctrl</kbd>+<kbd>Enter</kbd> | Secondary action (show in Explorer, copy instead of paste…) |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Enter</kbd> | Run as administrator |
| <kbd>Ctrl</kbd>+<kbd>K</kbd> | All actions for the selected row |
| <kbd>Ctrl</kbd>+<kbd>D</kbd> | Add to / remove from favorites |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>C</kbd> | Copy path / link |
| <kbd>Ctrl</kbd>+<kbd>P</kbd>, <kbd>Shift</kbd>+<kbd>Del</kbd> | Pin / delete a clipboard entry |
| <kbd>Tab</kbd> | Launcher ⇄ clipboard history |
| <kbd>Esc</kbd> | Back, clear the search, collapse, close (in that order) |
| <kbd>Backspace</kbd> on an empty search | Back to the launcher |

## Settings

Everything lives in `%APPDATA%\Tinycast\config.toml`; run **Tinycast Settings** from the palette
to open it. The file is reloaded as soon as you save it. Highlights:

```toml
[general]
hotkey = "Alt+Space"
language = "auto"            # auto | en | es

[appearance]
theme = "system"             # system | dark | light
backdrop = "acrylic"         # acrylic | mica | solid
compact = true

[hotkeys]                    # any command, window command, system action or app
"clipboard-history" = "Ctrl+Shift+Space"
"window:left-half" = "Ctrl+Alt+Left"
"window:right-half" = "Ctrl+Alt+Right"
"window:maximize" = "Ctrl+Alt+Enter"
"system:lock-screen" = "Win+Shift+L"
"app:Visual Studio Code" = "Ctrl+Alt+C"

[aliases]
vs = "Visual Studio Code"

[[quicklinks]]
name = "Search Google"
url = "https://www.google.com/search?q={query}"
keyword = "g"

[[snippets]]
name = "Email"
keyword = ";mail"
text = "me@example.com"
```

Learned state (favorites, ranking, frequent emoji) is in `state.json` and the clipboard history in
`clipboard.json`, next to the settings file. Logs and caches are in `%LOCALAPPDATA%\Tinycast`.

## Resource use

Measured on Windows 11 with the release build: idle CPU is zero (nothing polls; hotkeys, the
clipboard and the keyboard hook are event driven). While the palette is hidden Tinycast hands its
pages back to the OS, so its working set is ~3 MB; while shown it is ~80–100 MB, most of which
is the GPU driver's OpenGL context.

## Build

Requires Rust (stable, MSVC toolchain) and the Visual Studio C++ build tools.

```powershell
cargo test
cargo build --release      # target\release\tinycast.exe
iscc installer\tinycast.iss  # target-dist\installer\Tinycast-Setup-<version>.exe (Inno Setup 6)
```

For development, `TINYCAST_HOME=<folder>` keeps settings, history and caches in that folder and
leaves the login items alone.

## Layout

```
src/
  main.rs            single instance, window creation
  config.rs          the settings file (serde + commented template)
  i18n.rs            English source strings, Spanish table
  theme.rs           design tokens ported from upstream Theme.swift
  search/            LauncherMatch scorer and learned ranking (pure, unit tested)
  features/          catalogs, stores and engines: calculator, window management, clipboard
                     history, emoji, files, quicklinks, snippets, system actions, root search
  platform/          everything Win32: hotkey/clipboard service thread, shell (apps, icons),
                     Direct2D emoji, DWM backdrop, SendInput, registry, WinHTTP
  extensions/        Raycast extensions: manifests, import, node sessions, render tree
  ui/                the palette: rows, rendering, keyboard, icons, tray, Markdown, forms
runtime/             the @raycast/api runtime for Node (built into assets/raycast-runtime.js)
installer/           Inno Setup script for the per-user installer
assets/              icon, manifest, the built runtime
```

## License

AGPL-3.0, like upstream [Tinycast](https://github.com/abue-ammar/tinycast), from which the design,
the ranking and calculator semantics, the window-management rules and the extension runtime are
ported. Third-party notices are in [NOTICE.md](NOTICE.md).
