"""Real-client checks of the drag effects, run inside run.py's namespace.

docs/design/wayfire-gaps.md, "Prettier tile dragging as built".
Offscreen Shingle reads a synthetic wayfire.ini with move and
simple-tile on one 960x540 output, the core background blue and
simple-tile's drop preview a magenta border, with
`SHINGLE_RECORD_FRAMES` pointing at a tmpfs, so that every frame it
presents is written as a PPM. A thread reduces each frame to the box of
the dragged `wl_probe --pattern`'s red quadrant, the box of the magenta
outline and a few pixels (`measure`), and deletes it. Two plain
`wl_probe`s tile beside it. STIPC drives a super+left drag:

- `drag-effects`: pulled past the snap-off threshold and held still
  on its own tile, the dragged tile is drawn at 0.92 of its size about
  the pointer, its empty slot showing the background darkened by its
  shadow; moved over the second tile's right half and then over the
  third's, the target's rounded outline rests inset in each, and
  between them it glides through frames with boxes in between rather
  than jumping; the second and third tiles slide
  one tile left to make room before the drop; held still, no frames are
  presented; dropped, the window flies from the pointer to the third
  slot, growing back to its size, over several frames and within 0.4 s,
  and IPC then reports it in the third slot and the last frame shows its
  pattern there; after that, no frames. A second drag cancelled with Esc
  flies back to its slot and the button's release drops nothing. With
  `[move] effects = false` a drag is flat: the tile stays where it is,
  at its size, and simple-tile's straight preview shows the half.

`--captures DIR` saves the lifted frame, two consecutive frames of the
outline gliding, a frame of the flight and the landed frame.

Signals go through `run.signal_checked`, via the Shingle and Client
helpers of checks.py, to children of this process inside the PID
namespace.
"""

import json
import os
import subprocess
import threading
import time

import numpy

import checks

xw = checks.xw
GROUPS = ('drag-effects',)
OUTPUT = (960, 540)
INI = """[core]
plugins = move simple-tile
background_color = 0.0 0.0 1.0 1.0
xwayland = false
vwidth = 1
vheight = 1

[output:HEADLESS-1]
mode = {width}x{height}@60

[autostart]
autostart_wf_shell = false

[workarounds]
auto_reload_config = false

[simple-tile]
preview_base_color = 1.0 1.0 0.0 0.5
preview_base_border = 1.0 0.0 1.0 1.0
preview_border_width = 3
""".format(width=OUTPUT[0], height=OUTPUT[1])
APPS = ('alpha', 'bravo', 'charlie')
# How many recorded frames' bytes are kept for the captures.
KEPT_FRAMES = 120
# Frames a quiet second may present: the one that draws the last state
# and one more for a late cursor or redraw.
QUIET_FRAMES = 2

def masks(pixels):
  """Boolean masks of the red, magenta and blue pixels of an (height,
  width, 3) array."""
  r, g, b = (pixels[..., index].astype(int) for index in range(3))
  red = (r > 200) & (g < 80) & (b < 80)
  magenta = (r > 200) & (b > 200) & (g < 80)
  blue = (b > 150) & (r < 60) & (g < 60)
  return red, magenta, blue

def box(mask):
  """The inclusive (left, top, right, bottom) box of `mask`'s true
  pixels, or None with fewer than 20."""
  if mask.sum() < 20:
    return None
  rows = numpy.flatnonzero(mask.any(axis=1))
  columns = numpy.flatnonzero(mask.any(axis=0))
  return (int(columns[0]), int(rows[0]), int(columns[-1]), int(rows[-1]))

def measure(info, width, height, data):
  """What a recorded frame shows: its time and number, the boxes of the
  red quadrant and of the magenta outline, and its pixels, which the
  reader keeps for the last frames only."""
  pixels = numpy.frombuffer(data, dtype=numpy.uint8).reshape(
      height, width, 3)
  red, magenta, _ = masks(pixels)
  return {
      'time': float(info.get('time', '0')),
      'number': int(info.get('frame', '0')),
      'red': box(red),
      'magenta': box(magenta),
      'pixels': pixels,
  }

def parse_frame(data):
  """(info, width, height, RGB bytes) of a recorded frame, or None."""
  lines = data.split(b'\n', 4)
  if len(lines) < 5 or lines[0] != b'P6' or not lines[1].startswith(b'#'):
    return None
  info = dict(field.split('=', 1)
              for field in lines[1][1:].decode().split() if '=' in field)
  width, height = (int(value) for value in lines[2].split())
  pixels = lines[4]
  if len(pixels) != width * height * 3:
    return None
  return info, width, height, pixels

class FrameReader:
  """Measures the recorded frames as they appear, in a thread, and
  deletes them; keeps the pixels and bytes of the last KEPT_FRAMES."""

  def __init__(self, directory):
    self.directory = directory
    self.frames = []
    self.kept = {}
    self.lock = threading.Lock()
    self._stop = threading.Event()
    self._thread = threading.Thread(target=self._run, daemon=True)
    self._thread.start()

  def _run(self):
    while not self._stop.is_set():
      if not self._read_new():
        time.sleep(0.005)
    self._read_new()

  def _read_new(self):
    try:
      names = sorted(name for name in os.listdir(self.directory)
                     if name.endswith('.ppm'))
    except FileNotFoundError:
      return False
    for name in names:
      path = os.path.join(self.directory, name)
      try:
        with open(path, 'rb') as file:
          data = file.read()
        os.unlink(path)
      except OSError:
        continue
      parsed = parse_frame(data)
      if parsed is None:
        continue
      frame = measure(*parsed)
      with self.lock:
        self.frames.append(frame)
        self.kept[frame['number']] = data
        for old in self.frames[:-KEPT_FRAMES]:
          old.pop('pixels', None)
          self.kept.pop(old['number'], None)
    return bool(names)

  def between(self, start, end=float('inf')):
    """The frames presented from `start` to `end`, CLOCK_MONOTONIC."""
    with self.lock:
      return [frame for frame in self.frames if start <= frame['time'] < end]

  def save(self, frame, directory, name):
    """Writes `frame`'s PPM as DIRECTORY/NAME if it was kept."""
    with self.lock:
      data = self.kept.get(frame['number']) if frame else None
    if directory and data is not None:
      os.makedirs(directory, exist_ok=True)
      with open(os.path.join(directory, name), 'wb') as file:
        file.write(data)

  def stop(self):
    self._stop.set()
    self._thread.join(timeout=10)

def recording_directory(path):
  """A tmpfs at `path` for the frames, so that they never reach a disk."""
  os.makedirs(path)
  subprocess.run(['mount', '-t', 'tmpfs', '-o', 'size=256m', 'none', path],
                 check=True)

def geometry(view):
  """(x, y, width, height) of a `list-views` view."""
  rect = view['geometry']
  return (rect['x'], rect['y'], rect['width'], rect['height'])

def red_scale(frame, tile):
  """The dragged tile's drawn size as a share of its own, from the width
  of its red quadrant, or None."""
  if frame is None or frame['red'] is None:
    return None
  left, _, right, _ = frame['red']
  return (right - left + 1) / (tile[2] / 2)

def near(one, other, slack):
  """Whether two boxes are within `slack` pixels on every edge."""
  return (one is not None and other is not None
          and all(abs(a - b) <= slack for a, b in zip(one, other)))

def outline_box(tile, half):
  """The box the outline rests at over `half` ('right') of `tile`: the
  half, inset by 6 pixels (crates/shingle-frontend/src/drag_effects.rs,
  `OUTLINE_INSET`)."""
  x, y, width, height = tile
  left = x + width // 2 if half == 'right' else x
  right = x + width - 1 if half == 'right' else x + width // 2 - 1
  return (left + 6, y + 6, right - 6, y + height - 1 - 6)

def glide(frames, start, end):
  """None when `frames` show the outline gliding from box `start` to box
  `end`: at least two frames with a left edge strictly between theirs,
  and no frame-to-frame step of more than half the way; else why not.
  Also the frames in between."""
  boxes = [frame for frame in frames if frame['magenta'] is not None]
  low, high = sorted((start[0], end[0]))
  between = [frame for frame in boxes
             if low + 2 < frame['magenta'][0] < high - 2]
  steps = [abs(one['magenta'][0] - two['magenta'][0])
           for one, two in zip(boxes, boxes[1:])]
  problems = []
  if len(between) < 2:
    problems.append(f'{len(between)} frames between {low} and {high}')
  if steps and max(steps) > (high - low) / 2:
    problems.append(f'a step of {max(steps)} pixels')
  return '; '.join(problems) or None, between

def quiet(frames):
  """Whether `frames` are few enough for a quiet stretch."""
  return len(frames) <= QUIET_FRAMES

def move_cursor(shingle, x, y):
  """One `stipc/move_cursor`."""
  shingle.call('stipc/move_cursor', {'x': x, 'y': y})

def slide(shingle, start, end, seconds, steps):
  """Moves the pointer from `start` to `end` in `steps` steps over
  `seconds`."""
  for index in range(1, steps + 1):
    share = index / steps
    move_cursor(shingle, start[0] + (end[0] - start[0]) * share,
                start[1] + (end[1] - start[1]) * share)
    time.sleep(seconds / steps)

def button(shingle, mode):
  """Presses or releases super+left."""
  shingle.call('stipc/feed_button', {'combo': 'S-BTN_LEFT', 'mode': mode})

def key(shingle, name, pressed):
  """One `stipc/feed_key`."""
  shingle.call('stipc/feed_key', {'key': name, 'state': pressed})

def start(binary, name, ini, recorded, wl_probe, results):
  """Offscreen Shingle with `ini`, recording into `recorded`, and the
  three probes tiled; returns (shingle, clients, tiles by app id) or
  (shingle, clients, None) when they did not tile."""
  shingle = checks.Shingle(
      binary, name, None, ini=ini,
      extra_environment={'SHINGLE_RECORD_FRAMES': recorded})
  clients = []
  for app_id in APPS:
    command = [wl_probe, app_id] + (['--pattern'] if app_id == 'alpha'
                                    else [])
    clients.append(checks.Client(shingle, command, app_id,
                                 program='wl_probe'))
    xw.wait_for(lambda: shingle.view(app_id) is not None, timeout=15)

  def tiled():
    views = [shingle.view(app_id) for app_id in APPS]
    if any(view is None for view in views):
      return None
    tiles = {app_id: geometry(view) for app_id, view in zip(APPS, views)}
    lefts = [tiles[app_id][0] for app_id in APPS]
    return tiles if lefts == sorted(lefts) and len(set(lefts)) == 3 else None
  tiles = xw.wait_for(tiled, timeout=15)
  results.check(f'{name}: three probes tile side by side',
                bool(tiles), json.dumps(shingle.views()))
  # Their first frames drawn.
  time.sleep(1.0)
  return shingle, clients, tiles or None

def centre(tile, share_x=0.5):
  """The point `share_x` across `tile`, half way down."""
  x, y, width, height = tile
  return (x + width * share_x, y + height / 2)

def lifted_checks(results, shingle, reader, tiles, captures):
  """Lifts alpha, glides the outline over bravo and charlie, makes room
  and drops alpha right of charlie."""
  name = 'drag-effects'
  alpha, bravo, charlie = (tiles[app_id] for app_id in APPS)
  pointer = centre(alpha)
  move_cursor(shingle, *pointer)
  time.sleep(0.3)
  pressed = time.monotonic()
  button(shingle, 'press')
  # A tile is held in place until the pointer has gone the snap-off
  # threshold, 10 pixels, as Wayfire holds a tiled view; back where it
  # was grabbed, it stays lifted.
  move_cursor(shingle, pointer[0] + 12, pointer[1])
  time.sleep(0.05)
  move_cursor(shingle, *pointer)
  time.sleep(0.8)
  held = time.monotonic()
  time.sleep(0.5)
  lifted_frames = reader.between(pressed, held)
  still = reader.between(held, time.monotonic())
  last = lifted_frames[-1] if lifted_frames else None
  scale = red_scale(last, alpha)
  results.check(f'{name}: held still, the dragged tile is drawn at 0.92 '
                'of its size', scale is not None and abs(scale - 0.92) < 0.015,
                f'scale {scale}, red box {last and last["red"]}')
  expected_left = pointer[0] - (pointer[0] - alpha[0]) * 0.92
  results.check(f'{name}: it shrinks about the pointer',
                last is not None and last['red'] is not None
                and abs(last['red'][0] - expected_left) <= 3,
                f'red box {last and last["red"]}, expected left '
                f'{expected_left:.1f}')
  # Below its bottom edge, its empty slot is blue darkened by the shadow.
  shadow = None
  if last is not None and last['red'] is not None and 'pixels' in last:
    bottom = int(pointer[1] + (alpha[1] + alpha[3] - pointer[1]) * 0.92)
    probe_y = min(bottom + 6, OUTPUT[1] - 1)
    pixel = last['pixels'][probe_y, int(pointer[0])]
    shadow = [int(value) for value in pixel]
  results.check(f'{name}: a soft shadow darkens the background under the '
                'lifted tile', shadow is not None and shadow[2] < 235
                and shadow[2] > 120 and shadow[0] < 40,
                f'pixel {shadow}')
  results.check(f'{name}: the lift eases in over several frames',
                len(lifted_frames) >= 6, f'{len(lifted_frames)} frames')
  results.check(f'{name}: held still and lifted, no frames are presented',
                quiet(still), f'{len(still)} frames')
  reader.save(last, captures.directory, 'drag-lifted.ppm')

  # Over bravo's right half, then charlie's.
  over_bravo = centre(bravo, 0.8)
  slide(shingle, pointer, over_bravo, 0.4, 24)
  time.sleep(0.9)
  bravo_box = outline_box(bravo, 'right')
  rest = reader.between(time.monotonic() - 1.2)
  rest_box = next((frame['magenta'] for frame in reversed(rest)
                   if frame['magenta']), None)
  results.check(f'{name}: over the second tile the rounded outline rests '
                'inset in its right half', near(rest_box, bravo_box, 2),
                f'outline {rest_box}, expected {bravo_box}')
  moved = time.monotonic()
  over_charlie = centre(charlie, 0.8)
  slide(shingle, over_bravo, over_charlie, 0.1, 4)
  time.sleep(0.9)
  settled = time.monotonic()
  glide_frames = reader.between(moved, settled)
  charlie_box = outline_box(charlie, 'right')
  problem, between = glide(glide_frames, bravo_box, charlie_box)
  results.check(f'{name}: the outline glides between the candidates '
                'through frames in between, without a jump',
                problem is None, f'{problem}')
  for index, frame in enumerate(between[:2]):
    reader.save(frame, captures.directory, f'drag-glide-{index}.ppm')
  later = reader.between(settled - 0.15, settled)
  final_box = next((frame['magenta'] for frame in reversed(glide_frames)
                    if frame['magenta']), None)
  results.check(f'{name}: over the third tile it rests inset in its right '
                'half', near(final_box, charlie_box, 2),
                f'outline {final_box}, expected {charlie_box}')
  results.check(f'{name}: the glide settles and the frames stop',
                quiet(later), f'{len(later)} frames in the last 0.15 s')
  # bravo slid into alpha's slot to make room: white where alpha was.
  made = None
  last = glide_frames[-1] if glide_frames else None
  if last is not None and 'pixels' in last:
    x, y = centre(alpha)
    made = [int(value) for value in last['pixels'][int(y), int(x)]]
  results.check(f'{name}: the tiles make room before the drop: the second '
                'is drawn in the first slot', made is not None
                and min(made) > 200, f'pixel {made}')
  layout = [geometry(shingle.view(app_id)) for app_id in APPS]
  results.check(f'{name}: the layout itself is unchanged before the drop',
                layout == [alpha, bravo, charlie], json.dumps(layout))

  released = time.monotonic()
  button(shingle, 'release')
  time.sleep(1.0)
  landed_at = time.monotonic()
  flight = reader.between(released, landed_at)
  target = geometry(shingle.view('alpha'))
  results.check(f'{name}: the drop puts the window in the third slot',
                target == charlie, f'{target}, expected {charlie}')
  final_red = (target[0], target[1], target[0] + target[2] // 2 - 1,
               target[1] + target[3] // 2 - 1)
  moving = [frame for frame in flight
            if not near(frame['red'], final_red, 1)]
  duration = (moving[-1]['time'] - released) if moving else 0
  widths = [frame['red'][2] - frame['red'][0] for frame in moving
            if frame['red']]
  results.check(f'{name}: the window flies to its tile over several frames '
                'and settles within 0.4 s', len(moving) >= 5
                and duration <= 0.4, f'{len(moving)} frames, last at '
                f'{duration:.3f} s')
  results.check(f'{name}: it grows back to its size as it flies',
                len(widths) >= 2 and widths[-1] > widths[0],
                f'widths {widths}')
  if moving:
    reader.save(moving[len(moving) // 2], captures.directory,
                'drag-flight.ppm')
  landed = flight[-1] if flight else None
  results.check(f'{name}: the last frame shows the window\'s pattern in its '
                'tile, without an outline',
                landed is not None and near(landed['red'], final_red, 1)
                and landed['magenta'] is None,
                f'{landed and (landed["red"], landed["magenta"])}, red '
                f'expected {final_red}')
  reader.save(landed, captures.directory, 'drag-landed.ppm')
  after = reader.between(landed_at - 0.4, landed_at)
  results.check(f'{name}: after landing, no frames are presented',
                quiet(after), f'{len(after)} frames')
  return target

def cancel_checks(results, shingle, reader, home):
  """Drags alpha over bravo's left half and presses Esc."""
  name = 'drag-effects'
  bravo = geometry(shingle.view('bravo'))
  pointer = centre(home)
  move_cursor(shingle, *pointer)
  time.sleep(0.3)
  button(shingle, 'press')
  time.sleep(0.3)
  slide(shingle, pointer, centre(bravo, 0.2), 0.3, 15)
  time.sleep(0.5)
  cancelled = time.monotonic()
  key(shingle, 'KEY_ESC', True)
  key(shingle, 'KEY_ESC', False)
  time.sleep(0.1)
  button(shingle, 'release')
  time.sleep(1.0)
  views = {app_id: geometry(shingle.view(app_id)) for app_id in APPS}
  results.check(f'{name}: Esc cancels the drag: the release drops nothing',
                views['alpha'] == home and views['bravo'] == bravo,
                json.dumps(views))
  back = reader.between(cancelled, time.monotonic())
  final_red = (home[0], home[1], home[0] + home[2] // 2 - 1,
               home[1] + home[3] // 2 - 1)
  moving = [frame for frame in back if not near(frame['red'], final_red, 1)]
  results.check(f'{name}: and the window flies back to its tile',
                len(moving) >= 5 and back
                and near(back[-1]['red'], final_red, 1)
                and back[-1]['magenta'] is None,
                f'{len(moving)} frames away, last '
                f'{back[-1]["red"] if back else None}')

def flat_checks(results, binary, base, wl_probe):
  """A drag with `[move] effects = false`."""
  name = 'drag-flat'
  recorded = os.path.join(base, 'frames-flat')
  recording_directory(recorded)
  reader = FrameReader(recorded)
  ini = INI.replace('[simple-tile]',
                    '[move]\neffects = false\n\n[simple-tile]')
  shingle, clients, tiles = start(binary, name, ini, recorded, wl_probe,
                                  results)
  try:
    if not tiles:
      return
    alpha, _, charlie = (tiles[app_id] for app_id in APPS)
    move_cursor(shingle, *centre(alpha))
    time.sleep(0.3)
    button(shingle, 'press')
    slide(shingle, centre(alpha), centre(charlie, 0.8), 0.4, 20)
    time.sleep(0.6)
    frames = reader.between(time.monotonic() - 0.6)
    last = frames[-1] if frames else None
    if last is None:
      shown = reader.between(0)
      last = shown[-1] if shown else None
    red = last and last['red']
    alpha_red = (alpha[0], alpha[1], alpha[0] + alpha[2] // 2 - 1,
                 alpha[1] + alpha[3] // 2 - 1)
    results.check(f'{name}: with effects = false the dragged tile stays at '
                  'its place and size', near(red, alpha_red, 1),
                  f'red {red}, expected {alpha_red}')
    x, y, width, height = charlie
    half = (x + width // 2, y, x + width - 1, y + height - 1)
    results.check(f'{name}: and simple-tile\'s straight preview fills the '
                  'half', near(last and last['magenta'], half, 1),
                  f'preview {last and last["magenta"]}, expected {half}')
    button(shingle, 'release')
    time.sleep(0.5)
    results.check(f'{name}: the drop still moves the tile',
                  geometry(shingle.view('alpha')) == charlie,
                  json.dumps(shingle.view('alpha')))
  finally:
    for client in clients:
      client.stop()
    status = shingle.stop()
    reader.stop()
    results.check(f'{name}: SIGTERM exits offscreen Shingle with status 0',
                  status == 0,
                  f'status {status}, {checks.tail(shingle.log_text())}')

def drag_effects_checks(results, binary, wl_probe, captures):
  """The lifted tile, the gliding outline, the room, the flight and the
  cancel, and a flat drag with the effects off."""
  base = '/tmp/drag-effects-checks'
  os.makedirs(base)
  recorded = os.path.join(base, 'frames')
  recording_directory(recorded)
  reader = FrameReader(recorded)
  shingle, clients, tiles = start(binary, 'drag-effects', INI, recorded,
                                  wl_probe, results)
  try:
    if tiles:
      home = lifted_checks(results, shingle, reader, tiles, captures)
      cancel_checks(results, shingle, reader, home)
  finally:
    for client in clients:
      client.stop()
    status = shingle.stop()
    reader.stop()
    results.check('drag-effects: SIGTERM exits offscreen Shingle with '
                  'status 0', status == 0,
                  f'status {status}, {checks.tail(shingle.log_text())}')
  flat_checks(results, binary, base, wl_probe)

CHECKS = {
    'drag-effects': drag_effects_checks,
}
