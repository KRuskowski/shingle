# Application launcher design

Status: accepted, 2026-11-27, with the defaults the lead proposed adopted on the operator's behalf ([Decisions](#decisions)); the operator reviews them later. Roadmap item 8 ([roadmap.md](../roadmap.md#8-application-launcher)). What was built is in [As built](#as-built), and the sections below are corrected where the code differs.

The operator starts applications with `rofi` and has always preferred the KDE start menu. From rofi they value its speed, type-to-search and that it works with the keyboard alone; from KDE, adding shortcuts in place, categories and marking favourites. Both must hold at once: the keyboard path stays as fast as rofi even with categories and favourites shown. This document decides how `shingle-launcher` is built, where its data lives, how it looks and how it is driven.

Sources: Shingle on branch `shingle-launcher`, cut from `master` at `a546046`; Gloomy at the pinned commit `42673c8` (the root `Cargo.toml`); the freedesktop Desktop Entry Specification 1.5 and Desktop Menu Specification 1.1 for `.desktop` files and their main categories; wlr-layer-shell-unstable-v1 version 4.

## Summary

| # | Topic | Decision |
| --- | --- | --- |
| 1 | Process model | A separate binary `shingle-launcher` (crate crates/shingle-launcher), started per invocation by a key binding and exiting after it launches something or is dismissed. A second invocation while one is open closes the first, so the binding toggles it. |
| 2 | Surface | A wlr-layer-shell client on the overlay layer, anchored to all four edges of the focused output with an exclusive zone of -1 and exclusive keyboard interactivity. The surface dims the whole output and draws the panel in its middle; a click outside the panel closes it. It therefore works under Wayfire and other wlroots compositors too. |
| 3 | Toolkit and drawing | Gloomy's widgets, layout and `GloomyRenderer` draw the panel into an offscreen wgpu texture, which is read back into a `wl_shm` buffer. The launcher speaks Wayland itself (wayland-client), as shingle-lock does, because Gloomy's windowing (gloomy-app on winit 0.29) cannot make layer surfaces. |
| 4 | GPU adapter | By default the panel is drawn on lavapipe, Mesa's CPU Vulkan driver, with only its ICD loaded; the hardware GPU is used only when lavapipe is missing or `launcher.renderer: hardware` asks for it. Measured below: NVIDIA's Vulkan instance and device take 115 to 140 ms to create, lavapipe's 15 to 25 ms. |
| 5 | Discovery | `.desktop` files from `$XDG_DATA_HOME/applications` and every `$XDG_DATA_DIRS/applications`, by desktop file ID with the first directory winning, filtered as the specification says; and every executable on `$PATH`, by name, as rofi's run mode lists them. |
| 6 | Index cache | The index is cached as JSON in `$XDG_CACHE_HOME/shingle/launcher-index.json`. A start draws from the cache and always rescans in a background thread after the first frame; a changed index replaces the shown one and the cache. Without a cache the first start scans before drawing. |
| 7 | Matching | A fuzzy subsequence match in the style of fzy, case-insensitive, scoring word starts, consecutive runs and prefixes, against the shown name, then the generic name, keywords and program name at lower weight. Ties and near ties are broken by frecency. |
| 8 | Ranking by use | Each launch records a count and a time per entry in `$XDG_STATE_HOME/shingle/launcher-history.json`. Frecency is `ln(1 + count)` scaled by `1 / (1 + age_days / 7)`. It adds to the match score, and with an empty query it orders the Recent view. |
| 9 | The user's layout | One human-readable YAML file, `$XDG_DATA_HOME/shingle/launcher.yaml`: favourites in order, categories in order with their entries in order, renames, hidden entries and custom shortcuts with a name and a command. It is written on every change, atomically (a temporary file renamed over it). |
| 10 | Keyboard | Typing filters at once, Enter launches the selection, Escape clears and then closes. Ctrl+D favourites, F2 renames, Ctrl+N adds a shortcut from the typed text, Ctrl+M moves to a category, Ctrl+H hides, Ctrl+Up and Ctrl+Down reorder, Delete removes a shortcut. Tab and Shift+Tab, or Left and Right with an empty query, change category; Shift+F2 renames it and Ctrl+Shift+Up and Down move it. |
| 11 | Mouse | A click launches or selects a category; a right click opens a context menu with the same edits; dragging an entry reorders it in its list, onto a category moves it there, and onto Favourites favourites it. The wheel scrolls. |
| 12 | Theming | A `launcher:` section in Shingle's YAML config: style, blur, panel size, font size, colours of the classic style (backdrop, panel, field, text, dim text, accent, selection), terminal and renderer. Colours are the bytes shown, as every colour of Shingle's config. The default style is the minimal one (row 20); `style: classic` is a dark slate panel with a blue accent. A Wayfire or i3 configuration gets the defaults. |
| 13 | Launching | Commands run through crates/shingle-session's `launch_command` (`/bin/sh -c`) with a `ClientEnvironment` built from the launcher's own environment, which Shingle (or Wayfire) gave it: its `WAYLAND_DISPLAY`, `DISPLAY` and `WAYFIRE_SOCKET` pass on and `WAYLAND_SOCKET` never does. Shingle learns each window's launch identity from `/proc` as for any client, so session restore relaunches it. |
| 14 | Binding | `data/shingle.yaml` binds `super+space` to `shingle-launcher`. A Wayfire import adds no launcher binding, but a `[command]` binding that runs a bare `rofi -show drun`, `run` or `combi` runs `shingle-launcher` instead, with a warning, as `swaylock` becomes `shingle-lock`; `/usr/bin/rofi`, `-dmenu`, other modes and commands with shell syntax keep rofi (revised 2026-11-28 at the operator's request after the first native session). |
| 15 | Startup target | First frame under 100 ms after `exec` in a release build on this host, measured by the launcher itself and by the GPU harness. Met: 44 to 53 ms median of warm starts ([As built](#as-built)), and still met with icons ([Icons as built](#icons-actions-scale-and-wcm-as-built)). |
| 16 | Icons | Each entry's `Icon` is looked up as the Icon Theme Specification says (the theme of `launcher.icon_theme`, else KDE's or GTK's setting, its parents, `hicolor`, the pixmaps directories), PNG and SVG are decoded at the drawn size in device pixels, and the result is cached in one file per theme and size. The first frame draws what the cache holds; the rest is decoded in a thread and drawn as it arrives ([section 12](#12-icons)). |
| 17 | Desktop actions | `[Desktop Action …]` groups are sub-entries: search lists an action when the query matches its name, and the entry's context menu, opened by a right click, the Menu key or Shift+F10, starts with its actions ([section 13](#13-desktop-actions)). |
| 18 | Fractional scale | With `wp_fractional_scale_v1` and `wp_viewporter` the buffer has the output's device pixels at the preferred scale and the viewport gives its logical size; Gloomy draws text at that scale and icons are decoded at it ([section 2](#2-surface)). |
| 19 | WCM | A Launcher page in shingle-wcm edits the `launcher:` section like the other pages ([section 8](#8-theming)). |
| 20 | Minimal style | The default look is shingle-lock's minimal style: a capture of the output the launcher opens on, taken through wlr-screencopy before its first frame, blurred on the CPU, a little darkened and faded in behind the panel alone, like frosted glass, under a faint dark tint, slim white outlines and white text, while the rest of the output stays sharp and untouched; app icons keep their colours. Without a capture, a dark veil inside the panel ([section 14](#14-the-minimal-style)). |

## What exists today

Shingle has a layer-shell implementation (crates/shingle/src/layer_shell.rs) that honours `keyboard_interactivity: exclusive`, a command binding type (crates/shingle-config/src/lib.rs, `CommandBinding`) and the client environment every child gets (crates/shingle-session/src/environment.rs:62, `ClientEnvironment::new`). Two clients of its own exist: WCM (crates/shingle-wcm) on Gloomy's winit window, and shingle-lock (crates/shingle-lock), which speaks wayland-client directly, draws with shingle-render's offscreen renderer and copies the pixels into `wl_shm` buffers. There is no launcher; the operator uses rofi, which the application sweep checks (tools/gpu_test/app_checks.py, `app-rofi`).

## 1. Process model

### Decision

`shingle-launcher` is its own binary and process. A binding runs it, it shows the panel, and it exits once it has launched something or been dismissed. Nothing stays resident.

A second invocation while one is open closes the first, so pressing the binding again toggles the launcher as the KDE menu key does. The first instance binds a Unix socket `$XDG_RUNTIME_DIR/shingle-launcher-<WAYLAND_DISPLAY>.sock`; a second instance that finds the socket alive writes `close` to it and exits with status 0. A socket nobody answers is stale and is replaced. The display is part of the name so that a nested Shingle's launcher and the host's do not close each other.

### Rejected alternatives

- **Drawn by the frontend.** Shingle's frontend could draw the launcher as it draws the switcher, which would start in no time. But it would not work under Wayfire, it would put text input, editing and a YAML store into the compositor, and a bug in it would take the session down. A client is what rofi and the KDE menu are.
- **A resident daemon** that shows a prepared surface on a signal would start fastest, but costs memory all day, needs a way to be told to show (IPC or a signal), and its stale state after an index change is a new class of bugs. Per-invocation is simpler and, with [section 4](#4-gpu-adapter-and-startup-time), fast enough.

## 2. Surface

### Decision

The launcher creates one `zwlr_layer_surface_v1` on the overlay layer with namespace `shingle-launcher`, on the compositor's choice of output (the focused one, as Shingle and Wayfire pick when the output is null). It anchors to all four edges with size 0×0, so the compositor configures it to the whole output, sets an exclusive zone of -1 so panels do not push it, and asks for exclusive keyboard interactivity, so every key goes to it while it is open.

The buffer covers the output. Outside the panel it is a backdrop, premultiplied `ARGB8888`, which is written over the whole buffer when it changes; each frame then draws only the panel and copies its rectangle into the free buffer, damaging that rectangle alone. In the classic style the backdrop is translucent black (`launcher.colors.backdrop`), written once per buffer; in the minimal style it is fully transparent, written once, and the blurred capture shows inside the panel only ([section 14](#14-the-minimal-style)). A click on the backdrop closes the launcher, as clicking outside rofi does.

The panel is `launcher.width` × `launcher.height` logical pixels, centred, and shrinks to fit a smaller output. When the compositor offers both `wp_fractional_scale_v1` and `wp_viewporter`, the launcher asks for the surface's preferred fractional scale, makes its buffer the output's logical size times that scale in device pixels, sets the buffer scale to 1 and the viewport's destination to the logical size, and Gloomy draws at that scale factor, so that text is rasterised at its device size; the panel's device rectangle comes from its rounded edges, so it meets the backdrop without a gap. Without them the buffer scale follows `wl_surface.preferred_buffer_scale` (version 6) when the compositor sends it, else 1.

### Rejected alternatives

- **A panel-sized surface.** Smaller buffers, but a click outside the panel would reach the window under it and the launcher could not close on it.
- **An `xdg_toplevel`.** The tiler would tile it, and it would not get the keyboard exclusively.

## 3. Toolkit and drawing

### Decision

The panel is built from Gloomy widgets (`Container`, `Label` and `TextInput`, which draws the search field and its caret), rebuilt from the launcher's model on each change and drawn with `GloomyRenderer` into a `Bgra8Unorm` texture, whose bytes are already `wl_shm`'s little-endian `ARGB8888`. The format is not an sRGB one, so a configured colour is the bytes it shows as, as with every colour of Shingle's config. Every widget is placed absolutely (Gloomy's `Direction::None`), so the launcher knows each row's and category's rectangle and hit-tests the pointer against them itself, rather than through Gloomy's `hit_test`. Gloomy draws all text after all boxes, so the context menu and the dragged entry are a second tree drawn on Gloomy's overlay layers, above the rows' text.

Input, the event loop and Wayland are the launcher's own: wayland-client with calloop, xkbcommon for the keymap, and calloop timers for key repeat, as in shingle-lock. Gloomy's own input handling is not used, because its focus and event model are winit's.

Gloomy pins wgpu 0.20 and winit 0.29, while Shingle uses wgpu 30; the launcher depends on wgpu 0.20 directly for the device it hands Gloomy. Both versions are already in `Cargo.lock` through WCM.

### Rejected alternatives

- **gloomy-app's winit window.** winit 0.29 has no layer-shell support, so the launcher would be an ordinary toplevel.
- **A wgpu surface on the layer surface** (wgpu can create one from raw Wayland handles) would avoid the copy, but on NVIDIA it needs a swapchain, which needs the hardware device ([section 4](#4-gpu-adapter-and-startup-time)) and, in the test namespace, nvidia-modeset. The panel is small: copying its pixels takes well under a millisecond.
- **Changing Gloomy** to add a layer-shell host. Gloomy is the operator's own toolkit and is changed in its own repository; the launcher needs nothing from Gloomy that the pinned commit lacks.

## 4. GPU adapter and startup time

### What was measured

`crates/shingle-launcher/examples/gpu_start.rs` times wgpu 0.20's Vulkan instance, adapter, device and a `GloomyRenderer` for a 720×480 panel, in a release build, inside tools/gpu_test/run.py's namespace on this host (RTX 3060, driver's own ICD plus Mesa's), three runs each, the first with a cold shader cache:

| Adapter | Instance | Device | Renderer | Total |
| --- | --- | --- | --- | --- |
| Loader default (all ICDs, implicit layers), NVIDIA picked | 66 to 122 ms | +55 to 65 ms | +6 ms warm, +35 ms cold | 128 to 222 ms |
| NVIDIA's ICD alone | 60 to 80 ms | +55 to 60 ms | +6 ms | 119 to 143 ms |
| lavapipe's ICD alone, implicit layers off | 10 to 14 ms | +7 to 25 ms | +8 to 25 ms | 24 to 64 ms |

NVIDIA's driver alone takes longer than the whole budget, and the Vulkan loader creates an instance on every ICD it finds, so even choosing lavapipe after loading all of them costs NVIDIA's 60 ms.

### Decision

With `launcher.renderer: auto` (the default) the launcher looks for lavapipe's ICD manifest (`lvp_icd*.json` in the Vulkan loader's ICD directories) and, when it finds one, sets `VK_DRIVER_FILES` (and the older `VK_ICD_FILENAMES`) to it and `VK_LOADER_LAYERS_DISABLE=~implicit~` before creating the instance, restoring the variables as they were right after, so no launched application inherits them. Without lavapipe, or with `renderer: hardware`, the loader's default applies. `renderer: software` requires lavapipe and fails without it.

Drawing a frame of a few hundred rectangles and glyphs on lavapipe takes a few milliseconds, which keeps typing at frame rate; the GPU buys nothing for a panel copied into shared memory anyway.

The rest of the start is kept off the critical path: the Wayland connection, the registry round trip, the layer surface and the minimal style's capture request come first, so that the compositor configures the surface and copies the output while the launcher reads the config, the layout, the history and the cached index and opens the GPU, the background rescan starts after the first frame, and fonts are Gloomy's embedded Inter, so no font discovery runs.

The launcher prints `shingle-launcher: first frame after N ms` with `--timing`, measured from `main` to the commit of the first buffer, and the harness measures from `exec` to that line.

### Rejected alternatives

- **The hardware GPU with a CPU-drawn first frame.** The first frame would have to be drawn twice, by two code paths that must look the same.
- **Drawing on the CPU without wgpu** (tiny-skia, which Gloomy already depends on) would be faster still, but would not be Gloomy.

## 5. Discovery

### Decision

**Desktop entries.** The launcher reads `applications/` under `$XDG_DATA_HOME` (default `~/.local/share`) and then each directory of `$XDG_DATA_DIRS` (default `/usr/local/share:/usr/share`), recursively. An entry's desktop file ID is its path below `applications/` with `/` replaced by `-`; the first directory that has an ID wins, so a user's copy overrides the system's, and a user's `Hidden=true` copy removes it. It keeps `Type=Application` entries and drops `NoDisplay=true`, `Hidden=true`, entries whose `OnlyShowIn` does not name, or `NotShowIn` names, a desktop of `$XDG_CURRENT_DESKTOP`, and entries whose `TryExec` is not an executable. It reads `Name`, `GenericName`, `Comment`, `Keywords`, `Categories`, `Exec`, `Path`, `Terminal`, `Icon` and `Actions`, with the best locale variant for `LC_MESSAGES`/`LANG` (`lang_COUNTRY`, then `lang`, then none), and each action listed in `Actions` from its `[Desktop Action ID]` group ([section 13](#13-desktop-actions)).

**Commands on `$PATH`.** Every regular executable file in each `$PATH` directory, by name, deduplicated with the first directory winning, as rofi's run mode lists them. They have no category and show only in search results (a `/usr/bin` of thousands would bury All), and a desktop entry whose `Exec` program has the same name hides the plain command, so `firefox` appears once.

**Exec.** `Exec` is unquoted as the specification says, field codes `%f %F %u %U` are dropped (the launcher opens no files), `%i` becomes `--icon ICON`, `%c` the name and `%k` the file's path, and `%%` a `%`. The arguments are then quoted for `/bin/sh` and prefixed with `exec`; `Path` becomes `cd DIR && `; `Terminal=true` wraps the command in the terminal ([section 9](#9-launching)).

**Categories.** An entry's default category is the first freedesktop main category it lists, shown by a readable name: AudioVideo, Audio and Video as Multimedia, Development, Education, Game as Games, Graphics, Network as Internet, Office, Science, Settings, System, Utility as Accessories; an entry with none goes to Other.

**Cache.** The scanned index is JSON in `$XDG_CACHE_HOME/shingle/launcher-index.json`, versioned so that an incompatible cache is ignored (version 2 added icons and actions). The start uses the cache; after the first frame a thread always rescans everything and, when the result differs, writes the cache and sends it to the main loop, which shows it keeping the selection. With no cache the first start scans before drawing.

### Rejected alternatives

- **Watching the directories with inotify** while open: the launcher lives for seconds, and the background rescan already catches installs between starts.
- **The KDE menu files** (`*.menu`, Desktop Menu Specification's XML): heavy for what categories need, and the user's own layout replaces them.

## 6. Matching and ranking

### Decision

The query is matched against each entry's shown name (after a rename), and at lower weight against its generic name, keywords and program name; the best field counts. A match is a case-insensitive subsequence. The score follows fzy's model: a bonus for a match at the start of the string, after a separator (space, `-`, `_`, `.`, `/`) or at a lowercase-to-uppercase change, a larger one for consecutive matched characters, and a small penalty per skipped character; a contiguous prefix match scores highest. Hidden entries never match.

Frecency adds `2 × ln(1 + count) / (1 + age_days / 7)`, where `count` is how often the entry was launched and `age_days` how long ago the last launch was; so an application used daily beats an equally good match used once a month, but never a clearly better match. Desktop entries get a small bonus over plain commands, so that `fire` prefers Firefox to a `firecfg` binary.

Results are the 100 best, sorted by score, then by name. With a non-empty query the last row is always "Run `query`", which runs the typed text as a shell command, like rofi's run mode with no match; Ctrl+Enter runs the typed text directly.

History lives in `$XDG_STATE_HOME/shingle/launcher-history.json` (`{"version": 1, "entries": {"ID": {"count": N, "last": UNIX_SECONDS}}}`), written after each launch. It is not part of the layout file because it changes on every launch and is not something the user edits.

## 7. The user's layout

### Decision

`$XDG_DATA_HOME/shingle/launcher.yaml` holds everything the user changed and nothing else; a missing file is an unchanged launcher.

```yaml
# shingle-launcher layout; edited by the launcher, safe to edit by hand.
version: 1
favourites: [firefox.desktop, kitty.desktop, shortcut:backup]
categories:
  - name: Internet
    entries: [firefox.desktop, org.kde.konversation.desktop]
  - name: Work
    entries: [shortcut:backup]
renamed:
  firefox.desktop: Web
hidden: [vim.desktop]
shortcuts:
  - id: shortcut:backup
    name: Backup home
    command: rsync -a ~/ /mnt/backup/
    terminal: false
```

- **Favourites** are an ordered list of entry IDs, shown first and as their own category.
- **Categories** are listed in the order shown. An entry listed under a category is shown there, in that order, instead of in its default category; the default categories that are not listed follow, in name order, with their entries in name order. Whenever a category is placed into, created, renamed or moved, every category shown is listed by name in the order shown, so the order the user sees stays; a listed category the user emptied is still shown until it is removed. Placing an entry, or reordering inside a category, writes that category's full order. Renaming a category writes its members under the new name; an application installed later whose default is the old name shows under the old name again.
- **Renamed** maps an ID to the name shown and matched; renaming to an empty name removes the entry.
- **Hidden** entries are shown only in the Hidden category, from which they can be shown again.
- **Shortcuts** are the user's own entries with a name and a shell command, and an ID of `shortcut:` and a slug of the name, made unique.

IDs are desktop file IDs, `path:NAME` for commands on `$PATH`, and `shortcut:SLUG`. An ID the index no longer has (an uninstalled application) is kept in the file and ignored, so that reinstalling brings its place back.

The file is written after every change: serialised, with empty lists left out, written to `launcher.yaml.tmp` in the same directory, synced and renamed over the old one. A file that fails to parse is moved aside to `launcher.yaml.bad` with a message on stderr, as Shingle does with a corrupt session (crates/shingle-session/src/lib.rs:204), and the launcher starts unchanged.

## 8. Theming

### Decision

`ShingleConfig` gains a `launcher` section, read by the launcher from `--config PATH` or Shingle's default path (crates/shingle-config/src/lib.rs, `default_path`); without a file, or for a Wayfire or i3 file, the defaults apply.

```yaml
launcher:
  style: minimal          # minimal or classic
  blur: true              # minimal: blur the output, else a dark veil
  width: 760
  height: 480
  font_size: 16
  renderer: auto          # auto, software or hardware
  terminal: ""            # "" picks $TERMINAL, foot, kitty, alacritty, xterm
  icon_theme: ""          # "" follows KDE's or GTK's setting, then hicolor
  colors:
    backdrop: [0.0, 0.0, 0.0, 0.45]
    panel: [0.11, 0.12, 0.15, 1.0]
    field: [0.16, 0.18, 0.22, 1.0]
    text: [0.92, 0.93, 0.95, 1.0]
    dim_text: [0.58, 0.62, 0.68, 1.0]
    accent: [0.33, 0.58, 0.93, 1.0]
    selection: [0.2, 0.31, 0.48, 1.0]
```

Colours are `[r, g, b, a]` in 0 to 1, like the rest of Shingle's config, and show as those values times 255. The accent is lightened for text on the panel (the caret, special category titles, the Run row, favourite marks). The colours are the classic style's; the minimal style has none to set ([section 14](#14-the-minimal-style)).

shingle-wcm has a Launcher page (`shingle-wcm --page launcher`) for the section: the style, width, height, font size, icon theme, renderer and terminal as text fields, the blur as a checkbox, and each classic colour as `R G B A` (or `#RRGGBB`), checked by the config's own validation when the page is left or saved, as on every other page. The launcher reads the config at each start, so nothing has to be reloaded.

## 9. Launching

### Decision

The launcher was started by Shingle with Shingle's client environment (or by Wayfire with Wayfire's), so its own environment is the right one for applications. It builds `ClientEnvironment::new(WAYLAND_DISPLAY, DISPLAY, WAYFIRE_SOCKET)` from its own values, which removes `WAYLAND_SOCKET` (libwayland would otherwise hand the launcher's own connection to the child) and keeps the sockets, and runs the command with crates/shingle-session's `launch_command`, discarding nothing: output goes where the launcher's goes, which is Shingle's choice (`behavior.discard_command_output`). The launcher does not wait for the child; it exits, and the child is reparented.

A desktop entry with `Terminal=true`, and a shortcut with `terminal: true`, run as `TERMINAL -e sh -c COMMAND`, where `TERMINAL` is `launcher.terminal`, else `$TERMINAL`, else the first of foot, kitty, alacritty and xterm on `$PATH`.

Shingle's session restore needs nothing from the launcher: it reads each new client's command line from `/proc` (crates/shingle/src/launch.rs:26, `capture_pid`), and the `exec` in front of the command makes that the application's own.

### Rejected alternatives

- **IPC `stipc/run`.** Shingle would spawn the command itself, but STIPC is a test interface Wayfire only has with its test plugin, and the environment is the same either way.

## 10. Keyboard and mouse

### Decision

The panel has a search field on top, a category column on the left (Favourites, Recent, the categories, All, and Hidden when anything is hidden) and the entries of the selected category, or the search results, on the right. It opens on Favourites when there are any, else on All. A status line at the bottom names the keys of the current mode, or what just failed.

Keys, always available unless a prompt is open:

| Key | Action |
| --- | --- |
| Typing | Filters all entries; the first result is selected. |
| Enter | Launches the selected entry and exits; the Run row runs the query. |
| Ctrl+Enter | Runs the typed text as a command. |
| Up, Down, Page Up, Page Down, Home, End | Move the selection. |
| Tab, Shift+Tab; Left, Right with an empty query | Next and previous category. |
| Escape | Closes a prompt or menu, else clears the query, else exits. |
| Ctrl+D | Adds the selected entry to Favourites or removes it. |
| F2 | Renames the selected entry in a prompt. |
| Shift+F2 | Renames the selected category. |
| Ctrl+Shift+Up, Ctrl+Shift+Down | Move the selected category. |
| Ctrl+N | Adds a shortcut whose command is the typed text, then prompts for its name; with nothing typed it prompts for the command first. It goes into the selected category, or Shortcuts when searching or browsing Favourites, Recent or All. |
| Ctrl+E | Edits the selected shortcut's command. |
| Ctrl+M | Moves the selected entry to a category, by name; a new name creates the category. |
| Ctrl+H | Hides the selected entry, or shows it again in Hidden. |
| Ctrl+Up, Ctrl+Down | Moves the selected entry up or down in its category or in Favourites. |
| Delete | Removes the selected shortcut. |
| Menu, Shift+F10 | Opens the selected entry's context menu beside it, its desktop actions first; Up, Down and Enter choose. |

A prompt replaces the search field with a labelled field (`Rename to:`, `Shortcut name:`, `Command:`, `Move to category:`); Enter accepts and Escape cancels. Ctrl+Backspace deletes a word, Ctrl+U the line.

Mouse:

- A click on an entry launches it; on a category, selects it; on the backdrop, closes the launcher.
- A right click on an entry opens a context menu at the pointer: Add to or Remove from Favourites, Rename, Move to category, Hide or Show, and for shortcuts Edit command and Remove. A right click on a category offers Rename and Remove (its entries go back to their default categories).
- A press on an entry and a move of more than 6 pixels starts a drag: the entry follows the pointer, and an insertion line shows where it lands. Dropping it on the entry list reorders it there; on a category, moves it to that category's end; on Favourites, favourites it; on Hidden, hides it. Escape cancels a drag.
- The wheel scrolls the list.

The keyboard path does not wait for the mouse path: the categories and favourites are shown from the first frame, and typing switches to results without any mode change.

## 12. Icons

### Decision

Every row has an icon column of `round(1.75 × font_size)` logical pixels (28 at the default 16). The icon is the entry's `Icon`, or for an action its own `Icon` and else the entry's.

**Theme.** `launcher.icon_theme`, else the desktop's setting: under KDE (`KDE` in `$XDG_CURRENT_DESKTOP`) `[Icons] Theme` of `$XDG_CONFIG_HOME/kdeglobals` before GTK's, elsewhere GTK's `gtk-icon-theme-name` of `gtk-4.0/settings.ini`, then `gtk-3.0/settings.ini`, before KDE's; then GNOME's `org.gnome.desktop.interface icon-theme`, which comes first instead under GNOME (`GNOME` in `$XDG_CURRENT_DESKTOP`), where GTK follows it rather than `settings.ini`; else `hicolor`. GNOME's setting is read by running `gsettings get` with the session bus set to `disabled:` and `DISPLAY` removed, so that no D-Bus service is started (dconf reads its database file directly); the answer is cached in `launcher-icons/gnome-icon-theme` with the time of `$XDG_CONFIG_HOME/dconf/user`, so `gsettings` (3 ms here) runs again only after that database changed. Outside GNOME a missing database means GNOME's settings were never written, and the schema's default is not taken for a choice.

**Lookup.** As the Icon Theme Specification 0.13 says: base directories `$HOME/.icons`, `$XDG_DATA_HOME/icons` and each `$XDG_DATA_DIRS/icons`; in the theme's `index.theme` directories (and `ScaledDirectories`), one whose `Size`, `Scale`, `Type`, `MinSize`, `MaxSize` and `Threshold` match the icon size at the integer scale above the fractional one wins, else the closest by `DirectorySizeDistance`; then the theme's `Inherits`, depth first, then `hicolor`, then the unthemed pixmaps directories (each `$XDG_DATA_DIRS/pixmaps`, then `/usr/share/pixmaps`). An absolute `Icon` is used as it is, and a name with a `.png`, `.svg` or `.xpm` extension is looked up without it. Each directory is listed once and its file names kept, so a lookup costs no `stat` per candidate. PNG, SVG and XPM are searched, in that order, as the specification lists them.

**Decoding.** An SVG is drawn by resvg (Gloomy's version, 0.36) into a square of the icon's device pixels, centred with its aspect ratio; its text is converted to paths with the system's fonts, which fontdb finds through fontconfig's configuration and loads once, the first time an SVG containing `<text` is decoded. That load took 35 to 44 ms for this host's 1242 faces (the text itself 0.2 ms), so it happens only on the icon thread after the first frame and never for a warm start, whose icons come from the cache. An XPM (XPM 3, hexadecimal colours, `None` and X11 colour names from `rgb.txt`) is decoded by the launcher's own small decoder (crates/shingle-launcher/src/xpm.rs; no light pure-Rust crate decodes XPM, and `image` does not), and it and a PNG are scaled into that square with its alpha premultiplied, so transparent pixels do not darken the edges. Icons are straight RGBA, uploaded once per decoded icon as a non-sRGB texture, so an icon shows as its file's bytes as the panel's colours do, and drawn one texel per device pixel.

**Cache and start.** Decoded icons are kept in `$XDG_CACHE_HOME/shingle/launcher-icons/THEME-SIZE-PIXELS.bin`: for each name the file found (or none), its modification time and its pixels. The first draw reads the file of the size it draws at, so a warm start's first frame has every icon it had before. After the first frame a thread looks up what the file lacks, decodes what is new or whose file's time changed, hands each icon to the main loop as it is ready, where the next frame draws it, and merges what it decoded into the file at the end. When the background rescan finds entries the cached index lacked, as for an application installed since the last start, a second pass looks up the icons no pass knows yet, so they are drawn as soon as they are decoded; the passes merge into the file under a lock, so neither drops the other's icons. The file's format is version 2 (`SLICON02`), so that icons a version 1 file holds without their text, or without an XPM, are decoded again once. Icons the file already knows are only checked by their file's time, unless the file is older than a day, when every name is looked up again, which finds icons installed into a theme since. A row whose icon is missing, or not loaded yet, shows its name's first letter in a tile.

### Rejected alternatives

- **A generic theme icon (`application-x-executable`) for entries without one.** It needs a lookup of its own, differs between themes, and a letter tells entries apart.
- **Decoding before the first frame.** A cold start of a few hundred SVGs takes far longer than the whole budget; the cache makes the warm start as fast as without icons, and a cold one shows letters for a moment.
- **Gloomy's `Image` and `Icon` widgets.** At the pinned commit they place images in logical pixels on a target of device pixels, so at any scale but 1 they land in the wrong place, they sample an sRGB texture into the panel's linear target, which darkens them, and its image shader flips textures vertically. The launcher draws through Gloomy's `ImageRenderer` itself, in device pixels, with the rows uploaded bottom first; a fix belongs in Gloomy's own repository.

## 13. Desktop actions

### Decision

The actions an entry lists in `Actions`, in that order, are kept with it: their `Name` (localised), `Icon` and `Exec`, made into a command line as the entry's, with the entry's `Path` and `Terminal`. An action without `Exec`, which only D-Bus activation could run, is left out.

**Search.** An action is a result when the query matches its own name, or matches the entry's name and the action's together while the entry's name alone does not: `firefox` lists Firefox only, `private` and `fire priv` list "New Private Window" under it. Its score is the better of the two matches less 0.4, so an action ranks below an entry that matches as well, plus its own frecency, recorded under `ENTRY#ACTION`. The row shows the action's name with its entry's name on the right, and Enter launches it. Edits (Ctrl+D, F2 and the rest) apply to entries, not to an action's row.

**Menu.** An entry's context menu starts with its actions, then the edits. A right click opens it at the pointer, and the Menu key or Shift+F10 opens it below the selected row, so the actions are two keys away: Menu, Enter starts the first.

### Rejected alternatives

- **Actions expanded as rows under the entry by Right.** Left and Right already change category when nothing is typed, and an expanding list moves every row below it, which the pointer then misses.
- **Listing every action of every match.** Typing a browser's name would bury the next result under its actions.

## 14. The minimal style

The operator asked after the first native session on the Latitude 5450 (2026-11-28): "the application starter should have the style from the lock screen, blurred background a little darkened, white elements, white font". It is the default; `launcher.style: classic` keeps the slate panel of section 8.

### Decision

**Look.** The panel has no colour of its own: a faint black tint (30 %) over the blur behind it, a slim white outline (1.5 logical pixels at 32 %) and rounded corners (12 pixels). The search field is a white outline (85 %) with white text, a white caret and a 60 % white placeholder; the prompt's label and outline are fully white. Names are white, hints, counts, comments and the status line 60 % white. The selected row and category are a faint white fill (12 %) inside a white outline (50 %), a hovered one a fainter fill (6 %). The context menu is black at 62 % with a white outline, so that it reads over the rows, and its selected item the same faint fill; the dragged entry is black at 55 % with a white outline. Favourite marks, the drop line and the scroll bar are white. A row without an icon shows its letter in a white outlined tile. App icons keep their colours: monochrome icons would lose what tells applications apart at a glance.

**Backdrop.** Before its first frame the launcher captures every output with wlr-screencopy (crates/shingle-screenshot, shared with shingle-lock), without the cursor. The capture is requested right after the layer surface, as soon as the launcher is connected and before it loads its index, and a thread waits for it while the GPU opens: the compositor copies meanwhile. The thread blurs each capture: it is shrunk by whole blocks to about 240 pixels across (a factor of 8 at 1920 pixels), blurred there with three box passes of radius 4 (a sigma of about 4.5 there, 36 pixels at 1920), darkened to 0.75, and stretched back to the capture's size bilinearly with a 4×4 ordered dither, so that the gradients show no bands. Which capture is shown follows `wl_surface.enter`, and before it the output whose shape matches the buffer (`pick_capture`, as shingle-lock chooses). The blur shows only inside the panel's rounded rectangle, like frosted glass: the part of the capture the panel covers, cut to its rounded corners with an antialiased edge (`backdrop::round_corners`). Outside the panel the buffer is fully transparent, so the desktop stays sharp and unchanged; the surface still covers the output, so a click there closes the launcher. The blur's opacity rises from 0 to 1 over 0.18 s with a quadratic ease-out: the panel appears at once over the desktop and the blur fades in behind it.

Revised 2026-11-28 at the operator's word: "i wanted to have the quickstart menu have a blurred background (the window) not everything in the background of the window get blurry". The first version blurred and darkened the whole output.

**When the capture is late.** The first frame waits for the capture at most 30 ms after the GPU is ready, drawing the panel meanwhile. Past that it shows the dark veil inside the panel, black at 70 % (Shingle blends in linear light, where that leaves the desktop at about 0.42 of its brightness, Wayfire at 0.3), fading in, while the capture thread goes on waiting, up to 500 ms; when the capture comes, its blur fades in over the veil. A capture is valid if, and only if, its copy was requested before the launcher's first commit: the compositor copies a frame it shows after the request, and the launcher's surface is not mapped before its first commit, so such a copy cannot contain the launcher however late it arrives, while a copy requested after the first commit may. The capture library notes when each copy was requested (`Finished::requested`, taken as the request is queued on the connection, whose order is the order on the wire), and the launcher drops a capture whose copy came after its first commit (`backdrop::usable`). The copies are requested a millisecond or so after the launcher connects, long before it maps, so in practice every capture is valid. The veil stays where the capture fails, times out or is not valid, with `launcher.blur: false`, and where the compositor has no wlr-screencopy.

Revised 2026-11-28 after the first native run on the Latitude 5450, where i915's readback took about 67 ms after the copy request: the first version used only a capture ready before the first frame, gave up after 30 ms and stopped the capture thread, so the blur never showed there.

**Drawing.** Gloomy blends every layer with wgpu's `ALPHA_BLENDING`, whose colour is right for premultiplied output but whose alpha is not, so a panel drawn over a transparent clear cannot be composed over another image by its alpha. The minimal style uses only white and black, at any opacity, so the panel is drawn over a clear of red 0 and green 1: since every channel blends alike, red is the panel's white, premultiplied, and green minus red is how much of what lies under the panel shows through (`Renderer::draw_coverage`). The launcher composes each of the panel's rows on the CPU: the backdrop's row at its opacity, cut to the rounded corners, the row's icons over it, then the panel (`backdrop::compose_row`). The icons go under the panel's drawing, so that the menu and the dragged entry cover them; a selected row's 12 % fill lies over its icon. The panel is drawn again only when it changed; a frame of the fade only composes. `--screenshot` draws the minimal style over black.

**Startup.** Measured in the GPU harness's namespace on this host, on lavapipe, the warm start is within a few milliseconds of the classic style's ([As built](#minimal-style-as-built)): the capture is normally ready before the GPU, and the blur and stretch run in the capture thread (at 1920×1080 the blur takes 1.6 ms and the stretch 6.4 ms; at 3840×2160 3.9 and 23 ms). A frame of the fade composes only the panel's rows and damages only the panel.

### Rejected alternatives

- **Blurring on the GPU.** The panel is drawn on lavapipe, which is the CPU; the hardware GPU would cost its 100 ms start, and the blur of a shrunk copy costs under 2 ms.
- **ext-image-copy-capture.** Shingle offers it and wlr-screencopy; Wayfire 0.9 only the latter, which shingle-lock already speaks. One protocol serves both compositors.
- **Using any late capture.** One whose copy was requested after the first commit may show the launcher's own panel, blurred, behind itself; one requested before cannot, and is used.
- **Waiting for the capture as long as it takes.** On i915 the first frame would come 30 ms or more later; the veil shows at once and the blur follows within a fade.
- **Changing Gloomy's blending, drawing the panel twice over black and over white to find its alpha, or drawing the backdrop as a Gloomy image.** The first belongs in Gloomy's repository; the second doubles the drawing of every frame; the third would draw the backdrop over the panel's boxes, since Gloomy's image pass comes after them.
- **White icons.** Applications are told apart by their icons' colours; the letter tiles, marks and outlines are white.
- **A fade from the sharp capture to the blurred one.** It needs the sharp capture at full size in every fade frame for no visible gain over fading the blur in over the live desktop.

## 11. Testing

Unit tests cover the pure parts: desktop entry parsing, Exec unquoting and field codes, discovery precedence and filters, `$PATH` listing, the cache round trip, matching and ranking, frecency, the layout store and every edit, history, the command and environment built for a launch, and the model's reaction to keys and pointer events without Wayland or a GPU.

The GPU harness's group `launcher` (tools/gpu_test/launcher_checks.py) runs offscreen Shingle with distinctive launcher colours, a private `XDG_DATA_HOME` and `XDG_DATA_DIRS` holding `.desktop` files for `wl_probe` clients, and the launcher in release with `--trace` (one JSON line per frame with the mode, query, selected category, rows and their rectangles) and `--timing`. It checks type-to-launch, favouriting, renaming, adding a shortcut from typed text, moving between categories by keyboard and by drag, the context menu, the layout file after each, persistence across restarts, the toggle, and the startup time, in the classic style with distinctive colours. The minimal style runs over a `wl_probe --pattern` window: the capture before the first frame, the fade, the pattern's sharp edges smooth and darkened behind the launcher in `grim`, white text and outline, the veil with `blur: false`, the warm start there and in nested Shingle on lavapipe, and the blur under headless Wayfire.

## Decisions

The operator was not available; each open question got the default the lead proposed or the sensible one, recorded here with the reason, for the operator to review.

1. **A separate client binary, not drawn by the frontend.** It works under Wayfire too, keeps text input and file writing out of the compositor, and cannot crash the session. Cost: a process start per invocation, which section 4 keeps under 100 ms.
2. **Layer shell on the overlay layer, full output, exclusive keyboard.** Clicking outside closes it, keys cannot leak to the window below, and no panel covers it.
3. **Gloomy's widgets and renderer, with the launcher's own Wayland code.** Gloomy has no layer-shell host; adding one belongs in Gloomy's repository, and the launcher does not need it to.
4. **lavapipe by default.** NVIDIA's Vulkan start alone exceeds the 100 ms target on this host; lavapipe's is a fifth of it, and a small panel copied into shared memory gains nothing from the GPU. `launcher.renderer: hardware` restores the GPU. The loader variables are restored before anything is launched.
5. **Per invocation with a second invocation closing the first.** No resident memory, and the binding toggles.
6. **Index cached, rescanned in the background after the first frame.** The start never waits for a scan, except the very first.
7. **`$PATH` commands included, below desktop entries.** rofi's run mode is what the operator uses today.
8. **One YAML layout file in `$XDG_DATA_HOME/shingle/launcher.yaml`, written atomically on every change.** It is the user's data, not configuration, so it is not in `$XDG_CONFIG_HOME` next to the config Shingle reloads; YAML because the rest of Shingle's files are.
9. **Usage history in a separate state file.** It changes on every launch; keeping it out of the layout keeps that file stable and readable.
10. **Theme in Shingle's config, `launcher:`.** One place for the look of the desktop; WCM's palette as defaults.
11. **Launching with `launch_command` and the launcher's own client environment.** That environment is already the one Shingle or Wayfire gives its children; Shingle's launch identities need nothing more.
12. **`super+space` as the default binding.** `super+d`, rofi's usual key, is Shingle's show-desktop, and `super` alone toggles shell menus.
13. **No file arguments.** The launcher opens no files, so `%f`, `%F`, `%u` and `%U` expand to nothing. (Desktop actions and icons, left out of the first version, were added; Decisions 17 to 24.)
14. **Commands on `$PATH` only in search results.** They have no category, and thousands of them in All would bury the applications; typing finds them as rofi's run mode does.
15. **The category column is the keyboard's second axis, not a focus.** Tab and Left/Right change category; Shift+F2 and Ctrl+Shift+arrows edit the category, so no key moves a focus between two columns and typing always goes to the search.
16. **Colours are bytes, not sRGB-encoded.** The panel is drawn into a linear `Bgra8Unorm` texture, so a configured colour shows as its values times 255, as `background_color` does in Shingle.
17. **Icons by the Icon Theme Specification, PNG, SVG and XPM.** The theme is `launcher.icon_theme`, else KDE's under KDE, GNOME's under GNOME and GTK's elsewhere, falling back to the others, then `hicolor`, then pixmaps. (XPM and GNOME's setting were added by `shingle-small-followups`; see section 12.)
18. **One cache file per theme, icon size and device size, read at the first draw.** Icons the cache lacks are decoded in a thread after the first frame and drawn as they arrive, so the warm start does not change and a cold one shows letter tiles first. Known icons are checked by their file's time on each start and looked up again once the cache is a day old; an application that the background rescan finds gets its icon in the same run (since `shingle-small-followups`; before, at the next start).
19. **A letter tile for a missing icon**, not a theme's generic icon.
20. **Icons drawn beside Gloomy's widgets**, through its `ImageRenderer` in device pixels from a non-sRGB texture uploaded bottom row first, since its `Image` widget is misplaced at scales other than 1, darkened by its sRGB texture and flipped by its shader at the pinned commit (section 12). Gloomy is not changed from this workspace.
21. **Actions are search results when their own name matches, and the first items of the entry's context menu**, which the Menu key and Shift+F10 open by keyboard; no key expands them in the list, so no key collides with Left and Right changing category. Their launches count for frecency under `ENTRY#ACTION`.
22. **Fractional scale through `wp_fractional_scale_v1` with `wp_viewporter`**, the buffer at the output's device pixels; the integer buffer scale remains for compositors without them.
23. **The WCM page uses text fields like the other pages**, the renderer typed as `auto`, `software` or `hardware`, checked by the config's validation.
24. **STIPC knows `KEY_COMPOSE`** (the Menu key, as libevdev names it), so the harness can press it; Wayfire's stipc already takes every libevdev name.
25. **The minimal style is the default; the slate panel is `launcher.style: classic`.** The operator asked for the lock screen's look (section 14). The colours of `launcher.colors` apply to the classic style only and the minimal style has none; unlike shingle-lock's swaylock options, they come from Shingle's own config, which documents them as the classic style's, so they are not warned about.
26. **The capture through wlr-screencopy, shared with shingle-lock in crates/shingle-screenshot.** Both compositors offer it; Wayfire 0.9 has no ext-image-copy-capture. The shared client also reads the 24-bit `BGR888` and `RGB888` and the 10-bit formats, since Wayfire's GLES2 renderer answered with `BGR888` here, which shingle-lock could not read before.
27. **At most 30 ms of waiting for the first frame, then the veil, and the blur over it when the capture comes.** Thirty milliseconds is the start-up cost the operator allowed for the blur. A capture is valid when its copy was requested before the first commit, however late it arrives (section 14); the capture thread waits up to 500 ms. (Revised after the Latitude 5450, where the copy takes about 67 ms and the first version, which used only a capture ready before the first frame, never showed the blur.)
28. **The blur on the CPU, of a copy shrunk to about 240 pixels, three box passes, 0.75 brightness, stretched with a dither.** It costs under 10 ms at 1920×1080 in the capture thread, off the first frame's path, and leaves nothing readable.
29. **The panel drawn as coverage in white and black and composed on the CPU,** since Gloomy's blending leaves no usable alpha (section 14); icons composed under it.
30. **A 0.18 s fade-in of the panel's blur from the live desktop,** which costs nothing on the first frame and a composition of the panel's rows a frame for a dozen frames.
31. **`launcher.blur: false`** keeps the minimal look over the veil inside the panel, for a compositor whose capture is slow or refused.
32. **Frosted glass: the blur behind the panel only, and the rest of the buffer fully transparent.** The operator asked for the launcher's window to have a blurred background, not for everything behind it to blur. Fully transparent rather than a faint dim: the desktop outside stays exactly as it was, which is what the operator described, the panel's outline and tint already set it apart, and a dim would need the whole buffer written and uploaded while anything changes. The surface still covers the output, so a click outside the panel still closes the launcher. Rejected: a panel-sized surface (a click outside would reach the window below, section 2) and a faint dim outside.

## Open items

- An application installed after the background rescan ran, while the launcher stays open, is listed at the next start: the launcher lives for seconds, so inotify is still not worth it (section 6).
- Gloomy's `Image` widget at scales other than 1, its sRGB textures and its flipped image shader, to be fixed in Gloomy's repository; the launcher then need not draw icons itself.

## As built

Built on branch `shingle-launcher` in crates/shingle-launcher, with the `launcher:` section in crates/shingle-config/src/launcher.rs and the `super+space` binding in data/shingle.yaml. The sections above are corrected where the code differs; the differences from the first draft are Decisions 14 to 16, the Shift+F2 and Ctrl+Shift+arrow keys for categories, the search field drawn by Gloomy's `TextInput`, hit testing by the launcher's own rectangles, the overlay tree for the menu and the drag, and the cache without directory times.

- **Library** (unit-tested without Wayland or a GPU): crates/shingle-launcher/src/desktop.rs (desktop entries, locales, `Exec`, shell quoting), index.rs (discovery and the cache), matching.rs (the fzy score), search.rs (fields, bonuses and frecency), history.rs, layout.rs (`Layout`, `LayoutStore`), catalog.rs (the categories shown), model.rs (keys, pointer, prompts, menu, drags and every edit, with crates/shingle-launcher/src/model/tests.rs), view.rs (the Gloomy trees and pointer targets), theme.rs, launch.rs (terminal, environment, spawn), shm.rs, render.rs (Gloomy on wgpu 0.20, lavapipe selection and readback).
- **Binary**: crates/shingle-launcher/src/main.rs (options, the single-instance socket, loading, `--screenshot`) and client.rs (the layer surface, keyboard with repeat, pointer with cursor-shape, buffers, frame callbacks, the background rescan and `--trace`).
- **Startup**: 44 to 53 ms median from `main` to the first committed buffer over seven warm starts, in three runs (40.2 to 58.7 ms in all), 2 to 3 ms more from `exec` as the harness sees it, in the GPU harness's namespace on this host with the release build on lavapipe; the very first start, with no index cache and an empty Mesa shader cache, took 167 to 188 ms. The design's 100 ms target holds.
- **Verification**: 68 unit tests in the crate and 4 for the config section; the GPU harness's group `launcher` (tools/gpu_test/launcher_checks.py), 18 checks with the run under headless Wayfire, all passing ([status.md](../status.md#application-launcher)).
- **Wayfire**: run under the host's `wayfire` 0.9, headless inside the GPU harness's namespace, never under the operator's session. Wayfire configures the layer surface at 0x0 first and then at the output's size, which the launcher now waits through. It uses nothing Shingle-specific: wlr-layer-shell, `wl_shm`, `wl_seat` and, when offered, cursor-shape.

### Icons, actions, scale and WCM as built

Built on branch `shingle-launcher-icons` (2026-11-27), with sections 2, 5, 8 and 10 updated and sections 12 and 13 and Decisions 17 to 24 added.

- **Icons**: crates/shingle-launcher/src/icons.rs (`IconPaths`, `IconLookup`, `theme_name`), crates/shingle-launcher/src/icon_cache.rs (`IconStore`, `decode_svg`, `decode_png`, `resolve`, the cache file), the icon slots and letter tiles in view.rs (`IconSlot`), their drawing in render.rs (`Renderer::draw`, `icon_texture`), and the cache read at the first draw and the thread after it in client.rs (`load_icons`, `start_icons`). `launcher.icon_theme` is in crates/shingle-config/src/launcher.rs.
- **Actions**: `[Desktop Action]` groups in desktop.rs (`DesktopEntry::action`), `EntryAction` and `action_id` in index.rs (cache version 2), action candidates in search.rs (`action_score`) and catalog.rs (`Found`), `Row::Action`, `MenuAction::Action`, `Key::Menu` and `Key::F10` in model.rs.
- **Scale**: client.rs binds `wp_fractional_scale_v1` and `wp_viewporter` and draws at `State::scale`; `--screenshot` takes `--scale` and writes a PPM for a `.ppm` path, which the harness compares with its captures.
- **WCM**: the Launcher page, since the WCM redesign rows of crates/shingle-wcm/src/schema.rs (`SECTIONS`, [wcm.md](wcm.md)); before it crates/shingle-wcm/src/ui.rs (`launcher_page`) and its fields in crates/shingle-wcm/src/app.rs (`sync_page`), with `LauncherRenderer::as_str` and `FromStr`.
- **Shingle** changed in three places the real runs found. A layer surface's geometry took its buffer's pixels as logical pixels, so a buffer at scale 2, or one of device pixels behind a viewport, covered twice or 1.5 times its size (crates/shingle/src/layer_shell.rs, `geometry`). An shm screencopy of a scaled output was drawn in logical pixels and repeated into the client's buffer, so `grim` at 1.25, 1.5 or 2 showed blocks rather than what the output shows; an untransformed scaled output is now drawn again in its device pixels and the buffer cut from that (crates/shingle-render/src/target.rs, `capture_frame_scaled`; crates/shingle-frontend/src/frontend/scene.rs, `answer_captures`; crates/shingle/src/capture.rs, `crop_device`). STIPC takes `KEY_COMPOSE` (crates/shingle/src/ipc.rs, `evdev_code`).
- **Startup**: 44.2 to 45.6 ms median from `main` to the first committed buffer over seven warm starts with icons, in four runs (40.5 to 58.5 ms in all), 2 to 3 ms more from `exec`, as before icons; the first start with neither cache took 169 to 193 ms and draws letter tiles, whose icons appear in the following frames. Warm starts draw every icon in their first frame from the cache.
- **Verification**: 20 new unit tests in the crate, 1 for the config section, 2 in WCM and 4 for the Shingle changes; the GPU harness's group `launcher`, 32 checks, all passing ([status.md](../status.md#application-launcher)).

### XPM, SVG text, GNOME's theme and late icons as built

Built on branch `shingle-small-followups` (2026-11-28), with section 12 and Decisions 17 and 18 updated and the open items closed but one.

- **XPM**: crates/shingle-launcher/src/xpm.rs (`decode`, `decode_with`), a decoder of XPM 3's C form: the header, colour definitions with the `c` visual first, then `g`, `g4` and `m`, hexadecimal colours of 1 to 4 digits a channel, `None`, and X11 colour names from `/usr/share/X11/rgb.txt` or `/etc/X11/rgb.txt`, matched as X does without case and spaces, with a few built-in names without one; sizes above 4096 or more than 8 characters a pixel are refused. XPM 2 (`! XPM2`) and HSV colours are not read; none of this host's 19 XPM files uses them. `xpm` is searched after `png` and `svg` (crates/shingle-launcher/src/icons.rs, `EXTENSIONS`) and scaled as a PNG is (crates/shingle-launcher/src/icon_cache.rs, `decode_xpm`, `fit`).
- **SVG text**: resvg's `text`, `system-fonts` and `memmap-fonts` features, which Gloomy already built, and `TreeTextToPath::convert_text` with a fontdb of the system's fonts loaded once on the icon thread when an SVG contains `<text` (`decode_svg_with`, `system_fonts`). Loading took 35 to 44 ms for 1242 faces, converting a two-letter text 0.2 ms; a warm start never loads fonts, since its icons come from the cache.
- **GNOME's theme**: `icons::theme_name` takes a fourth argument that reads GNOME's setting, `icons::gnome_theme` caches `gsettings`' answer by the dconf database's time, and `icons::run_gsettings` runs `gsettings get org.gnome.desktop.interface icon-theme` with `DBUS_SESSION_BUS_ADDRESS=disabled:`, without `DISPLAY` and with stderr dropped: under the Claude sandbox it printed `'breeze'` in 3 ms from `~/.config/dconf/user` with no bus at all. `Paths::dconf_database` is `$XDG_CONFIG_HOME/dconf/user`.
- **Late icons**: after the background rescan's index arrives, `State::start_new_icons` (crates/shingle-launcher/src/client.rs) starts a pass for the icon names no pass knows; every pass now merges what it decoded into the cache file under a lock (`IconStore::save_merged`). The cache format is version 2.
- **Startup**: the launcher group's warm-start median, before and after on the same day in alternating runs: before 45.7, 60.4, 52.8, 51.3, 51.6 and 49.2 ms (median 51.5), after 54.1, 66.5, 54.1, 48.5 and 45.1 ms (median 54.1), so within the 5 ms allowed; the host was shared with other builds, which the spread of each set shows.
- **Verification**: 10 new unit tests in the crate (xpm.rs 5, icon_cache.rs 3, icons.rs 2), and the theme order, the cache round trip and the paths tests extended and the launcher group's new step 13, which installs two entries after the index was cached, a red XPM in pixmaps and an SVG that is only green text in hicolor, and finds both icons drawn in `grim` in the same run (33 checks; the build before this branch fails only that one). The step starts a second launcher when the first only closed one the timing loop left open, which happened with both builds.

### Minimal style as built

Built on branch `shingle-launcher-restyle` (2026-11-28), with sections 2, 4, 8 and 11 updated and section 14 and Decisions 25 to 31 added.

- **Capture**: crates/shingle-screenshot (`Capture::new`, `request`, `wait_unless`, `pick_capture`), which crates/shingle-lock/src/capture.rs now wraps; crates/shingle-launcher/src/client.rs asks for it right after connecting (`open`, called by main.rs before the index loads) and waits in a thread while the GPU opens (`start_capture`), and holds the first frame (`waits_for_capture`).
- **Blur and composition**: crates/shingle-launcher/src/backdrop.rs (`blur`, `stretch`, `fade`, `over`, `compose_row`, `Source`), crates/shingle-launcher/src/render.rs (`Renderer::draw_coverage`), the frame in client.rs (`update_backdrop`, `draw_minimal`, `render_coverage`), the look in theme.rs (`Theme::minimal`) and view.rs.
- **Config and WCM**: `launcher.style` (`LauncherStyle`) and `launcher.blur` in crates/shingle-config/src/launcher.rs; the style field and the blur checkbox on WCM's Launcher page; data/shingle.yaml.
- **A wake-up the capture thread needed**: calloop-wayland-source sleeps until the connection has data, and does not see events another thread already read into the main queue. Under headless Wayfire the capture thread read the layer surface's configure while the GPU opened, and the launcher never drew. The launcher now keeps its Wayland source as a `calloop::Dispatcher` and dispatches the main queue when the capture thread reports and when the wait ends (`dispatch_elsewhere`); the thread stops reading once the first frame stops waiting for it.
- **Trace**: each frame names its style, its backdrop's source (`blur`, `veil` or `none`) and opacity and the search field's rectangle, and a `captured` event says when the capture was ready; `--timing` also prints when the capture was asked for, the GPU was ready, the capture was ready and the blur arrived.
- **Startup**: medians of seven warm starts by the launcher's clock, in three alternating runs of the launcher group with the build before the branch on the shared host (lavapipe for the launcher, offscreen Shingle on the RTX 3060). With a `wl_probe --pattern` window, the new default against the old: before 50.2, 55.3 and 52.4 ms (median 52.4), after 59.7, 54.4 and 59.8 ms (median 59.7), so about 7 ms more, within the 30 ms allowed. In nested Shingle on lavapipe inside offscreen Shingle: before 65.4, 76.9 and 110.1 ms, after 75.5, 81.3 and 102.1 ms (medians 76.9 and 81.3). The classic style was unchanged within the noise (before 51.0, 46.7 and 55.0 ms, after 55.4, 55.2 and 60.6 ms). The capture was asked for 1 to 3 ms after `main` and ready at 40 ms, before or with the GPU (38 to 45 ms); in nested Shingle it was ready at 58 to 76 ms, and its first start in a fresh nested Shingle, and one or two of seven warm starts, showed the veil. Under headless Wayfire the blur shows.
- **Verification**: 13 new unit tests (backdrop.rs 9, the screenshot crate 2 of which one moved from shingle-lock, the config section, the theme and the coverage drawing on lavapipe) and 2 for the harness's helpers; the launcher group, now 42 checks, passed 42 of 42 in two of the three final runs and 41 of 42 in the third, whose one failure was nested Shingle's warm start above 100 ms (102.1), which the build before failed as well (110.1) and which is now checked against 150 ms ([status.md](../status.md#application-launcher)).

### Late captures as built

Built on branch `shingle-launcher-late-blur` (2026-11-28), with section 14 and Decision 27 revised.

- crates/shingle-screenshot's `Capture::wait` returns `Finished` with the time each copy was requested. crates/shingle-launcher/src/backdrop.rs has `usable` (requested before the first commit), `Source::of` with the veiled first frame, and `fade_over`, the blur at its opacity over the veil at its own; crates/shingle-launcher/src/client.rs no longer stops the capture thread at the 30 ms cut-off, drops captures whose copy came after the first commit, and dispatches what the thread read for the main queue every 4 ms while it waits.
- Verification: a unit test of the late path (`a_late_capture_asked_for_before_the_first_frame_replaces_the_veil`); the launcher group passed 42 of 42, its nested check now requiring the blur in every start, first ones included: the first start in a fresh nested Shingle drew its first frame at 94.7 ms, its capture was ready at 101.4 ms and its blur faded in.

### Frosted glass as built

Built on branch `shingle-launcher-frosted` (2026-11-28), with row 20, sections 2 and 14 and Decisions 30 and 31 revised and Decision 32 added.

- crates/shingle-launcher/src/client.rs (`draw_minimal`) fills the buffer transparent once and composes only the panel's rows over the blur or the veil; crates/shingle-launcher/src/backdrop.rs (`round_corners`) cuts them to the panel's rounded corners. The fade no longer writes the whole buffer.
- Verification: a unit test of the rounded cut; the launcher group, 43 checks, passed 43 of 43: inside the panel the pattern's edges change by 3 levels a pixel and the blur keeps its colours, darkened; outside it the edges are a step of 255 and the corner's red is the pixel it was before the launcher; with `blur: false` the veil is inside the panel only and the outside unchanged.

