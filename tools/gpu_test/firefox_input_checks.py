"""Firefox's modifiers after Super bindings and its clipboard through the
context menu, inside run.py's namespace, in app_checks' sweep setup.

`firefox-super`: Firefox and a `wl_probe` are tiled side by side, and
Firefox shows a page that writes the last keyboard and mouse events it
saw, with whether Meta or Alt was held, into its title. Super bindings
then move the focus onto Firefox and away (Super+H/L, released in
either order, twice under one Super, away and back, across two
outputs), Super+drag and Super alone run on Firefox, and Super is
released in Expo and Alt in the switcher. After each round the
wl_keyboard events Firefox got, from its WAYLAND_DEBUG log, must leave
no key held (a release that a binding took never reached it, and later
enters listed the key: the operator's session, 2026-12-06), and a typed
key and a click in the page must report neither modifier.

`firefox-clipboard`: a page with two text areas. Text copied with
Ctrl+C must be pasted by the context menu's Paste, text copied by the
context menu's Copy must be pasted by Ctrl+V and read by `wl-paste`,
and text must go from Firefox to kitty and from kitty to Firefox. The
menu's items are chosen with the pointer, as a hand does, at the rows
found in a capture of the open menu, and also by their access keys.

`firefox-tabs`: Firefox with three tabs tiled beside a `wl_probe` in
the setup like the operator's workstation (Firefox on the middle of
three outputs, at scale 1.5). Clicks on the tabs, still and wobbling,
select them and ask for no move; a wobbling click on the empty tab
strip, where Firefox asks for `xdg_toplevel.move` at its first motion,
must lift no tile and leave nothing following the pointer (the
operator's session, 2026-12-10); a tab dragged along the strip lands
there; and a tab dropped on the probe or on its own page, where nothing
accepts it, detaches into a window of its own without a
`wl_data_device.drop`, and dragged into the first window's strip goes
back.
"""

import base64
import os
import re
import time

import app_checks
import checks

xw = checks.xw
GROUPS = ('firefox-super', 'firefox-clipboard', 'firefox-tabs')
# The page of `firefox-super`: the title holds the last EVENTS_KEPT
# events as TYPE-KEY-META, KEY being the button number for a mouse event.
EVENTS_KEPT = 3
EVENT_PAGE = (
    'data:text/html,<title>ready</title>'
    '<body style="margin:0;height:100vh;background:black">'
    '<script>let seen=[];function t(e){seen.push(e.type+\'-\'+'
    '(e.type==\'mousedown\'?e.button:e.key)+\'-\'+(e.metaKey||e.altKey));'
    f'seen=seen.slice(-{EVENTS_KEPT});document.title=seen.join(\' \')}}'
    'for(const n of [\'keydown\',\'keyup\',\'mousedown\'])'
    'addEventListener(n,t)</script>')
# The page of `firefox-clipboard`: text area `a` holds COPIED, and any
# change of text area `b` writes `b-` and its value into the title.
COPIED = 'shinglecopied'
# Where the page's text areas are clicked, as fractions of the page: on
# COPIED's first letters in `a`, since a right click away from the
# selection collapses it, and in the middle of `b`.
ON_COPIED = (0.08, 0.09)
IN_B = (0.25, 0.75)
# The height of Firefox's tab strip and navigation bar at scale 1.
TOOLBARS = 84
CLIP_PAGE = (
    'data:text/html,<title>clip</title>'
    '<body style="margin:0;background:black">'
    '<textarea id=a spellcheck=false style="position:fixed;left:5vw;'
    f'top:5vh;width:40vw;height:35vh;font-size:6vh">{COPIED}</textarea>'
    '<textarea id=b spellcheck=false '
    'oninput="document.title=\'b-\'+this.value" '
    'style="position:fixed;left:5vw;top:55vh;width:40vw;height:35vh;'
    'font-size:4vh"></textarea>')
# The first items of Firefox 140's context menu of a text area, top to
# bottom, with or without a selection (spelling suggestions, which would
# come first, are off); the capture finds each as a run of rows with
# text, separators being thinner.
MENU_ITEMS = ('Undo', 'Redo', 'Cut', 'Copy', 'Paste', 'Delete',
              'Select All')
ACCESS_KEYS = {'Copy': 'c', 'Paste': 'p'}
# A pixel of a menu item's text differs from the menu's background by
# more than this in a channel.
MENU_CHANGE = 30
# What kitty copies, through OSC 52, which kitty answers by owning the
# Wayland selection itself.
KITTY_COPIED = 'kittycopied'
# What Firefox's menu copies for kitty.
TERMINAL_COPIED = 'terminalcopy'

KEYBOARD_EVENT = re.compile(
    r'\]\s*(?:\{[^}]*\}\s*)?wl_keyboard[#@](\d+)\.(\w+)\((.*)\)\s*$')

def keyboard_events(log, since=0):
  """The wl_keyboard events of a WAYLAND_DEBUG log after its first
  `since` characters, as (object, name, arguments) with the arguments
  split at commas."""
  events = []
  for line in log[since:].splitlines():
    match = KEYBOARD_EVENT.search(line)
    if match and '->' not in line:
      events.append((match.group(1), match.group(2),
                     [part.strip() for part in match.group(3).split(',')]))
  return events

def describe(events):
  """Short strings for keyboard_events' events of the first keyboard
  object among them: `enter N` (N keys listed), `leave`, `key KEY STATE`
  and `mods DEPRESSED`."""
  first = events[0][0] if events else None
  lines = []
  for object_id, name, arguments in events:
    if object_id != first:
      continue
    if name == 'enter':
      lines.append(f'enter {listed_keys(arguments)}')
    elif name == 'leave':
      lines.append('leave')
    elif name == 'key' and len(arguments) >= 4:
      lines.append(f'key {arguments[2]} {arguments[3]}')
    elif name == 'modifiers' and len(arguments) >= 2:
      lines.append(f'mods {arguments[1]}')
  return lines

def listed_keys(arguments):
  """How many keys an `enter`'s arguments list: WAYLAND_DEBUG prints the
  array as `array[BYTES]`, four bytes a key."""
  match = re.search(r'array\[(\d+)\]', arguments[-1]) if arguments else None
  return int(match.group(1)) // 4 if match else 0

def held_at_end(events):
  """{object: keys} of the keyboard objects that keyboard_events' events
  leave with keys held, by the client's count: an `enter` sets it to the
  keys it lists, a press adds one, a release takes one away and a
  `leave` forgets them all. With every key up it must be empty; a key
  whose release never came, or an `enter` listing a key that was up,
  leaves a count."""
  held = {}
  for object_id, name, arguments in events:
    if name == 'enter':
      held[object_id] = listed_keys(arguments)
    elif name == 'leave':
      held[object_id] = 0
    elif name == 'key' and len(arguments) >= 4:
      step = 1 if arguments[3] == '1' else -1
      held[object_id] = max(0, held.get(object_id, 0) + step)
  return {object_id: count for object_id, count in held.items() if count}

def page_title(title):
  """A Firefox window title without the ` — Mozilla Firefox` after the
  page's own."""
  return title.split(' \u2014 ')[0]

def meta_seen(title):
  """The events of the event page's `title` that saw Meta held."""
  return [event for event in title.split() if event.endswith('-true')]

POPUP_CONFIGURE = re.compile(
    r'xdg_popup[#@]\d+\.configure\((-?\d+), (-?\d+), (\d+), (\d+)\)')

def last_popup(log):
  """The (x, y, width, height) of the last `xdg_popup.configure` in a
  WAYLAND_DEBUG log, relative to the parent's window geometry, or
  None."""
  found = POPUP_CONFIGURE.findall(log)
  return tuple(int(value) for value in found[-1]) if found else None

def background_of(shot, rect):
  """The most common colour inside `rect` (x, y, width, height)."""
  counts = {}
  x0, y0, width, height = rect
  for y in range(y0, y0 + height, 3):
    for x in range(x0, x0 + width, 3):
      if 0 <= x < shot.width and 0 <= y < shot.height:
        colour = shot.pixel(x, y)
        counts[colour] = counts.get(colour, 0) + 1
  return max(counts, key=counts.get) if counts else None

def item_rows(shot, rect, inset=6, tallest_separator=3):
  """The (top, bottom) rows of the menu items inside `rect` (x, y,
  width, height) of `shot`: runs of rows with some pixel away from the
  menu's background, separators (runs of at most `tallest_separator`
  rows) left out."""
  background = background_of(shot, rect)
  x0, y0, width, height = rect
  runs = []
  for y in range(y0 + inset, y0 + height - inset):
    text = any(
        abs(a - b) > MENU_CHANGE
        for x in range(x0 + inset, x0 + width - inset, 2)
        for a, b in zip(shot.pixel(x, y), background))
    if text and runs and y - runs[-1][1] <= 1:
      runs[-1][1] = y
    elif text:
      runs.append([y, y])
  return [tuple(run) for run in runs
          if run[1] - run[0] + 1 > tallest_separator]

class Firefox:
  """Firefox in its own sweep, with helpers for its pages."""

  def __init__(self, results, binary, wl_probe, captures, name,
               changes=None):
    app_checks.wait_for_load()
    if captures.directory:
      os.makedirs(captures.directory, exist_ok=True)
    self.results = results
    self.name = name
    self.sweep = app_checks.Sweep(binary, name, captures.directory,
                                  changes)
    app = next(app for app in app_checks.APPS if app.name == 'firefox')
    self.scenario = app_checks.Scenario(results, self.sweep, app, wl_probe)
    self.wl_probe = wl_probe
    self.others = []
    directory = self.sweep.directory
    app.prepare(directory)
    arguments = [part.format(dir=directory, home=self.sweep.home)
                 for part in app.command]
    self.scenario.client = self.sweep.start(arguments, 'firefox')
    self.mapped = self.scenario.step_maps()

  def check(self, name, passed, detail=''):
    """One PASS or FAIL line."""
    return self.results.check(f'{self.name}: {name}', passed, detail)

  def log(self):
    """Firefox's WAYLAND_DEBUG log so far."""
    return self.scenario.log()

  def title(self):
    """The page's title, without Firefox's name after it."""
    return page_title(self.scenario.title())

  def view(self):
    """Firefox's view."""
    return self.scenario.main_view()

  def base(self):
    """Firefox's client rectangle."""
    return self.scenario.base()

  def page_point(self, fx, fy):
    """The point at the fractions (fx, fy) of Firefox's page, below its
    toolbars."""
    base = self.base()
    top = base['y'] + TOOLBARS
    return (base['x'] + int(base['width'] * fx),
            top + int((base['height'] - TOOLBARS) * fy))

  def open(self, url, title):
    """Opens `url` and waits until the title contains `title`."""
    self.scenario.open_url(url)
    loaded = xw.wait_for(lambda: title in self.title(), timeout=20)
    # The title comes before the page takes input.
    time.sleep(app_checks.SELECT_SETTLE)
    return loaded

  def start(self, arguments, name, program):
    """Another client of the sweep, ended with it."""
    client = checks.Client(
        self.sweep.shingle, app_checks.as_user(arguments), name,
        self.sweep.environment(), program=program)
    self.others.append(client)
    return client

  def focus(self, view_id):
    """Focuses `view_id` over IPC and waits for it."""
    self.sweep.shingle.call('window-rules/focus-view', {'id': view_id})
    return xw.wait_for(lambda: self.sweep.focused_id() == view_id, timeout=5)

  def stop(self):
    """Ends the other clients, Firefox and the sweep."""
    for client in self.others:
      client.stop()
      self.sweep.keep_log(f'{client.name}-client', client.output())
    try:
      self.scenario.finish()
    finally:
      panics = self.sweep.stop(self.results)
      if panics:
        self.check('crash', False, f'Shingle: {panics[:2]}')

def _probe_beside(firefox):
  """Starts a tiled `wl_probe` beside Firefox; returns its view."""
  firefox.start([firefox.wl_probe, app_checks.PROBE_APP_ID, '--pattern'],
                'probe', 'wl_probe')
  return xw.wait_for(lambda: next(
      (view for view in firefox.sweep.views()
       if view.get('app-id') == app_checks.PROBE_APP_ID), None), timeout=15)

def _super_round(firefox, name, keys, probe):
  """Focuses the probe unless `keys` starts on Firefox, feeds `keys`
  ((key, pressed) pairs, or callables), then types `x` and clicks the
  page. Firefox must see neither with Meta or Alt held, and the
  wl_keyboard events it got during `keys` must leave no key held."""
  sweep = firefox.sweep
  focus_on = probe if keys[0] != 'firefox' else firefox.view()['id']
  keys = [key for key in keys if key != 'firefox']
  if not firefox.focus(focus_on):
    return firefox.check(f'super: {name}', False, 'could not focus first')
  time.sleep(0.3)
  since = len(firefox.log())
  for key in keys:
    if callable(key):
      key()
    else:
      sweep.key(*key)
    time.sleep(0.05)
  time.sleep(0.5)
  on_firefox = xw.wait_for(
      lambda: sweep.focused_id() == firefox.view()['id'], timeout=5)
  if not on_firefox:
    firefox.focus(firefox.view()['id'])
  time.sleep(0.3)
  events = keyboard_events(firefox.log(), since)
  sweep.key('KEY_X', True)
  sweep.key('KEY_X', False)
  time.sleep(0.3)
  sweep.click(firefox.page_point(0.7, 0.7))
  done = xw.wait_for(lambda: firefox.title().startswith(
      'keydown-x-') and 'mousedown-0-' in firefox.title(), timeout=5)
  title = firefox.title()
  meta = meta_seen(title)
  held = held_at_end(events)
  return firefox.check(
      f'super: {name}', bool(done) and not meta and not held,
      f'title {title!r}, focus moved onto Firefox {bool(on_firefox)}, '
      f'keys Firefox holds {held or "none"}, wl_keyboard: '
      f'{" | ".join(describe(events)[:16])}')

def super_checks(results, binary, wl_probe, captures):
  """After Super bindings Firefox sees a key and a click without Meta."""
  app_checks._prepare_namespace()
  firefox = Firefox(results, binary, wl_probe, captures, 'firefox-super')
  try:
    if not firefox.mapped:
      return
    probe = _probe_beside(firefox)
    if probe is None:
      return firefox.check('super: the probe maps', False)
    firefox.focus(firefox.view()['id'])
    loaded = firefox.open(EVENT_PAGE, 'ready')
    if not firefox.check('super: the event page loads', loaded,
                         repr(firefox.title())):
      return
    # The probe's side: Super+H or Super+L from it reaches Firefox.
    left = firefox.view()['geometry']['x'] < probe['geometry']['x']
    onto, away = ('KEY_H', 'KEY_L') if left else ('KEY_L', 'KEY_H')
    meta = 'KEY_LEFTMETA'
    start = firefox.page_point(0.5, 0.5)
    rounds = (
        ('Super, key, key up, Super up',
         [(meta, True), (onto, True), (onto, False), (meta, False)]),
        ('Super, key, Super up, key up',
         [(meta, True), (onto, True), (meta, False), (onto, False)]),
        ('twice under one Super',
         [(meta, True), (onto, True), (onto, False), (away, True),
          (away, False), (onto, True), (onto, False), (meta, False)]),
        ('away and back from Firefox',
         ['firefox', (meta, True), (away, True), (away, False),
          (onto, True), (onto, False), (meta, False)]),
        ('Super+drag on Firefox',
         ['firefox', lambda: app_checks.drag(
             firefox.sweep.shingle, start, (start[0] + 40, start[1]))]),
        ('Super alone on Firefox',
         ['firefox', (meta, True), (meta, False)]),
        ('Super released in Expo',
         ['firefox', (meta, True), ('KEY_E', True), ('KEY_E', False),
          (meta, False), ('KEY_ESC', True), ('KEY_ESC', False)]),
        ('Alt released in the switcher',
         ['firefox', ('KEY_LEFTALT', True), ('KEY_TAB', True),
          ('KEY_TAB', False), ('KEY_LEFTALT', False)]),
    )
    for name, keys in rounds:
      _super_round(firefox, name, keys, probe['id'])
    # The probe on the second output, to the right of the first.
    second = firefox.sweep.outputs['HEADLESS-2']
    firefox.sweep.shingle.call('window-rules/configure-view',
                               {'id': probe['id'], 'output_id': second['id']})
    if not xw.wait_for(lambda: firefox.sweep.view(probe['id'])['output-id']
                       == second['id'], timeout=10):
      return firefox.check('super: the probe moves to HEADLESS-2', False)
    _super_round(firefox, 'across outputs, Super up first',
                 [(meta, True), ('KEY_H', True), (meta, False),
                  ('KEY_H', False)], probe['id'])
    _super_round(firefox, 'across outputs and back under one Super',
                 ['firefox', (meta, True), ('KEY_L', True), ('KEY_L', False),
                  ('KEY_H', True), ('KEY_H', False), (meta, False)],
                 probe['id'])
  finally:
    firefox.stop()

def _menu(firefox, point, step):
  """Right-clicks `point`; returns (capture, rect) of the menu that
  opens, rect being (x, y, width, height) in layout coordinates, or
  (None, None)."""
  sweep = firefox.sweep
  sweep.shingle.call('stipc/move_cursor', {'x': point[0], 'y': point[1]})
  time.sleep(0.3)
  opened_before = firefox.scenario.menus()[0]
  sweep.shingle.call('stipc/feed_button',
                     {'combo': 'BTN_RIGHT', 'mode': 'full'})
  if not xw.wait_for(lambda: firefox.scenario.menus()[0] > opened_before,
                     timeout=10):
    return None, None
  time.sleep(1)
  popup = last_popup(firefox.log())
  if popup is None:
    return None, None
  base = firefox.base()
  rect = (base['x'] + popup[0], base['y'] + popup[1], popup[2], popup[3])
  shot = sweep.settled(step, lambda shot: len(item_rows(shot, rect)) >= len(
      MENU_ITEMS), timeout=5)
  return shot, rect

def _choose(firefox, point, item, by_key, step):
  """Opens the context menu at `point` and chooses `item`, by its access
  key or a click on its row; returns a problem or None."""
  shot, rect = _menu(firefox, point, step)
  if rect is None:
    return f'no menu at {point}'
  if by_key:
    firefox.sweep.chord(ACCESS_KEYS[item])
    return None
  rows = item_rows(shot, rect) if shot else []
  if len(rows) < len(MENU_ITEMS):
    firefox.sweep.chord('esc')
    return f'menu {rect} has {len(rows)} text rows: {rows}'
  top, bottom = rows[MENU_ITEMS.index(item)]
  target = (rect[0] + rect[2] // 3, (top + bottom) // 2)
  firefox.sweep.hover_click(target, hover=0.5)
  return None

def _clear_b(firefox):
  """Empties text area b and leaves the focus in it."""
  firefox.sweep.click(firefox.page_point(*IN_B))
  time.sleep(0.3)
  firefox.sweep.chord('ctrl+a')
  firefox.sweep.chord('backspace')
  return xw.wait_for(lambda: firefox.title() == 'b-', timeout=5) or (
      firefox.title() == 'clip')

def _write_a(firefox, text):
  """Replaces text area a's text with `text`, which then stays selected.
  Each copy copies text of its own, so that no earlier copy passes it."""
  _select_a(firefox)
  firefox.sweep.type_text(text)
  time.sleep(0.3)
  firefox.sweep.chord('ctrl+a')
  time.sleep(0.3)

def _select_a(firefox):
  """Selects all of text area a."""
  firefox.sweep.click(firefox.page_point(*ON_COPIED))
  time.sleep(0.3)
  firefox.sweep.chord('ctrl+a')
  time.sleep(0.3)

def clipboard_checks(results, binary, wl_probe, captures):
  """Copy and paste between keys, Firefox's context menu and kitty."""
  app_checks._prepare_namespace()
  firefox = Firefox(results, binary, wl_probe, captures,
                    'firefox-clipboard')
  try:
    if not firefox.mapped:
      return
    firefox.focus(firefox.view()['id'])
    if not firefox.check('clipboard: the page loads',
                         firefox.open(CLIP_PAGE, 'clip'),
                         repr(firefox.title())):
      return
    for by_key in (False, True):
      how = 'its access key' if by_key else 'a click'
      suffix = 'key' if by_key else 'click'
      # Ctrl+C, then the menu's Paste.
      token = f'ctrlc{suffix}'
      _write_a(firefox, token)
      firefox.sweep.chord('ctrl+c')
      copied = xw.wait_for(lambda: firefox.sweep.wl_paste() == token,
                           timeout=5)
      _clear_b(firefox)
      since = len(firefox.log())
      problem = _choose(firefox, firefox.page_point(*IN_B), 'Paste',
                        by_key, f'paste-{suffix}')
      pasted = not problem and xw.wait_for(
          lambda: firefox.title() == f'b-{token}', timeout=5)
      firefox.check(
          f'clipboard: Ctrl+C, then the menu\'s Paste by {how}',
          bool(copied) and bool(pasted),
          problem or f'wl-paste read {firefox.sweep.wl_paste()!r}, '
          f'title {firefox.title()!r}; {_selection_events(firefox, since)}')
      # The menu's Copy, then Ctrl+V.
      token = f'menucopy{suffix}'
      _write_a(firefox, token)
      since = len(firefox.log())
      problem = _choose(firefox, firefox.page_point(*ON_COPIED), 'Copy',
                        by_key, f'copy-{suffix}')
      copied = not problem and xw.wait_for(
          lambda: firefox.sweep.wl_paste() == token, timeout=5)
      _clear_b(firefox)
      firefox.sweep.chord('ctrl+v')
      pasted = xw.wait_for(lambda: firefox.title() == f'b-{token}',
                           timeout=5)
      firefox.check(
          f'clipboard: the menu\'s Copy by {how}, then Ctrl+V',
          bool(copied) and bool(pasted),
          problem or f'wl-paste read {firefox.sweep.wl_paste()!r}, '
          f'title {firefox.title()!r}; {_selection_events(firefox, since)}')
    _terminal(firefox)
  finally:
    firefox.stop()

def _selection_events(firefox, since):
  """What Firefox's log says about the selection since `since`."""
  log = firefox.log()[since:]
  return (f'{app_checks.debug_events(log, "wl_data_device", "selection")} '
          f'selection events, '
          f'{app_checks.debug_requests(log, "wl_data_device", "set_selection")}'
          f' set_selection, '
          f'{app_checks.debug_requests(log, "wl_data_offer", "receive")} '
          f'receives, {len(keyboard_events(log))} keyboard events')

def _terminal(firefox):
  """Text goes from Firefox's menu Copy to kitty's paste, and from
  kitty's copy (OSC 52) to Firefox's menu Paste."""
  sweep = firefox.sweep
  kitty = firefox.start(['kitty', '--config', 'NONE', '-o',
                         'confirm_os_window_close=0'], 'kitty', 'kitty')
  del kitty
  view = xw.wait_for(lambda: next(
      (view for view in sweep.app_views() if view['id']
       != firefox.view()['id']), None), timeout=30)
  if view is None:
    firefox.check('clipboard: kitty maps', False)
    return
  time.sleep(2)
  firefox.focus(firefox.view()['id'])
  _write_a(firefox, TERMINAL_COPIED)
  problem = _choose(firefox, firefox.page_point(*ON_COPIED), 'Copy', False,
                    'terminal-copy')
  firefox.focus(view['id'])
  time.sleep(0.5)
  path = os.path.join(sweep.directory, 'kitty-pasted.txt')
  sweep.type_text('echo ')
  sweep.chord('ctrl+shift+v')
  time.sleep(0.5)
  sweep.type_text(f' > {path}\n')
  done = xw.wait_for(
      lambda: app_checks._read(path).strip() == TERMINAL_COPIED, timeout=10)
  firefox.check('clipboard: Firefox\'s menu Copy, then kitty\'s paste',
                bool(done) and not problem,
                problem or f'{path}: {app_checks._read(path)!r}')
  # The namespace has no /dev/tty for kitty's clipboard kitten; the
  # shell writes the same OSC 52 to kitty itself.
  encoded = base64.b64encode(KITTY_COPIED.encode()).decode()
  sweep.type_text(f"printf '\\033]52;c;{encoded}\\007'\n")
  copied = xw.wait_for(lambda: sweep.wl_paste() == KITTY_COPIED, timeout=10)
  firefox.focus(firefox.view()['id'])
  time.sleep(0.5)
  _clear_b(firefox)
  problem = _choose(firefox, firefox.page_point(*IN_B), 'Paste', False,
                    'terminal-paste')
  pasted = not problem and xw.wait_for(
      lambda: firefox.title() == f'b-{KITTY_COPIED}', timeout=5)
  firefox.check('clipboard: kitty\'s copy, then Firefox\'s menu Paste',
                bool(copied) and bool(pasted),
                problem or f'wl-paste read {sweep.wl_paste()!r}, title '
                f'{firefox.title()!r}')

# `firefox-tabs`: the tabs' pages, and where the tab strip is clicked and
# dragged, from the top left of Firefox's window at its default density:
# tabs are 225 pixels apart from the first one's middle, the strip's
# middle is TAB_ROW down, and the strip is empty from TABS_END on.
TAB_PAGES = ('tab-a', 'tab-b', 'tab-c')
FIRST_TAB = 132
TAB_STEP = 225
TAB_ROW = 22
TABS_END = 800
# A click's wobble, in pixels: below the snap-off threshold of 10.
WOBBLE = 3
# Past this share of changed samples a capture taken while a click on the
# tab strip is held shows more than hover effects: a lifted window.
LIFT_SHARE = 0.02

def tab_point(base, index):
  """The middle of tab `index` of a window whose client rectangle is
  `base`."""
  return (base['x'] + FIRST_TAB + TAB_STEP * index, base['y'] + TAB_ROW)

def drag_outcome(log):
  """What a WAYLAND_DEBUG log says of the drags in it: (start_drag
  requests, xdg_toplevel.move requests, drops performed, drags
  cancelled, drops finished)."""
  return (app_checks.debug_requests(log, 'wl_data_device', 'start_drag'),
          app_checks.debug_requests(log, 'xdg_toplevel', 'move'),
          app_checks.debug_events(log, 'wl_data_source',
                                  'dnd_drop_performed'),
          app_checks.debug_events(log, 'wl_data_source', 'cancelled'),
          app_checks.debug_events(log, 'wl_data_source', 'dnd_finished'))

def unanswered_drops(log):
  """How many `wl_data_device.drop` events a WAYLAND_DEBUG log has beyond
  its `dnd_drop_performed` ones: a drop told to a target for an offer the
  source heard was cancelled."""
  return max(0, app_checks.debug_events(log, 'wl_data_device', 'drop')
             - app_checks.debug_events(log, 'wl_data_source',
                                       'dnd_drop_performed'))

class Tabs:
  """Firefox with three tabs, tiled beside a probe, as on the operator's
  workstation, and STIPC's pointer on its tab strip."""

  def __init__(self, firefox):
    self.firefox = firefox
    self.sweep = firefox.sweep
    self.watcher = xw.Ipc(self.sweep.shingle.ipc_path)
    self.watcher.call('window-rules/events/watch',
                      {'events': ['plugin-activation-state-changed']})

  def pointer(self, point):
    """Moves STIPC's pointer to `point`."""
    self.sweep.shingle.call('stipc/move_cursor',
                            {'x': point[0], 'y': point[1]})

  def button(self, mode):
    """Presses or releases the left button."""
    self.sweep.shingle.call('stipc/feed_button',
                            {'combo': 'BTN_LEFT', 'mode': mode})

  def activations(self):
    """The plugin activations heard since the last call."""
    found = []
    while True:
      try:
        event = self.watcher.receive(0.05)
      except TimeoutError:
        return found
      if event.get('event') == 'plugin-activation-state-changed':
        found.append((event.get('plugin'), event.get('state')))

  def others(self):
    """Firefox's views but the first."""
    return [view for view in self.sweep.app_views()
            if view['id'] != self.firefox.view()['id']]

  def rect(self, view):
    """`view`'s client rectangle in layout coordinates."""
    return app_checks.in_layout(view['base-geometry'], view.get('output-id'),
                                self.sweep.outputs)

  def order(self):
    """The titles of the first window's tabs, chosen by Alt+1 to Alt+N."""
    self.firefox.focus(self.firefox.view()['id'])
    time.sleep(0.3)
    titles = []
    for index in range(1, len(TAB_PAGES) + 1):
      self.sweep.chord(f'alt+{index}')
      time.sleep(0.6)
      titles.append(self.firefox.title())
    return titles

  def click(self, point, wobble=0, held=None):
    """Clicks `point`, moving `wobble` pixels right and down while the
    button is down; returns a capture taken while it is held if `held`
    names it."""
    self.pointer((point[0], point[1] + 40))
    time.sleep(0.2)
    self.pointer(point)
    time.sleep(0.3)
    self.button('press')
    for step in range(1, wobble + 1):
      time.sleep(0.03)
      self.pointer((point[0] + step, point[1] + step // 2))
    time.sleep(0.3)
    shot = self.sweep.capture(held) if held else None
    self.button('release')
    time.sleep(0.5)
    return shot

  def drag(self, start, end, label, steps=40):
    """Drags from `start` to `end` with the left button; returns what the
    log says of it (drag_outcome) and the log of it."""
    since = len(self.firefox.log())
    self.pointer(start)
    time.sleep(0.3)
    self.button('press')
    for index in range(1, steps + 1):
      self.pointer((start[0] + (end[0] - start[0]) * index // steps,
                    start[1] + (end[1] - start[1]) * index // steps))
      time.sleep(0.02)
    time.sleep(0.4)
    self.button('release')
    time.sleep(2.5)
    self.sweep.capture(label)
    log = self.firefox.log()[since:]
    return drag_outcome(log), log

def _tab_clicks(tabs):
  """Clicks on tabs select them, and moving a few pixels while the button
  is down changes nothing; no click asks to move the window."""
  firefox = tabs.firefox
  geometry = firefox.view()['geometry']
  since = len(firefox.log())
  problems = []
  for index, page in enumerate(TAB_PAGES):
    for wobble in (0, WOBBLE):
      tabs.click(tab_point(firefox.base(), index), wobble)
      if not xw.wait_for(lambda: firefox.title() == page, timeout=3):
        problems.append(f'tab {index} with a {wobble} pixel wobble left '
                        f'{firefox.title()!r}')
  moves = drag_outcome(firefox.log()[since:])[1]
  firefox.check('tabs: clicks select tabs and move no tile',
                not problems and not moves
                and firefox.view()['geometry'] == geometry,
                '; '.join(problems) or f'{moves} xdg_toplevel.move, '
                f'geometry {firefox.view()["geometry"]}')

def _strip_click(tabs):
  """A click on the empty tab strip that wobbles: Firefox asks to move the
  window on its first motion, and the tile must stay where it is, as
  Wayfire holds a tiled view until the snap-off threshold, and nothing
  may follow the pointer after the release."""
  firefox = tabs.firefox
  base = firefox.base()
  point = (base['x'] + TABS_END, base['y'] + TAB_ROW)
  tabs.pointer(point)
  time.sleep(0.5)
  rest = tabs.sweep.capture('strip-rest')
  tabs.activations()
  since = len(firefox.log())
  held = tabs.click(point, WOBBLE, held='strip-held')
  moves = drag_outcome(firefox.log()[since:])[1]
  full = {'x': 0, 'y': 0, 'width': rest.width if rest else 0,
          'height': rest.height if rest else 0}
  lifted = app_checks.changed_share(rest, held, full, step=16)
  # Away from the strip, nothing follows the pointer.
  tabs.pointer((base['x'] + base['width'] // 2,
                base['y'] + base['height'] // 2))
  time.sleep(0.5)
  activations = tabs.activations()
  after = tabs.sweep.capture('strip-after')
  tabs.pointer((base['x'] + TABS_END, base['y'] + base['height'] // 2))
  time.sleep(0.5)
  later = tabs.sweep.capture('strip-later')
  following = app_checks.changed_share(after, later, full, step=16)
  ended = not activations or activations[-1][1] is False
  firefox.check('tabs: a wobbling click on the empty tab strip moves no tile',
                lifted < LIFT_SHARE and ended and following < LIFT_SHARE,
                f'{moves} xdg_toplevel.move, {lifted:.3f} of the capture '
                f'changed while held, activations {activations}, '
                f'{following:.3f} changed with the pointer after')

def _reorder(tabs):
  """The first tab dragged past the third ends up last."""
  firefox = tabs.firefox
  base = firefox.base()
  (starts, _, performed, _, finished), log = tabs.drag(
      tab_point(base, 0), (tab_point(base, 2)[0] + 60, base['y'] + TAB_ROW),
      'reorder')
  order = tabs.order()
  expected = [TAB_PAGES[1], TAB_PAGES[2], TAB_PAGES[0]]
  firefox.check('tabs: a tab dragged along the strip moves there',
                order == expected and starts == 1 and performed == 1
                and finished == 1 and len(tabs.sweep.app_views()) == 1,
                f'order {order}, {starts} start_drag, {performed} drops '
                f'performed, {finished} finished, '
                f'{unanswered_drops(log)} drops nobody accepted')

def _detach_and_back(tabs, where, drop):
  """A tab dropped at `drop`, where nothing takes it, opens a window of
  its own, and dragged from there into the first window's strip it goes
  back. Firefox's own page refuses the tab, so the drag must leave it
  instead of dropping there, as wlroots ends a drop nobody accepted."""
  firefox = tabs.firefox
  base = firefox.base()
  (starts, _, _, cancelled, _), log = tabs.drag(
      tab_point(base, 1), drop, f'detach-{where}', steps=60)
  others = xw.wait_for(tabs.others, timeout=15) or []
  if not firefox.check(f'tabs: a tab dropped on {where} detaches',
                       len(others) == 1 and starts == 1 and cancelled == 1
                       and not unanswered_drops(log),
                       f'{len(others)} new windows, {starts} start_drag, '
                       f'{cancelled} cancelled, {unanswered_drops(log)} '
                       'drops nobody accepted'):
    return
  time.sleep(2)
  detached = tabs.rect(others[0])
  base = firefox.base()
  (starts, _, performed, _, _), _ = tabs.drag(
      tab_point(detached, 0), (base['x'] + TAB_STEP, base['y'] + TAB_ROW),
      f'back-from-{where}', steps=60)
  gone = xw.wait_for(lambda: not tabs.others(), timeout=10)
  order = tabs.order()
  firefox.check(f'tabs: the tab detached on {where} dragged back joins the '
                'first window',
                bool(gone) and sorted(order) == sorted(TAB_PAGES)
                and starts == 1 and performed == 1,
                f'{len(tabs.others())} other windows, order {order}, '
                f'{starts} start_drag, {performed} drops performed')

def tab_checks(results, binary, wl_probe, captures):
  """Firefox's tabs tiled as on the operator's workstation: clicks, a
  click on the empty strip, reordering, detaching and dragging back."""
  app_checks._prepare_namespace()
  changes = dict(app_checks.BUTTON_SETUPS)['firefox-workstation']
  firefox = Firefox(results, binary, wl_probe, captures, 'firefox-tabs',
                    changes)
  try:
    if not firefox.mapped:
      return
    probe = _probe_beside(firefox)
    if probe is None:
      return firefox.check('tabs: the probe maps', False)
    firefox.focus(firefox.view()['id'])
    opened = firefox.open(f'data:text/html,<title>{TAB_PAGES[0]}</title>',
                          TAB_PAGES[0])
    for page in TAB_PAGES[1:]:
      firefox.scenario.open_url(f'data:text/html,<title>{page}</title>',
                                new_tab=True)
      opened = opened and xw.wait_for(lambda: page in firefox.title(),
                                      timeout=20)
    time.sleep(1)
    tabs = Tabs(firefox)
    if not firefox.check('tabs: three tabs open',
                         opened and tabs.order() == list(TAB_PAGES),
                         repr(firefox.title())):
      return
    _tab_clicks(tabs)
    _strip_click(tabs)
    _reorder(tabs)
    target = tabs.rect(probe)
    _detach_and_back(tabs, 'the probe',
                     (target['x'] + target['width'] // 2,
                      target['y'] + target['height'] // 2))
    base = firefox.base()
    _detach_and_back(tabs, 'its own page',
                     (base['x'] + base['width'] // 3,
                      base['y'] + base['height'] * 2 // 3))
    firefox.check('tabs: no protocol error',
                  not app_checks.protocol_errors(firefox.log()),
                  repr(app_checks.protocol_errors(firefox.log())[:2]))
  finally:
    firefox.stop()

CHECKS = {'firefox-super': super_checks,
          'firefox-clipboard': clipboard_checks,
          'firefox-tabs': tab_checks}
