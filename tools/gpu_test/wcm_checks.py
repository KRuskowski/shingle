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
- The rule editor (docs/design/wcm.md, "Window rules"): with a
  `wl_probe wcmprobe` open, a search for the Window rules page, Tab to
  the probe's "Add a rule" and Enter add a rule for it, turned off; Tab
  to the action's list, "Keep above others", Tab to the rule's switch
  and Space turn it on. The file holds the rule, WCM names the probe as
  matched, Shingle reloads it, and a second `wl_probe wcmprobe` opens
  always on top while the first stays as it was.
- The plugin switches: a search for "simple tile" and Enter put the
  keyboard on its switch; Enter asks first, Esc keeps it on, Enter and
  Enter turn it off. The plugins list in the file loses simple-tile,
  Shingle reloads it and a new probe floats; Enter turns it on again
  without asking, and the next probe tiles.
- A curve preview: the tile animation set to 1500 ms by its field, Tab
  to its curve and Enter start the square; a capture while it moves
  differs from one after it, and is kept as `wcm-curve-preview.png`.
- A capture of the window is kept with `--captures`, and closing the
  view ends WCM with status 0.
- `--screenshots` with `--ipc` draws every page from the live Shingle,
  kept as `wcm-page-NAME.png`.
- Without IPC, WCM's window reads the outputs over wlr-output-management
  (trace source `wayland`), both of them by name.
- Scale (Decision 35): `--screenshot --scale` at 1, 1.5 and 2 draws
  every sidebar icon beside its label (tools/gpu_test/wcm_scale.py),
  kept as `wcm-scale-S.png`. Then a second offscreen Shingle with a
  1920x1080 output at scale 1.5 (2880x1620 pixels) runs WCM's window: it sees scale 1.5 and
  a capture has its icons beside their labels (`wcm-window-1.5.png`);
  `output/scale` set to 2 over IPC makes WCM rasterize and place them
  for 2, and the next capture lines up too (`wcm-window-2.png`).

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
import wcm_scale

xw = checks.xw
GROUPS = ('wcm',)
WCM_VARIABLE = 'SHINGLE_WCM_BINARY'
TITLE = 'Shingle Settings'
FILES = '/tmp/wcm-files'
INHIBIT = 'shortcuts-inhibit/inhibit_by_default'
# The evdev names of what the checks type.
KEYS = {' ': 'KEY_SPACE', '-': 'KEY_MINUS'}
PROBE_ID = 'wcmprobe'
# WCM's pages, as --screenshots names their files.
PAGES = ('general', 'monitors', 'tiling', 'workspaces', 'focus', 'expo',
         'effects', 'keys', 'commands', 'rules', 'plugins', 'input', 'idle',
         'lock', 'launcher', 'screenshot', 'power', 'clock', 'log')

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

  def tab_to(self, target, backward=False, limit=300):
    """Presses Tab, or Shift+Tab, until the keyboard is on `target`, as
    the trace's `nav` events say; whether it got there."""
    for _ in range(limit):
      count = len(self.events())
      if backward:
        self.chord(['KEY_LEFTSHIFT'], 'KEY_TAB')
      else:
        self.key('KEY_TAB')
      moved = self.wait_new(count, lambda event: event.get('event') ==
                            'nav', timeout=5)
      if moved is None:
        return False
      if moved.get('target') == target:
        return True
    return False

  def search(self, text):
    """Ctrl+F, `text` and Enter, after Esc lets go of any field."""
    self.key('KEY_ESC')
    self.chord(['KEY_LEFTCTRL'], 'KEY_F')
    self.type(text)
    self.key('KEY_ENTER')
    # The page is laid out before the next key.
    time.sleep(0.4)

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
  probes = []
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
    _rules(results, shingle, client, path, wl_probe, probes)
    _plugins(results, shingle, client, path, wl_probe, probes)
    _curve(results, shingle, client, captures)
    shot = captures.settled(shingle, lambda shot: True, stable=True)
    launcher_checks.save_png(captures, shot, 'wcm-window')
    shingle.call('window-rules/close-view', {'id': view['id']})
    exit_status = client.client.exited(10)
    results.check('wcm: closing the view ends it with status 0',
                  exit_status == 0, f'status {exit_status}')
    if exit_status is not None:
      client = None
    _pages(results, shingle, wcm, captures)
    _wayland_outputs(results, shingle, wcm, outputs)
    _scaled_screenshots(results, wcm, captures)
  finally:
    if client is not None:
      client.client.stop()
    for probe in probes:
      probe.stop()
    stopped = shingle.stop()
  results.check('wcm: SIGTERM ends Shingle with status 0', stopped == 0,
                f'status {stopped}')
  _scaled_window(results, binary, wcm, captures)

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

def focus_wcm(shingle):
  """Gives WCM's view the keyboard back after a probe took it."""
  view = view_titled(shingle, TITLE)
  if view is not None:
    shingle.call('window-rules/focus-view', {'id': view['id']})
    time.sleep(0.3)

def reloaded_after(client, count):
  """The first status after the first `count` events saying Shingle
  reloaded the file, waiting for it."""
  return client.wait_new(
      count, lambda event: event.get('event') == 'status'
      and 'Shingle reloaded it' in event.get('text', ''))

def _rules(results, shingle, client, path, wl_probe, probes):
  """A rule made in the editor for an open probe, applied by Shingle."""
  probes.append(checks.Client(shingle, [wl_probe, PROBE_ID], 'probe-a'))
  first = xw.wait_for(lambda: shingle.view(PROBE_ID), timeout=20)
  if first is None:
    results.check('wcm: the rule editor\'s probe opens', False,
                  checks.tail(probes[-1].output()))
    return
  focus_wcm(shingle)
  count = len(client.events())
  client.search('window rules')
  seen = client.wait_new(
      count, lambda event: event.get('event') == 'views' and any(
          PROBE_ID in name for name in event.get('names', [])))
  added = False
  if client.tab_to(f'rule-from:{first["id"]}', backward=True):
    client.key('KEY_ENTER')
    added = client.wait_new(count, lambda event: event.get('event') ==
                            'rule-added') is not None
  time.sleep(0.4)
  text = read(path)
  results.check(
      'wcm: the Window rules page lists the probe and "Add a rule" adds '
      'a rule for it, turned off',
      seen is not None and added and PROBE_ID in text
      and '- rule: on created' in text,
      json.dumps({'seen': seen, 'added': added, 'file': text[-400:]}))
  count = len(client.events())
  chosen = False
  if client.tab_to('select:rule:0.action', backward=True):
    client.key('KEY_ENTER')
    time.sleep(0.3)
    if client.tab_to('rule-action:0=on-top'):
      client.key('KEY_ENTER')
      chosen = True
  time.sleep(0.4)
  toggled = False
  if client.tab_to('rule-toggle:0', backward=True):
    client.key('KEY_SPACE')
    toggled = True
  rule = client.wait_new(count, lambda event: event.get('event') == 'rule'
                         and event.get('enabled') is True)
  # The reload of the write that turned it on, not of an earlier one.
  events = client.events()
  after = next((index + 1 for index in range(count, len(events))
                if events[index] == rule), len(events))
  reloaded = reloaded_after(client, after)
  text = read(path)
  results.check(
      'wcm: the action and the switch are set by keys; the file holds '
      'the rule on, WCM names the probe as matched and Shingle reloads it',
      chosen and toggled and rule is not None
      and 'set always_on_top' in rule.get('text', '')
      and any(PROBE_ID in name for name in rule.get('matches', []))
      and reloaded is not None and '- rule: ' not in text
      and 'set always_on_top' in text,
      json.dumps({'chosen': chosen, 'toggled': toggled, 'rule': rule,
                  'statuses': statuses(client.events()[count:])}))
  probes.append(checks.Client(shingle, [wl_probe, PROBE_ID], 'probe-b'))
  second = xw.wait_for(
      lambda: next((view for view in shingle.views()
                    if view.get('app-id') == PROBE_ID
                    and view.get('id') != first['id']
                    and view.get('mapped', True)), None), timeout=20)
  again = next((view for view in shingle.views()
                if view.get('id') == first['id']), {})
  focus_wcm(shingle)
  results.check(
      'wcm: Shingle applies the rule: a second probe opens always on '
      'top, the first stays as it was',
      second is not None and second.get('always-on-top') is True
      and again.get('always-on-top') is False,
      json.dumps({'second': second, 'first': again}))

def plugin_list(text):
  """The names of the `plugins` list of a YAML file's text, or None."""
  names = None
  for line in text.splitlines():
    if line.startswith('plugins:'):
      names = []
      continue
    if names is not None:
      if line.startswith('- '):
        names.append(line[2:].strip())
      elif line and not line.startswith(' '):
        break
  return names

def _tiled(shingle, app_id, wl_probe, probes):
  """Opens `wl_probe app_id`; its view's tiled edges, or None."""
  probes.append(checks.Client(shingle, [wl_probe, app_id], app_id))
  view = xw.wait_for(lambda: shingle.view(app_id), timeout=20)
  focus_wcm(shingle)
  return None if view is None else view.get('tiled-edges')

def _plugins(results, shingle, client, path, wl_probe, probes):
  """simple-tile off, with the question first, and on again."""
  count = len(client.events())
  client.search('simple tile')
  # The jump puts the keyboard on the plugin's switch.
  landed = client.wait_new(count, lambda event: event.get('event') == 'page'
                           and event.get('page') == 'plugins')
  client.key('KEY_ENTER')
  asked = client.wait_new(count, lambda event: event.get('event') ==
                          'confirm')
  client.key('KEY_ESC')
  time.sleep(0.5)
  kept = plugin_list(read(path))
  results.check(
      'wcm: turning off simple-tile asks first, and Esc keeps it on',
      asked is not None and (kept is None or 'simple-tile' in kept),
      json.dumps({'landed': landed, 'asked': asked, 'plugins': kept}))
  count = len(client.events())
  client.key('KEY_ENTER')
  client.wait_new(count, lambda event: event.get('event') == 'confirm')
  client.key('KEY_ENTER')
  off = client.wait_new(count, lambda event: event.get('event') == 'plugin'
                        and event.get('on') is False)
  reloaded = reloaded_after(client, count)
  listed = plugin_list(read(path)) or []
  edges = _tiled(shingle, 'wcmfloat', wl_probe, probes)
  results.check(
      'wcm: Enter and Enter turn simple-tile off: the plugins list loses '
      'it, Shingle reloads it and a new window floats',
      off is not None and reloaded is not None and listed
      and 'simple-tile' not in listed and 'expo' in listed and edges == 0,
      json.dumps({'off': off, 'plugins': listed, 'edges': edges,
                  'statuses': statuses(client.events()[count:])}))
  count = len(client.events())
  client.key('KEY_ENTER')
  on = client.wait_new(count, lambda event: event.get('event') == 'plugin'
                       and event.get('on') is True)
  reloaded = reloaded_after(client, count)
  listed = plugin_list(read(path)) or []
  edges = _tiled(shingle, 'wcmtile', wl_probe, probes)
  results.check(
      'wcm: Enter turns simple-tile on again without asking; Shingle '
      'loads it on the reload and a new window tiles',
      on is not None and reloaded is not None and 'simple-tile' in listed
      and not events_named(client.events()[count:], 'confirm')
      and edges not in (None, 0),
      json.dumps({'on': on, 'plugins': listed, 'edges': edges}))
  # The two probes would cover WCM in the captures that follow.
  for _ in range(2):
    if probes:
      probes.pop().stop()
  focus_wcm(shingle)

def _curve(results, shingle, client, captures):
  """The tile animation's square, captured as it moves."""
  count = len(client.events())
  client.search('tile animation')
  client.type('1500')
  client.key('KEY_ENTER')
  reloaded_after(client, count)
  count = len(client.events())
  started = None
  if client.tab_to('preview:tiling.animation_duration'):
    client.key('KEY_ENTER')
    started = client.wait_new(count, lambda event: event.get('event') ==
                              'preview', timeout=5)
  time.sleep(0.5)
  moving = captures.take(shingle)
  time.sleep(2.5)
  still = captures.take(shingle)
  results.check(
      'wcm: Enter on the tile animation\'s curve moves its square for '
      '1500 ms: a capture while it moves differs from one after',
      started is not None and started.get('ms') == 1500
      and moving is not None and still is not None
      and moving.pixels != still.pixels,
      json.dumps({'preview': started}))
  launcher_checks.save_png(captures, moving, 'wcm-curve-preview')

def _pages(results, shingle, wcm, captures):
  """Every page drawn headlessly from the live Shingle."""
  directory = os.path.join(FILES, 'pages')
  environment = shingle.client_environment(
      {'VK_ICD_FILENAMES': checks.LAVAPIPE})
  try:
    done = subprocess.run(
        [wcm, '--ipc', shingle.ipc_path, '--config',
         os.path.join(shingle.directory, 'shingle.yaml'), '--screenshots',
         directory],
        env=environment, capture_output=True, text=True, timeout=300,
        stdin=subprocess.DEVNULL)
  except subprocess.TimeoutExpired:
    results.check('wcm: --screenshots of every page ends', False,
                  'timed out')
    return
  drawn = [page for page in PAGES
           if os.path.exists(os.path.join(directory, f'{page}.png'))]
  results.check(
      f'wcm: --screenshots --ipc draws all {len(PAGES)} pages',
      done.returncode == 0 and len(drawn) == len(PAGES),
      f'status {done.returncode}, {len(drawn)} drawn, '
      f'{checks.tail(done.stderr)}')
  if captures.directory:
    os.makedirs(captures.directory, exist_ok=True)
    for page in drawn:
      with open(os.path.join(directory, f'{page}.png'), 'rb') as source:
        name = os.path.join(captures.directory, f'wcm-page-{page}.png')
        with open(name, 'wb') as copy:
          copy.write(source.read())

def _wayland_outputs(results, shingle, wcm, outputs):
  """WCM without IPC reads the outputs over wlr-output-management."""
  client = checks.Client(
      shingle, [wcm, '--trace', '--page', 'monitors', '--config',
                os.path.join(shingle.directory, 'shingle.yaml')],
      'wcm-wayland', {'VK_ICD_FILENAMES': checks.LAVAPIPE})
  try:
    found = xw.wait_for(
        lambda: next((event for event in trace_events(client.output())
                      if event.get('event') == 'outputs'
                      and event.get('source') == 'wayland'), None),
        timeout=30)
    names = sorted(output['name'] for output in outputs)
    results.check(
        'wcm: without IPC the Monitors page reads both outputs over '
        'wlr-output-management',
        found is not None and sorted(found.get('names', [])) == names,
        json.dumps({'found': found, 'names': names,
                    'tail': checks.tail(client.output())}))
    view = xw.wait_for(lambda: view_titled(shingle, TITLE), timeout=20)
    if view is not None:
      shingle.call('window-rules/close-view', {'id': view['id']})
      client.exited(10)
  finally:
    client.stop()

def _scaled_screenshots(results, wcm, captures):
  """Icons beside their labels in headless screenshots at 1, 1.5 and 2."""
  environment = {key: value for key, value in os.environ.items()
                 if key not in checks.run.STRIPPED_VARIABLES}
  environment['VK_ICD_FILENAMES'] = checks.LAVAPIPE
  for scale in (1, 1.5, 2):
    path = os.path.join(FILES, f'scale-{scale}.png')
    try:
      done = subprocess.run(
          [wcm, '--page', 'effects', '--size', '1000x700', '--scale',
           str(scale), '--screenshot', path],
          env=environment, capture_output=True, text=True, timeout=120,
          stdin=subprocess.DEVNULL)
    except subprocess.TimeoutExpired:
      results.check(f'wcm: --screenshot --scale {scale} ends', False,
                    'timed out')
      continue
    ok, evidence = False, {'status': done.returncode}
    if done.returncode == 0 and os.path.exists(path):
      with open(path, 'rb') as file:
        image = wcm_scale.read_png(file.read())
      ok, evidence = wcm_scale.aligned(image, 0, 0, image.height, scale, 20)
      evidence['size'] = [image.width, image.height]
      ok = ok and image.width == round(1000 * scale)
      if captures.directory:
        os.makedirs(captures.directory, exist_ok=True)
        with open(os.path.join(captures.directory,
                               f'wcm-scale-{scale}.png'), 'wb') as copy:
          with open(path, 'rb') as source:
            copy.write(source.read())
    results.check(
        f'wcm: --screenshot --scale {scale} draws all 20 sidebar icons '
        'beside their labels',
        ok, json.dumps(evidence))

def _window_aligned(shingle, captures, scale, name):
  """Whether a capture of WCM's view at `scale` has its icons beside
  their labels, waiting for it; and the evidence."""
  found = [False, {}]

  def check(shot):
    view = view_titled(shingle, TITLE)
    if shot is None or view is None:
      return False
    geometry = view['geometry']
    found[:] = wcm_scale.aligned(
        shot, geometry['x'] * scale, int(geometry['y'] * scale),
        int((geometry['y'] + geometry['height']) * scale), scale, 19)
    return found[0]

  shot = captures.settled(shingle, check, timeout=30)
  launcher_checks.save_png(captures, shot, name)
  return found[0], found[1]

def _scaled_window(results, binary, wcm, captures):
  """WCM's window on an output at scale 1.5, then 2."""
  config = dict(checks.BASE_CONFIG)
  config['output'] = {'width': 1920, 'height': 1080, 'scale': 1.5}
  shingle = checks.Shingle(binary, 'wcm-scale', config)
  client = None
  try:
    client = Wcm(shingle, wcm)
    view = xw.wait_for(lambda: view_titled(shingle, TITLE), timeout=30)
    scaled = client.wait(lambda event: event.get('event') == 'scale'
                         and event.get('scale') == 1.5, timeout=20)
    ok, evidence = (False, {}) if view is None else _window_aligned(
        shingle, captures, 1.5, 'wcm-window-1.5')
    results.check(
        'wcm: on an output at scale 1.5 the window draws at 1.5 with every '
        'sidebar icon beside its label',
        view is not None and scaled is not None and ok,
        json.dumps({'scale': scaled, 'evidence': evidence,
                    'tail': checks.tail(client.client.output())}))
    count = len(client.events())
    shingle.call('wayfire/set-config-options', {'output/scale': '2'})
    rescaled = client.wait_new(count, lambda event: event.get('event') ==
                               'scale' and event.get('scale') == 2,
                               timeout=20)
    ok, evidence = _window_aligned(shingle, captures, 2, 'wcm-window-2')
    results.check(
        'wcm: the output\'s scale changed to 2 makes WCM draw its icons '
        'again for 2, beside their labels',
        rescaled is not None and ok,
        json.dumps({'scale': rescaled, 'evidence': evidence}))
    if view is not None:
      shingle.call('window-rules/close-view', {'id': view['id']})
      if client.client.exited(10) is not None:
        client = None
  finally:
    if client is not None:
      client.client.stop()
    shingle.stop()

CHECKS = {'wcm': wcm_checks}
