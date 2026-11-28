# Screenshot tool design

Status: built, 2026-11-28, on branch `shingle-screenshot-tool`; the Decisions were taken on the operator's behalf and wait for review. The operator asked (2026-11-28, native session on the Latitude 5450): "i really need a proper screenshot tool, most screenshot tools never worked for me, with drawing, boxes, arrows, labels, copy to memory or the disk." `shingle-shot` is a Wayland client of Shingle's own, in crates/shingle-shot, that works under Shingle and under Wayfire alike: both offer wlr-layer-shell, wlr-screencopy, `wl_data_device` and Wayfire IPC.

Sources: Shingle at `bf60911` with the Lucide icons of `1483082`; Wayfire's `ipc-rules` plugin at the pinned source (`plugins/ipc-rules/ipc-rules-common.hpp`, `view_to_json`); wlr-layer-shell-unstable-v1 version 4; wlr-screencopy-unstable-v1 version 3; the core `wl_data_device` protocol.

## Summary

| # | Topic | Decision |
| --- | --- | --- |
| 1 | Process | One process that freezes, edits and exits; a forked child keeps serving a copy |
| 2 | Capture and surfaces | Every output captured at once with crates/shingle-screenshot, one overlay layer surface per output with exclusive keyboard |
| 3 | Choosing | A mode bar of Region (drag, the default), Window and Screen (click), keys R, W and S; Space or `f` for the output under the pointer; the same three buttons on the toolbar switch the capture after a choice; one output per region |
| 4 | Annotating | Pen, box, arrow, label, highlighter, pixelate and a move tool; colour presets, widths, undo and redo of whole lists |
| 5 | Drawing | tiny-skia into `wl_shm` in the capture's byte order, only the items that changed; Inter through ab_glyph; Lucide icons through resvg |
| 6 | Output | Ctrl+C copies `image/png`, Ctrl+S saves a timestamped PNG, Enter does `screenshot.action` |
| 7 | Windows | Rectangles from Wayfire IPC `window-rules/list-views` when `WAYFIRE_SOCKET` is set |
| 8 | Look | The minimal style: dimmed outside the region, a thin white outline, a small frosted toolbar of white outline icons |
| 9 | Config and binding | A `screenshot` section; Print bound in the sample YAML and added to a Wayfire import that binds no Print |
| 10 | Testing | Unit tests of everything but Wayland, and the GPU harness group `screenshot` |

## 1. Process

### Decision

`shingle-shot` forks before it connects or starts a thread (crates/shingle-shot/src/daemon.rs). The parent waits on a pipe for the child's status and exits with it, so that a binding or a script sees the tool end when its surfaces close. The child does the work; when it copied, it reports its status and stays to serve the selection until the compositor cancels the source because another client set a newer one, as `wl-copy` does, with standard input and output sent to /dev/null unless `--trace` is given, so that a caller reading the output to its end is not held. `--foreground` skips the fork and serves from the process itself.

The exit status is 0 when the image was saved or copied, 1 when it was cancelled (Esc, a signal, the compositor closing the surfaces) or something failed, and 2 for a bad command line.

### Rejected alternatives

- Exiting at once and losing the copy: the selection would vanish with the process.
- A clipboard manager or `wl-copy` as a child: an extra dependency that is not always installed, and a second encode.
- `ext-data-control` or `wlr-data-control` for the selection: they need no serial, but Wayfire 0.9 offers only the wlr one and Shingle's is gated like any privileged protocol; `wl_data_device` with the serial of the key or click that finished works on both, because the surface still has the keyboard at that moment.

## 2. Capture and surfaces

### Decision

The captures of every output are asked for right after the registry, before any surface exists, so that nothing of the tool is in them and the compositor copies while the client binds its globals (crates/shingle-shot/src/client.rs `run`). The tool then waits for them (at most 2 s), creates one overlay layer surface per captured output, anchored to all edges with exclusive keyboard, and shows the capture frozen. The buffer is the capture's size, the output's device pixels, shown at the configured logical size through `wp_viewporter`; without the viewporter the buffer scale is the rounded ratio. The pointer's logical position maps to physical pixels by the ratio of the capture to the surface ([`Scale`](../../crates/shingle-shot/src/geometry.rs)), so every coordinate of the model is in the output's own pixels and the export is exact at any scale.

The frozen screen shows 21 to 54 ms after start in offscreen Shingle (medians of 32 to 40 ms over five warm starts in three runs), within the 100 ms target.

### Rejected alternatives

- Capturing after the surfaces map: the overlay would be in the copy.
- One surface spanning every output: layer surfaces are per output.
- `ext-image-copy-capture`: crates/shingle-screenshot already speaks wlr-screencopy, which both compositors offer.

## 3. Choosing

### Decision

While choosing, every output shows its capture dimmed and a hint at the top that starts with "Frozen", so that it is plain the screen no longer moves, then says what a click or drag does and the keys. The operator asked (2026-11-28) whether the tool freezes the screen, and wanted the usual drag of a region with a switch to the whole screen or a program once the interface is up; the mode bar is that switch.

A small frosted bar at the top centre of the output under the pointer holds three buttons, each a Lucide icon with a short label: Region (`scan`), Window (`app-window`) and Screen (`monitor`) (crates/shingle-shot/src/toolbar.rs, `ModeBar`). The current mode sits on a faint white square. A click on it switches the mode, as do the keys:

| Mode | Key | A drag | A click |
| --- | --- | --- | --- |
| Region, the default | R | chooses the rectangle between its corners | nothing |
| Window | W | nothing | takes the window under the pointer, shown outlined and undimmed while hovered |
| Screen | S | nothing | takes the output under the pointer, shown the same way |

In every mode Space or `f` takes the whole output under the pointer (or the first), Enter takes what is shown under the pointer, and Esc cancels, or, while choosing again after a choice, returns to the region that was left. In region mode a drag of more than 3 logical pixels chooses the rectangle between its corners on the output it began on, cut to that output, both corner pixels included; a loupe of 15×15 pixels magnified shows beside the pointer with its position and colour, and while dragging the region's size in pixels shows beside it.

The keys per phase: while choosing R, W and S pick the mode; once a region is chosen the same letters are the annotation keys of section 4 (R the box; S is unbound, Ctrl+S saves). The phases never overlap, so the letters do not conflict.

After a choice the annotation toolbar starts with the same three buttons, the current mode marked: Screen takes the output the region is on at once; Window and Region go back to choosing in that mode, keeping the region for Esc. Annotations survive a switch only when the new rectangle contains them, their bounds within 4 pixels of it; the others are dropped as one undoable step, so Ctrl+Z brings them back clipped to the new region (Decisions 11). Resizing the region by its handles keeps every annotation, cut to the region, since dropping them in the middle of a drag would lose work at every small move.

A region lies on one output. Choosing a region on another output drops the annotations, which are in the old output's pixels.

Once chosen, the region's eight handles resize it with any tool, and with the move tool a drag outside the region chooses a new one.

`--output NAME` starts with that output chosen; `--output` alone with the output IPC's `window-rules/get-focused-output` names, else the first.

## 4. Annotating

### Decision

The tools and their keys: V or M move, P pen, R or B box, A arrow, T text, H highlighter, X pixelate. 1 to 9 pick a colour preset (`screenshot.colors`, default red, yellow, green, blue, white and black); `[` and `]` (or `-` and `=`) step the stroke width through 1, 2, 3, 4, 6, 8, 12, 16, 24 and 32 logical pixels; Delete or Backspace remove the selected annotation, else the last; the arrow keys move it by a pixel, ten with Shift; Ctrl+Z undoes and Ctrl+Shift+Z or Ctrl+Y redo. The toolbar has a button for each tool, colour, the width (cycling 2, 4 and 8), undo, redo, copy and save.

- Pen and highlighter strokes are smoothed through their points' midpoints; the highlighter is four times as wide (at least 12 pixels), at 55 % of the colour and multiplied onto the capture, as a marker on paper.
- A box is an outline, mitred; an arrow is a round-capped shaft with a filled head four widths long (at least 12 pixels).
- A label is typed where the text tool clicks, its pill centred on the click: the text in the colour on a dark pill (black at 62 %), or on a light one (white at 82 %) for dark colours, so that it reads on any background. Enter or a click elsewhere adds it, Esc drops it, Backspace edits it; its font size is 14 plus twice the width, in logical pixels.
- A pixelated box averages the capture in blocks of three widths (at least 8 pixels), aligned to the box.
- The move tool picks the topmost annotation under the pointer (strokes within 6 logical pixels, boxes on their outline, labels and pixelated boxes anywhere inside), drags it, and resizes it by the handles of its bounds, scaling its geometry; a colour key recolours it.

Undo keeps whole lists of annotations ([`Document`](../../crates/shingle-shot/src/annotation.rs)): a screenshot has a few dozen annotations, so a copy per step is cheap and every step, drags included, undoes exactly; a drag records one step when it ends.

Annotations are cut to the region in the frame as in the export, so what is seen is what is saved.

## 5. Drawing

### Decision

Everything is drawn on the CPU with tiny-skia into `wl_shm` (crates/shingle-shot/src/render.rs). The pixmaps keep the capture's byte order, B, G, R, A, which is `ARGB8888` in memory: tiny-skia blends its first three channels alike, so colours are handed to it with red and blue swapped and nothing is converted until the PNG.

Each frame is a list of items, each with a hash of what it shows and its bounds: the region, every annotation, the shape being drawn (a stroke in chunks of 24 points, so that a growing stroke damages only its end), the label being typed, the loupe, the readout, the hint and the toolbar. The rectangles of the items that came, went or changed are redrawn, merged where they touch; each of the two buffers keeps the rectangles it has missed, and only those are drawn into it before it is attached, with `damage_buffer` for the frame's own. Frames follow the compositor's frame callbacks.

Text is the Inter Regular that Shingle bundles, laid out and rasterised with ab_glyph, as shingle-lock does. The toolbar's icons are Lucide's outline icons vendored in `data/icons/lucide` (ISC licence), embedded and drawn white with resvg, cached per size (crates/shingle-shot/src/icons.rs): `scan`, `app-window` and `monitor` (the modes), `mouse-pointer` (move), `pencil`, `square`, `move-up-right` (arrow), `type`, `highlighter`, `grid-3x3` (pixelate), `undo-2`, `redo-2`, `copy` and `save`. The colours and the width are dots.

The export draws the region of the capture and the document's annotations with the same code into a pixmap of the region's size, and the PNG is written with the `png` crate at its fast compression.

### Rejected alternatives

- The GPU and Gloomy, as the launcher draws: a device to open costs more than the frame, and a frozen image with a few strokes is cheap on the CPU.
- fontdb and the system's fonts: the bundled Inter is deterministic for the harness and needs no font scan at start.
- Glyphs drawn by the tool itself for the toolbar: the operator asked for icons, and Lucide's are the set Shingle vendors for its clients.

## 6. Output

### Decision

Ctrl+C copies, Ctrl+S saves and Enter does `screenshot.action` (default both); `--copy-only` and `--save-only` override it for a binding. Finishing exports the image, hands it to a thread to encode, sets the selection at once with the serial of the key or click, closes the surfaces, then waits for the encoding to save. A paste is written from a thread of its own once the PNG is ready (crates/shingle-shot/src/clipboard.rs), so a slow reader stalls nothing; the source offers `image/png` and `image/x-png`.

Saves go to `--path` (a file, or a directory to name the file in), else `screenshot.directory` (`~/` expanded), else `$XDG_PICTURES_DIR/Screenshots` from the environment or `user-dirs.dirs`, else `~/Pictures/Screenshots`, created when missing. The name is `Screenshot_YYYY-MM-DD_HH-MM-SS.png` in local time, with `_2` and on when taken; the file is written beside its place and renamed into it. The path is printed on standard output.

## 7. Windows

### Decision

Window rectangles come from Wayfire IPC: with `WAYFIRE_SOCKET` set, which Shingle sets for its clients, a thread asks `window-rules/list-views` at start and keeps the mapped, unminimised toplevels on an output, most recently focused first, by their `geometry` (output-local logical coordinates, the frame included) on the output their `output-name` names (crates/shingle-shot/src/views.rs). The foreign-toplevel protocols carry no geometry. Without IPC a click chooses nothing and the other ways remain.

## 8. Look

### Decision

The operator's minimal style (the lock screen's and the launcher's): outside the region the capture is darkened by `screenshot.dim` (default 0.45); the region shows the capture as it is, outlined by one logical pixel of white just outside it, with small white handles once chosen. The toolbar is 727×42 logical pixels, its first group the three modes, centred below the region, else above it, else inside its bottom, always on the output: the capture behind it blurred (three box passes of 7 logical pixels) and darkened to 45 %, rounded by 10, a hairline white outline, white outline icons, the active tool on a faint white square, the chosen colour ringed. Pills of the hint, the readout and the loupe's caption are translucent black with white text.

## 9. Config and binding

### Decision

The `screenshot` section ([`ScreenshotConfig`](../../crates/shingle-config/src/screenshot.rs)) holds `directory`, `action`, `tool` (the first tool after choosing, default `arrow`), `width` (default 4), `colors` (1 to 9 presets) and `dim`; Shingle itself does not read it, and WCM edits it on its Screenshots page. data/shingle.yaml binds `sysrq`, the Print Screen key of PC keyboards (evdev `KEY_SYSRQ`), to `shingle-shot`.

A Wayfire import adds the same binding as a Shingle extra, only when no binding of the file uses the Print key, with any modifiers: every string of the imported config that parses as a binding of `sysrq`, `print` or `xkb:Print` counts, so a file that binds Print to its own screenshot command, or to any plugin's action, keeps it alone. The operator asked for the tool and their wayfire.ini binds nothing to Print. The import gives no warning for it, as for the other extras.

## 10. Testing

Unit tests cover the geometry and handles, the annotations' bounds, hits, moves and undo, the model's keys and pointer (region, window, output, every tool, labels, the move tool, the toolbar, finishing), the frame's damage, the drawing and the export's pixels, the PNG, the blur, the icons, the save paths and names, the clipboard's serving through a pipe, the IPC framing and parsing, the command line and the config.

The GPU harness group `screenshot` (tools/gpu_test/screenshot_checks.py, `run.py --checks screenshot`) runs the release build against offscreen Shingle and headless Wayfire and drives it with STIPC keys and pointer; its checks are listed in docs/status.md.

## As built

As designed above. One detail differs from the brief: text uses the bundled Inter through ab_glyph rather than a font from fontdb (section 5).

## Decisions

1. One process with a fork that serves the copy (section 1).
2. Capture first, then one overlay layer surface per output (section 2).
3. A region lies on one output; a new output drops the annotations (section 3).
4. Undo of whole lists (section 4).
5. CPU drawing in the capture's byte order, by changed items (section 5).
6. `wl_data_device` with the finishing input's serial for the copy (section 1).
7. Window rectangles from Wayfire IPC only (section 7).
8. The minimal look with Lucide's icons (sections 5 and 8).
9. Print in the sample YAML, and in a Wayfire import only when the file binds no Print (section 9).
10. super+s as well in a Wayfire import, unless the file binds super+s itself: the operator asked for a key "like super+f or s" on the Latitude 5450 (2026-11-28), where Print is awkward. Neither Wayfire's defaults nor its plugins bind super+s; Shingle's own `toggle_sticky` default `super+s` is off under a Wayfire file, so the two never meet there. The sample YAML keeps super+s for sticky and Print for the screenshot (crates/shingle-config/src/screenshot.rs, `add_super_s_binding`).
11. Modes (`shingle-shot-modes`, the operator's request of 2026-11-28): a mode bar of Region, Window and Screen while choosing, keys R, W and S only in that phase, Region by default and drag-only, Window and Screen by click; the same three buttons first on the annotation toolbar switch the capture after a choice, Screen at once and Window and Region by choosing again, with Esc returning to the region left. Annotations survive a switch only when the new rectangle contains them, the rest dropped as one undoable step; resizing by the handles keeps them all. The hint says the screen is frozen (section 3).
