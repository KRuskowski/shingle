"""Real-client checks of Expo's look and float, run inside run.py's
namespace.

docs/design/wayfire-gaps.md, "Expo's float as built". Offscreen Shingle
reads a synthetic wayfire.ini with a 2x1 grid on one 640x400 output, the
core background blue, Expo's background magenta, its cells 40 pixels
apart, the unselected cell dimmed to 0.5 and a 1.5 s linear zoom, with
`SHINGLE_RECORD_FRAMES` pointing at a tmpfs, so that every frame it
presents is written as a PPM. A thread reads each frame as it appears,
reduces it to where each cell's blue is (`measure`) and deletes it. No
client runs: the cells hold only their fill, so any light pixel would be
a border. Input comes through IPC and STIPC:

- `expo`: with the float on by default under the Wayfire file, opening
  Expo starts from the flat workspace (the first frame of the zoom is
  an upright rectangle within a few pixels of the whole output); once
  open, no frame shows a light pixel and the selected cell is brighter
  than the other; the cells move while Expo is open, their edges
  slanting by a pixel or more and their rectangles changing over the
  seconds, never more than a dozen pixels from the flat layout and never
  more than a pixel between two frames, with a frame on every refresh;
  closing settles them flat along the zoom in, and the last frame is the
  flat workspace again; a click on the second cell's centre while it
  floats switches there. Then with `[expo] float_enabled = false` the
  open cells are exactly the flat layout and Shingle stops presenting
  frames while nothing changes.

`--captures DIR` saves the first frame of the zoom out, two frames of
the open Expo a second apart and the last frame of the zoom in.

Signals go through `run.signal_checked`, via the Shingle helper of
checks.py, to children of this process inside the PID namespace.
"""

import os
import subprocess
import threading
import time

import numpy

import checks

xw = checks.xw
GROUPS = ('expo',)
OUTPUT = (640, 400)
OFFSET = 40
ZOOM_SECONDS = 1.5
# How long Expo stays open, long enough for each cell's slow tilts to
# reach a slant of a pixel.
OPEN_SECONDS = 5
# The open Expo's flat cells, (left, top, right, bottom) inclusive, as
# crates/shingle-frontend/src/expo.rs `expo_cells` lays them out.
CELL_WIDTH = (OUTPUT[0] - 3 * OFFSET) // 2
CELL_HEIGHT = OUTPUT[1] - 2 * OFFSET
FLAT_CELLS = tuple(
    (OFFSET + index * (CELL_WIDTH + OFFSET), OFFSET,
     OFFSET + index * (CELL_WIDTH + OFFSET) + CELL_WIDTH - 1,
     OFFSET + CELL_HEIGHT - 1)
    for index in range(2))
# How far the float may move a corner of these cells, in pixels:
# crates/shingle-frontend/src/expo_float.rs at intensity 1.
MAX_SHIFT = 12
# Where the pointer is kept, over the gap, and the box around it that the
# light-pixel check leaves out in case a cursor is drawn there.
POINTER = (OUTPUT[0] - 10, OUTPUT[1] - 10)
POINTER_BOX = 40
INI = """[core]
plugins = vswitch expo
background_color = 0.0 0.0 1.0 1.0
xwayland = false
vwidth = 2
vheight = 1

[output:HEADLESS-1]
mode = {width}x{height}@60

[autostart]
autostart_wf_shell = false

[workarounds]
auto_reload_config = false

[vswitch]
duration = 0

[expo]
duration = {zoom}ms linear
offset = {offset}
background = 1.0 0.0 1.0 1.0
inactive_brightness = 0.5
transition_length = 0
""".format(width=OUTPUT[0], height=OUTPUT[1], zoom=int(ZOOM_SECONDS * 1000),
           offset=OFFSET)

def masks(pixels):
  """Boolean masks of the blue (any brightness), magenta and light pixels
  of an (height, width, 3) array."""
  r, g, b = (pixels[..., index].astype(int) for index in range(3))
  blue = (b > 100) & (r < 80) & (g < 80)
  magenta = (r > 200) & (b > 200) & (g < 60)
  light = numpy.minimum(numpy.minimum(r, g), b) > 120
  return blue, magenta, light

def edge_slant(mask, axis):
  """How far the first true pixel along `axis` wanders across the middle
  80 % of the other axis: 0 for an upright rectangle. `axis` 1 measures
  the left edge across rows, 0 the top edge across columns."""
  lines = mask.any(axis=axis)
  indices = numpy.flatnonzero(lines)
  if len(indices) < 10:
    return 0
  span = indices[-1] - indices[0]
  keep = indices[(indices >= indices[0] + span // 10)
                 & (indices <= indices[-1] - span // 10)]
  firsts = numpy.argmax(mask, axis=axis)[keep]
  return int(firsts.max() - firsts.min())

def cell_measure(blue, left, right):
  """The bounding box (left, top, right, bottom) of the blue between
  columns `left` and `right`, the slant of its left and top edges and
  its mean blue, or None without blue there."""
  part = blue[:, left:right]
  rows = numpy.flatnonzero(part.any(axis=1))
  columns = numpy.flatnonzero(part.any(axis=0))
  if not len(rows) or not len(columns):
    return None
  box = (left + int(columns[0]), int(rows[0]), left + int(columns[-1]),
         int(rows[-1]))
  slant = max(edge_slant(part, 1), edge_slant(part, 0))
  return {'box': box, 'slant': slant}

def measure(info, width, height, data):
  """What a recorded frame shows: its time, whether Expo's background
  shows, the light pixels away from the pointer, the share of blue, and
  each cell's measure."""
  pixels = numpy.frombuffer(data, dtype=numpy.uint8).reshape(
      height, width, 3)
  blue, magenta, light = masks(pixels)
  x, y = POINTER
  light[max(0, y - POINTER_BOX):y + POINTER_BOX,
        max(0, x - POINTER_BOX):x + POINTER_BOX] = False
  middle = width // 2
  halves = ((0, middle), (middle, width))
  brightness = [int(pixels[:, left:right, 2][blue[:, left:right]].mean())
                if blue[:, left:right].any() else 0
                for left, right in halves]
  return {
      'time': float(info.get('time', '0')),
      'number': int(info.get('frame', '0')),
      'expo': bool(magenta.sum() > 100),
      'light': int(light.sum()),
      'blue': float(blue.mean()),
      'cells': [cell_measure(blue, left, right) for left, right in halves],
      'brightness': brightness,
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
  deletes them; keeps the bytes of the last frames, of every sixtieth and
  of the first of each Expo, for the captures."""

  def __init__(self, directory):
    self.directory = directory
    self.frames = []
    self.kept = {}
    self.keep = set()
    self.in_expo = False
    self.lock = threading.Lock()
    self._stop = threading.Event()
    self._thread = threading.Thread(target=self._run, daemon=True)
    self._thread.start()

  def _run(self):
    while not self._stop.is_set():
      if not self._read_new():
        time.sleep(0.01)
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
        if frame['number'] % 60 == 0 or (frame['expo']
                                         and not self.in_expo):
          self.keep.add(frame['number'])
        self.in_expo = frame['expo']
        for number in sorted(self.kept)[:-240]:
          if number not in self.keep:
            del self.kept[number]
    return bool(names)

  def between(self, start, end=float('inf')):
    """The frames presented from `start` to `end`, CLOCK_MONOTONIC."""
    with self.lock:
      return [frame for frame in self.frames if start <= frame['time'] < end]

  def save(self, frame, directory, name):
    """Writes `frame`'s PPM as DIRECTORY/NAME if it was kept."""
    with self.lock:
      data = self.kept.get(frame['number'])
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

def near_flat(cell, flat, limit):
  """Whether `cell`'s box is within `limit` pixels of the box `flat`."""
  return cell is not None and all(
      abs(a - b) <= limit for a, b in zip(cell['box'], flat))

def zoom_start(frames):
  """None when the first Expo frame among `frames` is an upright
  rectangle covering nearly all of the output, else why not."""
  first = next((frame for frame in frames if frame['expo']), None)
  if first is None:
    return 'no Expo frame'
  cell = first['cells'][0]
  # The output's left half, as the selected workspace starts as all of
  # it; a linear 1.5 s zoom shrinks it by a few pixels in a frame.
  whole = (0, 0, OUTPUT[0] // 2 - 1, OUTPUT[1] - 1)
  if cell is None or cell['slant'] > 0 or not near_flat(cell, whole, 8):
    return f'first Expo frame {first}'
  return None

def floating(frames):
  """None when the open Expo's `frames` float as the float should: no
  light pixel, both cells near their flat place, an edge slanting by a
  pixel at least once, the boxes changing, by at most a pixel from one
  frame to the next, and the selected cell brighter; else why not."""
  if len(frames) < 2:
    return f'{len(frames)} open frames'
  problems = []
  if any(frame['light'] for frame in frames):
    problems.append('light pixels: '
                    f'{max(frame["light"] for frame in frames)}')
  for index, flat in enumerate(FLAT_CELLS):
    cells = [frame['cells'][index] for frame in frames]
    if not all(near_flat(cell, flat, MAX_SHIFT) for cell in cells):
      problems.append(f'cell {index} away from {flat}: '
                      f'{[c["box"] if c else None for c in cells][:5]}')
      continue
    if max(cell['slant'] for cell in cells) < 1:
      problems.append(f'cell {index} never slants')
    boxes = {cell['box'] for cell in cells}
    if len(boxes) < 2:
      problems.append(f'cell {index} does not move: {boxes}')
    steps = [max(abs(a - b) for a, b in zip(one['box'], two['box']))
             for one, two in zip(cells, cells[1:])]
    if steps and max(steps) > 1:
      problems.append(f'cell {index} jumps by {max(steps)} pixels')
  dim = [frame['brightness'] for frame in frames]
  if not all(bright > other + 30 for bright, other in dim):
    problems.append(f'selection not brighter: {dim[:3]}')
  return '; '.join(problems) or None

def zoom_end(frames):
  """None when the zoom in among `frames` lands flat: Expo's last frames
  slant by at most a pixel and the frame after them is the flat
  workspace, all blue; else why not."""
  expo = [frame for frame in frames if frame['expo']]
  after = [frame for frame in frames
           if expo and frame['time'] > expo[-1]['time']]
  if not expo or not after:
    return f'{len(expo)} Expo frames, {len(after)} after'
  tail = expo[-max(1, len(expo) // 5):]
  slants = [frame['cells'][0]['slant'] if frame['cells'][0] else None
            for frame in tail]
  if any(slant is None or slant > 1 for slant in slants):
    return f'last zoom frames slant {slants}'
  if after[0]['blue'] < 0.99:
    return f'after the zoom {after[0]["blue"]:.3f} of the output is blue'
  return None

def frame_rate(frames):
  """Frames a second over `frames`."""
  if len(frames) < 2:
    return 0.0
  return (len(frames) - 1) / (frames[-1]['time'] - frames[0]['time'])

def run_expo(binary, name, ini, recorded):
  """Offscreen Shingle with `ini`, recording its frames into
  `recorded`."""
  return checks.Shingle(
      binary, name, None, ini=ini,
      extra_environment={'SHINGLE_RECORD_FRAMES': recorded})

def float_checks(results, binary, base, captures):
  """Expo with the float on by default under the Wayfire file."""
  recorded = os.path.join(base, 'frames')
  recording_directory(recorded)
  reader = FrameReader(recorded)
  shingle = run_expo(binary, 'expo', INI, recorded)
  try:
    output = xw.wait_for(lambda: shingle.call(
        'window-rules/get-focused-output').get('info'), timeout=30)
    results.check('expo: offscreen Shingle starts with the Wayfire file',
                  bool(output), checks.tail(shingle.log_text()))
    if not output:
      return
    shingle.call('stipc/move_cursor', {'x': POINTER[0], 'y': POINTER[1]})
    time.sleep(1)
    opened = time.monotonic()
    shingle.call('expo/toggle')
    time.sleep(ZOOM_SECONDS + OPEN_SECONDS)
    closed = time.monotonic()
    shingle.call('expo/toggle')
    time.sleep(ZOOM_SECONDS + 1)
    before = reader.between(0, opened)
    results.check('expo: before Expo the output is the flat workspace',
                  bool(before) and before[-1]['blue'] > 0.99,
                  str(before[-1] if before else 'no frame'))
    entry = reader.between(opened, closed)
    problem = zoom_start(entry)
    results.check('expo: the zoom out starts from the flat workspace, an '
                  'upright rectangle', problem is None, str(problem))
    first = next((frame for frame in entry if frame['expo']), None)
    if first is not None:
      reader.save(first, captures.directory, 'expo-zoom-out-first.ppm')
    shown = reader.between(opened + ZOOM_SECONDS + 0.2, closed)
    problem = floating(shown)
    results.check('expo: open, the cells have no border, the selected one '
                  'is brighter, and they float within 12 pixels of the '
                  'flat layout, slanting and moving by at most a pixel a '
                  'frame', problem is None, str(problem))
    rate = frame_rate(shown)
    results.check('expo: the open Expo presents a frame on every refresh '
                  '(at least 50 a second on the 60 Hz output)',
                  rate >= 50, f'{rate:.1f} frames a second')
    slants = [cell['slant'] for frame in shown for cell in frame['cells']
              if cell]
    print(f'INFO expo: {len(shown)} open frames at {rate:.1f} a second, '
          f'largest slant {max(slants, default=0)} pixels', flush=True)
    # Two frames of the open Expo a second apart that were kept.
    kept = [frame for frame in shown if frame['number'] % 60 == 0]
    for name, frame in zip(('expo-open-a.ppm', 'expo-open-b.ppm'), kept):
      reader.save(frame, captures.directory, name)
    exit_frames = reader.between(closed)
    problem = zoom_end(exit_frames)
    results.check('expo: the zoom in settles flat and ends on the flat '
                  'workspace', problem is None, str(problem))
    last = [frame for frame in exit_frames if frame['expo']]
    if last:
      reader.save(last[-1], captures.directory, 'expo-zoom-in-last.ppm')
    # A click on the second cell's centre while it floats.
    shingle.call('expo/toggle')
    time.sleep(ZOOM_SECONDS + 1)
    left, top, right, bottom = FLAT_CELLS[1]
    shingle.call('stipc/move_cursor',
                 {'x': (left + right) // 2, 'y': (top + bottom) // 2})
    shingle.call('stipc/feed_button', {'combo': 'BTN_LEFT', 'mode': 'press'})
    shingle.call('stipc/feed_button',
                 {'combo': 'BTN_LEFT', 'mode': 'release'})
    workspace = xw.wait_for(lambda: shingle.call(
        'window-rules/get-focused-output')['info']['workspace'].get('x') == 1,
                            timeout=5)
    results.check('expo: a click on the floating second cell switches to '
                  'its workspace', bool(workspace),
                  str(shingle.call('window-rules/get-focused-output')))
  finally:
    status = shingle.stop()
    reader.stop()
    results.check('expo: SIGTERM exits offscreen Shingle with status 0',
                  status == 0,
                  f'status {status}, {checks.tail(shingle.log_text())}')

def flat_checks(results, binary, base):
  """Expo with `[expo] float_enabled = false`."""
  recorded = os.path.join(base, 'frames-flat')
  recording_directory(recorded)
  reader = FrameReader(recorded)
  ini = INI + 'float_enabled = false\n'
  shingle = run_expo(binary, 'expo-flat', ini, recorded)
  try:
    output = xw.wait_for(lambda: shingle.call(
        'window-rules/get-focused-output').get('info'), timeout=30)
    if not output:
      results.check('expo: offscreen Shingle starts without the float',
                    False, checks.tail(shingle.log_text()))
      return
    shingle.call('stipc/move_cursor', {'x': POINTER[0], 'y': POINTER[1]})
    time.sleep(1)
    opened = time.monotonic()
    shingle.call('expo/toggle')
    time.sleep(ZOOM_SECONDS + 2)
    # The zoom's last frame shows the open Expo; nothing changes after.
    settled = reader.between(opened)[-1:]
    exact = [frame for frame in settled
             if [cell['box'] if cell else None for cell in frame['cells']]
             != list(FLAT_CELLS) or frame['light']
             or any(cell['slant'] for cell in frame['cells'] if cell)]
    results.check('expo: with float_enabled = false the open cells are '
                  'exactly the flat layout, without a border',
                  bool(settled) and not exact, str(settled or 'no frame'))
    later = reader.between(opened + ZOOM_SECONDS + 0.2)
    results.check('expo: without the float the open Expo stops presenting '
                  'frames', len(later) <= 3, f'{len(later)} frames')
    shingle.call('expo/toggle')
  finally:
    status = shingle.stop()
    reader.stop()
    results.check('expo: SIGTERM exits offscreen Shingle without the float '
                  'with status 0', status == 0,
                  f'status {status}, {checks.tail(shingle.log_text())}')

def expo_checks(results, binary, wl_probe, captures):
  """Expo's cells without a border, floating, and flat when asked."""
  del wl_probe
  base = '/tmp/expo-checks'
  os.makedirs(base)
  float_checks(results, binary, base, captures)
  flat_checks(results, binary, base)

CHECKS = {
    'expo': expo_checks,
}
