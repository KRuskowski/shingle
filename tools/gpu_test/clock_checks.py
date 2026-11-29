"""Real-client checks of shingle-clock, run inside run.py's namespace.

docs/design/clock-widget.md, "Verification". The group `clock`:

- Offscreen Shingle with `clock_widget.enabled`, anchored top left with
  margins, in pure green, starts the widget itself (`SHINGLE_CLOCK` names
  a wrapper that adds `--trace`), over a `wl_probe --wallpaper`
  background-layer surface that reports clicks. Captures must show the
  digits where the anchor and margins put them, the digits' cap height
  equal to the calendar's height, and the widget hidden by a window and
  back when it closes (bottom layer). A click on the widget must reach
  the wallpaper below it (empty input region). Over 20 quiet seconds
  inside one minute it must not draw or wake at all; at the next minute
  it draws once. Days with events in the calendar file have dots, and
  adding an event redraws. A second instance exits at once with status
  0. SIGKILL more than a minute after its start restarts it at once; a
  second SIGKILL right after waits for the minute.
- A widget run directly with `--at` ten seconds before midnight on the
  last day of a month, at output scale 1.5 with `WAYLAND_DEBUG`: its
  requests must ask for the bottom layer, no keyboard, no exclusive zone
  and an empty input region; its buffer must have the output's device
  pixels, its digits 1.5 times their size, and at midnight the calendar
  turns to the next month with the 1st as today.
- Under headless Wayfire (wayfire_reference.py), anchored bottom right:
  it draws, sits at its anchor and keeps the equal heights.

The group `clock-window` runs it as an ordinary window
(`shingle-clock --window`, docs/design/clock-widget.md, "Window
mode"), started by hand while Shingle's own desktop widget runs: it
must open despite that one (the single-instance lock is per mode) while
a second `--window` exits, be a view with app_id `shingle-clock` and
title "Clock" tiled beside a `wl_probe` window, draw at its tile's size
with the layout fitted inside over its background, redraw at the new
size when the probe closes, and with the clock 0.4 of the calendar's height and
no date line by default. In a capture of the whole output nothing but
the background lies in the default padding (12 % of the smaller side
on each side), the digits are in `clock_color`'s green and the
calendar in `color`'s white. Its calendar is navigated with STIPC keys
(Right, Page Down, Shift+Left, `]`, Home, Esc), wheel clicks of
`stipc/feed_axis` (with Shift for years) and clicks on the arrows, the
title (the year view of twelve months, captured) and a small month; the
hand cursor shows over a target (`set_shape` in its `WAYLAND_DEBUG`),
and a minute after the last input it returns to today's month. Then it
must neither draw nor wake over 20 quiet seconds (the fetch thread
included), draw once at the next minute, and exit with status 0 when
the view is closed.

`run.py --clock PATH` (default target/debug/shingle-clock) names the
binary. Captures are kept as PNG files with `--captures DIR`. Signals
go through `run.signal_checked`, via checks.py's helpers.
"""

import json
import math
import os
import re
import shlex
import signal
import time

import checks
import idle_checks
import launcher_checks
import run
import wayfire_reference

xw = checks.xw
GROUPS = ('clock', 'clock-window')
CLOCK_VARIABLE = 'SHINGLE_CLOCK_BINARY'
# The comm the kernel keeps of `shingle-clock`.
CLOCK_COMM = 'shingle-clock'
GREEN = [0.0, 1.0, 0.0, 1.0]
SIZE = 120
MARGINS = {'top': 100, 'left': 80}
FILES = '/tmp/clock-files'
# The days of the month with events in the calendar file, never in the
# last week, whose dots would hang below the grid; and the day added.
EVENT_DAYS = (3, 10)
ADDED_DAY = 5
QUIET_SECONDS = 20
# How long a crashed widget may wait for its restart beyond the minute.
RESTART_SLACK = 15
WAYFIRE_INI = """[core]
plugins = ipc ipc-rules
"""
BUTTON_LEFT = 0x110

def tolerance(size):
  """Rows a measured top or bottom may differ by: round digits overshoot
  the cap height and the baseline by up to 3 % of their height, and
  ascenders and descenders such as the 7's differ in each text."""
  return math.ceil(0.035 * size) + 1

def green(r, g, b):
  """Whether a pixel shows the widget's green over the dark background or
  the white wallpaper, dimmed weekday names included but not today's
  faint highlight."""
  return g - max(r, b) >= 100

def device(value):
  """A logical size at a scale in device pixels, rounded half up as the
  widget rounds."""
  return math.floor(value + 0.5)

def trace_events(text):
  """The JSON lines of a `--trace` log."""
  return launcher_checks.trace_events(text)

def draws(events):
  """The `draw` events."""
  return [event for event in events if event.get('event') == 'draw']

def surfaces(events):
  """The `surface` events: one per surface the widget made."""
  return [event for event in events if event.get('event') == 'surface']

def ink_rows(shot, left, right, top, bottom):
  """(first, last) row with green pixels in the columns `left` to
  `right` and rows `top` to `bottom` of `shot`, or None."""
  rect = {'x': int(left), 'y': int(top), 'width': int(right - left),
          'height': int(bottom - top)}
  count, box = shot.matching(green, rect)
  if not count:
    return None
  return box[1], box[3]

def green_count(shot, rect=None):
  """How many pixels of `shot` show the widget's green."""
  return shot.matching(green, rect)[0]

def measure(shot, frame, origin, scale=1.0):
  """The digits' and the calendar's ink rows in `shot` for the widget
  whose last `frame` was drawn at logical `origin` and `scale`:
  {'digits': (top, bottom), 'grid': (top, bottom), 'expected_top'}."""
  x, y = origin
  digits_top = (y + frame['digits_ink'][0]) * scale
  grid_left, grid_right = frame['grid_span']
  below = (y + frame['size'][1]) * scale
  start = digits_top - 6 * scale
  return {
      'digits': ink_rows(shot, x * scale, (x + grid_left) * scale - 10,
                         start, below),
      'grid': ink_rows(shot, (x + grid_left) * scale,
                       (x + grid_right) * scale, start, below),
      'expected_top': digits_top,
  }

def equal_heights(measured, size):
  """Whether the digits' and the calendar's ink start and end on the same
  rows, but for the overshoot."""
  digits, grid = measured['digits'], measured['grid']
  return (digits is not None and grid is not None
          and abs(digits[0] - grid[0]) <= tolerance(size)
          and abs(digits[1] - grid[1]) <= tolerance(size))

def placed(measured, size):
  """Whether the digits' ink starts where the layout puts their cap
  height."""
  digits = measured and measured['digits']
  return (digits is not None
          and abs(digits[0] - measured['expected_top']) <= tolerance(size))

def calendar_text(year, month, days):
  """An iCalendar file with an all-day event on each of `days`."""
  events = ''.join(
      'BEGIN:VEVENT\r\n'
      f'UID:clock-check-{day}\r\n'
      f'DTSTART;VALUE=DATE:{year:04}{month:02}{day:02}\r\n'
      f'SUMMARY:Check {day}\r\n'
      'END:VEVENT\r\n' for day in days)
  return ('BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//shingle//check//EN\r\n'
          f'{events}END:VCALENDAR\r\n')

def wrapper(binary, log, arguments=()):
  """A script that runs `binary` with `--trace` and `arguments`,
  appending its output to `log`; the exec keeps the comm
  `shingle-clock`."""
  words = ' '.join(shlex.quote(word) for word in (binary, '--trace',
                                                  *arguments))
  return f'#!/bin/sh\nexec {words} "$@" >>{shlex.quote(log)} 2>&1\n'

def children_named(parent, comm, proc='/proc'):
  """The PIDs of `parent`'s children whose comm is `comm`."""
  found = []
  for entry in os.listdir(proc):
    if not entry.isdigit():
      continue
    try:
      with open(os.path.join(proc, entry, 'stat')) as file:
        stat = file.read()
    except OSError:
      continue
    name = stat[stat.find('(') + 1:stat.rfind(')')]
    fields = stat[stat.rfind(')') + 2:].split()
    if name == comm and len(fields) > 1 and fields[1] == str(parent):
      found.append(int(entry))
  return sorted(found)

def wait_for_quiet_window(second, seconds=QUIET_SECONDS):
  """How long to wait from local `second` of a minute so that `seconds`
  of measuring, with a margin of 3 on both sides, stay inside one
  minute."""
  if 3 <= second <= 57 - seconds:
    return 0
  return (63 - second) % 60

def layer_requests(debug):
  """What a `WAYLAND_DEBUG` log says the widget asked for: {'layer',
  'keyboard', 'exclusive_zone', 'empty_input'}; None for what it did not
  send."""
  # libwayland writes `interface#id`, wayland-rs `interface@id`.
  found = {'layer': None, 'keyboard': None, 'exclusive_zone': None}
  match = re.search(
      r'-> zwlr_layer_shell_v1[@#]\d+\.get_layer_surface\(([^)]*)\)', debug)
  if match:
    arguments = [part.strip() for part in match.group(1).split(',')]
    if len(arguments) >= 4 and arguments[3].isdigit():
      found['layer'] = int(arguments[3])
  match = re.search(r'\.set_keyboard_interactivity\((\d+)\)', debug)
  if match:
    found['keyboard'] = int(match.group(1))
  match = re.search(r'\.set_exclusive_zone\((-?\d+)\)', debug)
  if match:
    found['exclusive_zone'] = int(match.group(1))
  regions = re.findall(
      r'-> wl_surface[@#]\d+\.set_input_region\((\S+?)\)', debug)
  found['empty_input'] = (
      bool(regions) and 'wl_region' in regions[0]
      and not re.search(r'-> wl_region[@#]\d+\.add\(', debug))
  return found

def button_events(output):
  """The `button` events a `wl_probe --report-buttons` printed."""
  return checks.probe_events(output, 'button')

def output_name(compositor):
  """The first output's name from `window-rules/list-outputs`."""
  outputs = compositor.call('window-rules/list-outputs')
  return outputs[0]['name'] if outputs else None

class Widget:
  """A shingle-clock's trace log, whoever started it."""

  def __init__(self, log):
    self.log = log

  def text(self):
    """The log so far."""
    try:
      with open(self.log, errors='replace') as file:
        return file.read()
    except FileNotFoundError:
      return ''

  def events(self):
    """Its trace events."""
    return trace_events(self.text())

  def frames(self):
    """Its `draw` events."""
    return draws(self.events())

  def wait_frames(self, count, timeout=20.0):
    """The draws once there are at least `count`, or None."""
    return xw.wait_for(lambda: (lambda found: found if len(found) >= count
                                else None)(self.frames()), timeout=timeout)

  def last(self):
    """The last draw, or None."""
    frames = self.frames()
    return frames[-1] if frames else None

def save(captures, shot, name):
  """Keeps `shot` as NAME.png with `--captures`."""
  return launcher_checks.save_png(captures, shot, name)

def clock_checks(results, binary, wl_probe, captures):
  """The group `clock`; see the module documentation."""
  clock = os.environ.get(CLOCK_VARIABLE) or os.path.abspath(
      'target/debug/shingle-clock')
  if not os.access(clock, os.X_OK):
    results.check('clock: the shingle-clock binary exists', False, clock)
    return
  os.makedirs(FILES, exist_ok=True)
  _in_shingle(results, binary, wl_probe, clock, captures)
  _at_midnight(results, binary, clock, captures)
  _under_wayfire(results, clock, captures)

def _in_shingle(results, binary, wl_probe, clock, captures):
  """Started by offscreen Shingle; see the module documentation."""
  now = time.localtime()
  calendar = os.path.join(FILES, 'calendar.ics')
  launcher_checks.write_file(
      calendar, calendar_text(now.tm_year, now.tm_mon, EVENT_DAYS))
  log = os.path.join(FILES, 'shingle-clock.log')
  script = os.path.join(FILES, 'shingle-clock.sh')
  launcher_checks.write_file(script, wrapper(clock, log))
  os.chmod(script, 0o755)
  config = dict(checks.BASE_CONFIG)
  config['clock_widget'] = {
      'enabled': True, 'anchor': 'top-left', 'margins': MARGINS,
      'size': SIZE, 'color': GREEN, 'calendar_file': calendar,
  }
  shingle = checks.Shingle(binary, 'clock', config,
                           extra_environment={'SHINGLE_CLOCK': script})
  widget = Widget(log)
  wallpaper = None
  try:
    frames = widget.wait_frames(1)
    first_seen = time.monotonic()
    results.check('clock: Shingle starts shingle-clock when '
                  'clock_widget.enabled is set',
                  bool(frames), checks.tail(widget.text()))
    if not frames:
      return
    frame = frames[-1]
    results.check(
        'clock: it shows today and the calendar file\'s events',
        frame['today'] == now.tm_mday
        and frame['month'] == [now.tm_year, now.tm_mon]
        and frame['events'] == list(EVENT_DAYS),
        json.dumps({key: frame[key] for key in ('today', 'month', 'events')}))
    origin = (MARGINS['left'], MARGINS['top'])
    shot = captures.settled(
        shingle, lambda shot: green_count(shot) > 1000, stable=True)
    save(captures, shot, 'clock-shingle')
    measured = measure(shot, widget.last(), origin) if shot else None
    results.check(
        'clock: the digits sit where the anchor and margins put them',
        placed(measured, SIZE), f'{json.dumps(measured)}')
    results.check(
        'clock: in the capture the calendar is as tall as the digits',
        measured is not None and equal_heights(measured, SIZE),
        json.dumps(measured))
    # The white wallpaper comes after the measurements, which need the
    # dark background behind the dimmed weekday names.
    wallpaper = checks.Client(
        shingle, [wl_probe, 'wallpaper', '--wallpaper', output_name(shingle),
                  '--report-buttons'], 'wallpaper', program='wl_probe')
    xw.wait_for(lambda: 'layer-configure' in wallpaper.output(), timeout=10)
    shot = captures.settled(
        shingle, lambda shot: green_count(shot) > 1000, stable=True)
    save(captures, shot, 'clock-over-wallpaper')
    results.check(
        'clock: a wallpaper mapped after it stays below it',
        shot is not None and green_count(shot) > 1000,
        f'green {green_count(shot) if shot else None}')
    _click_passes(results, shingle, wallpaper, widget.last(), origin)
    _below_windows(results, shingle, wl_probe, captures, widget.last(),
                   origin)
    _quiet(results, shingle, widget)
    _calendar_change(results, widget, calendar, now)
    _second_instance(results, shingle, clock)
    _restart(results, shingle, widget, first_seen)
  finally:
    if wallpaper is not None:
      wallpaper.stop()
    status = shingle.stop()
  results.check('clock: SIGTERM ends Shingle with status 0', status == 0,
                f'status {status}')

def _click_passes(results, shingle, wallpaper, frame, origin):
  """A click on the widget's digits reaches the wallpaper below it."""
  x = round(origin[0] + frame['grid_span'][0] / 2)
  y = round(origin[1] + sum(frame['digits_ink']) / 2)
  before = len(button_events(wallpaper.output()))
  shingle.call('stipc/move_cursor', {'x': x, 'y': y})
  shingle.call('stipc/feed_button', {'combo': 'BTN_LEFT', 'mode': 'full'})
  clicked = xw.wait_for(
      lambda: len(button_events(wallpaper.output())) >= before + 2,
      timeout=5)
  events = button_events(wallpaper.output())[before:]
  results.check(
      'clock: a click on the digits passes through to the wallpaper',
      clicked and all(str(event.get('button')) == str(BUTTON_LEFT)
                      for event in events),
      f'{json.dumps(events)}, {checks.tail(wallpaper.output())}')

def _below_windows(results, shingle, wl_probe, captures, frame, origin):
  """A tiled window hides the widget; closing it shows it again."""
  probe = checks.Client(shingle, [wl_probe, 'cover'], 'cover',
                        program='wl_probe')
  try:
    view = xw.wait_for(lambda: shingle.view('cover'), timeout=15)
    area = {'x': origin[0], 'y': origin[1], 'width': frame['size'][0],
            'height': frame['size'][1]}
    shot = captures.settled(
        shingle, lambda shot: green_count(shot, area) == 0, stable=True)
    save(captures, shot, 'clock-under-window')
    geometry = view and view['geometry']
    covered = geometry and (
        geometry['x'] <= area['x'] and geometry['y'] <= area['y']
        and geometry['x'] + geometry['width'] >= area['x'] + area['width']
        and geometry['y'] + geometry['height'] >= area['y'] + area['height'])
    results.check(
        'clock: a window over it hides it (bottom layer, under windows)',
        covered and shot is not None and green_count(shot, area) == 0,
        f'geometry {json.dumps(geometry)}, '
        f'green {green_count(shot, area) if shot else None}')
  finally:
    probe.stop()
  shot = captures.settled(shingle, lambda shot: green_count(shot) > 1000,
                          stable=True)
  results.check('clock: it shows again when the window closes',
                shot is not None and green_count(shot) > 1000,
                f'green {green_count(shot) if shot else None}')

def _quiet(results, shingle, widget):
  """No draw and no wake-up inside a minute; one draw at the next."""
  pids = children_named(shingle.process.pid, CLOCK_COMM)
  if not pids:
    results.check('clock: Shingle\'s widget process is found', False,
                  'no child called shingle-clock')
    return
  pid = pids[0]
  time.sleep(wait_for_quiet_window(time.localtime().tm_sec))
  drawn = len(widget.frames())
  before = idle_checks.sample(pid)
  time.sleep(QUIET_SECONDS)
  after = idle_checks.sample(pid)
  quiet_draws = len(widget.frames()) - drawn
  wakes = after['main'] - before['main']
  print(f'INFO clock: over {QUIET_SECONDS} s: {quiet_draws} draws, {wakes} '
        f'wake-ups, {after["cpu"] - before["cpu"]:.3f} CPU s', flush=True)
  results.check(
      f'clock: it neither draws nor wakes over {QUIET_SECONDS} quiet '
      'seconds',
      quiet_draws == 0 and wakes == 0,
      f'{quiet_draws} draws, {wakes} wake-ups')
  shown = widget.last()['digits']
  next_minute = 60 - time.localtime().tm_sec + 3
  time.sleep(next_minute)
  frames = widget.frames()[drawn:]
  expected = time.strftime('%H:%M')
  results.check(
      'clock: at the next minute it draws once, with the new time',
      len(frames) == 1 and frames[0]['reason'] == 'time'
      and frames[0]['digits'] == expected and shown != expected,
      json.dumps([[frame['reason'], frame['digits']] for frame in frames]))

def _calendar_change(results, widget, calendar, now):
  """Rewriting the calendar file redraws with the new event's dot."""
  drawn = len(widget.frames())
  days = sorted((*EVENT_DAYS, ADDED_DAY))
  temporary = calendar + '.new'
  launcher_checks.write_file(
      temporary, calendar_text(now.tm_year, now.tm_mon, days))
  # Replaced by a rename, as editors and sync tools save.
  os.rename(temporary, calendar)
  frames = widget.wait_frames(drawn + 1, timeout=10)
  frame = frames[-1] if frames else None
  results.check(
      'clock: a changed calendar file redraws with the new event\'s dot',
      frame is not None and frame['reason'] == 'calendar'
      and frame['events'] == days,
      json.dumps(frame and {key: frame[key] for key in ('reason', 'events')}))

def _second_instance(results, shingle, clock):
  """A second widget on the same display leaves at once with status 0."""
  second = checks.Client(shingle, [clock], 'second-clock')
  status = second.exited(10)
  if status is None:
    second.stop()
  results.check(
      'clock: a second instance on the same display exits with status 0',
      status == 0 and 'already running' in second.output(),
      f'status {status}, {checks.tail(second.output())}')

def _restart(results, shingle, widget, first_seen):
  """SIGKILL more than a minute after the widget started: Shingle starts
  it again at once. SIGKILL again at once: the next start waits for the
  minute."""
  time.sleep(max(0.0, first_seen + 62 - time.monotonic()))
  restarts = []
  for _ in range(2):
    pids = xw.wait_for(
        lambda: children_named(shingle.process.pid, CLOCK_COMM), timeout=10)
    if not pids:
      results.check('clock: the widget runs before the crash', False,
                    checks.tail(shingle.log_text(), 3))
      return
    made = len(surfaces(widget.events()))
    run.signal_checked(pids[0], signal.SIGKILL, CLOCK_COMM)
    killed = time.monotonic()
    restarted = xw.wait_for(
        lambda: len(surfaces(widget.events())) > made,
        timeout=60 + RESTART_SLACK)
    restarts.append(time.monotonic() - killed if restarted else None)
  first, second = restarts
  results.check(
      'clock: a crash a minute after the start is restarted at once',
      first is not None and first < RESTART_SLACK,
      f'after {first} s, {checks.tail(shingle.log_text(), 2)}')
  results.check(
      'clock: a crash right after a restart waits for the minute',
      second is not None and 55 <= second <= 60 + RESTART_SLACK,
      f'after {second} s, {checks.tail(shingle.log_text(), 2)}')

def _at_midnight(results, binary, clock, captures):
  """`--at` before midnight at scale 1.5, with `WAYLAND_DEBUG`."""
  config = dict(checks.BASE_CONFIG)
  config['output'] = {'scale': 1.5}
  shingle = checks.Shingle(binary, 'clock-scaled', config)
  config_path = os.path.join(FILES, 'scaled.yaml')
  launcher_checks.write_file(config_path, json.dumps({'clock_widget': {
      'size': SIZE, 'color': GREEN,
      'calendar_file': os.path.join(FILES, 'none.ics')}}))
  client = checks.Client(
      shingle, [clock, '--trace', '--config', config_path, '--at',
                '2026-11-30T23:59:52'],
      'midnight-clock', extra_environment={'WAYLAND_DEBUG': '1'})
  widget = Widget(client.log_path)
  try:
    frames = widget.wait_frames(1)
    requests = layer_requests(client.output())
    results.check(
        'clock: it asks for the bottom layer, no keyboard, no exclusive '
        'zone and an empty input region',
        requests == {'layer': 1, 'keyboard': 0, 'exclusive_zone': 0,
                     'empty_input': True},
        json.dumps(requests))
    frame = frames[-1] if frames else None
    scale = frame and frame['scale']
    expected = frame and [device(side * 1.5) for side in frame['size']]
    results.check(
        'clock: at scale 1.5 its buffer has the output\'s device pixels',
        frame is not None and scale == 1.5 and frame['buffer'] == expected,
        json.dumps(frame and {key: frame[key]
                              for key in ('scale', 'size', 'buffer')}))
    if frame is None:
      return
    shot = captures.settled(
        shingle, lambda shot: green_count(shot) > 1000, stable=True)
    save(captures, shot, 'clock-scale-1.5')
    measured = None
    if shot is not None:
      # Centred on the output, whose logical size is the capture's.
      origin = ((shot.width / 1.5 - frame['size'][0]) / 2,
                (shot.height / 1.5 - frame['size'][1]) / 2)
      measured = measure(shot, frame, origin, 1.5)
    digits = measured and measured['digits']
    results.check(
        'clock: at scale 1.5 the digits are 1.5 times as tall and the '
        'calendar matches them',
        digits is not None
        and abs(digits[1] - digits[0] + 1 - SIZE * 1.5)
        <= tolerance(SIZE * 1.5) * 2
        and equal_heights(measured, SIZE * 1.5),
        json.dumps(measured))
    turned = xw.wait_for(
        lambda: (lambda last: last if last and last['month'] == [2026, 12]
                 else None)(widget.last()), timeout=20)
    results.check(
        'clock: at midnight the calendar turns to the next month with the '
        '1st as today',
        turned is not None and turned['today'] == 1
        and turned['digits'] == '00:00' and turned['reason'] == 'time',
        json.dumps(turned and {key: turned[key] for key in
                               ('reason', 'digits', 'month', 'today')}))
    shot = captures.settled(
        shingle, lambda shot: green_count(shot) > 1000, stable=True)
    save(captures, shot, 'clock-midnight')
  finally:
    client.stop()
    shingle.stop()

def _under_wayfire(results, clock, captures):
  """Anchored bottom right under headless Wayfire; INFO when Wayfire
  cannot run here."""
  try:
    wayfire = wayfire_reference.Wayfire('clock-wayfire', WAYFIRE_INI)
  except RuntimeError as error:
    print(f'INFO clock: no headless Wayfire to run under: {error}',
          flush=True)
    return
  margins = {'bottom': 40, 'right': 60}
  config_path = os.path.join(FILES, 'wayfire.yaml')
  launcher_checks.write_file(config_path, json.dumps({'clock_widget': {
      'anchor': 'bottom-right', 'margins': margins, 'size': SIZE,
      'color': GREEN, 'calendar_file': os.path.join(FILES, 'none.ics')}}))
  client = checks.Client(wayfire, [clock, '--trace', '--config', config_path],
                         'wayfire-clock')
  widget = Widget(client.log_path)
  try:
    frames = widget.wait_frames(1)
    results.check('clock: under headless Wayfire it draws',
                  bool(frames), checks.tail(client.output()))
    if not frames:
      return
    frame = frames[-1]
    shot = captures.settled(
        wayfire, lambda shot: green_count(shot) > 1000, stable=True)
    save(captures, shot, 'clock-wayfire')
    if shot is None:
      results.check('clock: under headless Wayfire grim captures it', False)
      return
    origin = (shot.width - margins['right'] - frame['size'][0],
              shot.height - margins['bottom'] - frame['size'][1])
    measured = measure(shot, frame, origin)
    results.check(
        'clock: under headless Wayfire it sits at the bottom right '
        'margins with the calendar as tall as the digits',
        placed(measured, SIZE) and equal_heights(measured, SIZE),
        f'output {shot.width}x{shot.height}, {json.dumps(measured)}')
  finally:
    client.stop()
    wayfire.stop()

WINDOW_BACKGROUND = [0.2, 0.0, 0.2, 1.0]
WHITE = [1.0, 1.0, 1.0, 1.0]
# clock_widget.padding's default, which the window group leaves set.
WINDOW_PADDING = 0.12

def purple(r, g, b):
  """The window's background, `WINDOW_BACKGROUND`, as drawn."""
  return 40 <= r <= 64 and g <= 10 and 40 <= b <= 64

def rect_of(geometry):
  """A capture rectangle from a view's `geometry`."""
  return {key: geometry[key] for key in ('x', 'y', 'width', 'height')}

def side_by_side(first, second):
  """Whether two geometries share no pixel and sit in one row."""
  apart = (first['x'] + first['width'] <= second['x']
           or second['x'] + second['width'] <= first['x'])
  return apart and first['y'] == second['y']

def border(frame, padding=WINDOW_PADDING):
  """The window's padding in logical pixels on each side."""
  return padding * min(frame['size'])

def fitted_inside(frame, padding=WINDOW_PADDING):
  """Whether a window draw's fitted layout lies within its size less the
  padding on each side and touches two opposite sides of that inside
  (it keeps the aspect and is as large as fits)."""
  factor, x, y = frame['fit']
  width, height = frame['size']
  content_width, content_height = frame['content']
  pad = border(frame, padding)
  right = x + content_width * factor
  bottom = y + content_height * factor
  inside = (x >= pad - 0.01 and y >= pad - 0.01
            and right <= width - pad + 0.01
            and bottom <= height - pad + 0.01)
  touches = abs(x - pad) < 0.51 or abs(y - pad) < 0.51
  return inside and touches

def white(r, g, b):
  """The calendar's white text."""
  return min(r, g, b) > 200

def drawn_rect(frame, origin, left, top, right, bottom):
  """The output rectangle of layout box (`left`, `top`, `right`,
  `bottom`) of a window draw whose window is at `origin`."""
  factor, x, y = frame['fit']
  x0 = origin[0] + x + left * factor
  y0 = origin[1] + y + top * factor
  return {'x': int(x0), 'y': int(y0),
          'width': int((right - left) * factor),
          'height': int((bottom - top) * factor)}

def style_counts(shot, frame, origin):
  """What a window's capture shows where: {'band': pixels in the
  padding that are not the background, 'clock': (green, white) in the
  digits' box, 'calendar': (green, white) in the calendar's box}."""
  width, height = frame['size']
  pad = int(border(frame)) - 1
  band = 0
  for rect in ({'x': 0, 'y': 0, 'width': width, 'height': pad},
               {'x': 0, 'y': height - pad, 'width': width, 'height': pad},
               {'x': 0, 'y': 0, 'width': pad, 'height': height},
               {'x': width - pad, 'y': 0, 'width': pad, 'height': height}):
    rect = {'x': rect['x'] + origin[0], 'y': rect['y'] + origin[1],
            'width': rect['width'], 'height': rect['height']}
    band += rect['width'] * rect['height'] - shot.matching(purple, rect)[0]
  top, bottom = frame['digits_ink']
  left, right = frame['grid_span']
  clock = drawn_rect(frame, origin, 0, top - 4, left - 8, bottom + 4)
  grid_top, grid_bottom = frame['grid_ink']
  calendar = drawn_rect(frame, origin, left, grid_top - 30, right,
                        grid_bottom + 8)

  def pair(rect):
    return (shot.matching(green, rect)[0], shot.matching(white, rect)[0])

  return {'band': band, 'clock': pair(clock), 'calendar': pair(calendar)}

def clock_window_checks(results, binary, wl_probe, captures):
  """The group `clock-window`; see the module documentation."""
  clock = os.environ.get(CLOCK_VARIABLE) or os.path.abspath(
      'target/debug/shingle-clock')
  if not os.access(clock, os.X_OK):
    results.check('clock-window: the shingle-clock binary exists', False,
                  clock)
    return
  os.makedirs(FILES, exist_ok=True)
  log = os.path.join(FILES, 'desktop-clock.log')
  script = os.path.join(FILES, 'desktop-clock.sh')
  launcher_checks.write_file(script, wrapper(clock, log))
  os.chmod(script, 0o755)
  config = dict(checks.BASE_CONFIG)
  config['clock_widget'] = {
      'enabled': True, 'size': SIZE, 'color': GREEN,
      'calendar_file': os.path.join(FILES, 'none.ics')}
  shingle = checks.Shingle(binary, 'clock-window', config,
                           extra_environment={'SHINGLE_CLOCK': script})
  window_config = os.path.join(FILES, 'window.yaml')
  launcher_checks.write_file(window_config, json.dumps({'clock_widget': {
      'size': SIZE, 'color': WHITE, 'clock_color': GREEN,
      'background': WINDOW_BACKGROUND,
      'calendar_file': os.path.join(FILES, 'none.ics')}}))
  probe = None
  client = None
  try:
    desktop = Widget(log)
    results.check('clock-window: Shingle\'s desktop widget runs',
                  bool(desktop.wait_frames(1)), checks.tail(desktop.text()))
    probe = checks.Client(shingle, [wl_probe, 'probe'], 'probe',
                          program='wl_probe')
    xw.wait_for(lambda: shingle.view('probe'), timeout=15)
    client = checks.Client(
        shingle, [clock, '--window', '--trace', '--config', window_config],
        'window-clock', extra_environment={'WAYLAND_DEBUG': '1'})
    widget = Widget(client.log_path)
    view = xw.wait_for(lambda: shingle.view('shingle-clock'), timeout=15)
    results.check(
        'clock-window: --window opens beside the desktop widget as a view '
        'with app_id shingle-clock and title Clock',
        view is not None and view.get('title') == 'Clock',
        json.dumps(view) if view else checks.tail(client.output()))
    if view is None:
      return
    second = checks.Client(shingle, [clock, '--window', '--config',
                                     window_config], 'second-window')
    status = second.exited(10)
    if status is None:
      second.stop()
    results.check(
        'clock-window: a second --window exits with status 0',
        status == 0 and 'already running' in second.output(),
        f'status {status}, {checks.tail(second.output())}')
    _tiled(results, shingle, widget, captures)
    _retiled(results, shingle, widget, probe)
    probe = None
    _styled(results, shingle, widget, captures)
    _navigation(results, shingle, widget, client, captures)
    _window_quiet(results, widget, client)
    shingle.call('window-rules/close-view',
                 {'id': shingle.view('shingle-clock')['id']})
    status = client.exited(10)
    results.check('clock-window: closing the view ends it with status 0',
                  status == 0, f'status {status}')
  finally:
    for running in (probe, client):
      if running is not None:
        running.stop()
    status = shingle.stop()
  results.check('clock-window: SIGTERM ends Shingle with status 0',
                status == 0, f'status {status}')

def _matching_frame(widget, geometry, timeout=15):
  """The last window draw at `geometry`'s size, waiting for it."""
  size = [geometry['width'], geometry['height']]
  return xw.wait_for(
      lambda: next((frame for frame in reversed(widget.frames())
                    if frame.get('mode') == 'window'
                    and frame['size'] == size), None), timeout=timeout)

def _tiled(results, shingle, widget, captures):
  """It tiles beside the probe, drawn at its tile's size."""
  views = xw.wait_for(
      lambda: (lambda pair: pair if all(pair) and side_by_side(
          pair[0]['geometry'], pair[1]['geometry']) else None)(
              (shingle.view('probe'), shingle.view('shingle-clock'))),
      timeout=15)
  results.check(
      'clock-window: it tiles beside the probe window',
      views is not None,
      json.dumps([shingle.view(name) and shingle.view(name)['geometry']
                  for name in ('probe', 'shingle-clock')]))
  if views is None:
    return
  geometry = views[1]['geometry']
  frame = _matching_frame(widget, geometry)
  results.check(
      'clock-window: it draws at its tile\'s size with the layout fitted '
      'inside',
      frame is not None and fitted_inside(frame),
      json.dumps(frame and {key: frame[key] for key in
                            ('size', 'content', 'fit', 'buffer')}))
  area = rect_of(geometry)
  shot = captures.settled(
      shingle, lambda shot: green_count(shot, area) > 1000, stable=True)
  save(captures, shot, 'clock-window-tiled')
  counts = shot and (green_count(shot, area), shot.matching(purple, area)[0])
  results.check(
      'clock-window: in the capture its tile holds the digits over its '
      'background',
      counts is not None and counts[0] > 1000
      and counts[1] > area['width'] * area['height'] // 4,
      f'green, background pixels {counts}')

def _styled(results, shingle, widget, captures):
  """The capture of the whole-output window: nothing but background in
  the padding, green digits and a white calendar."""
  view = shingle.view('shingle-clock')
  geometry = view['geometry']
  frame = _matching_frame(widget, geometry)
  if frame is None:
    results.check('clock-window: it draws at the whole output', False)
    return
  origin = (geometry['x'], geometry['y'])
  area = rect_of(geometry)
  shot = captures.settled(
      shingle, lambda shot: green_count(shot, area) > 1000, stable=True)
  save(captures, shot, 'clock-window-style')
  counts = style_counts(shot, frame, origin) if shot else None
  results.check(
      'clock-window: the padding (12 % of the smaller side) holds only the '
      'background',
      counts is not None and counts['band'] == 0
      and fitted_inside(frame),
      json.dumps({'border': border(frame), 'fit': frame['fit'],
                  'counts': counts}))
  results.check(
      'clock-window: the digits are drawn in clock_color and the calendar '
      'in color',
      counts is not None and counts['clock'][0] > 1000
      and counts['clock'][1] == 0 and counts['calendar'][1] > 200
      and counts['calendar'][0] == 0,
      json.dumps(counts))

def _retiled(results, shingle, widget, probe):
  """Closing the probe gives it the whole output; it redraws there."""
  before = shingle.view('shingle-clock')['geometry']
  probe.stop()
  geometry = xw.wait_for(
      lambda: (lambda view: view['geometry'] if view and view['geometry']
               != before else None)(shingle.view('shingle-clock')),
      timeout=15)
  frame = geometry and _matching_frame(widget, geometry)
  results.check(
      'clock-window: when the probe closes it redraws at its new tile size',
      frame is not None and frame['reason'] == 'configure'
      and fitted_inside(frame),
      json.dumps({'before': before, 'after': geometry,
                  'frame': frame and {key: frame[key] for key in
                                      ('reason', 'size', 'fit')}}))

def shifted_month(year, month, delta):
  """(year, month) `delta` months after `year`-`month`."""
  index = year * 12 + month - 1 + delta
  return [index // 12, index % 12 + 1]

def target_centre(frame, name, origin):
  """The output point at the middle of the draw's target `name`."""
  for target in frame.get('targets') or []:
    if target['target'] == name:
      x, y, width, height = target['rect']
      return (round(origin[0] + x + width / 2),
              round(origin[1] + y + height / 2))
  return None

def cursor_shapes(debug):
  """The shapes a `WAYLAND_DEBUG` log set, in order."""
  return [int(shape) for shape in re.findall(
      r'-> wp_cursor_shape_device_v1[@#]\d+\.set_shape\(\d+, (\d+)\)',
      debug)]

# wp_cursor_shape_device_v1's `default` and `pointer` (the hand).
SHAPE_DEFAULT = 1
SHAPE_POINTER = 4

class Navigator:
  """Feeds input to the windowed clock and waits for its next draw."""

  def __init__(self, shingle, widget):
    self.shingle = shingle
    self.widget = widget
    view = shingle.view('shingle-clock')
    self.origin = (view['geometry']['x'], view['geometry']['y'])
    self.inputs = []

  def drawn(self, before, timeout=5):
    """The first draw after index `before`, or None."""
    return xw.wait_for(
        lambda: (lambda frames: frames[before] if len(frames) > before
                 else None)(self.widget.frames()), timeout=timeout)

  def act(self, what, feed):
    """Runs `feed` and returns the draw it caused, or None."""
    before = len(self.widget.frames())
    feed()
    frame = self.drawn(before)
    self.inputs.append((what, frame and (frame['month'], frame['view'],
                                         frame['title'])))
    return frame

  def key(self, name, shift=False):
    """A key press and release, with Shift held around it."""
    def feed():
      if shift:
        self.shingle.call('stipc/feed_key',
                          {'key': 'KEY_LEFTSHIFT', 'state': True})
      for pressed in (True, False):
        self.shingle.call('stipc/feed_key', {'key': name, 'state': pressed})
      if shift:
        self.shingle.call('stipc/feed_key',
                          {'key': 'KEY_LEFTSHIFT', 'state': False})
    return self.act(('shift+' if shift else '') + name, feed)

  def wheel(self, steps, shift=False):
    """Wheel clicks over the window."""
    def feed():
      if shift:
        self.shingle.call('stipc/feed_key',
                          {'key': 'KEY_LEFTSHIFT', 'state': True})
      self.shingle.call('stipc/feed_axis', {'steps': steps})
      if shift:
        self.shingle.call('stipc/feed_key',
                          {'key': 'KEY_LEFTSHIFT', 'state': False})
    return self.act(f'{"shift+" if shift else ""}wheel {steps}', feed)

  def click(self, target):
    """A click on the last draw's `target`."""
    point = target_centre(self.widget.last(), target, self.origin)
    if point is None:
      self.inputs.append((f'click {target}', 'no such target'))
      return None

    def feed():
      self.shingle.call('stipc/move_cursor', {'x': point[0], 'y': point[1]})
      self.shingle.call('stipc/feed_button',
                        {'combo': 'BTN_LEFT', 'mode': 'full'})
    return self.act(f'click {target}', feed)

def _navigation(results, shingle, widget, client, captures):
  """Keys, the wheel and clicks move the calendar; it comes back."""
  # Inside one minute, so that no minute's draw comes between an input
  # and its own.
  time.sleep(wait_for_quiet_window(time.localtime().tm_sec, 25))
  now = time.localtime()
  today = [now.tm_year, now.tm_mon]
  first = widget.last()
  digits = first['digits_ink'][1] - first['digits_ink'][0]
  grid = first['grid_ink'][1] - first['grid_ink'][0]
  results.check(
      'clock-window: the clock is 0.4 of the calendar\'s height, without '
      'the date',
      abs(digits / grid - 0.4) < 0.01 and first['date'] == '',
      f'digits {digits:.1f}, calendar {grid:.1f}, date {first["date"]!r}')
  view = shingle.view('shingle-clock')
  shingle.call('window-rules/focus-view', {'id': view['id']})
  # The pointer rests in the window's middle for the wheel.
  geometry = view['geometry']
  shingle.call('stipc/move_cursor', {
      'x': geometry['x'] + geometry['width'] // 2,
      'y': geometry['y'] + geometry['height'] - 5})
  nav = Navigator(shingle, widget)

  def month(delta):
    return shifted_month(*today, delta)

  steps = [
      ('Right', nav.key('KEY_RIGHT'), month(1)),
      ('Page Down', nav.key('KEY_PAGEDOWN'), month(2)),
      ('Shift+Left', nav.key('KEY_LEFT', shift=True), month(-10)),
      (']', nav.key('KEY_RIGHTBRACE'), month(2)),
      ('Home', nav.key('KEY_HOME'), today),
      ('wheel down', nav.wheel(1), month(1)),
      ('wheel up twice', nav.wheel(-2), month(-1)),
      ('Shift+wheel', nav.wheel(1, shift=True), month(11)),
      ('t', nav.key('KEY_T'), today),
      ('the next arrow', nav.click('Next'), month(1)),
      ('the previous arrow', nav.click('Previous'), today),
  ]
  wrong = [(name, frame and frame['month'], expected)
           for name, frame, expected in steps
           if frame is None or frame['month'] != expected
           or frame['view'] != 'month' or frame['reason'] != 'input']
  results.check(
      'clock-window: keys, wheel clicks and the arrows move it by months '
      'and years',
      not wrong, json.dumps({'wrong': wrong, 'inputs': nav.inputs}))
  shapes = cursor_shapes(client.output())
  results.check(
      'clock-window: the hand cursor shows over an arrow and the arrow '
      'elsewhere',
      SHAPE_POINTER in shapes and SHAPE_DEFAULT in shapes,
      f'shapes set {shapes}')
  year = nav.click('Header')
  ok = (year is not None and year['view'] == 'year'
        and year['title'] == str(now.tm_year) and year['highlights'] == 1
        and len([target for target in year['targets']
                 if target['target'].startswith('Month')]) == 12)
  area = rect_of(view['geometry'])
  shot = captures.settled(
      shingle, lambda shot: green_count(shot, area) > 1000, stable=True)
  save(captures, shot, 'clock-window-year')
  results.check(
      'clock-window: a click on the title shows the year\'s twelve months '
      'with this month marked',
      ok and shot is not None,
      json.dumps(year and {key: year[key] for key in
                           ('view', 'title', 'highlights', 'month')}))
  march = nav.click('Month(3)')
  results.check(
      'clock-window: a click on a small month opens it',
      march is not None and march['view'] == 'month'
      and march['month'] == [now.tm_year, 3],
      json.dumps(march and march['month']))
  nav.click('Header')
  back = nav.key('KEY_ESC')
  results.check(
      'clock-window: Esc in the year view goes back to the month',
      back is not None and back['view'] == 'month'
      and back['month'] == [now.tm_year, 3],
      json.dumps(nav.inputs[-2:]))
  # A minute after the last input it shows today's month again.
  drawn = len(widget.frames())
  started = time.monotonic()
  idle = xw.wait_for(
      lambda: next((frame for frame in widget.frames()[drawn:]
                    if frame['reason'] == 'idle'), None), timeout=75)
  took = time.monotonic() - started
  results.check(
      'clock-window: a minute after the last input it returns to today\'s '
      'month',
      idle is not None and idle['month'] == today and idle['view'] == 'month'
      and idle['today'] == now.tm_mday and 55 <= took <= 65,
      json.dumps({'after': round(took, 1),
                  'frame': idle and {key: idle[key] for key in
                                     ('reason', 'month', 'today')}}))

def _window_quiet(results, widget, client):
  """No draw and no wake-up of any thread inside a minute; one draw at
  the next."""
  pid = client.process.pid
  time.sleep(wait_for_quiet_window(time.localtime().tm_sec))
  drawn = len(widget.frames())
  before = idle_checks.sample(pid)
  time.sleep(QUIET_SECONDS)
  after = idle_checks.sample(pid)
  draws = len(widget.frames()) - drawn
  wakes = after['main'] - before['main']
  switches = after['threads'] - before['threads']
  print(f'INFO clock-window: over {QUIET_SECONDS} s: {draws} draws, '
        f'{wakes} main wake-ups, {switches} switches of all threads',
        flush=True)
  results.check(
      f'clock-window: it neither draws nor wakes over {QUIET_SECONDS} '
      'quiet seconds',
      draws == 0 and wakes == 0 and switches == 0,
      f'{draws} draws, {wakes} wake-ups, {switches} switches')
  time.sleep(60 - time.localtime().tm_sec + 3)
  frames = widget.frames()[drawn:]
  expected = time.strftime('%H:%M')
  results.check(
      'clock-window: at the next minute it draws once, with the new time',
      len(frames) == 1 and frames[0]['reason'] == 'time'
      and frames[0]['digits'] == expected,
      json.dumps([[frame['reason'], frame['digits']] for frame in frames]))

CHECKS = {'clock': clock_checks, 'clock-window': clock_window_checks}
