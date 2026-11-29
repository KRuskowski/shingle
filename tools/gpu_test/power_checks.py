"""Real-client checks of the power menu, run inside run.py's namespace.

docs/design/power-menu.md, section 9. Offscreen Shingle on the render
node shows a `wl_probe --pattern` window, and `shingle-launcher --power
--trace` (the release build by default, `run.py --launcher PATH`) runs as
its client; its trace lines (one JSON object per frame, with every
button's label, focus, confirmation and rectangle, and one per action
run) say what it shows, and STIPC keys and pointer drive it.

No real power action can run here. The config points lock, suspend,
restart and shut down at a recording script; `SHINGLE_POWER_DRY_RUN=1`
makes the actions' own commands print what they would run instead; a
`systemctl` and a `loginctl` that only record come first on PATH, the
system bus address names nothing and `XDG_SESSION_ID` is empty. The
group fails if the fake `systemctl` or `loginctl` ever ran. Log out
under Shingle is real: it calls Shingle's `shingle/quit`, which ends
that offscreen Shingle in the namespace.

The group `power` checks:

- Ctrl+Alt+Delete, bound in the YAML config, opens the menu with five
  buttons, each with its white Lucide icon in `grim`; the panel is
  frosted glass (the pattern's edges blurred inside it, sharp and
  unchanged outside), and the focused button has a faint white fill;
- arrows and Tab move the focus; R arms Restart ("Restart?"), which
  turns back after `power.confirm_seconds`, and R and Enter run the
  restart override; S twice runs shut down's, U suspend's at once and
  L lock's; Esc and a click outside close without running anything;
- hovering focuses and two clicks on Restart run it;
- the binding toggles: a second `--power` closes the first, and the
  launcher takes over from an open power menu;
- without overrides, restart is `systemctl reboot` in a dry run;
- the launcher lists the actions in its Session category and search,
  where Restart asks once more in place before it runs;
- E and Enter log out through `shingle/quit`: Shingle exits with status
  0 and writes its session;
- under headless Wayfire (wayfire_reference.py) the menu shows with the
  blur, S twice runs shut down's override, and log out is `loginctl
  terminate-session` in a dry run, since Wayfire's IPC has no
  `shingle/quit`.

Captures are kept as PNG files with `--captures`. Signals go through
`run.signal_checked`, via checks.py's Shingle and Client helpers.
"""

import json
import os
import subprocess
import time

import checks
import launcher_checks
import wayfire_reference

xw = checks.xw
GROUPS = ('power', 'power-keyboard')
LAUNCHER_VARIABLE = launcher_checks.LAUNCHER_VARIABLE
LAUNCHER_COMM = launcher_checks.LAUNCHER_COMM
PROBE = 'power-pattern'
ACTIONS = ('lock', 'logout', 'suspend', 'restart', 'shutdown')
LABELS = ('Lock', 'Log out', 'Suspend', 'Restart', 'Shut down')
CONFIRM_SECONDS = 1.5
WAYFIRE_INI = launcher_checks.WAYFIRE_INI
KEYS = {'enter': 'KEY_ENTER', 'esc': 'KEY_ESC', 'tab': 'KEY_TAB',
        'left': 'KEY_LEFT', 'right': 'KEY_RIGHT', 'ctrl': 'KEY_LEFTCTRL',
        'alt': 'KEY_LEFTALT', 'delete': 'KEY_DELETE'}
# White enough to be an icon's stroke over the darkened blur.
WHITE = 200
# The least number of white pixels in a 44-pixel icon.
ICON_PIXELS = 30
# How much brighter the focused button's faint fill is than the same
# place unfocused, in its darkest channel.
FILL_LIFT = 8
FAKE_SCRIPT = """#!/bin/sh
echo "$(basename "$0") $*" >> {log}
"""
RECORD_SCRIPT = """#!/bin/sh
echo "$*" >> {log}
"""

def write_script(path, text):
  """Writes an executable script."""
  launcher_checks.write_file(path, text)
  os.chmod(path, 0o755)

class Bench:
  """The recording script, the fake systemctl and loginctl, and what
  every client of the group runs with."""

  def __init__(self, directory):
    self.directory = directory
    self.bin = os.path.join(directory, 'bin')
    os.makedirs(self.bin, exist_ok=True)
    self.records = os.path.join(directory, 'records.log')
    self.forbidden = os.path.join(directory, 'forbidden.log')
    self.record = os.path.join(self.bin, 'record')
    write_script(self.record, RECORD_SCRIPT.format(log=self.records))
    for name in ('systemctl', 'loginctl'):
      write_script(os.path.join(self.bin, name),
                   FAKE_SCRIPT.format(log=self.forbidden))
    self.data = os.path.join(directory, 'launcher')
    os.makedirs(os.path.join(self.data, 'system', 'applications'),
                exist_ok=True)

  def guards(self):
    """The guards against a real power action, for Shingle and every
    client."""
    return {
        'PATH': f'{self.bin}:{os.environ.get("PATH", "/usr/bin:/bin")}',
        'SHINGLE_POWER_DRY_RUN': '1',
        'DBUS_SYSTEM_BUS_ADDRESS': 'unix:path=/nonexistent',
        'XDG_SESSION_ID': '',
    }

  def environment(self):
    """The guards and private launcher data, for every client."""
    return {
        **self.guards(),
        'XDG_DATA_HOME': os.path.join(self.data, 'data'),
        'XDG_DATA_DIRS': os.path.join(self.data, 'system'),
        'XDG_STATE_HOME': os.path.join(self.data, 'state'),
        'XDG_CACHE_HOME': os.path.join(self.data, 'cache'),
    }

  def recorded(self):
    """The recording script's lines."""
    return read_lines(self.records)

  def forbidden_runs(self):
    """What the fake systemctl and loginctl were asked to do."""
    return read_lines(self.forbidden)

def read_lines(path):
  """The lines of `path`, or none."""
  try:
    with open(path) as file:
      return [line.strip() for line in file if line.strip()]
  except FileNotFoundError:
    return []

def power_config(bench, overrides=True, **extra):
  """BASE_CONFIG without gaps, with the power menu's overrides pointing
  at the recording script (lock, suspend, restart and shut down) and
  Ctrl+Alt+Delete running it."""
  config = json.loads(json.dumps(checks.BASE_CONFIG))
  config['animate'] = {'open_animation': 'none'}
  config['tiling'] = {'animation_duration': 0,
                      'gaps': {'top': 0, 'right': 0, 'bottom': 0, 'left': 0,
                               'inner': 0}}
  power = {'confirm_seconds': CONFIRM_SECONDS}
  if overrides:
    for action in ('lock', 'suspend', 'restart', 'shutdown'):
      power[action] = {'command': f'{bench.record} {action}'}
  config['power'] = power
  config.update(extra)
  return config

def trace_events(text):
  """The JSON objects of a trace."""
  return launcher_checks.trace_events(text)

def frames(events):
  """The power menu's frames among `events`."""
  return [event for event in events if event.get('event') == 'frame'
          and event.get('mode') == 'power']

def labels(frame):
  """The labels a frame's buttons show."""
  return [button['label'] for button in (frame or {}).get('buttons', [])]

def selected(frame):
  """The index of a frame's focused button, or None."""
  for index, button in enumerate((frame or {}).get('buttons', [])):
    if button.get('selected'):
      return index
  return None

def centre(rect):
  """The middle of a trace rectangle."""
  return (int(rect['x'] + rect['width'] / 2),
          int(rect['y'] + rect['height'] / 2))

def gap_column(frame):
  """The x of the middle of the gap between the two buttons nearest to
  the panel's middle, for a column inside the panel that crosses no
  button."""
  buttons = [button['rect'] for button in frame['buttons']]
  middle = frame['panel']['x'] + frame['panel']['width'] / 2
  gaps = [(left['x'] + left['width'] + right['x']) / 2
          for left, right in zip(buttons, buttons[1:])]
  return int(min(gaps, key=lambda x: abs(x - middle))) if gaps else None

def inner_profiles(shot, geometry, frame, span=40):
  """The pixels of `shot` across the pattern's edges inside the panel
  where it draws nothing: along a row in its top padding across the
  vertical edge, and down a column in a gap between buttons across the
  horizontal edge; None when the edges are not there."""
  panel = frame['panel']
  middle_x = geometry['x'] + geometry['width'] // 2
  middle_y = geometry['y'] + geometry['height'] // 2
  top = min(button['rect']['y'] for button in frame['buttons'])
  row = int((panel['y'] + top) / 2)
  column = gap_column(frame)
  if (column is None or not panel['y'] < row < top
      or not panel['x'] < middle_x - span
      or middle_x + span > panel['x'] + panel['width']
      or not top < middle_y - span):
    return None
  across = [shot.pixel(x, row)
            for x in range(middle_x - span, middle_x + span)]
  down = [shot.pixel(column, y)
          for y in range(middle_y - span, middle_y + span)]
  return across, down

def white_in(shot, rect):
  """How many white pixels the trace rectangle `rect` holds in `shot`."""
  return launcher_checks.bright_pixels(shot, rect, WHITE)

def fill_point(button):
  """A point inside a button's lower left corner, away from its icon,
  label and outline."""
  rect = button['rect']
  return (int(rect['x'] + 10), int(rect['y'] + rect['height'] - 10))

class Menu:
  """One run of `shingle-launcher --power` against a compositor."""

  count = 0

  def __init__(self, compositor, binary, bench, config_path, power=True,
               extra=None):
    Menu.count += 1
    self.compositor = compositor
    arguments = [binary, '--config', config_path, '--trace']
    if power:
      arguments.insert(1, '--power')
    environment = bench.environment()
    environment.update(extra or {})
    self.client = checks.Client(
        compositor, arguments, f'power-{Menu.count}',
        extra_environment=environment, program=LAUNCHER_COMM)

  def output(self):
    """What it printed."""
    return self.client.output()

  def events(self):
    """Its trace so far."""
    return trace_events(self.output())

  def frame(self):
    """Its last power frame, or None."""
    found = frames(self.events())
    return found[-1] if found else None

  def wait_frame(self, predicate=lambda frame: True, timeout=10):
    """Waits for a power frame `predicate` accepts."""
    def match():
      frame = self.frame()
      return frame if frame and predicate(frame) else None
    return xw.wait_for(match, timeout=timeout, interval=0.01)

  def wait_event(self, name, timeout=10):
    """Waits for a `name` event; returns the last one."""
    def match():
      found = [event for event in self.events() if event.get('event') == name]
      return found[-1] if found else None
    return xw.wait_for(match, timeout=timeout, interval=0.02)

  def key(self, *names):
    """Presses the keys `names` (KEYS names or evdev names) together."""
    keys = [KEYS.get(name, name) for name in names]
    for key in keys:
      self.compositor.call('stipc/feed_key', {'key': key, 'state': True})
    for key in reversed(keys):
      self.compositor.call('stipc/feed_key', {'key': key, 'state': False})

  def move(self, point):
    """Moves the STIPC pointer to `point`."""
    self.compositor.call('stipc/move_cursor', {'x': point[0], 'y': point[1]})

  def click(self, point):
    """Clicks the left button at `point`."""
    self.move(point)
    self.compositor.call('stipc/feed_button',
                         {'combo': 'BTN_LEFT', 'mode': 'press'})
    self.compositor.call('stipc/feed_button',
                         {'combo': 'BTN_LEFT', 'mode': 'release'})

  def exited(self, timeout=10):
    """Its exit status within `timeout`, or None."""
    return self.client.exited(timeout)

  def stop(self):
    """Ends it if it still runs."""
    return self.client.stop()

def power_checks(results, binary, wl_probe, captures):
  """The menu's look, keys, confirmation, pointer, toggle, actions, the
  launcher's Session entries, log out over IPC and Wayfire."""
  launcher = os.environ.get(LAUNCHER_VARIABLE)
  if not launcher or not os.access(launcher, os.X_OK):
    results.check('power: the shingle-launcher binary exists', False,
                  f'{LAUNCHER_VARIABLE}={launcher}')
    return
  bench = Bench(os.path.join('/tmp', 'power-bench'))
  log = os.path.join(bench.directory, 'binding.log')
  # Where checks.Shingle writes the config the binding's menu reads too.
  config_path = os.path.join('/tmp', 'power', 'shingle.yaml')
  config = power_config(bench, commands=[{
      'binding': 'ctrl+alt+delete',
      'command': f'exec {launcher} --power --trace --config {config_path} '
                 f'> {log} 2>&1'}])
  shingle = checks.Shingle(binary, 'power', config,
                           extra_environment=bench.guards())
  probe = None
  status = None
  try:
    probe, geometry = launcher_checks._pattern_scene(shingle, wl_probe, PROBE)
    if geometry is None:
      results.check('power: the pattern window maps', False,
                    checks.tail(shingle.log_text()))
      return
    _look(results, shingle, bench, log, geometry, captures)
    _keys(results, shingle, launcher, bench, config_path, captures)
    _pointer(results, shingle, launcher, bench, config_path)
    _toggle(results, shingle, launcher, bench, config_path)
    _dry_run(results, shingle, launcher, bench)
    _launcher_entries(results, shingle, launcher, bench, config_path,
                      captures)
    status = _log_out(results, shingle, launcher, bench, config_path)
  finally:
    if probe is not None:
      probe.stop()
    stopped = shingle.stop()
    if status is None:
      results.check('power: SIGTERM exits offscreen Shingle with status 0',
                    stopped == 0, f'status {stopped}')
  _under_wayfire(results, launcher, bench, captures)
  forbidden = bench.forbidden_runs()
  results.check('power: no real power action ran: the fake systemctl and '
                'loginctl were never called', not forbidden,
                f'{forbidden}')

def _look(results, shingle, bench, log, geometry, captures):
  """Ctrl+Alt+Delete, the five buttons and icons, frosted glass and the
  focused button's fill."""
  shingle.call('stipc/move_cursor', {'x': 5, 'y': 5})
  middle = {'x': geometry['width'] // 4, 'y': geometry['height'] // 4}

  def sharp_edges(shot):
    profiles = launcher_checks.edge_profiles(shot, geometry, middle)
    return [launcher_checks.steepest(profile) for profile in profiles] if (
        profiles) else None
  plain = captures.settled(shingle,
                           lambda shot: min(sharp_edges(shot) or [0]) > 200)
  before = plain.pixel(geometry['x'] + 20, geometry['y'] + 20) if (
      plain) else None
  shingle.call('stipc/feed_key', {'key': 'KEY_LEFTCTRL', 'state': True})
  shingle.call('stipc/feed_key', {'key': 'KEY_LEFTALT', 'state': True})
  shingle.call('stipc/feed_key', {'key': 'KEY_DELETE', 'state': True})
  for key in ('KEY_DELETE', 'KEY_LEFTALT', 'KEY_LEFTCTRL'):
    shingle.call('stipc/feed_key', {'key': key, 'state': False})

  def from_log():
    found = frames(trace_events(read_text(log)))
    return found[-1] if found else None
  first = xw.wait_for(from_log, timeout=20, interval=0.02)
  results.check(
      'power: Ctrl+Alt+Delete, bound in the YAML config, opens the power '
      'menu with its five buttons, Lock focused',
      first is not None and labels(first) == list(LABELS)
      and [button['action'] for button in first['buttons']]
      == list(ACTIONS) and selected(first) == 0,
      f'{labels(first)}, {checks.tail(read_text(log))} | '
      f'{checks.tail(shingle.log_text(), 3)}')
  if first is None:
    return
  blurred = xw.wait_for(
      lambda: (from_log() if launcher_checks.faded_in(from_log() or {})
               else None), timeout=10, interval=0.02)
  frame = blurred or first
  measured = {}

  def frosted(shot):
    inside = inner_profiles(shot, geometry, frame)
    outside = launcher_checks.edge_profiles(shot, geometry, frame['panel'])
    measured['inside'] = [launcher_checks.steepest(profile)
                          for profile in inside] if inside else None
    measured['outside'] = [launcher_checks.steepest(profile)
                           for profile in outside] if outside else None
    measured['icons'] = [
        white_in(shot, button['icon']['rect']) if button.get('icon') else 0
        for button in frame['buttons']]
    return (measured['inside'] is not None
            and max(measured['inside']) <= launcher_checks.SMOOTH_STEP
            and measured['outside'] is not None
            and min(measured['outside']) > 200
            and min(measured['icons']) >= ICON_PIXELS)
  shot = captures.settled(shingle, frosted, stable=True)
  launcher_checks.save_png(captures, shot, 'power-menu')
  corner = shot.pixel(geometry['x'] + 20, geometry['y'] + 20) if (
      shot) else None
  results.check(
      'power: each button shows its Lucide icon, drawn white',
      shot is not None and all(button.get('icon') for button in
                               frame['buttons'])
      and min(measured.get('icons') or [0]) >= ICON_PIXELS
      and [button['icon']['name'] for button in frame['buttons']]
      == ['shingle-lucide:lock', 'shingle-lucide:log-out',
          'shingle-lucide:moon', 'shingle-lucide:rotate-ccw',
          'shingle-lucide:power'],
      f'white pixels per icon {measured.get("icons")}')
  results.check(
      'power: the panel is frosted glass: the pattern\'s edges blurred '
      'inside it, sharp and unchanged outside',
      blurred is not None and measured.get('inside') is not None
      and max(measured['inside']) <= launcher_checks.SMOOTH_STEP
      and measured.get('outside') is not None
      and min(measured['outside']) > 200
      and launcher_checks.near(corner, before),
      f'backdrop {frame.get("backdrop")}, steepest inside '
      f'{measured.get("inside")}, outside {measured.get("outside")}, red '
      f'corner {corner} (before {before})')
  # The fill: Lock's corner focused, then with Log out focused.
  lock_point = fill_point(frame['buttons'][0])
  logout_point = fill_point(frame['buttons'][1])
  focused = [shot.pixel(*lock_point), shot.pixel(*logout_point)] if (
      shot) else None
  feed_key(shingle, 'KEY_RIGHT')
  moved = xw.wait_for(lambda: selected(from_log()) == 1 and from_log(),
                      timeout=5, interval=0.02)
  after = captures.settled(
      shingle, lambda capture: min(capture.pixel(*logout_point))
      > min(focused[1]) if focused else False, stable=True)
  unfocused = [after.pixel(*lock_point), after.pixel(*logout_point)] if (
      after) else None
  results.check(
      'power: the focused button has a faint white fill that moves with the '
      'focus',
      moved and focused and unfocused
      and min(focused[0]) - min(unfocused[0]) >= FILL_LIFT
      and min(unfocused[1]) - min(focused[1]) >= FILL_LIFT,
      f'Lock\'s corner focused {focused and focused[0]} then '
      f'{unfocused and unfocused[0]}; Log out\'s {focused and focused[1]} '
      f'then {unfocused and unfocused[1]}')
  feed_key(shingle, 'KEY_ESC')
  closed = xw.wait_for(lambda: '"event":"close"' in read_text(log)
                       .replace(' ', ''), timeout=5)
  results.check('power: Esc closes the menu without running anything',
                closed and not bench.recorded(),
                f'{bench.recorded()}, {checks.tail(read_text(log), 2)}')

def feed_key(compositor, key):
  """Presses and releases `key` through STIPC."""
  compositor.call('stipc/feed_key', {'key': key, 'state': True})
  compositor.call('stipc/feed_key', {'key': key, 'state': False})

def read_text(path):
  """The text of `path`, or ''."""
  try:
    with open(path, errors='replace') as file:
      return file.read()
  except FileNotFoundError:
    return ''

def _expect_run(results, bench, menu, action, label):
  """Checks that `menu` ran the override of `action` and exited."""
  ran = menu.wait_event('power')
  status = menu.exited()
  recorded = bench.recorded()
  results.check(
      label,
      ran is not None and ran.get('action') == action
      and ran.get('how') == 'command' and status == 0
      and recorded and recorded[-1] == action,
      f'{ran}, status {status}, records {recorded}, '
      f'{launcher_checks.log_tail(menu.output())}')

def _keys(results, shingle, launcher, bench, config_path, captures):
  """Arrows, Tab, the letters, the confirmation and its time."""
  shingle.call('stipc/move_cursor', {'x': 5, 'y': 5})
  menu = Menu(shingle, launcher, bench, config_path)
  try:
    menu.wait_frame(timeout=20)
    menu.key('right')
    menu.key('right')
    two = menu.wait_frame(lambda frame: selected(frame) == 2)
    menu.key('tab')
    three = menu.wait_frame(lambda frame: selected(frame) == 3)
    menu.key('left')
    menu.key('left')
    menu.key('left')
    menu.key('left')
    wrapped = menu.wait_frame(lambda frame: selected(frame) == 4)
    results.check('power: arrows and Tab move the focus, wrapping',
                  two and three and wrapped,
                  f'focused {selected(menu.frame())}')
    menu.key('KEY_R')
    armed = menu.wait_frame(lambda frame: labels(frame)[3] == 'Restart?')
    shot = captures.settled(shingle, lambda capture: True, stable=True) if (
        armed) else None
    launcher_checks.save_png(captures, shot, 'power-menu-restart')
    disarmed = menu.wait_frame(lambda frame: labels(frame)[3] == 'Restart',
                               timeout=CONFIRM_SECONDS + 5)
    results.check(
        'power: R asks "Restart?" in place, which turns back after '
        'confirm_seconds without running anything',
        armed is not None and armed['buttons'][3]['armed']
        and armed['hint'].startswith('Press Enter') and disarmed is not None
        and not bench.recorded()
        and menu.wait_event('disarmed') is not None,
        f'{labels(menu.frame())}, records {bench.recorded()}')
    menu.key('KEY_R')
    menu.wait_frame(lambda frame: labels(frame)[3] == 'Restart?')
    menu.key('enter')
    _expect_run(results, bench, menu, 'restart',
                'power: R then Enter runs restart\'s command')
  finally:
    menu.stop()
  for keys, action, label in (
      (('KEY_S', 'KEY_S'), 'shutdown',
       'power: S twice runs shut down\'s command'),
      (('KEY_U',), 'suspend',
       'power: U runs suspend\'s command at once'),
      (('KEY_L',), 'lock', 'power: L runs lock\'s command at once')):
    menu = Menu(shingle, launcher, bench, config_path)
    try:
      menu.wait_frame(timeout=20)
      for key in keys:
        menu.key(key)
      _expect_run(results, bench, menu, action, label)
    finally:
      menu.stop()

def _pointer(results, shingle, launcher, bench, config_path):
  """Hover, two clicks on Restart, and a click outside."""
  shingle.call('stipc/move_cursor', {'x': 5, 'y': 5})
  menu = Menu(shingle, launcher, bench, config_path)
  try:
    frame = menu.wait_frame(timeout=20)
    if frame is None:
      results.check('power: the menu shows for the pointer', False,
                    checks.tail(menu.output()))
      return
    restart = centre(frame['buttons'][3]['rect'])
    menu.move(restart)
    hovered = menu.wait_frame(lambda frame: selected(frame) == 3)
    menu.click(restart)
    asked = menu.wait_frame(lambda frame: labels(frame)[3] == 'Restart?')
    results.check('power: hovering focuses a button and a click on Restart '
                  'asks once more', hovered is not None and asked is not None,
                  f'{labels(menu.frame())}, focused {selected(menu.frame())}')
    menu.click(restart)
    _expect_run(results, bench, menu, 'restart',
                'power: a second click on Restart runs its command')
  finally:
    menu.stop()
  shingle.call('stipc/move_cursor', {'x': 5, 'y': 5})
  count = len(bench.recorded())
  menu = Menu(shingle, launcher, bench, config_path)
  try:
    menu.wait_frame(timeout=20)
    menu.click((20, 20))
    status = menu.exited()
    results.check('power: a click outside the panel closes the menu',
                  status == 0 and len(bench.recorded()) == count,
                  f'status {status}, records {bench.recorded()}')
  finally:
    menu.stop()

def _toggle(results, shingle, launcher, bench, config_path):
  """A second --power closes the first; the launcher takes over."""
  first = Menu(shingle, launcher, bench, config_path)
  second = None
  third = None
  try:
    first.wait_frame(timeout=20)
    second = Menu(shingle, launcher, bench, config_path)
    closed = first.exited()
    status = second.exited()
    results.check('power: running --power again closes the open menu',
                  closed == 0 and status == 0
                  and second.frame() is None,
                  f'first {closed}, second {status}, '
                  f'{launcher_checks.log_tail(second.output())}')
    first.stop()
    first = Menu(shingle, launcher, bench, config_path)
    first.wait_frame(timeout=20)
    third = Menu(shingle, launcher, bench, config_path, power=False)
    closed = first.exited()
    opened = xw.wait_for(
        lambda: launcher_checks.last_frame(third.events()), timeout=20)
    results.check('power: the launcher takes over from an open power menu',
                  closed == 0 and opened is not None,
                  f'power menu {closed}, '
                  f'{launcher_checks.log_tail(third.output())}')
  finally:
    for menu in (first, second, third):
      if menu is not None:
        menu.stop()

def _dry_run(results, shingle, launcher, bench):
  """Without overrides, restart is systemctl reboot, printed."""
  path = os.path.join(bench.directory, 'defaults.yaml')
  launcher_checks.write_file(
      path, json.dumps({'power': {'confirm_seconds': CONFIRM_SECONDS}}))
  menu = Menu(shingle, launcher, bench, path)
  try:
    menu.wait_frame(timeout=20)
    menu.key('KEY_R')
    menu.wait_frame(lambda frame: labels(frame)[3] == 'Restart?')
    menu.key('enter')
    ran = menu.wait_event('power')
    status = menu.exited()
    results.check(
        'power: without an override restart is systemctl reboot, printed '
        'and not run under SHINGLE_POWER_DRY_RUN',
        ran is not None and ran.get('how') == 'dry-run'
        and ran.get('ran') == 'systemctl reboot' and status == 0
        and not bench.forbidden_runs(),
        f'{ran}, status {status}, fakes {bench.forbidden_runs()}')
  finally:
    menu.stop()

def _launcher_entries(results, shingle, launcher, bench, config_path,
                      captures):
  """The Session entries: search, the question in place, the run."""
  shingle.call('stipc/move_cursor', {'x': 5, 'y': 5})
  menu = Menu(shingle, launcher, bench, config_path, power=False)
  try:
    def frame():
      return launcher_checks.last_frame(menu.events())

    def wait(predicate):
      return xw.wait_for(lambda: frame() if frame() and predicate(frame())
                         else None, timeout=10, interval=0.01)
    first = xw.wait_for(frame, timeout=20)
    session = [category for category in (first or {}).get('categories', [])
               if category['title'] == 'Session']
    for key, _ in launcher_checks.checks_app().key_sequence('restart'):
      menu.key(key)
    found = wait(lambda frame: frame['query'] == 'restart' and frame['rows']
                 and frame['rows'][0]['name'] == 'Restart')
    menu.key('enter')
    asked = wait(lambda frame: frame['rows']
                 and frame['rows'][0].get('armed'))
    shot = captures.settled(shingle, lambda capture: True, stable=True) if (
        asked) else None
    launcher_checks.save_png(captures, shot, 'power-launcher-restart')
    results.check(
        'power: the launcher lists the actions in its Session category and '
        'finds Restart, which asks once more in place',
        session and session[0]['count'] == 5 and found is not None
        and asked is not None
        and (asked['rows'][0].get('icon') or {}).get('name')
        == 'shingle-lucide:rotate-ccw',
        f'Session {session}, rows '
        f'{[row["name"] for row in (frame() or {}).get("rows", [])][:3]}')
    menu.key('enter')
    _expect_run(results, bench, menu, 'restart',
                'power: Enter again runs restart\'s command from the '
                'launcher')
  finally:
    menu.stop()

def _log_out(results, shingle, launcher, bench, config_path):
  """Without WAYFIRE_SOCKET log out would end Shingle with SIGTERM (a dry
  run); with it E and Enter call shingle/quit, which ends Shingle, and
  Shingle saves its session."""
  menu = Menu(shingle, launcher, bench, config_path)
  try:
    menu.wait_frame(timeout=20)
    menu.key('KEY_E')
    menu.key('KEY_E')
    ran = menu.wait_event('power')
    status = menu.exited()
    results.check(
        'power: without WAYFIRE_SOCKET log out would end the Shingle it is '
        'connected to with SIGTERM, found as the Wayland socket\'s peer '
        '(a dry run)',
        ran is not None and ran.get('how') == 'dry-run'
        and ran.get('ran') == f'SIGTERM {shingle.process.pid}'
        and shingle.alive() and status == 0,
        f'{ran}, status {status}')
  finally:
    menu.stop()
  session = os.path.join(shingle.directory, 'state', 'session.json')
  if os.path.exists(session):
    os.remove(session)
  # Not a dry run: shingle/quit ends only this Shingle in the namespace,
  # and without XDG_SESSION_ID nothing past it could run.
  menu = Menu(shingle, launcher, bench, config_path,
              extra={'WAYFIRE_SOCKET': shingle.ipc_path,
                     'SHINGLE_POWER_DRY_RUN': '0'})
  try:
    menu.wait_frame(timeout=20)
    menu.key('KEY_E')
    menu.wait_frame(lambda frame: labels(frame)[1] == 'Log out?')
    menu.key('enter')
    ran = menu.wait_event('power')
    try:
      status = shingle.process.wait(15)
    except subprocess.TimeoutExpired:
      status = None
    results.check(
        'power: E and Enter log out through shingle/quit: Shingle exits '
        'with status 0 and writes its session',
        ran is not None and ran.get('how') == 'ipc'
        and ran.get('ran') == 'shingle/quit' and status == 0
        and os.path.exists(session),
        f'{ran}, Shingle {status}, session written '
        f'{os.path.exists(session)}, {checks.tail(shingle.log_text(), 2)}')
    return status
  finally:
    menu.stop()

def _under_wayfire(results, launcher, bench, captures):
  """The menu, the blur, an override and log out's dry run under
  headless Wayfire."""
  try:
    wayfire = wayfire_reference.Wayfire('power-wayfire', WAYFIRE_INI)
  except RuntimeError as error:
    print(f'INFO power: no headless Wayfire to run under: {error}',
          flush=True)
    return
  config_path = os.path.join(wayfire.directory, 'power.yaml')
  launcher_checks.write_file(config_path, json.dumps(power_config(bench)))
  extra = {'WAYFIRE_SOCKET': wayfire.ipc_path, 'XDG_SESSION_ID': 'c99'}
  try:
    menu = Menu(wayfire, launcher, bench, config_path, extra=extra)
    try:
      first = menu.wait_frame(timeout=20)
      blurred = menu.wait_frame(launcher_checks.faded_in, timeout=10)
      shot = captures.settled(wayfire, lambda capture: True) if (
          blurred) else None
      launcher_checks.save_png(captures, shot, 'power-menu-wayfire')
      results.check(
          'power: under headless Wayfire the menu shows its five buttons '
          'over the blurred capture',
          first is not None and labels(first) == list(LABELS)
          and blurred is not None,
          f'{labels(first)}, {json.dumps((menu.frame() or {}).get("backdrop"))}'
          f', {launcher_checks.log_tail(menu.output())}')
      menu.key('KEY_S')
      menu.key('KEY_S')
      _expect_run(results, bench, menu, 'shutdown',
                  'power: under headless Wayfire S twice runs shut down\'s '
                  'command')
    finally:
      menu.stop()
    menu = Menu(wayfire, launcher, bench, config_path, extra=extra)
    try:
      menu.wait_frame(timeout=20)
      menu.key('KEY_E')
      menu.key('KEY_E')
      ran = menu.wait_event('power')
      status = menu.exited()
      results.check(
          'power: under headless Wayfire, whose IPC has no shingle/quit, '
          'log out is loginctl terminate-session, printed in a dry run',
          ran is not None and ran.get('how') == 'dry-run'
          and ran.get('ran') == 'loginctl terminate-session c99'
          and status == 0,
          f'{ran}, status {status}, '
          f'{launcher_checks.log_tail(menu.output())}')
    finally:
      menu.stop()
  finally:
    wayfire.stop()

# A lock command that fails at once, as shingle-lock did on the
# workstation without `session-lock` in `[core] plugins`.
FAILING_LOCK = """#!/bin/sh
echo "first line of the lock's output" >&2
echo "shingle-lock: required Wayland global ext_session_lock_manager_v1 \\
is not advertised" >&2
exit 3
"""
FAILING_MESSAGE = 'ext_session_lock_manager_v1 is not advertised'
KEYBOARD_PROBE = 'power-keyboard-probe'
# How soon a key fed through STIPC after the menu closed must reach the
# probe, in seconds.
KEY_DEADLINE = 0.5
TYPED = ('KEY_A', 'KEY_B', 'KEY_C', 'KEY_D', 'KEY_E')
EVDEV = {'KEY_A': 30, 'KEY_B': 48, 'KEY_C': 46, 'KEY_D': 32, 'KEY_E': 18}

def probe_keys(output):
  """The evdev codes of the presses a `wl_probe` reported."""
  return [event['key'] for event in checks.probe_events(output, 'key')
          if event.get('pressed')]

def type_into(shingle, probe, keys=TYPED):
  """Types `keys` one at a time through STIPC right away; returns, for
  each, the seconds until the probe reported its press, or None."""
  delays = []
  for key in keys:
    before = len(probe_keys(probe.output()))
    started = time.monotonic()
    feed_key(shingle, key)
    arrived = xw.wait_for(
        lambda: EVDEV[key] in probe_keys(probe.output())[before:],
        timeout=KEY_DEADLINE * 4, interval=0.005)
    delays.append(round(time.monotonic() - started, 3) if arrived else None)
  return delays

def probe_events_since(probe, count):
  """The probe's JSON events after its first `count`."""
  events = []
  for line in probe.output().splitlines():
    try:
      event = json.loads(line)
    except ValueError:
      continue
    if isinstance(event, dict) and 'event' in event:
      events.append(event)
  return events[count:]

def keyboard_back(probe, count):
  """(entered, depressed): whether the probe got an `enter` after its
  first `count` events, and the depressed modifiers it was told last,
  which it believes held."""
  events = probe_events_since(probe, 0)
  entered = any(event['event'] == 'enter' for event in events[count:])
  modifiers = [event.get('depressed') for event in events
               if event['event'] == 'modifiers']
  return entered, (modifiers[-1] if modifiers else None)

def keys_in_time(delays):
  """Whether every typed key arrived within KEY_DEADLINE."""
  return bool(delays) and all(delay is not None and delay <= KEY_DEADLINE
                              for delay in delays)

def power_keyboard_checks(results, binary, wl_probe, captures):
  """The keyboard after the power menu closes, and a lock command that
  fails at once: the menu shows why and stays open, its exit status
  reports it, and Shingle logs it with the command's last lines of
  standard error; after the menu closes, by Esc or by an action whose
  command runs, the window that had the keyboard gets it back with an
  enter and the modifiers of now, and keys typed at once reach it."""
  del captures
  launcher = os.environ.get(LAUNCHER_VARIABLE)
  if not launcher or not os.access(launcher, os.X_OK):
    results.check('power-keyboard: the shingle-launcher binary exists',
                  False, f'{LAUNCHER_VARIABLE}={launcher}')
    return
  bench = Bench(os.path.join('/tmp', 'power-keyboard-bench'))
  failing = os.path.join(bench.bin, 'failing-lock')
  write_script(failing, FAILING_LOCK)
  log = os.path.join(bench.directory, 'binding.log')
  config_path = os.path.join('/tmp', 'power-keyboard', 'shingle.yaml')
  # The launcher's trace goes to `log`; its standard error stays
  # Shingle's, as a binding's does.
  config = power_config(bench, commands=[{
      'binding': 'ctrl+alt+delete',
      'command': f'exec {launcher} --power --trace --config {config_path} '
                 f'>> {log}'}])
  config['power']['lock'] = {'command': failing}
  shingle = checks.Shingle(binary, 'power-keyboard', config,
                           extra_environment=bench.guards())
  probe = None
  try:
    probe = checks.Client(shingle, [wl_probe, KEYBOARD_PROBE], 'wl_probe')
    view = xw.wait_for(lambda: shingle.view(KEYBOARD_PROBE), timeout=15)
    focused = xw.wait_for(
        lambda: checks.probe_events(probe.output(), 'enter'), timeout=10)
    before = type_into(shingle, probe, ('KEY_A',))
    results.check('power-keyboard: the probe has the keyboard focus and '
                  'gets typed keys at once', view is not None and focused
                  and keys_in_time(before), f'{before}')
    _failing_lock(results, shingle, probe, log)
    _ran_and_typed(results, shingle, probe, bench, log)
  finally:
    if probe is not None:
      probe.stop()
    shingle.stop()

def _open_menu(shingle, log, count):
  """Presses Ctrl+Alt+Delete and holds it, as a person does, until the
  menu's first frame after `count` frames in `log`; returns that frame.
  The window saw Ctrl and Alt pressed, and the menu gets their
  releases."""
  for key in ('KEY_LEFTCTRL', 'KEY_LEFTALT', 'KEY_DELETE'):
    shingle.call('stipc/feed_key', {'key': key, 'state': True})
  frame = xw.wait_for(
      lambda: frames(trace_events(read_text(log)))[count:] or None,
      timeout=20, interval=0.02)
  # A moment for the menu's surface to take the keyboard.
  time.sleep(0.2)
  for key in ('KEY_DELETE', 'KEY_LEFTALT', 'KEY_LEFTCTRL'):
    shingle.call('stipc/feed_key', {'key': key, 'state': False})
  return frame

def _closed(log, count):
  """Whether the menu traced its `count + 1`th close or action."""
  events = [event for event in trace_events(read_text(log))
            if event.get('event') in ('close', 'power')
            and not event.get('error')]
  return len(events) > count

def _failing_lock(results, shingle, probe, log):
  """L with a lock command that fails at once, then Esc."""
  opened = _open_menu(shingle, log, 0)
  count = len(probe_events_since(probe, 0))
  feed_key(shingle, 'KEY_L')

  def reason():
    found = frames(trace_events(read_text(log)))
    frame = found[-1] if found else {}
    return frame if FAILING_MESSAGE in frame.get('hint', '') else None
  shown = xw.wait_for(reason, timeout=5, interval=0.02)
  events = trace_events(read_text(log))
  errors = [event for event in events
            if event.get('event') == 'power' and event.get('error')]
  kinds = [event.get('event') for event in events]
  results.check(
      'power-keyboard: a lock command that fails at once hides the menu '
      'while it runs, then shows it again with the command\'s exit status '
      'and last line of stderr in the hint line',
      opened and shown is not None and 'status 3' in shown['hint']
      and errors and 'hidden' in kinds and 'shown' in kinds
      and not _closed(log, 0),
      f'{(shown or {}).get("hint")}, errors {errors}')
  feed_key(shingle, 'KEY_ESC')
  closed = xw.wait_for(lambda: _closed(log, 0), timeout=5, interval=0.005)
  back = xw.wait_for(lambda: keyboard_back(probe, count)[0], timeout=2,
                     interval=0.005)
  entered, depressed = keyboard_back(probe, count)
  results.check(
      'power-keyboard: when the menu closes the window gets the keyboard '
      'back with an enter and no modifier held, though it saw Ctrl and Alt '
      'pressed for Ctrl+Alt+Delete',
      opened and closed and back and entered and depressed == 0,
      f'enter {entered}, depressed modifiers {depressed}')
  delays = type_into(shingle, probe)
  results.check(
      'power-keyboard: after Esc closes the menu, keys typed at once reach '
      f'the window within {KEY_DEADLINE} s',
      closed and keys_in_time(delays), f'seconds per key {delays}')

  def logged():
    text = shingle.log_text()
    return ('shingle-launcher --power' in text and 'status 1' in text
            and FAILING_MESSAGE in text
            and "first line of the lock's output" in text)
  results.check(
      'power-keyboard: the menu exits with status 1 after the failure, and '
      'Shingle logs that with the last lines of its standard error, the '
      'lock command\'s among them',
      xw.wait_for(logged, timeout=5), checks.tail(shingle.log_text(), 7))

def _ran_and_typed(results, shingle, probe, bench, log):
  """U, whose command runs, closes the menu; keys typed at once reach
  the window."""
  opened = _open_menu(shingle, log, len(frames(trace_events(read_text(log)))))
  count = len(probe_events_since(probe, 0))
  feed_key(shingle, 'KEY_U')
  closed = xw.wait_for(lambda: _closed(log, 1), timeout=5, interval=0.005)
  xw.wait_for(lambda: keyboard_back(probe, count)[0], timeout=2,
              interval=0.005)
  entered, depressed = keyboard_back(probe, count)
  delays = type_into(shingle, probe)
  results.check(
      'power-keyboard: after an action whose command runs closes the menu, '
      'the window gets the keyboard back without modifiers and keys typed '
      f'at once reach it within {KEY_DEADLINE} s',
      opened and closed and bench.recorded()[-1:] == ['suspend']
      and entered and depressed == 0 and keys_in_time(delays),
      f'enter {entered}, depressed modifiers {depressed}, seconds per key '
      f'{delays}, records {bench.recorded()}')

CHECKS = {'power': power_checks, 'power-keyboard': power_keyboard_checks}
