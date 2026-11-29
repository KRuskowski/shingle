# Clock widget design

Status: built, 2026-11-29, on branch `shingle-clock-widget`; the Decisions were taken on the operator's behalf and wait for review. The operator asked (2026-11-29), with a screenshot of tclock (large blocky green `HH:MM` digits with the date small above them): "a big digital clock (Fira Mono) and a calendar ... where i can put in events at some point, clock on the left, calendar on the right with the same height as the clock numbers". The widget is `shingle-clock` (crates/shingle-clock), a layer-shell client that works under Shingle and under Wayfire.

Sources: Shingle at `d762c32`; the wlr-layer-shell, fractional-scale-v1 and viewporter protocols; `timerfd_create(2)` (`TFD_TIMER_ABSTIME`, `TFD_TIMER_CANCEL_ON_SET`), `inotify(7)`, `tzset(3)`, `strftime(3)`; RFC 5545 (iCalendar); fontdb 0.15 and ab_glyph, already in the tree for resvg and the lock screen; the launcher's shm and fractional-scale code ([launcher.md](launcher.md)); the operator's minimal look (white outlines and text, as the lock screen and the launcher).

## Summary

| # | Topic | Decision |
| --- | --- | --- |
| 1 | Process | A client of its own, `shingle-clock`, not drawn by the compositor, so it runs under Wayfire too |
| 2 | Surface | wlr-layer-shell, bottom layer, no exclusive zone, no keyboard, an empty input region; placed by anchor and margins on a named output, by default centred on the first |
| 3 | Layout | Digits on the left with the date small above, the month on the right with its title on the date's line; the grid's height is the digits' cap height |
| 4 | Font | Fira Mono Bold for the digits and Fira Mono Regular for the rest, found with fontdb; else a monospace family with a logged warning |
| 5 | Look | One colour, white by default; weekday names and week numbers dimmed, today a faint rounded fill, events a dot; no panel, or a faint dark one |
| 6 | Scale | Buffers of the output's device pixels through fractional-scale-v1 and a viewport, baselines on whole pixels |
| 7 | Wake-ups | A real-time timerfd armed for the next minute (or second) and an inotify watch; drawn only when what it shows changes |
| 8 | Events | A small iCalendar reader marks days of `$XDG_DATA_HOME/shingle/calendar.ics` with a dot; changes redraw |
| 9 | Editing events | Designed, not built: a click mode on the widget, with the launcher as a second way in |
| 10 | Config | A `clock_widget:` section and Wayfire's `[shingle-clock]`; off by default, in the sample config too |
| 11 | Start and restart | Shingle starts it with the session when enabled, restarts it after a crash at most once a minute, and follows reloads; one instance per display |
| 12 | Testing | Unit tests for dates, layout, iCalendar, timers and the supervisor, and the GPU harness group `clock` |

## 1. Process

### Decision

`shingle-clock` is a binary of its own (crates/shingle-clock/src/main.rs) with a library for its parts: `civil` (dates), `clock` (local time and texts), `ics` (events), `font`, `layout`, `draw`, `wake` (timer and file watch), `widget` (what is shown) and `client` (Wayland). It draws with tiny-skia and ab_glyph into `wl_shm` buffers: two dozen glyphs and three shapes a minute need no GPU, and the CPU path starts in milliseconds and holds no device.

### Rejected alternatives

- **Drawing it in the compositor.** It would not work under Wayfire, which the operator still runs on other machines, and every change to it would need a compositor restart.
- **Gloomy and lavapipe, as the launcher.** A Vulkan device for a once-a-minute frame costs memory and start-up time for nothing; the widget has no widgets to lay out.

## 2. Surface

### Decision

A wlr-layer-shell surface with namespace `shingle-clock` on the **bottom** layer: above the wallpaper (background layer) and below windows. Its exclusive zone is 0, so it moves out of panels' zones but reserves none of its own; keyboard interactivity is `none`; its input region is empty, so every click and scroll goes to what is below, the wallpaper or the desktop. It asks for its own size and anchors to the edges `clock_widget.anchor` names: `center` (none: the compositor centres it), `top`, `bottom`, `left`, `right`, `top-left`, `top-right`, `bottom-left` or `bottom-right`, with `clock_widget.margins` from the anchored edges.

It goes on the output named `clock_widget.output`, else the first `wl_output` the compositor lists. When the named output is missing it shows on the first and says so once, and moves when the named one appears; when its output goes, or the compositor closes the surface, it makes a new one on the output it then chooses (crates/shingle-clock/src/client.rs, `ensure_surface`).

### Found while building

Shingle drew the background and bottom layers together in the order their surfaces were made, so a wallpaper client that mapped after the widget covered it, as the harness's wallpaper probe showed. The two layers are now ordered by layer first, as in Wayfire (crates/shingle/src/state.rs, `append_layers`), with a test in crates/shingle/src/output/protocol_tests.rs.

The harness's click through the widget also found that Shingle gave pointer input only to layer surfaces that take the keyboard, so a wallpaper, or a panel with keyboard interactivity `none`, never got clicks. Every layer surface now takes the pointer where its input region is, as in wlroots (crates/shingle/src/input.rs, `pointer_allowed`).

## 3. Layout

### Decision

Left, the clock: `HH:MM` (or `HH:MM:SS`) in large digits, with the date centred small above them, as in tclock. Right, the month: its title (`November 2026`) on the date's line, then a grid of the weekday names and four to six weeks (crates/shingle-clock/src/layout.rs).

- **Equal heights.** `clock_widget.size` is the digits' cap height in logical pixels: from the baseline to the ink top of a capital H, which flat digits (1, 4, 5, 7) reach and round ones overshoot by a few percent, as in any typeface. It is not the font size. The grid spans exactly that height, from the cap height of the weekday names to the baseline of the last week, so its top and bottom line up with the digits'.
- **Fixed text size.** The grid's text size is set by a six-week month with lines 1.75 cap heights apart; a five- or four-week month spreads its lines further apart, so neither the text nor the grid's height changes from month to month.
- **Fixed width.** Hours keep two digits (`09:05`, and `03:07` with AM or PM on a 12-hour clock), and the digits are monospaced, so the width only changes with the date's and the month title's text; the widget then asks for its new size.
- **Sizes.** The date and the title are 0.13 digit heights tall, 0.2 above the digits; the calendar is 0.42 to the right; a cell is 1.55 times the widest of `00` to `99` and the weekday names; AM or PM sits on the digits' baseline in the date's size.
- **Date and names.** The date is `clock_widget.date_format` in strftime's notation (default `%Y-%m-%d`, as tclock; empty hides it); month and weekday names follow the locale's `LC_TIME`, the weekday names cut to two letters.
- **Weeks.** `week_start` sets the first column (Monday by default), and `week_numbers` adds a dimmed column of ISO week numbers, each the week of the row's fourth day, which holds most of its days.

## 4. Font

### Decision

fontdb loads the faces in fontconfig's directories (which include `~/.fonts` and `~/.local/share/fonts`, where the operator keeps Fira Mono) and the widget asks it for `clock_widget.font` (default `Fira Mono`) at `clock_widget.weight` (default 700, bold) for the digits and at 400 for everything else (crates/shingle-clock/src/font.rs). Without that family it takes the first installed of DejaVu Sans Mono, Noto Sans Mono, Liberation Mono, Hack and Source Code Pro, else any monospace family, and logs a warning; without any, the Inter that Shingle bundles. The faces it took are logged at start.

## 5. Look

### Decision

The operator's minimal look: everything in `clock_widget.color`, white by default (tclock's green is about `[0.71, 0.91, 0.33, 1]`). Weekday names and week numbers are at 55 % of its alpha; today's day has a rounded fill at 16 %; a day with events has a small dot under its number at 85 %. `clock_widget.panel: frosted` puts a faint dark rounded panel (black at 28 %) with a hairline edge (white at 12 %) behind it, for bright wallpapers; the default `none` draws nothing behind the text.

### Rejected alternatives

- **A blurred panel, as the launcher's frosted glass.** It needs a capture of what lies below, which for a bottom-layer surface means capturing the output without itself and capturing again whenever the wallpaper changes; a translucent panel is enough on a static wallpaper and costs nothing.
- **A separate colour for the date**, as tclock's white date over green digits. Not asked for; one option is simpler, and the field can be added later.

## 6. Scale

### Decision

With `wp_fractional_scale_v1` and `wp_viewporter` the widget draws a buffer of the output's device pixels (the logical size times the preferred scale, rounded) and sets the viewport's destination to its logical size, as the launcher does; without them it follows `wl_surface.preferred_buffer_scale`. Baselines and pens are rounded to whole device pixels, so the flat edges of the digits stay sharp at 1.25 or 1.5.

## 7. Wake-ups

### Decision

The widget sleeps in `poll(2)` on three descriptors: the Wayland connection, a `timerfd` on `CLOCK_REALTIME` and an inotify watch (crates/shingle-clock/src/wake.rs, client.rs `run`). The timer is armed with `TFD_TIMER_ABSTIME` for the next whole minute (the next second with `clock_widget.seconds`); every time zone in use is offset from UTC by whole minutes, so local minutes, midnight among them, start on epoch minutes. `TFD_TIMER_CANCEL_ON_SET` wakes it when the clock is set, and `tzset(3)` before each `localtime_r` picks up a new `/etc/localtime`. A wake draws only when what is shown changed (`Widget::set_time`); there are no frame callbacks, no animation and no polling, so between minutes the process does not run at all. At midnight the date, today's highlight and, on the 1st, the month change in the same frame.

## 8. Events

### Decision

The widget reads `clock_widget.calendar_file`, by default `$XDG_DATA_HOME/shingle/calendar.ics`, and marks each day of the shown month that an event covers with a dot (crates/shingle-clock/src/ics.rs). The reader follows what calendar programs write for ordinary events: folded lines and escapes; `VEVENT`s and their `DTSTART`, `DTEND`, `DURATION`, `SUMMARY`, `RRULE` and `EXDATE`, skipping `VALARM`s; all-day events (`VALUE=DATE`, end exclusive), UTC times moved to local dates, and times with `TZID` or no zone taken as local wall-clock time; and `RRULE` with `FREQ` `DAILY`, `WEEKLY` (with a plain `BYDAY` list), `MONTHLY` or `YEARLY` and `INTERVAL`, `COUNT` and `UNTIL`, so birthdays and weekly meetings show. A rule with other parts marks its first day only and is logged; so are events it cannot read.

The file's directory is created and watched with inotify for writes, renames into it (as editors and sync tools save) and removals of the file; a change reads the file again and redraws when the dots changed.

### Rejected alternatives

- **An iCalendar crate.** The ones in the registry parse everything RFC 5545 allows and still leave recurrence to the caller; a dot per day needs a few hundred lines.
- **Time zones by `TZID`.** It needs the zone database's rules; an event in another zone that crosses midnight in local time is the only case it changes, and only by a day.

## 9. Editing events

### Design, not built

Events are edited outside the widget for now: any program that writes the `.ics` file (an editor, `khal`, a vdirsyncer pull) shows at once. Two ways to edit from Shingle were considered; both write the same file, through a temporary file and a rename, keeping every property and `UID` they do not change, so that sync tools see ordinary edits.

1. **A click mode on the widget** (preferred). A binding (say `super+c`) or a click on a hotspot asks the widget to take input: it moves to the top layer and sets its input region to its own rectangle, with on-demand keyboard focus. A click on a day lists that day's events below the grid; Enter on an empty line adds an all-day event (or `10:00 Dentist` a timed one), Delete removes one; Esc or a click outside returns it to the bottom layer with its empty input region. The binding would reach the widget over a small socket in `$XDG_RUNTIME_DIR`, as the launcher's single-instance socket does, so it works under Wayfire too. This keeps the in-place editing the operator likes in the launcher.
2. **The launcher.** Typing `+ 3.12 Dentist` in `shingle-launcher` offers "Add event on 3 December"; it suits keyboard-only use and needs no input on the widget, but shows nothing of the month while typing. It can come in addition, sharing the writer.

A directory of `.ics` files (vdirsyncer's layout) is the natural next source, read with the same parser.

## 10. Config

### Decision

The `clock_widget:` section (crates/shingle-config/src/clock_widget.rs): `enabled` (false), `output` (empty: the first), `anchor` (`center`), `margins` (`{top, right, bottom, left}`, 0), `size` (120, 24 to 1000), `font` (`Fira Mono`), `weight` (700, 100 to 900), `color` (`[1, 1, 1, 1]`), `twelve_hour` (false; `12h` is accepted too), `seconds` (false), `date_format` (`%Y-%m-%d`), `week_start` (`monday`), `week_numbers` (false), `calendar_file` (unset: `$XDG_DATA_HOME/shingle/calendar.ics`) and `panel` (`none`). A Wayfire file has no such widget, so its import reads Shingle's own `[shingle-clock]` section with the same keys (`margin_top`, `margin_right`, `margin_bottom`, `margin_left` for the margins, colours in Wayfire's notation), which Wayfire itself ignores; without it the widget is off. WCM edits the section on its Clock widget page.

The widget finds its config as `--config`, else `SHINGLE_CONFIG_FILE` (which Shingle sets for it), else Shingle's default file when it exists, else `WAYFIRE_CONFIG_FILE` (which Wayfire sets), else the defaults.

**Off by default**, in the defaults and in data/shingle.yaml, which lists the section with `enabled: false`: a desktop widget is a matter of taste, and a fresh install should look as it did. The coordinator enables it for the operator's own `~/.config/shingle/shingle.yaml`.

## 11. Start and restart

### Decision

Shingle's frontend runs the widget while `clock_widget.enabled` is set (crates/shingle-frontend/src/clock_widget.rs, `ClockWidget`): once clients start, after autostart, as `shingle-clock` from `PATH` (`SHINGLE_CLOCK` names another program) with Shingle's client environment and `SHINGLE_CONFIG_FILE`. When it exits with a failure or a signal it is started again, but not sooner than a minute after its last start, so a widget that crashes at once costs one start a minute; the loop wakes for that deadline. A clean exit (status 0) is deliberate and not restarted. A reload stops it (SIGTERM to its own unreaped child) when the section turns it off, starts it when it turns it on, and restarts it when any other option of the section changed, since the widget reads its options once.

The widget takes an exclusive `flock` on a file beside the Wayland socket (`wayland-1.shingle-clock.lock`), so a second instance on the same display, say from an `[autostart]` line besides `enabled`, exits at once with status 0. Under Wayfire an `[autostart]` line (`clock = shingle-clock`) starts it; Wayfire does not restart it.

## 12. Testing

Unit tests: dates (leap years, weekdays, ISO weeks, every month's grid for every first weekday from 2000 to 2039), local time and strftime, the next wake, the timer and the file watch, the iCalendar reader (all-day and timed events, exclusive ends, UTC, folding, alarms, recurrence, leap days, broken input), the layout (the grid as tall as the digits for four-, five- and six-week months and three sizes, the text size fixed across months, placement, today and dots, the panel), the drawn pixels (equal ink heights at scales 1 to 2), the widget's state (only a new minute redraws, midnight, the calendar file), the config section and its Wayfire import, the WCM page, the supervisor (through fake processes) and the command line.

The GPU harness group `clock` (tools/gpu_test/clock_checks.py) runs the widget in offscreen Shingle and headless Wayfire; see [status.md](../status.md#clock-widget-1) for its results.

## Decisions

1. `shingle-clock` is a client of its own, drawn with tiny-skia and ab_glyph into `wl_shm`.
2. Bottom layer, exclusive zone 0, no keyboard, an empty input region; anchor and margins on a named output, by default centred on the first; it moves when its output comes or goes.
3. Digits left with the date above, the month right with its title on the date's line; the grid's height is the digits' cap height, its text size fixed by a six-week month.
4. Fira Mono Bold and Regular through fontdb, falling back to a monospace family with a warning, then to the bundled Inter.
5. One colour, white by default; dimmed names and week numbers, a faint fill for today and a dot for events; no panel or a faint dark one, without blur.
6. Device-pixel buffers through fractional-scale-v1 and viewporter, baselines on whole pixels.
7. A real-time timerfd for the next minute or second with `TFD_TIMER_CANCEL_ON_SET`, an inotify watch and `poll(2)`; a frame only when what is shown changed.
8. A small iCalendar reader with all-day events, UTC times and simple recurrence; dots for covered days; the file watched for changes.
9. Editing events later through a click mode on the widget, with the launcher as a second way in; both rewrite the file atomically.
10. `clock_widget:` and `[shingle-clock]`, off by default and in the sample config; the coordinator enables it for the operator.
11. Started by Shingle when enabled, restarted after a crash at most once a minute, following reloads; one instance per display.
12. Unit tests and the GPU harness group `clock`.

## As built

As described above. Additions: `--at TIME` runs the clock from a given local time, for tests and screenshots; `--trace` prints one JSON line per surface and frame (what is shown, the size, scale, buffer and the ink rows of the digits and the grid); `--screenshot PATH [--scale F]` draws the widget to a PNG without Wayland. `wl_probe --wallpaper OUTPUT` (crates/shingle/examples/wl_probe.rs) maps a background-layer surface over an output, which the harness uses to see clicks pass through the widget.
