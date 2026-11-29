"""Real-client checks of shingle-shot, run inside run.py's namespace.

docs/design/screenshot.md, section 9. Offscreen Shingle on the render
node shows a `wl_probe --pattern` window, and `shingle-shot --trace`
(the release build by default, `run.py --shot PATH`) runs as its client;
its trace lines (one JSON object per change of state, per output shown,
and for the close, the save, the copy and each paste) say what it shows,
and STIPC keys and pointer drive it. The group `screenshot` checks:

- Print (KEY_SYSRQ), bound in the YAML config, starts the tool, which
  shows every output frozen and dimmed in `grim`; its first frame's time
  from start is recorded over warm starts and checked against the
  design's target;
- a drag chooses exactly the dragged region; a box, an arrow, a label
  and a pen stroke are drawn in a chosen colour, and undo and redo step
  through them;
- Enter saves a PNG of exactly the region's size, whose pixels are the
  capture's where nothing is drawn and the annotations' colour on the
  box's edges and the arrow, and copies it: after the tool's surfaces
  closed `wl-paste --type image/png` returns the same bytes from the
  process left serving, which ends once `wl-copy` replaces the selection;
- while choosing a mode bar of Region, Window and Screen shows at the
  top centre with Region selected; with `WAYFIRE_SOCKET` its Window button
  and a click take the window's rectangle from `window-rules/list-views`;
  after the choice the toolbar's Screen, Window and Region buttons switch
  the capture, keeping only the annotations the new rectangle contains;
  W, S and R switch the mode while choosing and a click in screen mode
  takes the output; Space takes the whole output; Esc while choosing
  again returns to the region, and Esc cancels without saving;
- at scale 2 the buffer is the output's device pixels and the saved
  region is in device pixels;
- with two outputs both show, and Space takes the one under the pointer;
- under headless Wayfire (wayfire_reference.py) a drag and Ctrl+S save
  the region, W and a click take a window, and Ctrl+C copies.

Captures of the tool are kept as PNG files with `--captures`. Signals go
through `run.signal_checked`, via checks.py's Shingle and Client helpers,
and the serving processes, by the PID their trace names, through
`signal_checked` with their comm.
"""

import json
import os
import signal
import statistics
import struct
import subprocess
import zlib

import checks
import run
import wayfire_reference

xw = checks.xw
GROUPS = ('screenshot',)
SHOT_VARIABLE = 'SHINGLE_SHOT_BINARY'
# The comm the kernel keeps of `shingle-shot`.
SHOT_COMM = 'shingle-shot'
# The design's target for the frozen screen, from start, in milliseconds.
STARTUP_TARGET_MS = 100.0
STARTS = 5
PROBE = 'shot-pattern'
WAYFIRE_INI = """[core]
plugins = ipc ipc-rules stipc
"""
KEYS = {'enter': 'KEY_ENTER', 'esc': 'KEY_ESC', 'space': 'KEY_SPACE',
        'ctrl': 'KEY_LEFTCTRL', 'shift': 'KEY_LEFTSHIFT',
        'print': 'KEY_SYSRQ', 'backspace': 'KEY_BACKSPACE'}
# The second colour preset, yellow, which no quadrant of the pattern
# has: 0.98, 0.8, 0.15.
YELLOW_KEY = 'KEY_2'

def trace_events(text):
  """The JSON objects of the trace in `text`; other lines are skipped."""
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

def unfilter(kind, line, previous, size):
  """One PNG scanline after its filter `kind`, given the one above."""
  out = bytearray(line)
  for index in range(len(out)):
    left = out[index - size] if index >= size else 0
    up = previous[index]
    corner = previous[index - size] if index >= size else 0
    if kind == 1:
      out[index] = (out[index] + left) & 0xff
    elif kind == 2:
      out[index] = (out[index] + up) & 0xff
    elif kind == 3:
      out[index] = (out[index] + (left + up) // 2) & 0xff
    elif kind == 4:
      guess = left + up - corner
      distances = (abs(guess - left), abs(guess - up), abs(guess - corner))
      nearest = (left, up, corner)[distances.index(min(distances))]
      out[index] = (out[index] + nearest) & 0xff
  return bytes(out)

def decode_png(data):
  """(width, height, RGB bytes) of an 8-bit RGB or RGBA PNG, or None."""
  if not data.startswith(b'\x89PNG\r\n\x1a\n'):
    return None
  offset = 8
  width = height = kind = None
  compressed = b''
  while offset < len(data):
    length, = struct.unpack('>I', data[offset:offset + 4])
    name = data[offset + 4:offset + 8]
    body = data[offset + 8:offset + 8 + length]
    offset += 12 + length
    if name == b'IHDR':
      width, height, depth, kind = struct.unpack('>IIBB', body[:10])
      if depth != 8 or kind not in (2, 6) or body[12] != 0:
        return None
    elif name == b'IDAT':
      compressed += body
    elif name == b'IEND':
      break
  if width is None:
    return None
  size = 4 if kind == 6 else 3
  raw = zlib.decompress(compressed)
  stride = width * size
  previous = bytes(stride)
  rgb = bytearray()
  for row in range(height):
    start = row * (stride + 1)
    line = unfilter(raw[start], raw[start + 1:start + 1 + stride], previous,
                    size)
    previous = line
    for index in range(0, stride, size):
      rgb += line[index:index + 3]
  return width, height, bytes(rgb)

def png_capture(data):
  """A PNG as an xw.Capture, or None."""
  decoded = decode_png(data)
  return xw.Capture(*decoded) if decoded else None

def is_yellow(pixel):
  """Whether `pixel` is the yellow preset, as drawn."""
  r, g, b = pixel
  return r > 200 and g > 150 and b < 90

def near(first, second, tolerance=3):
  """Whether two pixels differ by at most `tolerance` in every channel."""
  return (first is not None and second is not None
          and all(abs(a - b) <= tolerance for a, b in zip(first, second)))

def rect_of(value):
  """(x, y, width, height) of a trace or IPC rectangle."""
  return (value['x'], value['y'], value['width'], value['height'])

def selected(state):
  """(x, y, width, height) of a state's region, or None."""
  selection = (state or {}).get('selection')
  return rect_of(selection['rect']) if selection else None

def end_servers(events):
  """Ends the processes left serving a copy, by the PIDs their `copied`
  events name, through `signal_checked` with their comm."""
  for event in events:
    pid = event.get('pid') if event.get('event') == 'copied' else None
    if isinstance(pid, int):
      run.signal_checked(pid, signal.SIGTERM, SHOT_COMM)

def gone(pid):
  """Whether `pid` has exited: no longer there, or a zombie."""
  try:
    with open(f'/proc/{pid}/stat') as file:
      return file.read().rsplit(')', 1)[1].split()[0] == 'Z'
  except (FileNotFoundError, ProcessLookupError, IndexError):
    return True

class Shot:
  """One run of shingle-shot against a Shingle or a Wayfire."""

  count = 0

  def __init__(self, compositor, binary, directory, extra=(), ipc=None,
               log=None):
    Shot.count += 1
    self.compositor = compositor
    self.directory = directory
    environment = {}
    if ipc:
      environment['WAYFIRE_SOCKET'] = ipc
    self.log_path = log
    # How many trace events there were when the last input was sent: a
    # wait looks only at later ones, so that a state from before the
    # input, which may still match, is never taken for its answer.
    self.since = 0
    self.client = None
    if log is None:
      self.client = checks.Client(
          compositor,
          [binary, '--trace', '--path', directory, '--config',
           os.path.join(directory, 'none.yaml'), *extra],
          f'shot-{Shot.count}', extra_environment=environment,
          program=SHOT_COMM)

  def output(self):
    """What the tool printed."""
    if self.client is not None:
      return self.client.output()
    try:
      with open(self.log_path, errors='replace') as file:
        return file.read()
    except FileNotFoundError:
      return ''

  def events(self):
    """Its trace so far."""
    return trace_events(self.output())

  def last(self, name):
    """Its last `name` event, or None."""
    found = [event for event in self.events() if event.get('event') == name]
    return found[-1] if found else None

  def wait(self, name, predicate=lambda event: True, timeout=10):
    """Waits for a `name` event `predicate` accepts; returns it."""
    def match():
      for event in reversed(self.events()[self.since:]):
        if event.get('event') == name and predicate(event):
          return event
      return None
    return xw.wait_for(match, timeout=timeout, interval=0.02)

  def mark(self):
    """Notes that an input is about to be sent: later waits see only the
    trace events printed after this."""
    self.since = len(self.events())

  def state(self, predicate, timeout=10):
    """Waits for a state `predicate` accepts; returns it or None."""
    return self.wait('state', predicate, timeout)

  def key(self, *names):
    """Presses the keys `names` (KEYS names or evdev names) together."""
    keys = [KEYS.get(name, name) for name in names]
    self.mark()
    for key in keys:
      self.compositor.call('stipc/feed_key', {'key': key, 'state': True})
    for key in reversed(keys):
      self.compositor.call('stipc/feed_key', {'key': key, 'state': False})

  def type(self, text):
    """Types `text` through STIPC keys."""
    import app_checks
    for key, shifted in app_checks.key_sequence(text):
      if shifted:
        self.key('shift', key)
      else:
        self.key(key)

  def move(self, point):
    """Moves the STIPC pointer to `point`."""
    self.mark()
    self.compositor.call('stipc/move_cursor',
                         {'x': point[0], 'y': point[1]})

  def button(self, mode):
    """Presses, releases or clicks (`full`) the left button."""
    self.mark()
    self.compositor.call('stipc/feed_button',
                         {'combo': 'BTN_LEFT', 'mode': mode})

  def drag(self, start, end, steps=4):
    """Drags with the left button from `start` to `end`."""
    self.move(start)
    self.button('press')
    for step in range(1, steps + 1):
      self.move((start[0] + (end[0] - start[0]) * step / steps,
                 start[1] + (end[1] - start[1]) * step / steps))
    self.button('release')

  def click(self, point):
    """Clicks at `point`."""
    self.move(point)
    self.button('press')
    self.button('release')

  def exited(self, timeout=10):
    """Its exit status within `timeout`, or None."""
    if self.client is None:
      return None
    return self.client.exited(timeout)

  def stop(self):
    """Ends it if it still runs, and any process it left serving."""
    end_servers(self.events())
    if self.client is not None:
      self.client.stop()

def kinds(state):
  """The kinds of a state's annotations."""
  return [annotation['kind'] for annotation in state['annotations']]

def save_png(captures, shot, name):
  """Keeps `shot` as NAME.png in the captures directory, if there is
  one."""
  import launcher_checks
  path = launcher_checks.save_png(captures, shot, name)
  if path:
    print(f'INFO screenshot: kept {path}', flush=True)
  return path

def config(shot=None, directory=None, log=None, **extra):
  """BASE_CONFIG without gaps or open animation, with Print running
  `shot` when given."""
  result = json.loads(json.dumps(checks.BASE_CONFIG))
  result['animate'] = {'open_animation': 'none'}
  result['tiling'] = {'animation_duration': 0,
                      'gaps': {'top': 0, 'right': 0, 'bottom': 0,
                               'left': 0, 'inner': 0}}
  if shot:
    result['commands'] = [{
        'binding': 'sysrq',
        'command': f'exec {shot} --trace --path {directory} > {log} 2>&1'}]
  result.update(extra)
  return result

def pattern(compositor, wl_probe):
  """A `wl_probe --pattern` window; (client, its geometry)."""
  probe = checks.Client(compositor, [wl_probe, PROBE, '--pattern'],
                        'wl_probe')
  view = xw.wait_for(lambda: compositor.view(PROBE), timeout=15)
  return probe, (view or {}).get('geometry')

def saved_image(event):
  """(bytes, xw.Capture) of the file a `saved` event names."""
  if not event:
    return None, None
  try:
    with open(event['path'], 'rb') as file:
      data = file.read()
  except OSError:
    return None, None
  return data, png_capture(data)

def paste(compositor, mime='image/png'):
  """What `wl-paste --type MIME` returns, or None."""
  try:
    done = subprocess.run(['wl-paste', '--no-newline', '--type', mime],
                          env=compositor.client_environment(),
                          capture_output=True, timeout=10,
                          stdin=subprocess.DEVNULL)
  except subprocess.TimeoutExpired:
    return None
  return done.stdout if done.returncode == 0 else None

def copy_text(compositor, text):
  """`wl-copy TEXT`, which replaces the selection; returns its status."""
  # wl-copy forks a process that serves the text and keeps its output,
  # so none is captured.
  done = subprocess.run(['wl-copy', text],
                        env=compositor.client_environment(),
                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                        timeout=10, stdin=subprocess.DEVNULL)
  return done.returncode

def screenshot_checks(results, binary, wl_probe, captures):
  """Print, the region, the annotations, save, copy, windows, scale 2,
  two outputs and Wayfire."""
  shot_binary = os.environ.get(SHOT_VARIABLE)
  if not shot_binary or not os.access(shot_binary, os.X_OK):
    results.check('screenshot: the shingle-shot binary exists', False,
                  f'{SHOT_VARIABLE}={shot_binary}')
    return
  directory = os.path.join('/tmp', 'shots')
  os.makedirs(directory, exist_ok=True)
  log = os.path.join(directory, 'print.log')
  shingle = checks.Shingle(binary, 'screenshot',
                           config(shot_binary, directory, log))
  probe = None
  try:
    probe, geometry = pattern(shingle, wl_probe)
    if geometry is None:
      results.check('screenshot: the pattern window maps', False,
                    checks.tail(shingle.log_text()))
      return
    _annotate(results, shingle, shot_binary, directory, log, geometry,
              captures)
    _windows(results, shingle, shot_binary, wl_probe, directory, captures)
    _warm_starts(results, shingle, shot_binary, directory)
  finally:
    if probe is not None:
      probe.stop()
    status = shingle.stop()
    results.check('screenshot: SIGTERM exits offscreen Shingle with status 0',
                  status == 0, f'status {status}')
  _scaled(results, binary, shot_binary, wl_probe, captures)
  _two_outputs(results, binary, shot_binary, captures)
  _under_wayfire(results, shot_binary, wl_probe, captures)

def _annotate(results, shingle, binary, directory, log, geometry, captures):
  """Print, a dragged region, the annotations, undo, Enter, the saved PNG
  and the copy that outlives the surfaces."""
  shingle.call('stipc/move_cursor', {'x': 5, 'y': 5})
  before = captures.settled(shingle, lambda shot: True, stable=True)
  shot = Shot(shingle, binary, directory, log=log)
  shingle.call('stipc/feed_key', {'key': 'KEY_SYSRQ', 'state': True})
  shingle.call('stipc/feed_key', {'key': 'KEY_SYSRQ', 'state': False})
  shown = shot.wait('shown', timeout=20)
  results.check('screenshot: Print, bound to sysrq in the YAML config, '
                'starts shingle-shot, which shows the output',
                shown is not None,
                f'{checks.tail(shot.output())} | '
                f'{checks.tail(shingle.log_text(), 3)}')
  if shown is None or before is None:
    return
  try:
    x, y = geometry['x'], geometry['y']
    width, height = geometry['width'], geometry['height']
    # The red quadrant's middle, dimmed while choosing.
    red_at = (x + width // 4, y + height // 4)
    # The dimmed level, and two captures alike, so that a frame of the
    # overlay fading in is not taken for it.
    dimmed = captures.settled(
        shingle, lambda capture: capture.pixel(*red_at)[0] <= 170,
        stable=True)
    pixel = dimmed.pixel(*red_at) if dimmed else None
    results.check(
        'screenshot: the frozen output is shown dimmed while choosing',
        pixel is not None and 110 <= pixel[0] <= 170 and max(pixel[1:]) < 40,
        f'red quadrant {pixel} (before {before.pixel(*red_at)})')
    save_png(captures, dimmed, 'screenshot-choosing')
    # A region inside the pattern, away from its edges.
    region = (x + 40, y + 40, width - 80, height - 80)
    start = (region[0], region[1])
    end = (region[0] + region[2] - 1, region[1] + region[3] - 1)
    shot.move(start)
    shot.button('press')
    middle = ((start[0] + end[0]) // 2, (start[1] + end[1]) // 2)
    shot.move(middle)
    # A drag prints no state until it ends; the capture waits for it.
    dragging = captures.settled(
        shingle, lambda capture: capture.pixel(start[0] + 2, start[1] + 2)
        == before.pixel(start[0] + 2, start[1] + 2))
    save_png(captures, dragging, 'screenshot-dragging')
    shot.move(end)
    shot.button('release')
    state = shot.state(lambda state: state['phase'] == 'annotate')
    chosen = selected(state)
    results.check('screenshot: a drag chooses exactly the dragged region',
                  chosen == region, f'chose {chosen}, dragged {region}')
    if chosen != region:
      return
    left, top, side_x, side_y = region
    # The box in the green quadrant, the arrow across the lower half, the
    # label and a stroke, all yellow.
    box = (left + side_x * 5 // 8, top + side_y // 8,
           left + side_x * 7 // 8, top + side_y * 3 // 8)
    arrow = ((left + side_x // 8, top + side_y * 3 // 4),
             (left + side_x * 3 // 4, top + side_y * 5 // 8))
    label = (left + side_x // 8, top + side_y // 8)
    stroke = ((left + side_x // 4, top + side_y // 2),
              (left + side_x // 2, top + side_y // 2))
    shot.key(YELLOW_KEY)
    shot.key('KEY_R')
    shot.drag(box[:2], box[2:])
    shot.state(lambda state: kinds(state) == ['box'])
    shot.key('KEY_A')
    shot.drag(*arrow)
    shot.state(lambda state: kinds(state) == ['box', 'arrow'])
    shot.key('KEY_T')
    shot.click(label)
    shot.state(lambda state: state['editing'] == '')
    shot.type('Hi')
    shot.key('enter')
    shot.state(lambda state: kinds(state) == ['box', 'arrow', 'text'])
    shot.key('KEY_P')
    shot.drag(*stroke, steps=8)
    drawn = shot.state(
        lambda state: kinds(state) == ['box', 'arrow', 'text', 'pen'])
    texts = [annotation.get('text') for annotation in
             (drawn or {}).get('annotations', [])]
    colours = {annotation['colour'] for annotation in
               (drawn or {}).get('annotations', [])}
    results.check(
        'screenshot: a box, an arrow, a typed label and a pen stroke are '
        'drawn in the chosen colour',
        drawn is not None and 'Hi' in texts and colours == {'#facc26'},
        f'{json.dumps((shot.last("state") or {}).get("annotations"))[:400]}')
    shot.key('ctrl', 'KEY_Z')
    undone = shot.state(lambda state: kinds(state) == ['box', 'arrow', 'text'])
    shot.key('ctrl', 'KEY_Z')
    twice = shot.state(lambda state: kinds(state) == ['box', 'arrow'])
    shot.key('ctrl', 'shift', 'KEY_Z')
    shot.key('ctrl', 'shift', 'KEY_Z')
    redone = shot.state(
        lambda state: kinds(state) == ['box', 'arrow', 'text', 'pen'])
    results.check('screenshot: Ctrl+Z undoes and Ctrl+Shift+Z redoes',
                  undone and twice and redone,
                  f'{kinds(shot.last("state") or {"annotations": []})}')
    # The pointer off the region, so that its cursor does not matter.
    shot.move((5, 5))
    annotated = captures.settled(
        shingle,
        lambda capture: is_yellow(capture.pixel(box[0], (box[1] + box[3])
                                                // 2)),
        stable=True)
    save_png(captures, annotated, 'screenshot-annotated')
    toolbar = (redone or {}).get('toolbar') or {}
    bar = toolbar.get('rect')
    bar_pixel = None
    if annotated and bar:
      bar_pixel = annotated.pixel(bar['x'] + 4,
                                  bar['y'] + bar['height'] // 2)
    inside = annotated.pixel(left + side_x // 2, top + side_y // 8) if (
        annotated) else None
    results.check(
        'screenshot: the region shows undimmed with the annotations and the '
        'toolbar beside it',
        annotated is not None and bar is not None
        and near(inside, before.pixel(left + side_x // 2, top + side_y // 8))
        and len(toolbar.get('buttons', [])) == 21 and bar_pixel is not None
        and max(bar_pixel) < 200,
        f'inside {inside}, toolbar {bar}, its pixel {bar_pixel}')
    shot.key('enter')
    closed = shot.wait('closed')
    saved = shot.wait('saved')
    copied = shot.wait('copied')
    data, image = saved_image(saved)
    results.check(
        'screenshot: Enter closes the tool and saves a PNG of exactly the '
        'region into the --path directory',
        closed is not None and image is not None
        and (image.width, image.height) == region[2:]
        and os.path.dirname(saved['path']) == directory
        and os.path.basename(saved['path']).startswith('Screenshot_'),
        f'{saved}, image {(image.width, image.height) if image else None}')
    if image is None:
      return

    def at(point):
      return image.pixel(point[0] - left, point[1] - top)
    plain = [(left + side_x // 2, top + side_y // 16),
             (left + 3, top + 3),
             (left + side_x - 4, top + side_y - 4),
             (left + side_x // 8, top + side_y * 15 // 16)]
    unchanged = [(point, at(point), before.pixel(*point)) for point in plain
                 if not near(at(point), before.pixel(*point))]
    results.check(
        'screenshot: the saved region is the capture where nothing is drawn',
        not unchanged, f'differ at {unchanged}')
    middle_y = (box[1] + box[3]) // 2
    middle_x = (box[0] + box[2]) // 2
    edges = [(box[0], middle_y), (box[2], middle_y), (middle_x, box[1]),
             (middle_x, box[3])]
    inner = (middle_x, middle_y)
    shaft = ((arrow[0][0] + arrow[1][0]) // 2,
             (arrow[0][1] + arrow[1][1]) // 2)
    head = (arrow[1][0] - 6, arrow[1][1] + 1)
    results.check(
        'screenshot: the saved PNG shows the box\'s edges and the arrow in '
        'yellow and the capture inside the box',
        all(is_yellow(at(point)) for point in edges + [shaft, head])
        and near(at(inner), before.pixel(*inner)),
        f'edges {[at(point) for point in edges]}, shaft {at(shaft)}, head '
        f'{at(head)}, inside {at(inner)} vs {before.pixel(*inner)}')
    pid = (copied or {}).get('pid')
    pasted = paste(shingle)
    types = subprocess.run(['wl-paste', '--list-types'],
                           env=shingle.client_environment(),
                           capture_output=True, timeout=10, text=True,
                           stdin=subprocess.DEVNULL).stdout.split()
    results.check(
        'screenshot: after the tool\'s surfaces closed, wl-paste --type '
        'image/png returns the saved PNG from the process left serving',
        copied is not None and pasted == data and 'image/png' in types
        and isinstance(pid, int) and not gone(pid),
        f'pasted {len(pasted) if pasted else None} bytes of {len(data)}, '
        f'types {types}, pid {pid}')
    status = copy_text(shingle, 'replaced')
    ended = xw.wait_for(lambda: isinstance(pid, int) and gone(pid),
                        timeout=10)
    results.check(
        'screenshot: the serving process ends once wl-copy replaces the '
        'selection', status == 0 and ended and shot.last('replaced'),
        f'wl-copy {status}, ended {ended}')
  finally:
    shot.stop()

def button_centre(state, name):
  """The centre of the toolbar button `name` (such as `Mode(Screen)`) or
  of the mode bar's button for mode `name`, from a state; or None."""
  for key, field in (('toolbar', 'button'), ('mode_bar', 'mode')):
    for button in ((state or {}).get(key) or {}).get('buttons', []):
      if button[field] == name:
        rect = button['rect']
        return (rect['x'] + rect['width'] // 2,
                rect['y'] + rect['height'] // 2)
  return None

def _press(shot, state, name):
  """Clicks the button `name` of `state`'s bars; returns whether it was
  there."""
  centre = button_centre(state, name)
  if centre is None:
    return False
  shot.click(centre)
  return True

def _windows(results, shingle, binary, wl_probe, directory, captures):
  """With a second window tiled beside the pattern: the mode bar's
  Window button and a click take the pattern's rectangle from IPC; the
  toolbar's Screen, Window and Region buttons switch the capture, keeping
  only the annotations the new rectangle contains; Space takes the
  output, on which a pixelated box and a highlighter stroke are saved;
  the mode keys and Esc."""
  second = checks.Client(shingle, [wl_probe, 'shot-second'], 'wl_probe')
  shot = None
  try:
    geometry = xw.wait_for(
        lambda: shingle.view('shot-second')
        and (shingle.view(PROBE) or {}).get('geometry', {}).get('width', 0)
        < checks.OUTPUT[0] and shingle.view(PROBE)['geometry'], timeout=15)
    other = (shingle.view('shot-second') or {}).get('geometry')
    if not geometry or not other:
      results.check('screenshot: a second window tiles beside the pattern',
                    False, json.dumps(shingle.views())[:300])
      return
    shingle.call('stipc/move_cursor', {'x': 5, 'y': 5})
    shot = Shot(shingle, binary, directory, ipc=shingle.ipc_path)
    ready = shot.state(lambda state: state['windows'] >= 2
                       and state['mode_bar'], timeout=20)
    modes = captures.settled(shingle, lambda capture: True, stable=True)
    save_png(captures, modes, 'screenshot-modes')
    bar = (ready or {}).get('mode_bar') or {}
    results.check(
        'screenshot: while choosing a mode bar of Region, Window and Screen '
        'shows at the top centre, Region selected, and the hint says the '
        'screen is frozen',
        ready is not None and ready['mode'] == 'region'
        and [button['mode'] for button in bar.get('buttons', [])]
        == ['region', 'window', 'screen']
        and bar['rect']['y'] == 16
        and bar['rect']['x'] * 2 + bar['rect']['width'] == checks.OUTPUT[0],
        f'{json.dumps(bar)[:300]}')
    _press(shot, ready, 'window')
    windowed = shot.state(lambda state: state['mode'] == 'window')
    x, y = geometry['x'], geometry['y']
    width, height = geometry['width'], geometry['height']
    shot.move((x + width // 3, y + height // 3))
    hovered = shot.state(lambda state: state['hovered'] is not None
                         and state['mode'] == 'window')
    hover = captures.settled(shingle, lambda capture: True, stable=True)
    save_png(captures, hover, 'screenshot-window-hover')
    shot.button('press')
    shot.button('release')
    chosen = shot.state(lambda state: state['phase'] == 'annotate')
    expected = rect_of(geometry)
    rect = selected(chosen)
    results.check(
        'screenshot: the mode bar\'s Window button, then a click, takes the '
        'window\'s rectangle from window-rules/list-views',
        windowed is not None and hovered is not None and rect == expected
        and expected[2] < checks.OUTPUT[0],
        f'chose {rect}, window {expected}, windows listed '
        f'{(shot.last("state") or {}).get("windows")}, hovered '
        f'{(hovered or {}).get("hovered")}')
    # An arrow inside the pattern's window, then the capture switched.
    shot.key('KEY_A')
    shot.drag((x + width // 4, y + height // 4),
              (x + width * 3 // 4, y + height // 3))
    arrow = shot.state(lambda state: kinds(state) == ['arrow'])
    _press(shot, arrow, 'Mode(Screen)')
    screen = shot.state(lambda state: selected(state)
                        == (0, 0) + checks.OUTPUT)
    switched = captures.settled(shingle, lambda capture: True, stable=True)
    save_png(captures, switched, 'screenshot-switched')
    _press(shot, screen, 'Mode(Window)')
    again = shot.state(lambda state: state['phase'] == 'select'
                       and state['mode'] == 'window')
    shot.click((other['x'] + other['width'] // 2,
                other['y'] + other['height'] // 2))
    beside = shot.state(lambda state: selected(state) == rect_of(other))
    shot.key('ctrl', 'KEY_Z')
    undone = shot.state(lambda state: kinds(state) == ['arrow'])
    _press(shot, undone, 'Mode(Region)')
    region_mode = shot.state(lambda state: state['phase'] == 'select'
                             and state['mode'] == 'region')
    shot.drag((x + 10, y + 10), (x + width - 11, y + height - 11))
    dragged = shot.state(lambda state: selected(state)
                         == (x + 10, y + 10, width - 20, height - 20))
    results.check(
        'screenshot: after a choice the toolbar\'s Screen takes the output '
        'keeping the arrow, Window chooses again and the other window drops '
        'it (undoable), and Region drags a region that keeps it',
        arrow is not None and screen is not None
        and kinds(screen) == ['arrow'] and again is not None
        and beside is not None and kinds(beside) == []
        and undone is not None and region_mode is not None
        and dragged is not None and kinds(dragged) == ['arrow'],
        f'screen {selected(screen)} {kinds(screen or {"annotations": []})}, '
        f'beside {selected(beside)} '
        f'{kinds(beside or {"annotations": []})}, dragged '
        f'{selected(shot.last("state"))}')
    shot.key('ctrl', 'KEY_Z')
    shot.key('space')
    whole = shot.state(lambda state: selected(state)
                       == (0, 0) + checks.OUTPUT and not state['annotations'])
    # A pixelated box across the pattern's vertical edge, between red and
    # green, and a red highlighter stroke over its white quadrant.
    edge_x = x + width // 2
    shot.key('KEY_1')
    shot.key('KEY_X')
    shot.drag((edge_x - 20, y + height // 8), (edge_x + 20, y + height // 4))
    shot.key('KEY_H')
    stroke_y = y + height * 3 // 4
    shot.drag((edge_x + width // 8, stroke_y),
              (edge_x + width * 3 // 8, stroke_y), steps=6)
    drawn = shot.state(
        lambda state: kinds(state) == ['pixelate', 'highlighter'])
    shot.key('ctrl', 'KEY_S')
    saved = shot.wait('saved')
    status = shot.exited()
    _, image = saved_image(saved)
    results.check(
        'screenshot: Space takes the whole output and Ctrl+S saves it',
        whole is not None and image is not None
        and (image.width, image.height) == checks.OUTPUT and status == 0,
        f'{saved}, status {status}')
    mixed = image.pixel(edge_x - 2, y + height * 3 // 16) if image else None
    marked = image.pixel(edge_x + width // 4, stroke_y) if image else None
    results.check(
        'screenshot: a pixelated box averages blocks across the red and '
        'green edge, and the highlighter tints white red',
        drawn is not None and mixed is not None
        and 60 <= mixed[0] <= 220 and 40 <= mixed[1] <= 200
        and marked is not None and marked[0] > 200
        and marked[0] - marked[1] > 60 and marked[1] > 80,
        f'block at the edge {mixed}, highlighted white {marked}')
  finally:
    if shot is not None:
      shot.stop()
    second.stop()
  files = set(os.listdir(directory))
  shot = Shot(shingle, binary, directory)
  try:
    shown = shot.wait('shown', timeout=20)
    shot.move((checks.OUTPUT[0] // 2, checks.OUTPUT[1] // 2))
    seen = []
    for key, mode in (('KEY_W', 'window'), ('KEY_S', 'screen'),
                      ('KEY_R', 'region'), ('KEY_S', 'screen')):
      shot.key(key)
      state = shot.state(lambda state, mode=mode: state['mode'] == mode)
      seen.append(state['mode'] if state else None)
    shot.click((checks.OUTPUT[0] // 2, checks.OUTPUT[1] // 2))
    screen = shot.state(lambda state: selected(state)
                        == (0, 0) + checks.OUTPUT)
    results.check(
        'screenshot: while choosing W, S and R switch the mode, and in '
        'screen mode a click takes the output',
        seen == ['window', 'screen', 'region', 'screen']
        and screen is not None, f'modes {seen}, chose '
        f'{selected(shot.last("state"))}')
    _press(shot, screen, 'Mode(Region)')
    back = shot.state(lambda state: state['phase'] == 'select'
                      and state['previous'] is not None)
    shot.key('esc')
    restored = shot.state(lambda state: state['phase'] == 'annotate'
                          and selected(state) == (0, 0) + checks.OUTPUT)
    shot.key('esc')
    status = shot.exited()
    results.check(
        'screenshot: Esc while choosing again returns to the region, and '
        'Esc then cancels with status 1 and saves nothing',
        shown is not None and back is not None and restored is not None
        and status == 1 and set(os.listdir(directory)) == files
        and shot.last('cancel'),
        f'back {back is not None}, restored {restored is not None}, status '
        f'{status}')
  finally:
    shot.stop()

def _warm_starts(results, shingle, binary, directory):
  """The time from start to the frozen screen over warm starts."""
  times = []
  for _ in range(STARTS):
    shot = Shot(shingle, binary, directory)
    try:
      shown = shot.wait('shown', timeout=20)
      if shown:
        times.append(shown['ms'])
      shot.key('esc')
      shot.exited()
    finally:
      shot.stop()
  median = statistics.median(times) if times else None
  print(f'INFO screenshot: first frame after {[round(t, 1) for t in times]} '
        f'ms', flush=True)
  results.check(
      f'screenshot: the frozen screen shows within {STARTUP_TARGET_MS:.0f} '
      'ms of start (median of warm starts)',
      median is not None and median <= STARTUP_TARGET_MS,
      f'median {median} ms')

def _scaled(results, binary, shot_binary, wl_probe, captures):
  """At scale 2: device pixels for the buffer and the saved region."""
  extra = {'output': {'mode': '2560x1440', 'scale': 2.0}}
  shingle = checks.Shingle(binary, 'screenshot-scale', config(**extra))
  directory = os.path.join(shingle.directory, 'shots')
  os.makedirs(directory)
  probe = None
  shot = None
  try:
    probe, geometry = pattern(shingle, wl_probe)
    shingle.call('stipc/move_cursor', {'x': 5, 'y': 5})
    shot = Shot(shingle, shot_binary, directory)
    shown = shot.wait('shown', timeout=20)
    shot.drag((100, 100), (399, 299))
    state = shot.state(lambda state: state['phase'] == 'annotate')
    rect = selected(state)
    shot.key('ctrl', 'KEY_S')
    saved = shot.wait('saved')
    _, image = saved_image(saved)
    size = (image.width, image.height) if image else None
    results.check(
        'screenshot: at scale 2 the buffer is the output\'s 2560x1440 '
        'device pixels and a drag of 300x200 logical pixels saves 600x400',
        shown is not None and shown['buffer'] == [2560, 1440]
        and shown['logical'] == [1280, 720] and rect is not None
        and abs(rect[2] - 600) <= 2 and abs(rect[3] - 400) <= 2
        and size == rect[2:],
        f'shown {shown}, chose {rect}, saved {size}, '
        f'window {geometry}')
  finally:
    if shot is not None:
      shot.stop()
    if probe is not None:
      probe.stop()
    shingle.stop()

def _two_outputs(results, binary, shot_binary, captures):
  """Both outputs show, and Space takes the one under the pointer."""
  import output_checks
  shingle = checks.Shingle(binary, 'screenshot-outputs',
                           output_checks.config(),
                           backend=('--backend', 'offscreen', '--outputs',
                                    '2'))
  directory = os.path.join(shingle.directory, 'shots')
  os.makedirs(directory)
  shot = None
  try:
    shingle.call('stipc/move_cursor', {'x': 1500, 'y': 300})
    shot = Shot(shingle, shot_binary, directory)
    both = xw.wait_for(
        lambda: len([event for event in shot.events()
                     if event.get('event') == 'shown']) == 2, timeout=20)
    shown = [event for event in shot.events() if event.get('event') == 'shown']
    shot.move((1500, 310))
    shot.key('space')
    state = shot.state(lambda state: state['phase'] == 'annotate')
    output = state['selection']['output'] if state else None
    shot.key('ctrl', 'KEY_S')
    saved = shot.wait('saved')
    _, image = saved_image(saved)
    size = (image.width, image.height) if image else None
    results.check(
        'screenshot: with two outputs both show frozen, and Space takes the '
        'one under the pointer',
        both and sorted(tuple(event['logical']) for event in shown)
        == [(1024, 768), (1280, 720)] and output == 'HEADLESS-2'
        and size == (1024, 768),
        f'shown {[(e["output"], e["logical"]) for e in shown]}, chose '
        f'{output}, saved {size}')
  finally:
    if shot is not None:
      shot.stop()
    shingle.stop()

def _under_wayfire(results, shot_binary, wl_probe, captures):
  """A region, a window and a copy under headless Wayfire."""
  try:
    wayfire = wayfire_reference.Wayfire('screenshot-wayfire', WAYFIRE_INI)
  except RuntimeError as error:
    print(f'INFO screenshot: no headless Wayfire to run under: {error}',
          flush=True)
    return
  directory = os.path.join(wayfire.directory, 'shots')
  os.makedirs(directory)
  probe = None
  try:
    probe, geometry = pattern(wayfire, wl_probe)
    wayfire.call('stipc/move_cursor', {'x': 5, 'y': 5})
    shot = Shot(wayfire, shot_binary, directory, ipc=wayfire.ipc_path)
    try:
      shown = shot.wait('shown', timeout=20)
      region = (200, 150, 320, 240)
      shot.drag(region[:2], (region[0] + region[2] - 1,
                             region[1] + region[3] - 1))
      state = shot.state(lambda state: state['phase'] == 'annotate')
      rect = selected(state)
      shot.key('ctrl', 'KEY_S')
      saved = shot.wait('saved')
      _, image = saved_image(saved)
      size = (image.width, image.height) if image else None
      results.check(
          'screenshot: under headless Wayfire a drag chooses the region and '
          'Ctrl+S saves it',
          shown is not None and rect == region and size == region[2:],
          f'shown {shown}, chose {rect}, saved {size}, '
          f'{checks.tail(shot.output())}')
    finally:
      shot.stop()
    shot = Shot(wayfire, shot_binary, directory, ipc=wayfire.ipc_path)
    try:
      shot.state(lambda state: state['windows'] >= 1, timeout=20)
      shot.key('KEY_W')
      shot.state(lambda state: state['mode'] == 'window')
      if geometry:
        shot.click((geometry['x'] + geometry['width'] // 2,
                    geometry['y'] + geometry['height'] // 2))
      state = shot.state(lambda state: state['phase'] == 'annotate')
      rect = selected(state)
      chosen = captures.settled(wayfire, lambda capture: True)
      save_png(captures, chosen, 'screenshot-wayfire')
      shot.key('ctrl', 'KEY_C')
      copied = shot.wait('copied')
      status = shot.exited()
      pasted = paste(wayfire)
      results.check(
          'screenshot: under headless Wayfire W and a click take the '
          'window\'s rectangle and Ctrl+C copies a PNG that outlives the '
          'surfaces',
          geometry is not None and rect == rect_of(geometry)
          and copied is not None and status == 0 and pasted
          and png_capture(pasted) is not None
          and (png_capture(pasted).width, png_capture(pasted).height)
          == rect[2:],
          f'chose {rect}, window {geometry}, status {status}, pasted '
          f'{len(pasted) if pasted else None} bytes')
    finally:
      shot.stop()
  finally:
    if probe is not None:
      probe.stop()
    wayfire.stop()

CHECKS = {'screenshot': screenshot_checks}
