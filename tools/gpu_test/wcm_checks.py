"""Real-client checks of shingle-wcm, run inside run.py's namespace.

docs/design/wcm.md, "Verification". The group `wcm`:

- Offscreen Shingle with a YAML config, auto reload on and a second
  output made over IPC. `shingle/config-status` names that file at
  generation 1, and `shingle/list-outputs` both outputs.
- `shingle-wcm --ipc --page monitors --screenshot` draws the Monitors
  page from Shingle's live outputs, both named in its trace.
- `shingle-wcm --trace --ipc` opens as a view titled "Shingle
  Settings" and edits the file Shingle says it reads. Driven by STIPC
  keys alone: Ctrl+F, "between tiles" and Enter jump to the inner gap's
  field, "12" and Enter write it; WCM's status line then says Shingle
  reloaded it, `wayfire/get-config-option` gives 12 and the generation
  moved. "-3" is refused in its field: the file, the option and the
  generation stay. Ctrl+Z writes the old gap back and Shingle reloads
  it.
- The recorder: a search for the close binding, Enter and Enter again
  start recording, which adds WCM's window to
  `shortcuts-inhibit/inhibit_by_default`; Super+F, Shingle's fullscreen
  binding, then reaches WCM instead of fullscreening it, becomes the
  close binding with a conflict noted, and the option is put back.
- A capture of the window is kept with `--captures`, and closing the
  view ends WCM with status 0.

`run.py --wcm PATH` (default target/debug/shingle-wcm) names the
binary, run on lavapipe. Signals go through `run.signal_checked`, via
checks.py's helpers.
"""

import json
import os
import subprocess
import time

import checks
import launcher_checks

xw = checks.xw
GROUPS = ('wcm',)
WCM_VARIABLE = 'SHINGLE_WCM_BINARY'
TITLE = 'Shingle Settings'
FILES = '/tmp/wcm-files'
INHIBIT = 'shortcuts-inhibit/inhibit_by_default'
# The evdev names of what the checks type.
KEYS = {' ': 'KEY_SPACE', '-': 'KEY_MINUS'}

def key_names(text):
  """The evdev key of each character of `text`: lower-case letters,
  digits, space and minus."""
  names = []
  for character in text:
    if character in KEYS:
      names.append(KEYS[character])
    elif character.isascii() and (character.islower()
                                  or character.isdigit()):
      names.append(f'KEY_{character.upper()}')
    else:
      raise ValueError(f'cannot type {character!r}')
  return names

def trace_events(text):
  """The JSON objects of WCM's `--trace` output."""
  return launcher_checks.trace_events(text)

def events_named(events, name):
  """The events of kind `name`."""
  return [event for event in events if event.get('event') == name]

def statuses(events):
  """The status lines WCM showed, in order."""
  return [event.get('text', '') for event in events_named(events, 'status')]

def inner_gap(text):
  """`tiling.gaps.inner` of a YAML file's text, or None."""
  in_tiling = in_gaps = False
  for line in text.splitlines():
    stripped = line.strip()
    indent = len(line) - len(line.lstrip())
    if indent == 0:
      in_tiling = stripped == 'tiling:'
      in_gaps = False
    elif in_tiling and indent == 2:
      in_gaps = stripped == 'gaps:'
    elif in_gaps and stripped.startswith('inner:'):
      return int(stripped.split(':', 1)[1])
  return None

def view_titled(shingle, title):
  """The one mapped view titled `title`, or None."""
  views = [view for view in shingle.views()
           if view.get('title') == title and view.get('mapped', True)]
  return views[0] if len(views) == 1 else None

class Wcm:
  """shingle-wcm as a client of `shingle`, driven by STIPC keys."""

  def __init__(self, shingle, binary):
    self.shingle = shingle
    self.client = checks.Client(
        shingle, [binary, '--trace', '--ipc', shingle.ipc_path], 'wcm',
        {'VK_ICD_FILENAMES': checks.LAVAPIPE})

  def events(self):
    """Its trace so far."""
    return trace_events(self.client.output())

  def key(self, name, pressed=None):
    """Presses and releases `name`, or only presses or releases it."""
    for state in ((True, False) if pressed is None else (pressed,)):
      reply = self.shingle.call('stipc/feed_key',
                                {'key': name, 'state': state})
      if reply.get('result') != 'ok':
        raise RuntimeError(f'stipc/feed_key: {json.dumps(reply)}')
    time.sleep(0.03)

  def chord(self, modifiers, name):
    """`name` with `modifiers` held."""
    for modifier in modifiers:
      self.key(modifier, True)
    self.key(name)
    for modifier in reversed(modifiers):
      self.key(modifier, False)

  def type(self, text):
    """Types `text`."""
    for name in key_names(text):
      self.key(name)

  def wait(self, predicate, timeout=15.0):
    """The first event that `predicate` holds for, waiting for it."""
    return xw.wait_for(
        lambda: next((event for event in self.events()
                      if predicate(event)), None), timeout=timeout)

  def wait_new(self, count, predicate, timeout=15.0):
    """The first event after the first `count` that `predicate` holds
    for, waiting for it."""
    return xw.wait_for(
        lambda: next((event for event in self.events()[count:]
                      if predicate(event)), None), timeout=timeout)

def read(path):
  """A file's text, or ''."""
  try:
    with open(path) as file:
      return file.read()
  except OSError:
    return ''

def wcm_checks(results, binary, wl_probe, captures):
  """The group `wcm`; see the module documentation."""
  del wl_probe
  wcm = os.environ.get(WCM_VARIABLE) or os.path.abspath(
      'target/debug/shingle-wcm')
  if not os.access(wcm, os.X_OK):
    results.check('wcm: the shingle-wcm binary exists', False, wcm)
    return
  os.makedirs(FILES, exist_ok=True)
  config = dict(checks.BASE_CONFIG)
  config['behavior'] = {'auto_reload': True, 'config_reload_delay': 20}
  shingle = checks.Shingle(binary, 'wcm', config)
  client = None
  try:
    path = os.path.join(shingle.directory, 'shingle.yaml')
    status = shingle.call('shingle/config-status')
    results.check(
        'wcm: shingle/config-status names the config at generation 1',
        status.get('path') == path and status.get('generation') == 1
        and status.get('loaded') is True, json.dumps(status))
    shingle.call('wayfire/create-headless-output',
                 {'width': 1024, 'height': 768})
    outputs = shingle.call('shingle/list-outputs').get('outputs', [])
    results.check(
        'wcm: shingle/list-outputs lists both outputs with scale and mode',
        len(outputs) == 2 and all('scale' in output and 'current-mode'
                                  in output for output in outputs),
        json.dumps(outputs))
    _screenshot(results, shingle, wcm, captures, outputs)
    client = Wcm(shingle, wcm)
    view = xw.wait_for(lambda: view_titled(shingle, TITLE), timeout=30)
    results.check(f'wcm: it opens as a view titled "{TITLE}"',
                  view is not None, checks.tail(client.client.output()))
    if view is None:
      return
    ready = client.wait(lambda event: event.get('event') == 'status')
    results.check('wcm: it edits the file Shingle reads',
                  ready is not None and path in ready.get('text', ''),
                  json.dumps(ready))
    _live_apply(results, shingle, client, path)
    _recorder(results, shingle, client, path)
    shot = captures.settled(shingle, lambda shot: True, stable=True)
    launcher_checks.save_png(captures, shot, 'wcm-window')
    shingle.call('window-rules/close-view', {'id': view['id']})
    exit_status = client.client.exited(10)
    results.check('wcm: closing the view ends it with status 0',
                  exit_status == 0, f'status {exit_status}')
    if exit_status is not None:
      client = None
  finally:
    if client is not None:
      client.client.stop()
    stopped = shingle.stop()
  results.check('wcm: SIGTERM ends Shingle with status 0', stopped == 0,
                f'status {stopped}')

def _screenshot(results, shingle, wcm, captures, outputs):
  """The Monitors page drawn headlessly from the live outputs."""
  path = os.path.join(FILES, 'monitors.png')
  environment = shingle.client_environment(
      {'VK_ICD_FILENAMES': checks.LAVAPIPE})
  try:
    done = subprocess.run(
        [wcm, '--trace', '--ipc', shingle.ipc_path, '--config',
         os.path.join(shingle.directory, 'shingle.yaml'), '--page',
         'monitors', '--screenshot', path],
        env=environment, capture_output=True, text=True, timeout=120,
        stdin=subprocess.DEVNULL)
  except subprocess.TimeoutExpired:
    results.check('wcm: --screenshot of the Monitors page ends', False,
                  'timed out')
    return
  found = events_named(trace_events(done.stdout), 'outputs')
  names = sorted(output['name'] for output in outputs)
  results.check(
      'wcm: the Monitors page reads both outputs from Shingle',
      done.returncode == 0 and os.path.exists(path) and any(
          event.get('source') == 'shingle'
          and sorted(event.get('names', [])) == names for event in found),
      f'status {done.returncode}, {json.dumps(found)}, '
      f'{checks.tail(done.stderr)}')
  if captures.directory and os.path.exists(path):
    os.makedirs(captures.directory, exist_ok=True)
    with open(path, 'rb') as source, open(
        os.path.join(captures.directory, 'wcm-monitors.png'), 'wb') as copy:
      copy.write(source.read())

def _set_inner_gap(client, text):
  """Ctrl+F, the inner gap's search, Enter, `text` and Enter."""
  client.chord(['KEY_LEFTCTRL'], 'KEY_F')
  client.type('between tiles')
  client.key('KEY_ENTER')
  client.type(text)
  client.key('KEY_ENTER')

def _live_apply(results, shingle, client, path):
  """A typed value is written, validated and reloaded; undo too."""
  before = shingle.call('shingle/config-status').get('generation', 0)
  count = len(client.events())
  _set_inner_gap(client, '12')
  focused = client.wait_new(count, lambda event: event.get('event') ==
                            'focus')
  results.check(
      'wcm: Ctrl+F, "between tiles" and Enter focus the inner gap',
      focused is not None and focused.get('field') == 'tiling.gaps.inner',
      json.dumps(client.events()[count:])[-600:])
  reloaded = client.wait_new(
      count, lambda event: event.get('event') == 'status'
      and 'Shingle reloaded it' in event.get('text', ''))
  option = shingle.call('wayfire/get-config-option',
                        {'option': 'simple-tile/inner_gap_size'})
  status = shingle.call('shingle/config-status')
  results.check(
      'wcm: 12 is written at once and Shingle reloads it',
      reloaded is not None and inner_gap(read(path)) == 12
      and option.get('value') == '12'
      and status.get('generation', 0) > before
      and status.get('loaded') is True,
      json.dumps({'statuses': statuses(client.events()[count:]),
                  'option': option, 'status': status,
                  'file': inner_gap(read(path))}))
  generation = status.get('generation', 0)
  count = len(client.events())
  _set_inner_gap(client, '-3')
  refused = client.wait_new(count, lambda event: event.get('event') ==
                            'invalid')
  time.sleep(1.5)
  option = shingle.call('wayfire/get-config-option',
                        {'option': 'simple-tile/inner_gap_size'})
  status = shingle.call('shingle/config-status')
  results.check(
      'wcm: -3 is refused in its field and never written',
      refused is not None and refused.get('key') == 'tiling.gaps.inner'
      and inner_gap(read(path)) == 12 and option.get('value') == '12'
      and status.get('generation') == generation
      and not events_named(client.events()[count:], 'saved'),
      json.dumps({'refused': refused, 'status': status}))
  count = len(client.events())
  client.key('KEY_ESC')
  client.chord(['KEY_LEFTCTRL'], 'KEY_Z')
  reloaded = client.wait_new(
      count, lambda event: event.get('event') == 'status'
      and 'Shingle reloaded it' in event.get('text', ''))
  option = shingle.call('wayfire/get-config-option',
                        {'option': 'simple-tile/inner_gap_size'})
  results.check(
      'wcm: Ctrl+Z writes the old gap back and Shingle reloads it',
      reloaded is not None and inner_gap(read(path)) != 12
      and option.get('value') != '12',
      json.dumps({'statuses': statuses(client.events()[count:]),
                  'option': option}))

def _recorder(results, shingle, client, path):
  """Super+F reaches the recorder while it records."""
  original = shingle.call('wayfire/get-config-option',
                          {'option': INHIBIT}).get('value')
  count = len(client.events())
  client.chord(['KEY_LEFTCTRL'], 'KEY_F')
  client.type('close the window super')
  client.key('KEY_ENTER')
  client.wait_new(count, lambda event: event.get('event') == 'page'
                  and event.get('page') == 'keys')
  client.key('KEY_ENTER')
  recording = client.wait_new(count, lambda event: event.get('event') ==
                              'recording')
  during = shingle.call('wayfire/get-config-option',
                        {'option': INHIBIT}).get('value', '')
  results.check(
      'wcm: Enter on the close binding records, and Shingle passes WCM '
      'every chord meanwhile',
      recording is not None and recording.get('id') == 'keybindings.close'
      and f'title is "{TITLE}"' in during,
      json.dumps({'recording': recording, 'during': during}))
  client.chord(['KEY_LEFTMETA'], 'KEY_F')
  recorded = client.wait_new(count, lambda event: event.get('event') ==
                             'recorded')
  noted = client.wait_new(
      count, lambda event: event.get('event') == 'status'
      and 'also bound to' in event.get('text', ''), timeout=5)
  view = view_titled(shingle, TITLE) or {}
  after = shingle.call('wayfire/get-config-option',
                       {'option': INHIBIT}).get('value')
  text = read(path)
  results.check(
      'wcm: Super+F becomes the close binding with its conflict noted; '
      'the window is not fullscreened and the option is put back',
      recorded is not None and 'close: super+f' in text
      and noted is not None and not view.get('fullscreen', False)
      and after == original,
      json.dumps({'recorded': recorded, 'noted': noted,
                  'fullscreen': view.get('fullscreen'), 'after': after,
                  'original': original}))
  client.chord(['KEY_LEFTCTRL'], 'KEY_Z')

CHECKS = {'wcm': wcm_checks}
