"""Real-client checks of shingle-launcher, run inside run.py's namespace.

docs/design/launcher.md, section 11. Offscreen Shingle on the render node
runs with distinctive launcher colours in the classic style;
`shingle-launcher --trace --timing`
(the release build by default, `run.py --launcher PATH`) runs as its client
with a private XDG_DATA_HOME, XDG_STATE_HOME and XDG_CACHE_HOME and an
XDG_DATA_DIRS holding only three `.desktop` files that start `wl_probe`
windows, and with `wl_probe` on PATH. STIPC keys and pointer drive it, its
`--trace` lines (one JSON object per frame, launch and close) say what it
shows and where, and `launcher.yaml` what it saved. The group `launcher`
checks type-to-launch, favouriting, renaming, a shortcut from the typed
text, moving to a category by keyboard and by drag, the context menu,
persistence across restarts, the toggle, closing by a click outside, and
the startup time; icons from a configured theme, hicolor and pixmaps in
captures and from the icon cache in a later first frame; a desktop
action found by search and by the Menu key and a right click; entries
installed after the index was cached getting their icons from the
rescan, an XPM and an SVG of text; and the
panel at scales 1, 1.25, 1.5 and 2, which must be the output's device
pixels and match the launcher's own `--screenshot --scale` drawing in
the capture but for a few glyph edges. The default minimal style runs
over a `wl_probe --pattern` window: the output is captured, the blur
fades in, and `grim` shows frosted glass: the pattern's sharp edges
smooth and darkened inside the panel, unchanged outside it; text and the
field's outline are white, and `blur: false` shows a dark veil inside
the panel instead; its warm starts are
timed there and in nested Shingle on lavapipe inside offscreen Shingle.
Then it checks type-to-launch again under the host's `wayfire`, headless
in the namespace (wayfire_reference.py), since the launcher is meant to
work there too, with the blurred backdrop.

Signals go through `run.signal_checked`, via checks.py's Shingle and Client
helpers, and the launched probes through `signal_checked` with their comm.
"""

import json
import math
import os
import signal
import statistics
import struct
import subprocess
import time
import zlib

import checks
import run
import wayfire_reference

xw = checks.xw
GROUPS = ('launcher',)
LAUNCHER_VARIABLE = 'SHINGLE_LAUNCHER_BINARY'
# The comm the kernel keeps of `shingle-launcher` (15 characters).
LAUNCHER_COMM = 'shingle-launcher'
# The first-frame target of the design, in milliseconds.
STARTUP_TARGET_MS = 100.0
# In nested Shingle, which draws on lavapipe too and so competes with
# the launcher for the CPU: the build before the minimal style took 65 to
# 110 ms there (median of warm starts, three runs).
NESTED_TARGET_MS = 150.0
# Warm starts measured.
STARTS = 7
# Headless Wayfire with IPC and STIPC for keys, and layer-shell, which is
# Wayfire's own.
WAYFIRE_INI = """[core]
plugins = ipc ipc-rules stipc
"""
# Colours the checks can tell apart in captures, in the classic style.
PANEL = [1.0, 0.0, 1.0, 1.0]
BACKDROP = [0.0, 0.0, 0.0, 0.5]
PROBES = (('alpha', 'Alpha Probe', 'Utility;'),
          ('beta', 'Beta Probe', 'Graphics;'),
          ('gamma', 'Gamma Probe', 'Office;'))
# The icon theme the launcher is configured with; it inherits hicolor.
ICON_THEME = 'ProbeTheme'
# Each probe's icon name and the colour the fixture draws it: alpha's is
# an SVG in ProbeTheme that hides hicolor's red PNG, beta's an SVG in
# hicolor and gamma's a PNG in pixmaps.
ICONS = {'alpha': ('alpha-icon', 'yellow'), 'beta': ('beta-icon', 'green'),
         'gamma': ('gamma-icon', 'blue')}
# The entries installed after the index is cached, by ID: their names and
# icons, delta's a red XPM in pixmaps, epsilon's an SVG in hicolor that is
# nothing but green text.
LATE = {'delta': ('Delta Probe', 'delta-icon'),
        'epsilon': ('Epsilon Probe', 'epsilon-icon')}
XPM = """/* XPM */
static char *delta[] = {
"4 4 2 1",
". c None",
"# c #FF0000",
"####",
"####",
"####",
"####"
};
"""
# Two wide glyphs of a heavy weight cover much of the square in any font.
TEXT_SVG = ('<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48">'
            '<text x="0" y="44" font-size="48" font-weight="bold" '
            'fill="#00ff00" stroke="#00ff00" stroke-width="6" '
            'font-family="DejaVu Sans, sans-serif">MW</text></svg>')
# Alpha's desktop action: its ID, name, the probe it starts and its icon,
# a cyan PNG in hicolor.
ACTION = {'id': 'second', 'name': 'Second Window', 'app_id': 'alpha-second',
          'icon': 'action-icon', 'colour': 'cyan'}
RGBA = {'red': (255, 0, 0, 255), 'green': (0, 255, 0, 255),
        'blue': (0, 0, 255, 255), 'yellow': (255, 255, 0, 255),
        'cyan': (0, 255, 255, 255)}
# The icon's side at the default font size, in logical pixels.
ICON_SIZE = 28
# The scales checked, on an output of this many device pixels.
SCALES = (1.0, 1.25, 1.5, 2.0)
# Glyph edges of a live frame and of `--screenshot` differ by up to about
# 30 levels in a few hundred pixels; a capture scaled from other pixels
# differs in tens of thousands, by far more.
GLYPH_TOLERANCE = 40
MISMATCH_SHARE = 0.002
SCALED_OUTPUT = (1920, 1080)
# The minimal style: how many levels one pixel of the blurred backdrop may
# differ from the next across the pattern's edges (a sharp edge is 255),
# how bright the blur of the pattern's red and white is near the window's
# corners (the dim is 0.75 of 255, 191, plus the dither; less where the
# background around the window is blurred in), and the levels of the
# white text and outline.
SMOOTH_STEP = 12
DIMMED = (120, 215)
WHITE = 240
OUTLINE = 190
# How far either side of an edge of the pattern the steps are measured.
EDGE_SPAN = 48
HICOLOR_INDEX = """[Icon Theme]
Name=Hicolor
Directories=48x48/apps,scalable/apps

[48x48/apps]
Size=48
Type=Threshold

[scalable/apps]
Size=48
MinSize=8
MaxSize=512
Type=Scalable
"""
PROBE_THEME_INDEX = """[Icon Theme]
Name=Probe Theme
Inherits=hicolor
Directories=scalable/apps

[scalable/apps]
Size=48
MinSize=8
MaxSize=512
Type=Scalable
"""
KEYS = {'enter': 'KEY_ENTER', 'esc': 'KEY_ESC', 'tab': 'KEY_TAB',
        'up': 'KEY_UP', 'down': 'KEY_DOWN', 'f2': 'KEY_F2',
        'backspace': 'KEY_BACKSPACE', 'delete': 'KEY_DELETE',
        'ctrl': 'KEY_LEFTCTRL', 'shift': 'KEY_LEFTSHIFT', 'menu': 'KEY_COMPOSE'}

def desktop_entry(name, command, categories, icon=None, actions=()):
  """The text of a desktop entry file with `actions`, (id, name, command,
  icon) tuples."""
  text = ('[Desktop Entry]\nType=Application\n'
          f'Name={name}\nExec={command}\nCategories={categories}\n')
  if icon:
    text += f'Icon={icon}\n'
  if actions:
    text += 'Actions=' + ''.join(f'{action[0]};' for action in actions) + '\n'
  for action_id, action_name, action_command, action_icon in actions:
    text += (f'\n[Desktop Action {action_id}]\nName={action_name}\n'
             f'Exec={action_command}\n')
    if action_icon:
      text += f'Icon={action_icon}\n'
  return text

def png(width, height, rgba):
  """A PNG of `width` × `height` pixels of the colour `rgba`."""
  line = b'\x00' + bytes(rgba) * width

  def chunk(kind, data):
    return (struct.pack('>I', len(data)) + kind + data
            + struct.pack('>I', zlib.crc32(kind + data) & 0xffffffff))
  return (b'\x89PNG\r\n\x1a\n'
          + chunk(b'IHDR', struct.pack('>IIBBBBB', width, height, 8, 6, 0, 0,
                                       0))
          + chunk(b'IDAT', zlib.compress(line * height))
          + chunk(b'IEND', b''))

def svg(rgba):
  """An SVG square of the colour `rgba`."""
  red, green, blue, _ = rgba
  return ('<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48">'
          f'<rect width="48" height="48" fill="#{red:02x}{green:02x}'
          f'{blue:02x}"/></svg>')

def round_half_up(value):
  """`value` rounded as Rust's `f64::round` rounds positive values."""
  return int(math.floor(value + 0.5))

def device_rect(rect, scale):
  """A trace rectangle in logical pixels as the device pixels the
  launcher draws it at: (x, y, width, height) from its rounded edges."""
  left = round_half_up(rect['x'] * scale)
  top = round_half_up(rect['y'] * scale)
  return (left, top,
          round_half_up((rect['x'] + rect['width']) * scale) - left,
          round_half_up((rect['y'] + rect['height']) * scale) - top)

def mismatches(shot, image, rect, tolerance=2, far=GLYPH_TOLERANCE):
  """(how many, how many far) pixels of `rect` (x, y, width, height) of
  the capture `shot` differ from `image`, a capture of that rectangle
  alone, by more than `tolerance`, and by more than `far`, in any
  channel."""
  x0, y0, width, height = rect
  if (image.width, image.height) != (width, height):
    return width * height, width * height
  count = 0
  distant = 0
  for y in range(height):
    for x in range(width):
      shown = shot.pixel(x0 + x, y0 + y)
      drawn = image.pixel(x, y)
      difference = max(abs(a - b) for a, b in zip(shown, drawn))
      count += difference > tolerance
      distant += difference > far
  return count, distant

def same_drawing(counts, area):
  """Whether `mismatches` counts show the same drawing over `area`
  pixels: none far off and few off at all."""
  count, distant = counts
  return distant == 0 and count <= area * MISMATCH_SHARE

def colour_box(shot, rect, colour):
  """The (width, height) of the box around the pixels of `colour` in
  `rect` (x, y, width, height) of `shot`, or None."""
  x0, y0, width, height = rect
  found = [(x, y) for y in range(y0, y0 + height) for x in range(x0, x0 + width)
           if checks.classify(*shot.pixel(x, y)) == colour]
  if not found:
    return None
  xs = [x for x, _ in found]
  ys = [y for _, y in found]
  return (max(xs) - min(xs) + 1, max(ys) - min(ys) + 1)

def trace_events(text):
  """The JSON objects of a `--trace` log, in order."""
  events = []
  for line in text.splitlines():
    if not line.startswith('{'):
      continue
    try:
      event = json.loads(line)
    except ValueError:
      continue
    if isinstance(event, dict):
      events.append(event)
  return events

def last_frame(events):
  """The last `frame` event, or None."""
  frames = [event for event in events if event.get('event') == 'frame']
  return frames[-1] if frames else None

def row(frame, name):
  """The row named `name` of `frame`, or None."""
  return next((entry for entry in (frame or {}).get('rows', [])
               if entry.get('name') == name), None)

def category(frame, title):
  """The category titled `title` of `frame`, or None."""
  return next((entry for entry in (frame or {}).get('categories', [])
               if entry.get('title') == title), None)

def menu_item(frame, label):
  """The context menu item `label` of `frame`, or None."""
  return next((entry for entry in (frame or {}).get('menu') or []
               if entry.get('label') == label), None)

def centre(rect):
  """The integer centre of a trace rectangle."""
  return (int(rect['x'] + rect['width'] / 2),
          int(rect['y'] + rect['height'] / 2))

def first_frame_ms(text, marker='first frame after'):
  """The launcher's own first-frame time from its `--timing` line, or the
  time after another `marker` of those lines."""
  for line in text.splitlines():
    if marker in line:
      try:
        return float(line.split(marker, 1)[1].split()[0])
      except (IndexError, ValueError):
        return None
  return None

def summary(values):
  """`median, min-max` of `values` in ms, for INFO lines."""
  if not values:
    return 'none'
  return (f'median {statistics.median(values):.1f} ms, '
          f'{min(values):.1f}-{max(values):.1f} ms')

def steepest(values):
  """The largest difference between neighbours of `values`, tuples of
  channels, in any channel."""
  return max((max(abs(a - b) for a, b in zip(first, second))
              for first, second in zip(values, values[1:])), default=0)

def edge_profiles(shot, geometry, panel):
  """The pixels of `shot` across the pattern's two edges outside the
  panel: along a row above the panel across the vertical edge, and along
  a column left of it across the horizontal edge; None when the panel
  leaves no room."""
  middle_x = geometry['x'] + geometry['width'] // 2
  middle_y = geometry['y'] + geometry['height'] // 2
  row = (geometry['y'] + int(panel['y'])) // 2
  column = (geometry['x'] + int(panel['x'])) // 2
  if row >= panel['y'] or column >= panel['x']:
    return None
  across = [shot.pixel(x, row)
            for x in range(middle_x - EDGE_SPAN, middle_x + EDGE_SPAN)]
  down = [shot.pixel(column, y)
          for y in range(middle_y - EDGE_SPAN, middle_y + EDGE_SPAN)]
  return across, down

def inner_profiles(shot, geometry, panel):
  """The pixels of `shot` across the pattern's two edges inside the
  panel, where it draws nothing but its tint: along a row in its lower
  part, below the few rows of entries and above the status line, across
  the vertical edge, and along a column near its right side, right of
  the names, across the horizontal edge; None when the edges are not
  inside the panel."""
  middle_x = geometry['x'] + geometry['width'] // 2
  middle_y = geometry['y'] + geometry['height'] // 2
  row = int(panel['y'] + panel['height'] * 0.8)
  column = int(panel['x'] + panel['width'] - 60)
  left, top = int(panel['x']), int(panel['y'])
  right, bottom = left + int(panel['width']), top + int(panel['height'])
  if not (left < middle_x - EDGE_SPAN and middle_x + EDGE_SPAN < right
          and top < middle_y - EDGE_SPAN and middle_y + EDGE_SPAN < row
          and row < bottom):
    return None
  across = [shot.pixel(x, row)
            for x in range(middle_x - EDGE_SPAN, middle_x + EDGE_SPAN)]
  down = [shot.pixel(column, y)
          for y in range(middle_y - EDGE_SPAN, middle_y + EDGE_SPAN)]
  return across, down

def near(first, second, tolerance=2):
  """Whether two pixels differ by at most `tolerance` in each channel."""
  return (first is not None and second is not None
          and all(abs(a - b) <= tolerance for a, b in zip(first, second)))

def bright_pixels(shot, rect, level=WHITE):
  """How many pixels of the trace rectangle `rect` in `shot` are white:
  every channel at least `level`."""
  return shot.matching(lambda r, g, b: min(r, g, b) >= level,
                       {'x': int(rect['x']), 'y': int(rect['y']),
                        'width': int(rect['width']),
                        'height': int(rect['height'])})[0]

def outline_level(shot, rect):
  """The median over the middle half of the field's top edge of the
  brightest of the rows around it, by its darkest channel: the outline's
  white."""
  left = int(rect['x'] + rect['width'] / 4)
  right = int(rect['x'] + rect['width'] * 3 / 4)
  top = int(rect['y'])
  levels = sorted(max(min(shot.pixel(x, y)) for y in range(top - 1, top + 3))
                  for x in range(left, right))
  return levels[len(levels) // 2] if levels else 0

def rgb_png(shot):
  """`shot`, an xw.Capture, as a PNG."""
  rows = b''.join(b'\x00' + bytes(shot.pixels[y * shot.width * 3:
                                              (y + 1) * shot.width * 3])
                  for y in range(shot.height))

  def chunk(kind, data):
    return (struct.pack('>I', len(data)) + kind + data
            + struct.pack('>I', zlib.crc32(kind + data) & 0xffffffff))
  return (b'\x89PNG\r\n\x1a\n'
          + chunk(b'IHDR', struct.pack('>IIBBBBB', shot.width, shot.height, 8,
                                       2, 0, 0, 0))
          + chunk(b'IDAT', zlib.compress(rows))
          + chunk(b'IEND', b''))

def save_png(captures, shot, name):
  """Keeps `shot` as NAME.png in the captures directory, if there is one;
  returns the path or None."""
  if not captures.directory or shot is None:
    return None
  path = os.path.join(captures.directory, f'{name}.png')
  write_file(path, rgb_png(shot))
  print(f'INFO launcher: saved {path}', flush=True)
  return path

def log_tail(text, lines=6):
  """The last `lines` lines of a launcher's output that are not trace
  lines."""
  kept = [line for line in text.splitlines() if not line.startswith('{')]
  return ' | '.join(kept[-lines:])

def write_file(path, data):
  """Writes `data`, text or bytes, to `path`, creating its directory."""
  os.makedirs(os.path.dirname(path), exist_ok=True)
  with open(path, 'wb' if isinstance(data, bytes) else 'w') as file:
    file.write(data)

class Fixture:
  """The private data, state and cache directories, three desktop files
  with icons and one action, their icon theme, and a PATH directory
  holding `wl_probe`."""

  def __init__(self, shingle, wl_probe):
    self.directory = os.path.join(shingle.directory, 'launcher')
    self.data_home = os.path.join(self.directory, 'data')
    self.system = os.path.join(self.directory, 'system')
    self.bin = os.path.join(self.directory, 'bin')
    applications = os.path.join(self.system, 'applications')
    for path in (self.data_home, applications, self.bin):
      os.makedirs(path)
    os.symlink(wl_probe, os.path.join(self.bin, 'wl_probe'))
    self.wl_probe = wl_probe
    for app_id, name, categories in PROBES:
      actions = ()
      if app_id == 'alpha':
        actions = ((ACTION['id'], ACTION['name'],
                    f'{wl_probe} {ACTION["app_id"]}', ACTION['icon']),)
      with open(os.path.join(applications, f'{app_id}.desktop'), 'w') as file:
        file.write(desktop_entry(name, f'{wl_probe} {app_id}', categories,
                                 ICONS[app_id][0], actions))
    icons = os.path.join(self.system, 'icons')
    write_file(os.path.join(icons, 'hicolor', 'index.theme'), HICOLOR_INDEX)
    write_file(os.path.join(icons, ICON_THEME, 'index.theme'),
               PROBE_THEME_INDEX)
    write_file(os.path.join(icons, 'hicolor', '48x48', 'apps',
                            'alpha-icon.png'), png(48, 48, RGBA['red']))
    write_file(os.path.join(icons, ICON_THEME, 'scalable', 'apps',
                            'alpha-icon.svg'), svg(RGBA['yellow']))
    write_file(os.path.join(icons, 'hicolor', 'scalable', 'apps',
                            'beta-icon.svg'), svg(RGBA['green']))
    write_file(os.path.join(self.system, 'pixmaps', 'gamma-icon.png'),
               png(64, 64, RGBA['blue']))
    write_file(os.path.join(icons, 'hicolor', '48x48', 'apps',
                            f'{ACTION["icon"]}.png'),
               png(48, 48, RGBA[ACTION['colour']]))
    self.layout_path = os.path.join(self.data_home, 'shingle',
                                    'launcher.yaml')
    self.icon_cache = os.path.join(self.directory, 'cache', 'shingle',
                                   'launcher-icons')

  def install_late(self):
    """Installs LATE's entries and icons, as a package installed while
    the launcher's caches are warm."""
    applications = os.path.join(self.system, 'applications')
    for app_id, (name, icon) in LATE.items():
      with open(os.path.join(applications, f'{app_id}.desktop'), 'w') as file:
        file.write(desktop_entry(name, f'{self.wl_probe} {app_id}',
                                 'Utility;', icon))
    write_file(os.path.join(self.system, 'pixmaps', 'delta-icon.xpm'), XPM)
    write_file(os.path.join(self.system, 'icons', 'hicolor', 'scalable',
                            'apps', 'epsilon-icon.svg'), TEXT_SVG)

  def icon_cache_file(self, pixels):
    """The icon cache of the fixture's theme at `pixels` device pixels."""
    return os.path.join(self.icon_cache,
                        f'{ICON_THEME}-{ICON_SIZE}-{pixels}.bin')

  def environment(self):
    """What the launcher runs with besides the client environment."""
    return {
        'XDG_DATA_HOME': self.data_home,
        'XDG_DATA_DIRS': self.system,
        'XDG_STATE_HOME': os.path.join(self.directory, 'state'),
        'XDG_CACHE_HOME': os.path.join(self.directory, 'cache'),
        'PATH': f'{self.bin}:{os.environ.get("PATH", "/usr/bin:/bin")}',
    }

  def layout_text(self):
    """launcher.yaml as written, or ''."""
    try:
      with open(self.layout_path) as file:
        return file.read()
    except FileNotFoundError:
      return ''

class Launcher:
  """One run of the launcher against `shingle`."""

  count = 0

  def __init__(self, shingle, binary, fixture, config_path):
    Launcher.count += 1
    self.shingle = shingle
    self.started = time.monotonic()
    self.client = checks.Client(
        shingle,
        [binary, '--config', config_path, '--trace', '--timing'],
        f'launcher-{Launcher.count}', extra_environment=fixture.environment(),
        program=LAUNCHER_COMM)

  def events(self):
    """Its trace so far."""
    return trace_events(self.client.output())

  def frame(self):
    """Its last frame."""
    return last_frame(self.events())

  def wait_frame(self, predicate, timeout=10):
    """Waits for a frame `predicate` accepts; returns it or None."""
    def match():
      frame = self.frame()
      return frame if frame and predicate(frame) else None
    return xw.wait_for(match, timeout=timeout, interval=0.01)

  def key(self, *names):
    """Presses the keys `names` (KEYS names or evdev names) together."""
    keys = [KEYS.get(name, name) for name in names]
    for key in keys:
      self.shingle.call('stipc/feed_key', {'key': key, 'state': True})
    for key in reversed(keys):
      self.shingle.call('stipc/feed_key', {'key': key, 'state': False})

  def type(self, text):
    """Types `text` through STIPC keys."""
    for key, shifted in checks_app().key_sequence(text):
      if shifted:
        self.key('shift', key)
      else:
        self.key(key)

  def move(self, point):
    """Moves the STIPC pointer to `point`."""
    self.shingle.call('stipc/move_cursor', {'x': point[0], 'y': point[1]})

  def button(self, mode, button='BTN_LEFT'):
    """Presses, releases or clicks (`full`) a button."""
    self.shingle.call('stipc/feed_button', {'combo': button, 'mode': mode})

  def exited(self, timeout=10):
    """Its exit status within `timeout`, or None."""
    return self.client.exited(timeout)

  def stop(self):
    """Ends it if it still runs."""
    return self.client.stop()

def checks_app():
  """app_checks, for its key tables; imported late, as run.py does."""
  import app_checks
  return app_checks

def end_launched(events):
  """Ends the `wl_probe` clients the launcher started, by the PIDs of its
  launch events, through `signal_checked` with their comm."""
  for event in events:
    pid = event.get('pid') if event.get('event') == 'launch' else None
    if isinstance(pid, int):
      run.signal_checked(pid, signal.SIGTERM, 'wl_probe')

def launcher_config(style='classic', **launcher):
  """BASE_CONFIG with the fixture's icon theme and, in the classic style,
  the distinctive launcher colours; the minimal style is the default and
  is not named, so that an older launcher reads the file too."""
  config = dict(checks.BASE_CONFIG)
  config['launcher'] = {'icon_theme': ICON_THEME, **launcher}
  if style == 'classic':
    config['launcher'].update(
        {'style': 'classic',
         'colors': {'panel': PANEL, 'backdrop': BACKDROP}})
  return config

def icon_colours(shot, frame, names):
  """The colour at the centre of the icon of each row in `names`, by
  name; None for a row without a drawn icon."""
  colours = {}
  for name in names:
    icon = (row(frame, name) or {}).get('icon')
    colours[name] = (checks.classify(*shot.pixel(*centre(icon['rect'])))
                     if icon else None)
  return colours

def coloured_share(shot, rect, colour):
  """The share of the pixels of the trace rectangle `rect` in `shot` that
  classify as `colour`."""
  left, top = int(rect['x']), int(rect['y'])
  width, height = int(rect['width']), int(rect['height'])
  points = [(x, y) for y in range(top, top + height)
            for x in range(left, left + width)]
  matching = sum(1 for point in points
                 if checks.classify(*shot.pixel(*point)) == colour)
  return matching / len(points) if points else 0.0

def mapped_count(shingle, app_id):
  """How many mapped views have `app_id`."""
  return len([view for view in shingle.views()
              if view.get('app-id') == app_id and view.get('mapped', True)])

def launcher_checks(results, binary, wl_probe, captures):
  """Type-to-launch, the in-place edits, persistence and startup time."""
  launcher_binary = os.environ.get(LAUNCHER_VARIABLE)
  if not launcher_binary or not os.access(launcher_binary, os.X_OK):
    results.check('launcher: the shingle-launcher binary exists', False,
                  f'{LAUNCHER_VARIABLE}={launcher_binary}')
    return
  shingle = checks.Shingle(binary, 'launcher', launcher_config())
  config_path = os.path.join(shingle.directory, 'shingle.yaml')
  fixture = Fixture(shingle, wl_probe)
  launched = []
  try:
    _run_scenario(results, shingle, launcher_binary, fixture, config_path,
                  captures, launched)
  finally:
    end_launched(launched)
    status = shingle.stop()
    results.check('launcher: SIGTERM exits offscreen Shingle with status 0',
                  status == 0,
                  f'status {status}, {checks.tail(shingle.log_text())}')
  for scale in SCALES:
    _scaled(results, binary, launcher_binary, fixture, captures, scale)
  _minimal(results, binary, launcher_binary, wl_probe, fixture, captures)
  _veil(results, binary, launcher_binary, wl_probe, fixture, captures)
  _nested(results, binary, launcher_binary, wl_probe, fixture)
  _under_wayfire(results, launcher_binary, fixture)

def _screenshot(shingle, binary, fixture, config_path, scale, directory):
  """The launcher's own drawing of its panel at `scale`, or None; kept in
  `directory` when one is given."""
  path = os.path.join(directory or shingle.directory,
                      f'screenshot-{scale}.ppm')
  os.makedirs(os.path.dirname(path), exist_ok=True)
  done = subprocess.run(
      [binary, '--config', config_path, '--screenshot', path,
       '--scale', str(scale)],
      env=shingle.client_environment(fixture.environment()),
      capture_output=True, timeout=60, stdin=subprocess.DEVNULL)
  if done.returncode != 0:
    print(f'INFO launcher: --screenshot failed: {done.stderr[-300:]!r}',
          flush=True)
    return None
  with open(path, 'rb') as file:
    parsed = xw.parse_ppm(file.read())
  return xw.Capture(*parsed) if parsed else None

def _scaled(results, binary, launcher_binary, fixture, captures, scale):
  """The panel on an output at the fractional `scale`: a buffer of the
  output's device pixels, the panel as the launcher draws it at that
  scale pixel for pixel, and icons at their device size."""
  name = f'launcher: at scale {scale}'
  config = launcher_config()
  # An explicit mode is in device pixels.
  config['output'] = {'mode': f'{SCALED_OUTPUT[0]}x{SCALED_OUTPUT[1]}',
                      'scale': scale}
  shingle = checks.Shingle(binary, f'launcher-scale-{scale}', config)
  config_path = os.path.join(shingle.directory, 'shingle.yaml')
  launched = []
  try:
    # Keep the pointer off the panel, so that no row is hovered.
    shingle.call('stipc/move_cursor', {'x': 0, 'y': 0})
    launcher = Launcher(shingle, launcher_binary, fixture, config_path)

    def ready(frame):
      applications = [entry for entry in frame['rows']
                      if entry['id'] and entry['id'].endswith('.desktop')]
      return (frame.get('scale') == scale and frame.get('fractional')
              and applications
              and all(entry.get('icon') for entry in applications))
    frame = launcher.wait_frame(ready, timeout=20)
    image = _screenshot(shingle, launcher_binary, fixture, config_path, scale,
                        captures.directory)
    if frame is None or image is None:
      results.check(f'{name} the launcher draws a fractional frame and a '
                    'screenshot', False,
                    json.dumps(launcher.frame())[:400])
      return
    buffer = frame['buffer']
    rect = device_rect(frame['panel'], scale)
    counted = [None]

    def matches(shot):
      counted[0] = mismatches(shot, image, rect)
      return same_drawing(counted[0], rect[2] * rect[3])
    shot = captures.settled(shingle, matches, stable=True)
    results.check(
        f'{name} the buffer is the output\'s {SCALED_OUTPUT[0]}x'
        f'{SCALED_OUTPUT[1]} device pixels and the capture shows the '
        'panel as the launcher draws it at that scale',
        (buffer['width'], buffer['height']) == SCALED_OUTPUT
        and shot is not None and same_drawing(counted[0], rect[2] * rect[3]),
        f'buffer {buffer}, panel {rect}, pixels off and far off '
        f'{counted[0]}')
    pixels = round_half_up(ICON_SIZE * scale)
    sizes = {}
    for entry in frame['rows']:
      icon = entry.get('icon')
      app_id = (entry['id'] or '').split('.')[0]
      colour = ICONS.get(app_id, (None, None))[1]
      if icon and colour and shot is not None:
        sizes[entry['name']] = colour_box(
            shot, device_rect(icon['rect'], scale), colour)
    results.check(
        f'{name} icons fill {pixels}x{pixels} device pixels',
        sizes and all(size == (pixels, pixels) for size in sizes.values()),
        json.dumps(sizes))
    launcher.key('esc')
    launcher.exited()
    _finish(launcher, launched)
  finally:
    end_launched(launched)
    shingle.stop()

def _under_wayfire(results, binary, fixture):
  """Type-to-launch under headless Wayfire in the minimal style, with the
  blurred backdrop; INFO when it cannot run."""
  try:
    wayfire = wayfire_reference.Wayfire('launcher-wayfire', WAYFIRE_INI)
  except RuntimeError as error:
    print(f'INFO launcher: no headless Wayfire to run under: {error}',
          flush=True)
    return
  launched = []
  config_path = os.path.join(fixture.directory, 'minimal.yaml')
  write_file(config_path, json.dumps(launcher_config('minimal')))
  try:
    launcher, frame = _start(wayfire, binary, fixture, config_path, results,
                             'under Wayfire')
    if frame is None:
      return
    blurred = launcher.wait_frame(faded_in, timeout=10)
    results.check('launcher: under headless Wayfire the minimal style shows '
                  'the blurred capture of the output',
                  blurred is not None,
                  f'{json.dumps((launcher.frame() or {}).get("backdrop"))}, '
                  f'{log_tail(launcher.client.output())}')
    launcher.type('beta')
    launcher.wait_frame(lambda frame: frame['rows']
                        and frame['rows'][0]['name'] == 'Beta Probe')
    launcher.key('enter')
    status = launcher.exited()
    _finish(launcher, launched)
    mapped = xw.wait_for(lambda: wayfire.view('beta'), timeout=15)
    results.check('launcher: under headless Wayfire it shows, takes typed '
                  'text and launches', status == 0 and bool(mapped),
                  f'status {status}, {checks.tail(launcher.client.output())}')
  finally:
    end_launched(launched)
    wayfire.stop()

def _start(shingle, binary, fixture, config_path, results, step):
  """Starts the launcher and waits for its first frame."""
  launcher = Launcher(shingle, binary, fixture, config_path)
  frame = launcher.wait_frame(lambda frame: True, timeout=20)
  if frame is None:
    results.check(f'launcher: {step}: the launcher shows a frame', False,
                  checks.tail(launcher.client.output()))
  return launcher, frame

def _finish(launcher, launched):
  """Collects a finished launcher's launches and ends it."""
  launched.extend(launcher.events())
  launcher.stop()

def _warm_starts(results, shingle, binary, fixture, config_path, launched,
                 label, target=STARTUP_TARGET_MS):
  """Times STARTS warm starts, as the launcher and the harness see them,
  and checks the median against the target; returns the launcher's times
  and how many starts showed the blur (all of them for an older
  launcher)."""
  own, observed, captured, blurred, sent, gpu = [], [], [], [], [], []
  shown = 0
  for _ in range(STARTS):
    checks_app().wait_for_load()
    launcher = Launcher(shingle, binary, fixture, config_path)
    seen = xw.wait_for(lambda: first_frame_ms(launcher.client.output()),
                       timeout=20, interval=0.002)
    if seen is not None:
      own.append(seen)
      observed.append((time.monotonic() - launcher.started) * 1000)
    # Let the backdrop finish, so that the next start finds the
    # compositor idle again.
    shown += launcher.wait_frame(faded_in, timeout=2) is not None
    output = launcher.client.output()
    for marker, values in (('output(s) ready after', captured),
                           ('backdrop blurred after', blurred),
                           ('capture asked for after', sent),
                           ('GPU ready after', gpu)):
      value = first_frame_ms(output, marker)
      if value is not None:
        values.append(value)
    launcher.key('esc')
    launcher.exited()
    _finish(launcher, launched)
  print(f'INFO launcher: {label}: first frame by the launcher\'s clock, '
        f'{STARTS} warm starts: {summary(own)}', flush=True)
  print(f'INFO launcher: {label}: first frame from exec as the harness '
        f'sees it: {summary(observed)}', flush=True)
  if captured or blurred:
    print(f'INFO launcher: {label}: copies asked for {summary(sent)}; GPU '
          f'ready {summary(gpu)}; capture ready {summary(captured)}; '
          f'blurred {summary(blurred)}', flush=True)
  results.check(
      f'launcher: {label}: the first frame comes within '
      f'{target:.0f} ms (median of warm starts)',
      own and statistics.median(own) < target, summary(own))
  return own, shown

def faded_in(frame):
  """Whether `frame`'s backdrop is the blur at full opacity; an older
  launcher, which reports no backdrop, counts as faded in."""
  if 'backdrop' not in frame:
    return True
  backdrop = frame.get('backdrop') or {}
  return backdrop.get('source') == 'blur' and backdrop.get('opacity') == 1.0

def _pattern_scene(shingle, wl_probe, name):
  """A `wl_probe --pattern` window on `shingle`; (client, its geometry)
  or (client, None)."""
  probe = checks.Client(shingle, [wl_probe, name, '--pattern'], 'wl_probe')
  view = xw.wait_for(lambda: shingle.view(name), timeout=15)
  return probe, (view or {}).get('geometry')

def _minimal(results, binary, launcher_binary, wl_probe, fixture, captures):
  """The default minimal style over a sharp pattern: the capture, the
  fade, frosted glass in `grim` (the pattern blurred and darkened inside
  the panel, unchanged and sharp outside it), white text and outline,
  and its warm starts."""
  shingle = checks.Shingle(binary, 'launcher-minimal',
                           launcher_config('minimal'))
  config_path = os.path.join(shingle.directory, 'shingle.yaml')
  launched = []
  probe = None
  try:
    shingle.call('stipc/move_cursor', {'x': 0, 'y': 0})
    probe, geometry = _pattern_scene(shingle, wl_probe, 'minimal-pattern')
    sharp = None
    before = None
    if geometry:
      # Where the panel will be, roughly: the middle half.
      middle = {'x': geometry['width'] // 4, 'y': geometry['height'] // 4}

      def edges(shot):
        profiles = edge_profiles(shot, geometry, middle)
        return [steepest(profile) for profile in profiles] if (
            profiles) else None
      plain = captures.settled(
          shingle, lambda shot: min(edges(shot) or [0]) > 200)
      sharp = edges(plain) if plain else None
      before = plain.pixel(geometry['x'] + 20, geometry['y'] + 20) if (
          plain) else None
    launcher = Launcher(shingle, launcher_binary, fixture, config_path)
    first = launcher.wait_frame(lambda frame: True, timeout=20)
    blurred = launcher.wait_frame(faded_in, timeout=10)
    events = launcher.events()
    kinds = [event.get('event') for event in events]
    frames = [event for event in events if event.get('event') == 'frame']
    # The blur fades in from the desktop, or over the veil when the
    # capture came after the first frame.
    shown = [((frame.get('backdrop') or {}).get('source'),
              (frame.get('backdrop') or {}).get('opacity', 0))
             for frame in frames]
    blur = [opacity for source, opacity in shown if source == 'blur']
    if 'captured' in kinds and 'frame' in kinds:
      early = kinds.index('captured') < kinds.index('frame')
      print(f'INFO launcher: minimal: the capture came '
            f'{"before" if early else "after"} the first frame', flush=True)
    results.check(
        'launcher: minimal: the output is captured and its blur fades in '
        'behind the panel',
        first is not None and blurred is not None
        and first.get('style') == 'minimal' and 'captured' in kinds
        and blur and blur[0] < 1.0 and blur == sorted(blur)
        and len(frames) > 2,
        f'events {kinds[:8]}, backdrops {shown[:12]}')
    if blurred is None or geometry is None:
      return
    panel = blurred['panel']
    measured = [None, None]

    def frosted(shot):
      inside = inner_profiles(shot, geometry, panel)
      outside = edge_profiles(shot, geometry, panel)
      measured[0] = [steepest(profile) for profile in inside] if (
          inside) else None
      measured[1] = [steepest(profile) for profile in outside] if (
          outside) else None
      return (measured[0] is not None and max(measured[0]) <= SMOOTH_STEP
              and measured[1] is not None and min(measured[1]) > 200)
    shot = captures.settled(shingle, frosted, stable=True)
    corner = shot.pixel(geometry['x'] + 20, geometry['y'] + 20) if (
        shot) else None
    inside = inner_profiles(shot, geometry, panel) if shot else None
    # Inside the panel, below the horizontal edge: left of the vertical
    # edge the blurred blue under the tint, right of it the white, both
    # darkened.
    blues = inside[0][0] if inside else None
    whites = inside[0][-1] if inside else None
    results.check(
        'launcher: minimal: grim shows frosted glass: inside the panel the '
        'pattern\'s edges, sharp before, change by a few levels a pixel',
        sharp is not None and min(sharp) > 200 and measured[0] is not None
        and max(measured[0]) <= SMOOTH_STEP,
        f'steepest step before {sharp}, inside the panel {measured[0]} '
        f'(at most {SMOOTH_STEP})')
    results.check(
        'launcher: minimal: inside the panel the blur is darkened and keeps '
        'the colours under it',
        blues is not None and DIMMED[0] // 2 <= blues[2] < DIMMED[1]
        and blues[2] > max(blues[:2]) + 40
        and DIMMED[0] // 2 <= min(whites) and max(whites) < DIMMED[1]
        and max(whites) - min(whites) < 30,
        f'left of the edge {blues}, right of it {whites}')
    results.check(
        'launcher: minimal: outside the panel the desktop is unchanged and '
        'sharp',
        measured[1] is not None and min(measured[1]) > 200
        and near(corner, before),
        f'steepest step outside {measured[1]}, red corner {corner} '
        f'(before {before})')
    save_png(captures, shot, 'launcher-minimal')
    launcher.type('probe')
    typed = launcher.wait_frame(
        lambda frame: frame['query'] == 'probe' and frame['rows'])
    counts = [None]

    def white(shot):
      field = typed.get('field')
      entry = typed['rows'][0]['rect']
      if field is None:
        return False
      counts[0] = (bright_pixels(shot, field), outline_level(shot, field),
                   bright_pixels(shot, entry))
      return (counts[0][0] >= 20 and counts[0][1] >= OUTLINE
              and counts[0][2] >= 20)
    shot = captures.settled(shingle, white, stable=True) if typed else None
    results.check(
        'launcher: minimal: the typed text, the entries\' names and the '
        'search field\'s outline are white',
        shot is not None and counts[0] is not None and white(shot),
        f'white pixels in the field, its outline\'s level, white pixels in '
        f'the first row: {counts[0]}')
    save_png(captures, shot, 'launcher-minimal-typed')
    launcher.key('esc')
    launcher.key('esc')
    launcher.exited()
    _finish(launcher, launched)
    _warm_starts(results, shingle, launcher_binary, fixture, config_path,
                 launched, 'minimal')
  finally:
    end_launched(launched)
    if probe is not None:
      probe.stop()
    shingle.stop()

def _veil(results, binary, launcher_binary, wl_probe, fixture, captures):
  """`blur: false`: no capture, a dark veil over the sharp pattern."""
  shingle = checks.Shingle(binary, 'launcher-veil',
                           launcher_config('minimal', blur=False))
  config_path = os.path.join(shingle.directory, 'shingle.yaml')
  launched = []
  probe = None
  try:
    shingle.call('stipc/move_cursor', {'x': 0, 'y': 0})
    probe, geometry = _pattern_scene(shingle, wl_probe, 'veil-pattern')
    plain = captures.settled(
        shingle, lambda shot: checks.classify(*shot.pixel(
            geometry['x'] + 20, geometry['y'] + 20)) == 'red') if (
                geometry) else None
    before = plain.pixel(geometry['x'] + 20, geometry['y'] + 20) if (
        plain) else None
    launcher = Launcher(shingle, launcher_binary, fixture, config_path)
    veiled = launcher.wait_frame(
        lambda frame: (frame.get('backdrop') or {}) == {
            'source': 'veil', 'opacity': 1.0}, timeout=20)
    seen = [None, None]

    def dark(shot):
      # Inside the panel, in its empty lower part over the blue quadrant:
      # the veil and the tint over blue, blended in linear light as
      # Shingle does, about 120; outside it the red as before.
      panel = veiled['panel']
      seen[0] = shot.pixel(int(panel['x'] + 40),
                           int(panel['y'] + panel['height'] * 0.8))
      seen[1] = shot.pixel(geometry['x'] + 20, geometry['y'] + 20)
      return seen[0][2] < 170 and near(seen[1], before)
    shot = captures.settled(shingle, dark, stable=True) if (
        veiled and geometry) else None
    results.check(
        'launcher: minimal with blur: false captures nothing and shows a dark '
        'veil inside the panel only',
        veiled is not None
        and 'captured' not in [event.get('event')
                               for event in launcher.events()]
        and shot is not None and dark(shot),
        f'backdrop {json.dumps((launcher.frame() or {}).get("backdrop"))}, '
        f'inside the panel {seen[0]}, red corner {seen[1]} (before {before})')
    save_png(captures, shot, 'launcher-veil')
    launcher.key('esc')
    launcher.exited()
    _finish(launcher, launched)
  finally:
    end_launched(launched)
    if probe is not None:
      probe.stop()
    shingle.stop()

def _nested(results, binary, launcher_binary, wl_probe, fixture):
  """Warm starts in nested Shingle on lavapipe inside offscreen Shingle,
  in the minimal style over a pattern, with the blur."""
  outer = checks.Shingle(binary, 'launcher-outer', checks.BASE_CONFIG)
  inner = None
  launched = []
  probe = None
  try:
    inner = checks._nested(binary, outer, 'launcher-nested',
                           {'VK_ICD_FILENAMES': checks.LAVAPIPE},
                           config=launcher_config('minimal'))
    window = xw.wait_for(lambda: checks._window_geometry(outer), timeout=30)
    if window is None:
      results.check('launcher: nested Shingle maps its window', False,
                    checks.tail(inner.log_text()))
      return
    config_path = os.path.join(inner.directory, 'shingle.yaml')
    probe, _ = _pattern_scene(inner, wl_probe, 'nested-pattern')
    launcher = Launcher(inner, launcher_binary, fixture, config_path)
    # The first start in a fresh nested Shingle may find its capture
    # late, behind nested's own first frames on lavapipe.
    # Its first start in a fresh nested Shingle finds the capture late,
    # behind nested's own first frames on lavapipe; the blur then fades
    # in over the veil.
    first = launcher.wait_frame(faded_in, timeout=20)
    print(f'INFO launcher: nested: the first start: '
          f'{log_tail(launcher.client.output(), 3)}', flush=True)
    launcher.key('esc')
    launcher.exited()
    _finish(launcher, launched)
    _, shown = _warm_starts(results, inner, launcher_binary, fixture,
                            config_path, launched, 'nested', NESTED_TARGET_MS)
    results.check('launcher: in nested Shingle the minimal style shows the '
                  'blurred capture in every start, late or not',
                  first is not None and shown == STARTS,
                  f'first {first is not None}, warm {shown} of {STARTS}')
  finally:
    end_launched(launched)
    if probe is not None:
      probe.stop()
    if inner is not None:
      inner.stop()
    outer.stop()

def _run_scenario(results, shingle, binary, fixture, config_path, captures,
                  launched):
  """The steps of the group, in order; each starts its own launcher."""
  # 1. The first start scans and shows the panel over a backdrop.
  launcher, frame = _start(shingle, binary, fixture, config_path,
                           results, 'start')
  if frame is None:
    return
  cold = first_frame_ms(launcher.client.output())
  print(f'INFO launcher: first start without a cache: {cold} ms', flush=True)
  panel = frame['panel']
  inside = (int(panel['x']) + 6, int(panel['y'] + panel['height']) - 6)
  outside = (int(panel['x']) - 20, int(panel['y']) + 20)

  def shows_panel(shot):
    return (checks.classify(*shot.pixel(*inside)) == 'magenta'
            and checks.classify(*shot.pixel(*outside)) == 'black')
  shot = captures.settled(shingle, shows_panel)
  results.check(
      'launcher: grim shows the panel in the middle over a darkened output',
      shot is not None and shows_panel(shot),
      f'inside {shot.pixel(*inside)}, outside {shot.pixel(*outside)}'
      if shot else 'no capture')
  results.check(
      'launcher: the categories and the fixture entries are shown',
      category(frame, 'Favourites') and category(frame, 'Accessories')
      and row(frame, 'Alpha Probe') and row(frame, 'Gamma Probe'),
      json.dumps(frame)[:300])

  # 1b. Icons: alpha's from the configured theme over hicolor's, beta's
  # from hicolor, gamma's from pixmaps; then the cache is written.
  names = {f'{name}': ICONS[app_id][1] for app_id, name, _ in PROBES}
  drawn = sum(1 for entry in frame['rows'] if entry.get('icon'))
  print(f'INFO launcher: the first frame without an icon cache draws '
        f'{drawn} icons', flush=True)
  iconed = launcher.wait_frame(
      lambda frame: all((row(frame, name) or {}).get('icon')
                        for name in names), timeout=15)
  shown = [None]

  def shows_icons(shot):
    shown[0] = icon_colours(shot, iconed, names)
    return shown[0] == names
  shot = captures.settled(shingle, shows_icons) if iconed else None
  results.check(
      'launcher: icons from the configured theme, hicolor and pixmaps are '
      'drawn as they load', iconed is not None and shown[0] == names,
      f'{shown[0]}, {json.dumps(launcher.frame())[:300]}')
  cache_file = fixture.icon_cache_file(ICON_SIZE)
  results.check('launcher: the decoded icons are cached',
                xw.wait_for(lambda: os.path.exists(cache_file), timeout=10),
                cache_file)

  # 2. Type-to-launch.
  launcher.type('alpha')
  typed = launcher.wait_frame(
      lambda frame: frame['query'] == 'alpha' and frame['rows']
      and frame['rows'][0]['name'] == 'Alpha Probe')
  results.check('launcher: typing filters to the best match',
                typed is not None, json.dumps(launcher.frame())[:300])
  launcher.key('enter')
  status = launcher.exited()
  _finish(launcher, launched)
  mapped = xw.wait_for(lambda: shingle.view('alpha'), timeout=15)
  results.check('launcher: Enter launches it, the launcher exits 0 and the '
                'window maps', status == 0 and bool(mapped),
                f'status {status}, views {shingle.views()}')

  # 2b. The desktop action: found by its name, with its own icon, and
  # launched.
  launcher, frame = _start(shingle, binary, fixture, config_path,
                           results, 'actions')
  if frame is None:
    return
  first_icons = [entry['name'] for entry in frame['rows'] if entry.get('icon')]
  results.check('launcher: a later start draws the cached icons in its '
                'first frame', len(first_icons) >= 3,
                json.dumps(frame['rows'])[:300])
  launcher.type('second')
  found = launcher.wait_frame(
      lambda frame: frame['rows'] and frame['rows'][0].get('action')
      == ACTION['id'] and frame['rows'][0].get('icon'))
  colour = [None]

  def shows_action_icon(shot):
    colour[0] = checks.classify(
        *shot.pixel(*centre(found['rows'][0]['icon']['rect'])))
    return colour[0] == ACTION['colour']
  shot = captures.settled(shingle, shows_action_icon) if found else None
  results.check(
      'launcher: typing an action\'s name lists it under its entry with its '
      'own icon', found is not None
      and found['rows'][0]['parent'] == 'Alpha Probe'
      and colour[0] == ACTION['colour'],
      f'{colour[0]}, {json.dumps(launcher.frame())[:300]}')
  launcher.key('enter')
  status = launcher.exited()
  _finish(launcher, launched)
  mapped = xw.wait_for(lambda: mapped_count(shingle, ACTION['app_id']) == 1,
                       timeout=15)
  results.check('launcher: Enter on the action runs its Exec',
                status == 0 and bool(mapped),
                f'status {status}, views {shingle.views()}')
  launcher, frame = _start(shingle, binary, fixture, config_path,
                           results, 'action menu')
  if frame is None:
    return
  launcher.type('alpha')
  launcher.wait_frame(lambda frame: frame['rows']
                      and frame['rows'][0]['name'] == 'Alpha Probe')
  launcher.key('menu')
  by_key = launcher.wait_frame(
      lambda frame: (frame['menu'] or [{}])[0].get('label') == ACTION['name'])
  launcher.key('esc')
  launcher.wait_frame(lambda frame: not frame['menu'])
  launcher.key('shift', 'KEY_F10')
  by_f10 = launcher.wait_frame(
      lambda frame: (frame['menu'] or [{}])[0].get('label') == ACTION['name'])
  launcher.key('esc')
  frame = launcher.wait_frame(lambda frame: not frame['menu'])
  by_click = None
  if frame and row(frame, 'Alpha Probe'):
    launcher.move(centre(row(frame, 'Alpha Probe')['rect']))
    launcher.button('full', 'BTN_RIGHT')
    by_click = launcher.wait_frame(
        lambda frame: menu_item(frame, ACTION['name']))
  if by_click:
    launcher.move(centre(menu_item(by_click, ACTION['name'])['rect']))
    launcher.button('full')
  status = launcher.exited()
  _finish(launcher, launched)
  mapped = xw.wait_for(lambda: mapped_count(shingle, ACTION['app_id']) == 2,
                       timeout=15)
  results.check(
      'launcher: the Menu key, Shift+F10 and a right click open the '
      'entry\'s menu with its action first, and choosing it launches it',
      by_key is not None and by_f10 is not None and by_click is not None
      and status == 0 and bool(mapped),
      f'key {by_key is not None}, F10 {by_f10 is not None}, click '
      f'{by_click is not None}, status {status}, views {shingle.views()}')

  # 3. Ctrl+D favourites.
  launcher, frame = _start(shingle, binary, fixture, config_path,
                           results, 'favourite')
  if frame is None:
    return
  launcher.type('beta')
  launcher.wait_frame(lambda frame: frame['query'] == 'beta')
  launcher.key('ctrl', 'KEY_D')
  favoured = launcher.wait_frame(
      lambda frame: (row(frame, 'Beta Probe') or {}).get('favourite'))
  results.check('launcher: Ctrl+D marks the entry a favourite and saves it',
                favoured is not None
                and 'favourites:\n- beta.desktop' in fixture.layout_text(),
                fixture.layout_text())

  # 4. F2 renames.
  launcher.key('ctrl', 'KEY_U')
  launcher.type('gamma')
  launcher.wait_frame(lambda frame: frame['query'] == 'gamma')
  launcher.key('f2')
  launcher.wait_frame(lambda frame: frame['prompt'])
  launcher.key('ctrl', 'KEY_U')
  launcher.type('Delta Ray')
  launcher.key('enter')
  launcher.wait_frame(lambda frame: not frame['prompt'])
  launcher.key('esc')
  launcher.type('delta')
  renamed = launcher.wait_frame(
      lambda frame: frame['rows'] and frame['rows'][0]['name'] == 'Delta Ray')
  results.check('launcher: F2 renames in place, the new name is searched '
                'and saved', renamed is not None
                and 'gamma.desktop: Delta Ray' in fixture.layout_text(),
                fixture.layout_text())

  # 5. Ctrl+N adds a shortcut from the typed text; 6. Ctrl+M moves it.
  launcher.key('esc')
  launcher.type('wl_probe epsilon')
  launcher.wait_frame(lambda frame: frame['query'] == 'wl_probe epsilon')
  launcher.key('ctrl', 'KEY_N')
  launcher.wait_frame(lambda frame: frame['prompt'])
  launcher.key('ctrl', 'KEY_U')
  launcher.type('Epsilon')
  launcher.key('enter')
  added = launcher.wait_frame(
      lambda frame: not frame['prompt'] and row(frame, 'Epsilon'))
  results.check('launcher: Ctrl+N adds a shortcut running the typed text',
                added is not None
                and 'command: wl_probe epsilon' in fixture.layout_text(),
                fixture.layout_text())
  launcher.key('ctrl', 'KEY_M')
  launcher.wait_frame(lambda frame: frame['prompt'])
  launcher.key('ctrl', 'KEY_U')
  launcher.type('Probes')
  launcher.key('enter')
  moved = launcher.wait_frame(
      lambda frame: frame['category'] == 'Probes' and row(frame, 'Epsilon'))
  results.check('launcher: Ctrl+M moves it to a new category',
                moved is not None
                and '- name: Probes\n  entries:\n  - shortcut:epsilon'
                in fixture.layout_text(), fixture.layout_text())

  # 7. A drag from Accessories onto Probes moves Alpha Probe there.
  frame = launcher.frame()
  accessories = category(frame, 'Accessories')
  if accessories:
    launcher.move(centre(accessories['rect']))
    launcher.button('full')
  shown = launcher.wait_frame(
      lambda frame: frame['category'] == 'Accessories'
      and row(frame, 'Alpha Probe'))
  probes = category(shown, 'Probes')
  dragged = None
  if shown and probes:
    start = centre(row(shown, 'Alpha Probe')['rect'])
    end = centre(probes['rect'])
    launcher.move(start)
    launcher.button('press')
    for step in range(1, 9):
      launcher.move((start[0] + (end[0] - start[0]) * step // 8,
                     start[1] + (end[1] - start[1]) * step // 8))
      time.sleep(0.02)
    launcher.wait_frame(lambda frame: frame['drag'] == 'Alpha Probe')
    launcher.button('release')
    dragged = launcher.wait_frame(
        lambda frame: frame['category'] == 'Probes'
        and row(frame, 'Alpha Probe') and not frame['drag'])
  results.check('launcher: dragging an entry onto a category moves it there',
                dragged is not None and 'alpha.desktop'
                in fixture.layout_text().split('- name: Probes', 1)[-1],
                fixture.layout_text())

  # 8. The context menu favourites Delta Ray.
  launcher.key('ctrl', 'KEY_U')
  launcher.type('delta')
  frame = launcher.wait_frame(lambda frame: row(frame, 'Delta Ray'))
  menu = None
  if frame:
    launcher.move(centre(row(frame, 'Delta Ray')['rect']))
    launcher.button('full', 'BTN_RIGHT')
    menu = launcher.wait_frame(
        lambda frame: menu_item(frame, 'Add to Favourites'))
  if menu:
    launcher.move(centre(menu_item(menu, 'Add to Favourites')['rect']))
    launcher.button('full')
  results.check(
      'launcher: the right-click menu adds the entry to the favourites',
      menu is not None and launcher.wait_frame(
          lambda frame: not frame['menu']
          and (row(frame, 'Delta Ray') or {}).get('favourite')) is not None
      and '- gamma.desktop' in fixture.layout_text(),
      fixture.layout_text())
  launcher.key('esc')
  launcher.key('esc')
  status = launcher.exited()
  _finish(launcher, launched)
  results.check('launcher: Escape clears the query and then closes it',
                status == 0, f'status {status}')

  # 9. Persistence: a new launcher opens on the favourites, keeps the
  # category and launches the shortcut.
  launcher, frame = _start(shingle, binary, fixture, config_path,
                           results, 'restart')
  if frame is None:
    return
  names = [entry['name'] for entry in frame['rows']]
  probes = category(frame, 'Probes')
  results.check(
      'launcher: after a restart it opens on the favourites with the '
      'renamed entry and the new category',
      frame['category'] == 'Favourites'
      and names == ['Beta Probe', 'Delta Ray']
      and probes is not None and probes['count'] == 2,
      json.dumps(frame)[:400])
  launcher.type('eps')
  launcher.wait_frame(
      lambda frame: frame['rows'] and frame['rows'][0]['name'] == 'Epsilon')
  launcher.key('enter')
  status = launcher.exited()
  _finish(launcher, launched)
  mapped = xw.wait_for(lambda: shingle.view('epsilon'), timeout=15)
  results.check('launcher: the saved shortcut launches its command',
                status == 0 and bool(mapped),
                f'status {status}, views {shingle.views()}')

  # 10. A second invocation closes the first; 11. a click outside closes.
  first, frame = _start(shingle, binary, fixture, config_path,
                        results, 'toggle')
  if frame is None:
    return
  second = Launcher(shingle, binary, fixture, config_path)
  second_status = second.exited()
  first_status = first.exited()
  results.check(
      'launcher: running it again while it is open closes both',
      second_status == 0 and first_status == 0
      and 'closed the open launcher' in second.client.output(),
      f'first {first_status}, second {second_status}')
  _finish(first, launched)
  _finish(second, launched)
  launcher, frame = _start(shingle, binary, fixture, config_path,
                           results, 'click outside')
  if frame is None:
    return
  launcher.move(outside)
  launcher.button('full')
  status = launcher.exited()
  _finish(launcher, launched)
  results.check('launcher: a click outside the panel closes it',
                status == 0, f'status {status}')

  # 12. Startup time, warm: the index is cached.
  _warm_starts(results, shingle, binary, fixture, config_path, launched,
               'classic')

  # 13. Applications installed since the index was cached: the background
  # rescan lists them and loads their icons at once, an XPM in pixmaps
  # and an SVG whose only content is text, drawn in a system font.
  fixture.install_late()
  launcher = Launcher(shingle, binary, fixture, config_path)
  frame = launcher.wait_frame(lambda frame: True, timeout=20)
  if frame is None and 'closed the open launcher' in launcher.client.output():
    # A launcher of the timing loop still had its socket; this start
    # closed it, as a second invocation does, so start once more.
    print('INFO launcher: a launcher was still open before step 13',
          flush=True)
    _finish(launcher, launched)
    launcher, frame = _start(shingle, binary, fixture, config_path,
                             results, 'installed late')
  elif frame is None:
    results.check('launcher: installed late: the launcher shows a frame',
                  False, checks.tail(launcher.client.output()))
  if frame is None:
    return
  late = [name for name, _ in LATE.values()]
  launcher.type('probe')
  iconed = launcher.wait_frame(
      lambda frame: all((row(frame, name) or {}).get('icon')
                        for name in late), timeout=15)
  seen = [None]

  def shows_late_icons(shot):
    xpm = row(iconed, LATE['delta'][0])['icon']['rect']
    text = row(iconed, LATE['epsilon'][0])['icon']['rect']
    seen[0] = (checks.classify(*shot.pixel(*centre(xpm))),
               coloured_share(shot, text, 'green'))
    return seen[0][0] == 'red' and seen[0][1] > 0.1
  shot = captures.settled(shingle, shows_late_icons) if iconed else None
  results.check(
      'launcher: an application the rescan finds gets its icon at once: an '
      'XPM, and an SVG\'s text drawn in a system font',
      iconed is not None and seen[0] is not None and seen[0][0] == 'red'
      and seen[0][1] > 0.1,
      f'{seen[0]}, {json.dumps(launcher.frame())[:300]}')
  launcher.key('esc')
  launcher.exited()
  _finish(launcher, launched)

CHECKS = {
    'launcher': launcher_checks,
}
