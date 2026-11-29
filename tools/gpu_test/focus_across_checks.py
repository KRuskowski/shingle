"""The real-client checks of directional focus across outputs and the
focus highlight, run inside run.py's namespace.

docs/design/wayfire-gaps.md, focus across outputs as built and the pop
as built. Offscreen Shingle reads a synthetic wayfire.ini with
simple-tile's focus keys (super+H/J/K/L) and move keys
(super+shift+H/J/K/L), a black background, a 3 s highlight so that a
capture can catch it, and three outputs:

    HEADLESS-1 1280x720 at 0,0      HEADLESS-2 1024x768 at 1280,0
    HEADLESS-3 1280x720 at scale 2, 640x360 logical, at 320,720

`wl_probe --pattern` clients tile as `left-a` and `left-b` side by side
on HEADLESS-1, `right` on HEADLESS-2 and `below` on HEADLESS-3. Input
comes through `stipc/feed_key`; focus is read with
`window-rules/get-focused-view` and `get-focused-output`:

- `focus-across`: super+L from `left-a` stays on HEADLESS-1 for
  `left-b`, as in Wayfire; super+L again crosses to `right` and makes
  HEADLESS-2 the focused output; super+L there does nothing at the
  layout's edge; super+H comes back to `left-b`; super+J goes down to
  `below` on the scaled output and super+K back up to HEADLESS-1.
  The default `pop` style: at rest `grim -o` shows no mark; a capture
  during the pop after super+L shows `right` wider than its tile,
  taller at its right edge than its left (tilted, entered from the
  left) and a grey glow outside its edge; a capture after it is the
  same, pixel for pixel, as the one at rest. Frames are counted from
  `SHINGLE_TRACE_TURNS=0`'s render turns: many during the pop and none
  at rest. super+shift+L at the edge of HEADLESS-1 moves `left-b` onto
  HEADLESS-2, focused there.
- The `outline` style with `rest_alpha` 0.25, around a
  `wl_probe --pattern --shadow 30` window with a client-side shadow
  margin: the outline lies on the window geometry IPC reports, not on
  the shadow's edge 30 pixels out, and is four pixels wide on the scale
  2 output.
- With `focus_across_outputs = false` and `focus_highlight = false` in
  `[simple-tile]`, super+L at the edge stays on HEADLESS-1 and nothing
  is drawn.

Signals go through `run.signal_checked`, via the Shingle and Client
helpers of checks.py, to children of this process inside the PID
namespace.
"""

import json
import os
import re
import time

import checks

xw = checks.xw
GROUPS = ('focus-across',)
OUTPUTS = """[output:HEADLESS-1]
mode = 1280x720@60
position = 0,0

[output:HEADLESS-2]
mode = 1024x768@60
position = 1280,0

[output:HEADLESS-3]
mode = 1280x720@60
position = 320,720
scale = 2
"""
SCALES = {'HEADLESS-1': 1, 'HEADLESS-2': 1, 'HEADLESS-3': 2}
INI = """[core]
plugins = simple-tile
xwayland = false
vwidth = 1
vheight = 1
background_color = \\#000000FF

[workarounds]
auto_reload_config = false

[autostart]
autostart_wf_shell = false

[simple-tile]
animation_duration = 0
inner_gap_size = 10
outer_horiz_gap_size = 20
outer_vert_gap_size = 20
key_move_left = <super> <shift> KEY_H
key_move_right = <super> <shift> KEY_L
key_move_above = <super> <shift> KEY_K
key_move_below = <super> <shift> KEY_J
focus_highlight_duration = {pulse}
focus_highlight_pulse_duration = {pulse}
{extra}
""" + OUTPUTS
PULSE_MS = 3000
# The client-side shadow margin of the outline instance's probe.
SHADOW = 30
# The outline at rest is 25 % white over the red quadrant: its green
# and blue channels are sRGB(0.25), about 137; the pulse starts at 70 %,
# about 218. The red quadrant itself has none.
REST_RANGE = (110, 165)
PULSE_MIN = 190
PLAIN_MAX = 20
# Render turns asked for while a 3 s pulse fades, in the 2 s counted:
# well over one a refresh would be 120; at least this many.
PULSE_FRAMES_MIN = 60
DIRECTIONS = {'left': 'KEY_H', 'right': 'KEY_L', 'up': 'KEY_K',
              'down': 'KEY_J'}
TURN = re.compile(r'^shingle: turn render \S+ ms at (\d+\.\d+)')

def ini(across=True, highlight=True, pulse_ms=PULSE_MS, outline=False):
  """The wayfire.ini, with the Shingle extras on or off, and the
  `outline` style faint at rest instead of the pop, with outer gaps
  wider than the shadow probe's margin."""
  extra = []
  if not across:
    extra.append('focus_across_outputs = false')
  if not highlight:
    extra.append('focus_highlight = false')
  text = INI
  if outline:
    extra += ['focus_highlight_style = outline',
              'focus_highlight_rest_alpha = 0.25']
    text = text.replace('_gap_size = 20', f'_gap_size = {2 * SHADOW}')
  return text.replace('{pulse}', str(pulse_ms)).replace(
      '{extra}', '\n'.join(extra))

def render_turns(log, start, end):
  """How many render turns of a `SHINGLE_TRACE_TURNS=0` log began
  between the monotonic times `start` and `end`."""
  count = 0
  for line in log.splitlines():
    match = TURN.match(line)
    if match and start <= float(match.group(1)) < end:
      count += 1
  return count

def outline_rows(geometry, scale):
  """(edge, inside): the pixel just inside the top edge of `geometry`
  (logical, relative to its output) at its red quadrant, and one ten
  logical pixels further in, in the output's own pixels."""
  x = (geometry['x'] + geometry['width'] // 4) * scale
  y = geometry['y'] * scale
  return (x, y), (x, y + 10 * scale)

def outline_level(shot, geometry, scale):
  """The green channel of the outline's pixel and of the red quadrant
  inside it, or None without a capture."""
  if shot is None:
    return None
  (x, y), (inner_x, inner_y) = outline_rows(geometry, scale)
  return shot.pixel(x, y)[1], shot.pixel(inner_x, inner_y)[1]

def at_rest(level):
  """Whether `level` shows the faint outline over plain red."""
  return (level is not None and REST_RANGE[0] <= level[0] <= REST_RANGE[1]
          and level[1] <= PLAIN_MAX)

def plain(level):
  """Whether `level` shows no outline."""
  return level is not None and level[0] <= PLAIN_MAX and level[1] <= PLAIN_MAX

def press(shingle, key, modifiers=('KEY_LEFTMETA',)):
  """Taps `key` with `modifiers` held, through `stipc/feed_key`."""
  for name, state in ([(modifier, True) for modifier in modifiers]
                      + [(key, True), (key, False)]
                      + [(modifier, False) for modifier in modifiers[::-1]]):
    reply = shingle.call('stipc/feed_key', {'key': name, 'state': state})
    if reply.get('result') != 'ok':
      raise RuntimeError(f'stipc/feed_key: {json.dumps(reply)}')

def focused(shingle):
  """(app id of the focused view, name of the focused output)."""
  view = shingle.call('window-rules/get-focused-view').get('info') or {}
  output = shingle.call('window-rules/get-focused-output').get('info') or {}
  return view.get('app-id'), output.get('name')

def focus_app(shingle, app_id):
  """Focuses `app_id`'s view over IPC, which does not pulse, and waits
  for it."""
  view = shingle.view(app_id) or {}
  shingle.call('window-rules/focus-view', {'id': view.get('id')})
  return xw.wait_for(lambda: focused(shingle)[0] == app_id, timeout=5)

def outputs_by_name(shingle):
  """Output ids by name."""
  return {output['name']: output['id']
          for output in shingle.call('window-rules/list-outputs')}

def output_of(shingle, app_id):
  """The name of the output `app_id`'s view is on."""
  view = shingle.view(app_id) or {}
  names = {number: name for name, number in outputs_by_name(shingle).items()}
  return names.get(view.get('output-id'))

def grim(shingle, output):
  """A capture of `output` alone, or None."""
  import output_checks
  return output_checks.grim(shingle, output)

# Where `--captures` keeps the captures of this group, if anywhere.
SAVED = {'directory': None}

def save(name, shot):
  """Keeps `shot` as NAME.ppm in the `--captures` directory, if any."""
  directory = SAVED['directory']
  if directory is None or shot is None:
    return
  os.makedirs(directory, exist_ok=True)
  with open(os.path.join(directory, f'focus-across-{name}.ppm'), 'wb') as file:
    file.write(xw.encode_ppm(shot))

def level_of(shingle, app_id, name=None):
  """The outline's level on `app_id`'s view, captured now and kept as
  `name` with `--captures`."""
  view = shingle.view(app_id)
  output = output_of(shingle, app_id)
  if view is None or output is None:
    return None
  shot = grim(shingle, output)
  if name:
    save(name, shot)
  return outline_level(shot, view['geometry'], SCALES[output])

PROBES = (('left-a', 'HEADLESS-1', ()), ('left-b', 'HEADLESS-1', ()),
          ('right', 'HEADLESS-2', ()), ('below', 'HEADLESS-3', ()))
SHADOW_PROBES = (('shadowed', 'HEADLESS-1', ('--shadow', str(SHADOW))),
                 ('below', 'HEADLESS-3', ()))

def is_window(pixel):
  """Whether `pixel` is one of the pattern's saturated colours."""
  return max(pixel) >= 200 and min(pixel) <= 60

def is_glow(pixel):
  """Whether `pixel` is a grey of the glow over the black background."""
  return (12 <= min(pixel) and max(pixel) <= 200
          and max(pixel) - min(pixel) <= 12)

def row_span(shot, y, start, end):
  """The first and last x in `start`..`end` on row `y` of `shot` showing
  the window, or None."""
  xs = [x for x in range(max(start, 0), min(end, shot.width))
        if is_window(shot.pixel(x, y))]
  return (xs[0], xs[-1]) if xs else None

def column_top(shot, x, start, end):
  """The first y in `start`..`end` of column `x` showing the window, or
  None."""
  for y in range(max(start, 0), min(end, shot.height)):
    if is_window(shot.pixel(x, y)):
      return y
  return None

def pop_measure(shot, geometry):
  """What a capture shows of the window at `geometry` (logical, its
  output at scale 1): its drawn width on the row a quarter down, the
  top edge's y near its left and right sides, and how many glow pixels
  lie within 8 pixels left of its drawn left edge on that row."""
  if shot is None:
    return None
  x, y = geometry['x'], geometry['y']
  width, height = geometry['width'], geometry['height']
  row = y + height // 4
  span = row_span(shot, row, x - 20, x + width + 20)
  if span is None:
    return None
  left_top = column_top(shot, x + 10, y - 20, y + 40)
  right_top = column_top(shot, x + width - 10, y - 20, y + 40)
  glow = sum(1 for gx in range(span[0] - 8, span[0])
             if 0 <= gx < shot.width and is_glow(shot.pixel(gx, row)))
  return {'width': span[1] - span[0] + 1, 'left_top': left_top,
          'right_top': right_top, 'glow': glow}

def popped(measure, geometry):
  """Whether `measure` shows the window grown, tilted with its right
  edge nearer (entered from the left) and glowing."""
  return (measure is not None and measure['width'] >= geometry['width'] + 3
          and measure['left_top'] is not None
          and measure['right_top'] is not None
          and measure['left_top'] - measure['right_top'] >= 2
          and measure['glow'] >= 2)

def start_probes(shingle, wl_probe, probes_wanted=PROBES):
  """Maps `probes_wanted`, (app id, output, extra arguments), on their
  outputs; returns them, and the app id of one that did not map or
  None."""
  probes = []
  ids = outputs_by_name(shingle)
  for app_id, output, extra in probes_wanted:
    probes.append(checks.Client(
        shingle, [wl_probe, app_id, '--pattern', *extra], app_id,
        program='wl_probe'))
    view = xw.wait_for(lambda: shingle.view(app_id), timeout=15)
    if view is None:
      return probes, app_id
    shingle.call('window-rules/configure-view',
                 {'id': view['id'], 'output_id': ids[output]})
    xw.wait_for(lambda: output_of(shingle, app_id) == output, timeout=10)
  return probes, None

def walk_checks(results, shingle):
  """The focus keys across the three outputs."""
  focus_app(shingle, 'left-a')
  steps = (
      ('right', ('left-b', 'HEADLESS-1'),
       'super+L stays on HEADLESS-1 while a tile lies that way'),
      ('right', ('right', 'HEADLESS-2'),
       'super+L at the edge crosses to the tile on HEADLESS-2'),
      ('right', ('right', 'HEADLESS-2'),
       'super+L at the edge of the layout does nothing'),
      ('left', ('left-b', 'HEADLESS-1'),
       'super+H comes back to the nearest tile on HEADLESS-1'),
      ('down', ('below', 'HEADLESS-3'),
       'super+J goes down to the scaled output below'),
  )
  for direction, expected, label in steps:
    press(shingle, DIRECTIONS[direction])
    seen = xw.wait_for(lambda: focused(shingle) == expected, timeout=5)
    results.check(f'focus-across: {label}', seen,
                  f'{focused(shingle)}, expected {expected}')
  press(shingle, DIRECTIONS['up'])
  seen = xw.wait_for(
      lambda: focused(shingle)[1] == 'HEADLESS-1'
      and focused(shingle)[0] in ('left-a', 'left-b'), timeout=5)
  results.check('focus-across: super+K goes back up to a tile of HEADLESS-1',
                seen, str(focused(shingle)))

def pop_checks(results, shingle):
  """The pop in captures: nothing at rest, grown, tilted and glowing
  during it, and nothing again after it."""
  focus_app(shingle, 'left-b')
  time.sleep(0.5)
  view = shingle.view('right')
  rest = grim(shingle, 'HEADLESS-2')
  save('rest', rest)
  geometry = view['geometry'] if view else None
  calm = pop_measure(rest, geometry) if geometry else None
  results.check(
      'focus-across: at rest nothing marks the focused window',
      calm is not None and calm['width'] == geometry['width']
      and calm['glow'] == 0 and calm['left_top'] == calm['right_top'],
      f'{calm} for {geometry}')
  press(shingle, DIRECTIONS['right'])
  xw.wait_for(lambda: focused(shingle)[0] == 'right', timeout=5)
  # The growth peaks at 30 % of the 3 s pop, the tilt at 12 %.
  time.sleep(0.5)
  shot = grim(shingle, 'HEADLESS-2')
  save('pop', shot)
  measure = pop_measure(shot, geometry) if geometry else None
  results.check(
      'focus-across: during the pop the window is larger, tilted in from '
      'the left and glows', popped(measure, geometry),
      f'{measure} for {geometry}')
  time.sleep(PULSE_MS / 1000 + 0.5)
  after = grim(shingle, 'HEADLESS-2')
  save('after', after)
  results.check(
      'focus-across: after the pop the output is the same as at rest',
      checks.same_pixels(rest, after),
      'the same' if checks.same_pixels(rest, after) else 'captures differ')

def outline_checks(results, binary, wl_probe):
  """The outline style around a window with a client-side shadow."""
  shingle = checks.Shingle(
      binary, 'focus-across-outline', None, ini=ini(outline=True),
      backend=('--backend', 'offscreen', '--outputs', '3'))
  probes = []
  try:
    probes, missing = start_probes(shingle, wl_probe, SHADOW_PROBES)
    if missing:
      results.check(f'focus-across: {missing} maps', False,
                    checks.tail(shingle.log_text()))
      return
    focus_app(shingle, 'shadowed')
    time.sleep(0.5)
    view = shingle.view('shadowed')
    level = level_of(shingle, 'shadowed', 'shadowed')
    shot = grim(shingle, 'HEADLESS-1')
    geometry = view['geometry']
    # Just outside the window and 30 pixels out, on the shadow's own top
    # edge, no outline.
    outside = []
    if shot is not None:
      x = geometry['x'] + geometry['width'] // 4
      outside = [shot.pixel(x, geometry['y'] - offset)
                 for offset in (1, 2, SHADOW - 1, SHADOW)]
    if shot is not None:
      inside = shot.pixel(geometry['x'] + 50, geometry['y'] + 50)
      print(f'INFO focus-across: the shadowed window\'s red reads {inside}',
            flush=True)
    results.check(
        'focus-across: the outline follows the window geometry, not the '
        'client-side shadow', at_rest(level) and len(outside) == 4
        and all(max(pixel) < 40 for pixel in outside),
        f'outline and inside green {level}, shadow edge {outside}, '
        f'geometry {geometry}')
    # On the scale 2 output the outline is 2 logical pixels, 4 of its own.
    focus_app(shingle, 'below')
    time.sleep(0.5)
    view = shingle.view('below')
    shot = grim(shingle, 'HEADLESS-3')
    save('scaled', shot)
    rows = []
    if view is not None and shot is not None:
      (x, y), _ = outline_rows(view['geometry'], 2)
      rows = [shot.pixel(x, y + row)[1] for row in range(6)]
    results.check(
        'focus-across: on the scale 2 output the outline is 4 pixels wide',
        len(rows) == 6 and all(REST_RANGE[0] <= level <= REST_RANGE[1]
                               for level in rows[:4])
        and all(level <= PLAIN_MAX for level in rows[4:]),
        f'green of the top six rows {rows}')
  finally:
    for probe in probes:
      probe.stop()
    status = shingle.stop()
  results.check('focus-across: SIGTERM exits Shingle with the outline with '
                'status 0', status == 0,
                f'status {status}, {checks.tail(shingle.log_text())}')

def frame_checks(results, shingle):
  """Frames while a pulse fades, and none at rest."""
  focus_app(shingle, 'right')
  time.sleep(0.5)
  press(shingle, DIRECTIONS['left'])
  started = time.monotonic()
  xw.wait_for(lambda: focused(shingle)[1] == 'HEADLESS-1', timeout=5)
  # No captures or other requests while counting.
  time.sleep(2.5)
  during = render_turns(shingle.log_text(), started + 0.3, started + 2.3)
  results.check(
      f'focus-across: the pop redraws smoothly, at least '
      f'{PULSE_FRAMES_MIN} frames in 2 s', during >= PULSE_FRAMES_MIN,
      f'{during} render turns')
  time.sleep(PULSE_MS / 1000 - 2.5 + 1.0)
  quiet = time.monotonic()
  time.sleep(2.0)
  after = render_turns(shingle.log_text(), quiet, quiet + 2.0)
  results.check('focus-across: at rest the highlight costs no frames',
                after == 0, f'{after} render turns in 2 s')

def move_checks(results, shingle):
  """super+shift+L at the edge of HEADLESS-1 carries the tile over."""
  focus_app(shingle, 'left-b')
  press(shingle, DIRECTIONS['right'], ('KEY_LEFTMETA', 'KEY_LEFTSHIFT'))
  moved = xw.wait_for(lambda: output_of(shingle, 'left-b') == 'HEADLESS-2',
                      timeout=5)
  results.check(
      'focus-across: super+shift+L at the edge moves the tile to HEADLESS-2',
      moved and focused(shingle) == ('left-b', 'HEADLESS-2'),
      f'on {output_of(shingle, "left-b")}, focus {focused(shingle)}')

def off_checks(results, binary, wl_probe):
  """Both extras turned off in [simple-tile]."""
  shingle = checks.Shingle(
      binary, 'focus-across-off', None, ini=ini(across=False, highlight=False),
      backend=('--backend', 'offscreen', '--outputs', '3'))
  probes = []
  try:
    probes, missing = start_probes(shingle, wl_probe)
    if missing:
      results.check(f'focus-across: {missing} maps without the extras',
                    False, checks.tail(shingle.log_text()))
      return
    focus_app(shingle, 'left-b')
    press(shingle, DIRECTIONS['right'])
    time.sleep(0.5)
    results.check(
        'focus-across: with focus_across_outputs = false super+L stays on '
        'HEADLESS-1', focused(shingle) == ('left-b', 'HEADLESS-1'),
        str(focused(shingle)))
    level = level_of(shingle, 'left-b', 'off')
    results.check(
        'focus-across: with focus_highlight = false no outline is drawn',
        plain(level), f'outline and inside green {level}')
  finally:
    for probe in probes:
      probe.stop()
    status = shingle.stop()
  results.check('focus-across: SIGTERM exits Shingle without the extras '
                'with status 0', status == 0,
                f'status {status}, {checks.tail(shingle.log_text())}')

def focus_across_checks(results, binary, wl_probe, captures):
  """Directional focus across three outputs and the focus highlight."""
  SAVED['directory'] = captures.directory
  shingle = checks.Shingle(
      binary, 'focus-across', None, ini=ini(),
      backend=('--backend', 'offscreen', '--outputs', '3'),
      extra_environment={'SHINGLE_TRACE_TURNS': '0'})
  probes = []
  try:
    found = xw.wait_for(lambda: len(outputs_by_name(shingle)) == 3,
                        timeout=15)
    listed = {output['name']: output['geometry']
              for output in shingle.call('window-rules/list-outputs')}
    results.check(
        'focus-across: offscreen Shingle starts with the three outputs',
        found and listed.get('HEADLESS-3', {}).get('width') == 640
        and listed.get('HEADLESS-3', {}).get('y') == 720, json.dumps(listed))
    probes, missing = start_probes(shingle, wl_probe)
    if missing:
      results.check(f'focus-across: {missing} maps', False,
                    checks.tail(shingle.log_text()))
      return
    walk_checks(results, shingle)
    pop_checks(results, shingle)
    frame_checks(results, shingle)
    move_checks(results, shingle)
  finally:
    for probe in probes:
      probe.stop()
    status = shingle.stop()
  results.check('focus-across: SIGTERM exits offscreen Shingle with status 0',
                status == 0,
                f'status {status}, {checks.tail(shingle.log_text())}')
  outline_checks(results, binary, wl_probe)
  off_checks(results, binary, wl_probe)

CHECKS = {
    'focus-across': focus_across_checks,
}
