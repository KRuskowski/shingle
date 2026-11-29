# Clock widget design

Status: built, 2026-11-29, on branch `shingle-clock-widget`; calendar subscriptions (sections 13 and 14) and the window mode (section 15) on branch `shingle-clock-feeds`, navigation (section 16) on `shingle-clock-nav`, and the window's padding and clock colour (section 17) on `shingle-clock-style`, the same day. The Decisions were taken on the operator's behalf and wait for review. The operator asked (2026-11-29), with a screenshot of tclock (large blocky green `HH:MM` digits with the date small above them): "a big digital clock (Fira Mono) and a calendar ... where i can put in events at some point, clock on the left, calendar on the right with the same height as the clock numbers". The widget is `shingle-clock` (crates/shingle-clock), a layer-shell client that works under Shingle and under Wayfire.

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
| 13 | Subscriptions | Google's and Outlook's ICS links in `calendars.yaml` (mode 0600, never in the main config), fetched over HTTPS on a thread of their own every `refresh_minutes`, cached for offline, dots in each subscription's colour |
| 14 | Two-way sync | Planned, not built: the widget reads only local files; sync tools (vdirsyncer for Google and CalDAV, a small Microsoft Graph helper with device-code OAuth and the keyring) write a vdir it reads and its click mode writes |
| 15 | Window mode | `shingle-clock --window` or `clock_widget.mode: window`: an `xdg_toplevel` (`shingle-clock`, "Clock") that tiles, the same layout fitted and centred into its size over an opaque `background`; the lock is per mode |
| 16 | Navigation | In a window: the calendar the main part with the clock at `clock_scale` (0.4) of its height and no date by default; keys, the wheel and clickable arrows step months and years, the title opens a year of twelve months, back to today after a minute without input |
| 17 | Window style | `padding` (0.12 of the window's smaller side on each side) around the layout in a window; `clock_color` for the digits, the calendar keeping `color` |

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

- **Clock scale.** Since `shingle-clock-nav`, `clock_widget.size` names the calendar's height and `clock_scale` (0.1 to 2) makes the digits that fraction of it, centred on the calendar beside it, with the gap scaled down with them to half. Unset, it is 1 on the desktop, where the equal heights below hold, and 0.4 in a window (section 16).
- **Equal heights.** `clock_widget.size` is the digits' cap height in logical pixels: from the baseline to the ink top of a capital H, which flat digits (1, 4, 5, 7) reach and round ones overshoot by a few percent, as in any typeface. It is not the font size. The grid spans exactly that height, from the cap height of the weekday names to the baseline of the last week, so its top and bottom line up with the digits'.
- **Fixed text size.** The grid's text size is set by a six-week month with lines 1.75 cap heights apart; a five- or four-week month spreads its lines further apart, so neither the text nor the grid's height changes from month to month.
- **Fixed width.** Hours keep two digits (`09:05`, and `03:07` with AM or PM on a 12-hour clock), and the digits are monospaced, so the width only changes with the date's and the month title's text; the widget then asks for its new size.
- **Sizes.** The date and the title are 0.13 digit heights tall, 0.2 above the digits; the calendar is 0.42 to the right; a cell is 1.55 times the widest of `00` to `99` and the weekday names; AM or PM sits on the digits' baseline in the date's size.
- **Date and names.** The date is shown with `clock_widget.show_date` (off by default since `shingle-clock-nav`: the operator found it unneeded) in `date_format`'s strftime notation (default `%Y-%m-%d`, as tclock; empty hides it too); month and weekday names follow the locale's `LC_TIME`, the weekday names cut to two letters.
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

The widget reads `clock_widget.calendar_file`, by default `$XDG_DATA_HOME/shingle/calendar.ics`, and marks each day of the shown month that an event covers with a dot (crates/shingle-clock/src/ics.rs). The reader follows what calendar programs write for ordinary events: folded lines and escapes; `VEVENT`s and their `DTSTART`, `DTEND`, `DURATION`, `RRULE` and `EXDATE`, skipping `VALARM`s; all-day events (`VALUE=DATE`, end exclusive), UTC times moved to local dates, and times without a zone taken as local wall-clock time; and `RRULE` with `FREQ` `DAILY`, `WEEKLY`, `MONTHLY` or `YEARLY` and `INTERVAL`, `COUNT` and `UNTIL`, so birthdays and weekly meetings show. A rule with other parts marks its first day only and is logged; so are events it cannot read. Since the subscriptions (section 13) it follows the rest of what Google's and Outlook's exports hold: `TZID`s, `RECURRENCE-ID`, `RDATE`, `STATUS:CANCELLED` and the full `BYDAY`, `BYMONTHDAY`, `BYMONTH`, `BYSETPOS` and `WKST`.

The file's directory is created and watched with inotify for writes, renames into it (as editors and sync tools save) and removals of the file; a change reads the file again and redraws when the dots changed.

### Rejected alternatives

- **An iCalendar crate.** The ones in the registry parse everything RFC 5545 allows and still leave recurrence to the caller; a dot per day needs a few hundred lines.
- **Time zones by `TZID`.** Rejected at first: it needs the zone database's rules, and an event in another zone that crosses midnight in local time is the only case it changes, and only by a day. Reversed for the subscriptions (section 13): every timed event of Google's and Outlook's exports carries a `TZID`, Outlook's in Windows names, and meetings with other continents are exactly the ones that cross midnight.

## 9. Editing events

### Design, not built

Events are edited outside the widget for now: any program that writes the `.ics` file (an editor, `khal`, a vdirsyncer pull) shows at once. Two ways to edit from Shingle were considered; both write the same file, through a temporary file and a rename, keeping every property and `UID` they do not change, so that sync tools see ordinary edits.

1. **A click mode on the widget** (preferred). A binding (say `super+c`) or a click on a hotspot asks the widget to take input: it moves to the top layer and sets its input region to its own rectangle, with on-demand keyboard focus. A click on a day lists that day's events below the grid; Enter on an empty line adds an all-day event (or `10:00 Dentist` a timed one), Delete removes one; Esc or a click outside returns it to the bottom layer with its empty input region. The binding would reach the widget over a small socket in `$XDG_RUNTIME_DIR`, as the launcher's single-instance socket does, so it works under Wayfire too. This keeps the in-place editing the operator likes in the launcher.
2. **The launcher.** Typing `+ 3.12 Dentist` in `shingle-launcher` offers "Add event on 3 December"; it suits keyboard-only use and needs no input on the widget, but shows nothing of the month while typing. It can come in addition, sharing the writer.

A directory of `.ics` files (vdirsyncer's layout) is the natural next source, read with the same parser.

## 10. Config

### Decision

The `clock_widget:` section (crates/shingle-config/src/clock_widget.rs): `enabled` (false), `padding` (0.12, section 17), `clock_color` (unset: `color`), `show_date` (false), `clock_scale` (unset: 1 on the desktop, 0.4 in a window; section 3), `mode` (`desktop` or `window`, section 15), `background` (the window's, `#111111`), `refresh_minutes` (15, section 13), `output` (empty: the first), `anchor` (`center`), `margins` (`{top, right, bottom, left}`, 0), `size` (120, 24 to 1000; the calendar's height, the digits' too unless `clock_scale`), `font` (`Fira Mono`), `weight` (700, 100 to 900), `color` (`[1, 1, 1, 1]`), `twelve_hour` (false; `12h` is accepted too), `seconds` (false), `date_format` (`%Y-%m-%d`), `week_start` (`monday`), `week_numbers` (false), `calendar_file` (unset: `$XDG_DATA_HOME/shingle/calendar.ics`) and `panel` (`none`). A Wayfire file has no such widget, so its import reads Shingle's own `[shingle-clock]` section with the same keys (`margin_top`, `margin_right`, `margin_bottom`, `margin_left` for the margins, colours in Wayfire's notation), which Wayfire itself ignores; without it the widget is off. WCM edits the section on its Clock widget page.

The widget finds its config as `--config`, else `SHINGLE_CONFIG_FILE` (which Shingle sets for it), else Shingle's default file when it exists, else `WAYFIRE_CONFIG_FILE` (which Wayfire sets), else the defaults.

**Off by default**, in the defaults and in data/shingle.yaml, which lists the section with `enabled: false`: a desktop widget is a matter of taste, and a fresh install should look as it did. The coordinator enables it for the operator's own `~/.config/shingle/shingle.yaml`.

## 11. Start and restart

### Decision

Shingle's frontend runs the widget while `clock_widget.enabled` is set (crates/shingle-frontend/src/clock_widget.rs, `ClockWidget`): once clients start, after autostart, as `shingle-clock` from `PATH` (`SHINGLE_CLOCK` names another program) with Shingle's client environment and `SHINGLE_CONFIG_FILE`. When it exits with a failure or a signal it is started again, but not sooner than a minute after its last start, so a widget that crashes at once costs one start a minute; the loop wakes for that deadline. A clean exit (status 0) is deliberate and not restarted. A reload stops it (SIGTERM to its own unreaped child) when the section turns it off, starts it when it turns it on, and restarts it when any other option of the section changed, since the widget reads its options once.

The widget takes an exclusive `flock` on a file beside the Wayland socket (`wayland-1.shingle-clock.lock`, `wayland-1.shingle-clock-window.lock` in window mode, section 15), so a second instance in the same mode on the same display, say from an `[autostart]` line besides `enabled`, exits at once with status 0. Under Wayfire an `[autostart]` line (`clock = shingle-clock`) starts it; Wayfire does not restart it.

## 12. Testing

Unit tests: dates (leap years, weekdays, ISO weeks, every month's grid for every first weekday from 2000 to 2039), local time and strftime, the next wake, the timer and the file watch, the iCalendar reader (all-day and timed events, exclusive ends, UTC, folding, alarms, recurrence, leap days, broken input), the layout (the grid as tall as the digits for four-, five- and six-week months and three sizes, the text size fixed across months, placement, today and dots, the panel), the drawn pixels (equal ink heights at scales 1 to 2), the widget's state (only a new minute redraws, midnight, the calendar file), the config section and its Wayfire import, the WCM page, the supervisor (through fake processes) and the command line.

The GPU harness group `clock` (tools/gpu_test/clock_checks.py) runs the widget in offscreen Shingle and headless Wayfire; see [status.md](../status.md#clock-widget-1) for its results.

## 13. Subscriptions

The operator asked (2026-11-29) for their Google Calendar and Outlook 365 events in the widget "if at all possible". Both services publish a calendar read-only as an iCalendar file at a secret URL, without OAuth: Google as a calendar's "Secret address in iCal format" (Settings, Integrate calendar), Outlook on the web as Settings, Calendar, Shared calendars, Publish a calendar, ICS link. The widget subscribes to such URLs (crates/shingle-clock/src/feeds.rs and its modules). Either service can turn the feature off: a Google Workspace admin can hide secret addresses, and an organisation can forbid publishing in Exchange Online; then only section 14 helps.

### The subscriptions file

`$XDG_CONFIG_HOME/shingle/calendars.yaml` (crates/shingle-clock/src/feeds/subscriptions.rs):

```yaml
- name: Personal
  url: https://calendar.google.com/calendar/ical/.../private-.../basic.ics
  color: "#4285F4"
- name: Work
  url: https://outlook.office365.com/owa/calendar/.../reachcalendar.ics
  color: [0.0, 0.47, 0.84, 1.0]
- name: Holidays
  url: webcal://example.org/holidays.ics
  enabled: false
```

A list of `name`, `url`, `color` (optional: `#RRGGBB[AA]`, Wayfire's notation, or `[r, g, b]` or `[r, g, b, a]` in 0 to 1; without it the dots take the text colour, white by default) and `enabled` (optional, true). A mapping with the list under `subscriptions:` reads the same, which leaves room for more keys later. `https://`, `webcal://` and `webcals://` URLs are fetched (webcal as https); `http://` is refused, except to 127.0.0.1, `::1` or `localhost` with `--allow-loopback-http`, which only tests pass. A bad entry is skipped with a line naming it; a broken file says at which line, never what it holds.

The URLs are secrets: anyone with one reads the calendar. So the file is its own, apart from shingle.yaml, which WCM shows (and its screenshots), IPC reports (`wayfire/get-config-option`) and the operator may share. The widget opens it and checks the opened file: it must be a regular file owned by the user with no permission bits for group or others (0600 or 0400). Otherwise it is not read, and the log says why and how to fix it, `run chmod 600 PATH` (or `chown`), without its contents. No URL is ever logged, traced or shown: messages carry the subscription's name and its URL redacted to scheme and host (`https://calendar.google.com/…`), library and server errors are described from their kind and scrubbed of the URLs involved, warnings of the parser name lines rather than event titles, and the cache's files are named by a hash. `Subscription`'s `Debug` redacts too.

### Fetching

A thread of its own (crates/shingle-clock/src/feeds/worker.rs) does everything that can wait: it reads the file, loads the caches, fetches and parses, and hands each new set of calendars to the drawing thread through a channel and a socket that the drawing thread's `poll(2)` watches, so a slow server never delays a minute's frame. It sleeps in `poll(2)` on a real-time timerfd armed for the next fetch with `TFD_TIMER_ABSTIME | TFD_TIMER_CANCEL_ON_SET` and an inotify watch on the file's directory. Fetches come:

- right after start, for every subscription (the cached copies show before that, at once);
- every `clock_widget.refresh_minutes` (default 15, 1 to 1440) after the last success;
- after a resume from suspend and after the clock is set: the kernel cancels `CANCEL_ON_SET` timers on both (timerfd_resume), the read returns `ECANCELED`, and every subscription is due at once;
- when the file is written, renamed into place or `chmod`ed (inotify `CLOSE_WRITE`, `MOVED_TO`, `ATTRIB`): new subscriptions are fetched at once, dropped ones disappear;
- after a failure, with exponential back-off (crates/shingle-clock/src/feeds/schedule.rs): 1, 2, 4 minutes and so on, up to the longer of the refresh interval and an hour, and never sooner than a `Retry-After` (capped at a day). A resume makes a backed-off subscription due at once, which is what a laptop that wakes without a network yet needs: the first try fails, the next a minute later succeeds.

The HTTP client is ureq 3 with rustls, ring and webpki's root certificates, and gzip (crates/shingle-clock/src/feeds/fetch.rs): pure Rust but ring's assembly, no OpenSSL, and the proxy of `HTTPS_PROXY`/`NO_PROXY` applies except to the loopback interface. Each request is a `GET` with `If-None-Match` and `If-Modified-Since` from the cached copy, so an unchanged calendar costs a `304`; a 60 s timeout for the whole request (15 s to connect); a 32 MiB cap on the decompressed body. Redirects are followed by the widget, not by ureq, at most five, each `Location` resolved and checked as the subscription's own URL is, so that no redirect can lead to plain http. A `200` whose body does not start with `BEGIN:VCALENDAR` is an error and keeps the cached copy: a revoked Outlook link answers with a sign-in page. Statuses 401, 403, 404 and 410 say the link may have been revoked or reset.

### The cache

`$XDG_CACHE_HOME/shingle/calendars/` (crates/shingle-clock/src/feeds/cache.rs), mode 0700, holds two files per subscription named by the first 32 hex digits of the SHA-256 of its URL: `<hash>.ics`, the calendar as served (so that a better parser applies to old copies), and `<hash>.json`, its `ETag`, `Last-Modified` and fetch time. Both are mode 0600 and written through a temporary file and a rename. The widget reads them at start, before any fetch, and they stay when the network is down. A subscription taken out of the file loses its files at the next reload; a refused file removes nothing, since the operator is likely just fixing its mode.

### Real exports

Google's export: `X-WR-TIMEZONE`, a `VTIMEZONE` for each zone used with `X-LIC-LOCATION`, `TZID=Europe/Berlin` times, `RRULE`s with `UNTIL` in UTC, `EXDATE;TZID=...`, overrides as further `VEVENT`s with the same `UID` and a `RECURRENCE-ID`, cancelled occurrences as overrides with `STATUS:CANCELLED`, all-day `VALUE=DATE` events, long folded `DESCRIPTION`s and `ATTENDEE`s, `VALARM`s. Outlook's: `TZID:W. Europe Standard Time` and other Windows names (quoted at times), a `VTIMEZONE` per zone with rules from 1601, "Customized Time Zone" for zones it cannot name, `BYDAY=2TU` or `BYDAY=TU;BYSETPOS=2`, `UID`s folded over two lines, `SUMMARY;LANGUAGE=...`, cancelled meetings with `STATUS:CANCELLED`. The reader (section 8, crates/shingle-clock/src/ics.rs) resolves a `TZID` through the system's zoneinfo by IANA name, by Windows name through CLDR's windowsZones table (crates/shingle-clock/src/ics/zone.rs), by the last parts of a path such as `/mozilla.org/.../Europe/Berlin`, and by `X-LIC-LOCATION`; else it follows the `VTIMEZONE`'s `STANDARD` and `DAYLIGHT` rules itself; else it takes the time as local and warns once per zone. jiff reads the zoneinfo (pure Rust, the system's tzdata, no bundled copy). Each occurrence is expanded in its own zone's wall time and moved to local days when the dots are counted, so a 19:00 New York meeting marks the next day in Berlin, before and after either side's change of summer time. Recurrence (crates/shingle-clock/src/ics/rrule.rs) follows `BYDAY` with ordinals, `BYMONTHDAY` (negative from the end), `BYMONTH`, `BYSETPOS` and `WKST` besides `INTERVAL`, `COUNT` and `UNTIL`; `BYWEEKNO`, `BYYEARDAY`, `BYHOUR` and the like and hourly frequencies still mark the first day only. Only the shown month, with a margin of the event's length and two days, is expanded, and a rule without `COUNT` starts at the window rather than at its first period, so Outlook's 1601 time zone rules and ten years of events cost little; the month's dots are kept until the month or a calendar changes. Hand-written fixtures shaped like both exports (crates/shingle-clock/testdata/google.ics, outlook.ics) check the days; no real calendar was used.

### Display

Days with events get the same dot as before (section 5); a subscription's `color` colours its dots. One dot per day: when several calendars have an event on a day, the first in order gives the colour, the calendar file first, then the subscriptions in the file's order. `--trace` reports each drawn dot with its day, place and colour, and the fetch thread's results (`subscriptions` and `feed` lines with the redacted host, the event count, the outcome and the next wait). `--screenshot` shows the cached subscriptions without fetching. No other UI yet.

### Found while building

- The design's own rejection of `TZID`s (section 8) did not survive real exports; see there.
- A `200` with an HTML body is what a revoked Outlook link returns, so the body is checked before it may replace the cache.
- The same ETag for different content is not possible in practice but was in a test fake; the worker compares the parsed calendar before it redraws, so a server that changes ETags without changing events costs no frame.

## 14. Two-way sync

### Plan, not built

The subscriptions are read-only; the click mode of section 9 would add and change events. Writing back needs the services' own APIs or CalDAV, with authentication. Two ways:

1. **OAuth in Shingle.** A helper (`shingle-calendar`, say) talks to the Google Calendar API and Microsoft Graph. It signs in with the OAuth 2.0 device authorization grant, which suits a desktop driven over SSH: it shows a short code and a URL, the operator signs in on any device, and no browser redirect to localhost is needed. Refresh tokens go into the user's keyring through the Secret Service API (GNOME Keyring or KWallet over D-Bus), never into a file. It syncs into a local vdir (one `.ics` per event, as vdirsyncer writes) with sync tokens (Google's `syncToken`, Graph's delta queries), and pushes local changes back with ETags for conflicts. Costs: an OAuth client of Shingle's own for each service; Google's calendar scopes are "sensitive", so an unverified app is limited to its test users and its refresh tokens expire after 7 days while it is in testing; Microsoft work tenants often require an admin's consent for `Calendars.ReadWrite`. And two APIs to follow as they change.
2. **vdirsyncer (or another CalDAV sync) into a local directory.** The widget reads a directory of `.ics` files with the parser it has, and the click mode writes new or changed `.ics` files into it; vdirsyncer, khal's companion, syncs the directory both ways. Google offers CalDAV, which vdirsyncer reaches with its own OAuth flow (`google_calendar` storage; the operator registers the client). Microsoft 365 offers no CalDAV: DavMail, a local gateway, offers CalDAV to Exchange Online with OAuth, and vdirsyncer syncs through it. Shingle stores no tokens and speaks no service API.

**Recommendation:** make the widget read a vdir directory (`$XDG_DATA_HOME/shingle/calendars/NAME/*.ics`, watched with inotify) as the next step, and write to it from the click mode; leave the network to vdirsyncer, with DavMail for Microsoft 365. It is little code in Shingle, keeps every secret out of the widget, works with khal and other tools on the same files, and needs no OAuth client of Shingle's own. Only if DavMail does not work for the operator's tenant would a Graph helper (option 1, Microsoft only) be built, writing the same vdir layout so that the widget does not change. The ICS subscriptions stay for read-only calendars (holidays, shared team calendars).

## 15. Window mode

The operator (2026-11-29): "i have shingle-clock running in the background of the tiles, i cannot run it as a normal tile". So the widget can also be an ordinary window.

### Decision

`shingle-clock --window`, or `clock_widget.mode: window` (`[shingle-clock] mode = window` in a Wayfire file; default `desktop`), makes an `xdg_toplevel` instead of the layer surface (crates/shingle-clock/src/client.rs, `ensure_window`), with app_id `shingle-clock` (the layer namespace's name) and title "Clock", so that window rules and IPC match it. Shingle starts the widget in its configured mode when `enabled` is set, as before; the supervisor needs no change, since the widget reads the mode itself.

- **Size.** It tiles like any window: it draws at the size of each `xdg_toplevel.configure`, and at its layout's own size for 0x0. The layout is the desktop one, clock left and calendar right at the same height, scaled as a whole to the largest size that fits and centred, aspect kept (crates/shingle-clock/src/layout.rs, `fit`); the rest of the window is `clock_widget.background`, `#111111` and opaque by default, which is then also the opaque region. Each configure redraws at once into a buffer of the new size, so a resize follows the tile frame by frame. Drawing the layout at the output scale times the fit factor and placing it at a whole device pixel keeps the text sharp at any size (crates/shingle-clock/src/widget.rs, `draw_window`).
- **Scale.** fractional-scale-v1 and a viewport, as in desktop mode.
- **Input.** The default input region: clicks and the keyboard go to it like to any window; they navigate the calendar (section 16), and Esc does not close it. `xdg_toplevel.close` ends it with status 0, which Shingle's supervisor does not restart; a reload of the section starts it again.
- **The rest.** The minute timer, the calendar file, the subscriptions and `--trace` (with `mode`, `size`, the natural `content` size and the `fit`) work the same; `output`, `anchor` and `margins` do not apply.
- **One per mode.** The single-instance lock is per mode (section 11), so a `--window` started by hand opens while Shingle's desktop widget runs, and a second `--window` exits.

### Rejected alternatives

- **A layer surface on the top layer.** It would float above the tiles rather than be one.
- **Letting the window choose its size.** Tilers ignore it; a fixed aspect would leave a tile half empty or overflow it.
- **Stretching to the tile.** Digits and calendar must keep their equal height and shapes.

## 16. Navigation

The operator, after trying the window (2026-11-29): "we dont need the date above the clock, the clock should be much smaller, the calendar cannot be switched in month or year right now".

### Decision

- **Layout.** In a window the calendar is the main part: the clock is `clock_scale` (0.4 unless set) of the calendar's height, vertically centred to its left, the gap 0.42 of the calendar's height times the scale, at least 0.6 of that (a quarter of the calendar's height beside the window's clock, since `shingle-clock-style`); the whole is fitted and centred in the window as before (section 15), so a wide tile fills its height with the calendar. The date line is off in both modes unless `show_date`. The desktop keeps the equal heights unless `clock_scale` is set, and takes no input.
- **Keys** (the window has the keyboard; keysyms through xkbcommon from the compositor's keymap, so `[`, `]` and `t` follow the layout): Left/Right and Page Up/Down the month before and after; with Shift, or `[` and `]` (or `{` and `}`), the year; Home or `t` today; Esc the month from the year view.
- **Pointer.** The wheel steps months, one per click (smooth scrolling one per 15 pixels), with Shift or sideways years, at most twelve steps a frame. Small `‹` and `›` arrows sit beside the title (`<` `>` in a face without them) with generous hit boxes, and the cursor is the hand over them, the title and the year view's months through cursor-shape-v1 (`pointer`), else the default arrow. A click on an arrow steps, on the title shows the year view, on a small month opens it.
- **Year view.** Twelve small months in four columns and three rows, as tall as the month grid: each with its short name and its weeks without weekday names, event dots in their calendar's colour, today's month marked with today's faint fill. Steps move whole years there; Esc returns to the month the year view was opened from, in the year shown.
- **Back to today.** A minute after the last input (`nav::IDLE_SECONDS`) the calendar shows today's month again; the timer is armed for that or the next minute, whichever comes first, so the window sleeps as before. Coming back to today's month by steps counts as today, without a deadline.
- **Events.** Every shown month's marks come from the same expansion as before: the month plus a margin, per month, the year view's twelve each. They are kept per month until a calendar or a subscription changes (at most 48 months). Subscriptions are whole parsed files, so any month or year can be shown.
- **Frames.** Only input, the minute and calendar changes draw; there is no slide between months, which would cost frames for little.
- **Tests.** `stipc/feed_axis` (Shingle's own, docs/ipc.md) feeds the wheel, since Wayfire's STIPC has none.

### Rejected alternatives

- **Evdev key codes without a keymap.** `[`, `]` and `t` sit elsewhere on other layouts; the window gets the compositor's keymap anyway.
- **A slide between months.** Optional in the request; it would need frame callbacks and an animation clock in a client that otherwise wakes once a minute.
- **The year view stepping months.** Steps of a month in a view of twelve change nothing visible but the marked month; years are what the view is for.

## 17. Window style

The operator, after the navigation (2026-11-29): "the calendar is too big, could use more spacing around; having the clock in my tclock green for extra style points".

### Decision

- **Padding.** `clock_widget.padding` (0 to 0.4, default 0.12) is the window mode's space on each side, as a fraction of the window's smaller side: the layout is fitted, aspect kept, into the window less that border and centred (crates/shingle-clock/src/layout.rs, `fit`). In a 1280x720 window that is 86 pixels on every side, so the calendar and clock sit smaller with air around them. A fraction of the smaller side gives the same border at any tile size and on every side; pixels would vanish in a large tile and swallow a small one. The desktop keeps `margins`, which place the surface rather than pad it.
- **Gap.** Beside the window's smaller clock the gap is a quarter of the calendar's height (0.42 times `clock_scale`, at least 0.6 of 0.42); beside equal digits it stays 0.42.
- **Clock colour.** `clock_widget.clock_color` (unset by default, meaning `color`) colours the digits, AM or PM and the date above them, the clock's own parts as in tclock; the calendar, its title, arrows and dots keep `color`. tclock's green is `#B5E853`.
- **Config.** Both have `[shingle-clock]` keys (`padding`, `clock_color`, empty for unset) and rows on WCM's Clock page: a slider from 0 to 40 % and a swatch with a hex field, where an empty hex unsets the clock's colour and the swatch shows the colour it falls back to.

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
13. Calendar subscriptions by ICS URL in `$XDG_CONFIG_HOME/shingle/calendars.yaml` (`name`, `url`, `color`, `enabled`), read only as a regular file of the user's with mode 0600 or stricter, with the chmod advice otherwise; URLs never logged, traced or shown, only their scheme and host; never in the main config, WCM or IPC.
14. `TZID`s through the system's zoneinfo by IANA, Windows (CLDR's table) and path names, else the file's `VTIMEZONE` rules, else local time with a warning; jiff reads the zoneinfo.
15. Recurrence with `BYDAY` ordinals, `BYMONTHDAY`, `BYMONTH`, `BYSETPOS` and `WKST`; overrides by `RECURRENCE-ID`, `RDATE`, `STATUS:CANCELLED`; only the shown month and a margin expanded.
16. ureq with rustls and webpki's roots, gzip, conditional requests, redirects followed and checked by the widget, a 60 s timeout and a 32 MiB cap; plain http only to the loopback interface with a test flag.
17. A fetch thread: right after start, every `refresh_minutes` (15), after a resume or a set clock (`TFD_TIMER_CANCEL_ON_SET`) and on file changes; back-off from a minute, doubling, to the longer of the interval and an hour.
18. A cache per subscription in `$XDG_CACHE_HOME/shingle/calendars/`, named by the URL's SHA-256, mode 0600 in a 0700 directory, used at start and offline and removed with its subscription.
19. One dot per day, coloured by the first calendar with an event on it: the calendar file in the text colour, then the subscriptions in their order with their `color`.
20. Two-way sync later through a vdir the widget reads and writes, synced by vdirsyncer (Google's CalDAV, Microsoft 365 through DavMail); a Microsoft Graph helper with device-code OAuth and the Secret Service keyring only if that fails.
21. A window mode, `--window` or `clock_widget.mode: window`: an `xdg_toplevel` `shingle-clock`/"Clock" that tiles, the desktop layout fitted and centred into any configured size (0x0 its own) over an opaque `background` (`#111111`), fractional scale, the keyboard like any window, closed by `xdg_toplevel.close` with status 0; the single-instance lock per mode.
22. `show_date` off by default in both modes; `size` is the calendar's height and `clock_scale` the digits' fraction of it, unset 1 on the desktop (the equal heights) and 0.4 in a window.
23. The window's calendar navigates by keys through the compositor's keymap, the wheel (Shift or sideways for years), clickable arrows with the hand cursor, and a year view of twelve small months from a click on the title; it returns to today's month a minute after the last input and otherwise sleeps as before; no slide. The desktop takes no input.
24. `stipc/feed_axis`, Shingle's own, scrolls the STIPC pointer by wheel clicks for tests.
25. In a window the layout is fitted inside `padding` (0.12) of the smaller side on each side, and the gap beside its smaller clock is a quarter of the calendar's height; `clock_color` colours the clock's digits, AM or PM and date, unset meaning `color`, which the calendar keeps.

## As built

As described above. Additions: `--at TIME` runs the clock from a given local time, for tests and screenshots; `--trace` prints one JSON line per surface and frame (what is shown, the size, scale, buffer and the ink rows of the digits and the grid); `--screenshot PATH [--scale F]` draws the widget to a PNG without Wayland. `wl_probe --wallpaper OUTPUT` (crates/shingle/examples/wl_probe.rs) maps a background-layer surface over an output, which the harness uses to see clicks pass through the widget.

Subscriptions as built (`shingle-clock-feeds`): as section 13 describes. Additions: `--allow-loopback-http` for tests; `--trace` prints `subscriptions` and `feed` lines and each drawn dot with its colour. The first reload of the subscriptions file and the cache runs before the fetch thread starts, so that the cached dots are in the first frame; with it on the thread they came a frame later, which the GPU harness group `clock-feeds` (tools/gpu_test/clock_feed_checks.py) caught. Testing adds unit tests of the recurrence rules (RFC 5545's examples among them), the zones (VTIMEZONE rules against zoneinfo, gaps and folds, every Windows name present in the system's zoneinfo), both export fixtures, overrides, cancellations, a ten-year file, the subscriptions file (formats, refusals by mode, owner and type, redaction and scrubbing), the cache (modes, hashed names, pruning), the fetcher (validators, 304, redirects and their checks, errors without URLs, a real ureq request to a server on 127.0.0.1), the back-off, the fetch thread's state with a fake transport and clock, the coloured dots and the drawn colours.
