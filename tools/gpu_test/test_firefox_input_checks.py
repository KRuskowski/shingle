"""Tests of the pure helpers of firefox_input_checks.py."""

import unittest

import checks
import firefox_input_checks as fic
import run

xw = checks.xw

LOG = '\n'.join([
    '[1.0] {Default Queue}  -> wl_seat#26.get_keyboard(new id '
    'wl_keyboard#33)',
    '[2.0] {Default Queue} wl_keyboard#33.key(5, 100, 125, 1)',
    '[2.1] {Default Queue} wl_keyboard#52.key(5, 100, 125, 1)',
    '[3.0] {Default Queue} wl_keyboard#33.modifiers(6, 64, 0, 16, 0)',
    '[4.0] {Default Queue} wl_keyboard#33.leave(7, wl_surface#57)',
    '[5.0] {Default Queue} wl_keyboard#33.enter(8, wl_surface#57, '
    'array[8])',
    '[6.0] {Default Queue} wl_keyboard#33.key(9, 101, 56, 0)',
])

class KeyboardEventsTest(unittest.TestCase):
  """Reading wl_keyboard events from WAYLAND_DEBUG logs."""

  def test_events_are_parsed_without_requests(self):
    events = fic.keyboard_events(LOG)
    self.assertEqual(len(events), 6)
    self.assertEqual(events[0], ('33', 'key', ['5', '100', '125', '1']))
    self.assertEqual(fic.keyboard_events(LOG, since=LOG.index('[4.0]')),
                     fic.keyboard_events(LOG)[3:])

  def test_description_follows_the_first_keyboard(self):
    self.assertEqual(fic.describe(fic.keyboard_events(LOG)), [
        'key 125 1', 'mods 64', 'leave', 'enter 2', 'key 56 0'])

  def test_held_keys_count_enters_presses_releases_and_leaves(self):
    # #33: one key after the enter's two and a release; #52: Super's
    # press without its release.
    self.assertEqual(fic.held_at_end(fic.keyboard_events(LOG)),
                     {'33': 1, '52': 1})
    self.assertEqual(fic.held_at_end([
        ('1', 'key', ['1', '1', '125', '1']),
        ('1', 'key', ['2', '2', '125', '0'])]), {})
    self.assertEqual(fic.held_at_end([('1', 'enter', ['1', 's', 'array[0]'])]),
                     {})

class TitleTest(unittest.TestCase):
  """The event page's title."""

  def test_firefox_name_is_cut_and_meta_is_found(self):
    title = 'keydown-x-false mousedown-0-true — Mozilla Firefox'
    self.assertEqual(fic.page_title(title),
                     'keydown-x-false mousedown-0-true')
    self.assertEqual(fic.meta_seen(fic.page_title(title)),
                     ['mousedown-0-true'])
    self.assertEqual(fic.meta_seen('keyup-x-false'), [])

class MenuTest(unittest.TestCase):
  """Finding the context menu and its items."""

  def test_last_popup_configure(self):
    log = ('xdg_popup#84.configure(307, 202, 159, 329)\n'
           'xdg_popup#86.configure(-3, 242, 159, 329)\n')
    self.assertEqual(fic.last_popup(log), (-3, 242, 159, 329))
    self.assertIsNone(fic.last_popup('nothing'))

  def test_item_rows_skip_separators(self):
    width, height = 40, 60
    menu = (40, 40, 40)
    pixels = bytearray(bytes(menu) * (width * height))

    def row(y):
      for x in range(10, 30):
        offset = (y * width + x) * 3
        pixels[offset:offset + 3] = bytes((220, 220, 220))
    for y in range(10, 18):
      row(y)
    # A separator, one row tall.
    row(25)
    for y in range(32, 40):
      row(y)
    shot = xw.Capture(width, height, bytes(pixels))
    self.assertEqual(fic.background_of(shot, (0, 0, width, height)), menu)
    self.assertEqual(fic.item_rows(shot, (0, 0, width, height)),
                     [(10, 17), (32, 39)])

DRAG_LOG = '\n'.join([
    '[1.0] {Default Queue}  -> wl_data_device#29.start_drag('
    'wl_data_source#69, wl_surface#57, wl_surface#78, 318)',
    '[2.0] {Default Queue} wl_data_device#29.drop()',
    '[2.1] {Default Queue} wl_data_source#69.dnd_drop_performed()',
    '[3.0] {Default Queue} wl_data_source#69.dnd_finished()',
    '[4.0] {Default Queue}  -> wl_data_device#29.start_drag('
    'wl_data_source#83, wl_surface#57, wl_surface#87, 328)',
    '[5.0] {Default Queue} wl_data_device#29.drop()',
    '[5.1] {Default Queue} wl_data_source#83.cancelled()',
    '[6.0] {Default Queue}  -> xdg_toplevel#55.move(wl_seat#26, 311)',
])

class TabsTest(unittest.TestCase):
  """The helpers of `firefox-tabs`."""

  def test_tabs_are_found_along_the_strip(self):
    base = {'x': 1680, 'y': 0, 'width': 1279, 'height': 1440}
    self.assertEqual(fic.tab_point(base, 0), (1680 + 132, 22))
    self.assertEqual(fic.tab_point(base, 2), (1680 + 132 + 450, 22))

  def test_drags_are_counted_from_the_log(self):
    self.assertEqual(fic.drag_outcome(DRAG_LOG), (2, 1, 1, 1, 1))
    self.assertEqual(fic.drag_outcome(''), (0, 0, 0, 0, 0))

  def test_a_drop_without_its_performed_drop_is_unanswered(self):
    self.assertEqual(fic.unanswered_drops(DRAG_LOG), 1)
    self.assertEqual(fic.unanswered_drops(DRAG_LOG[:DRAG_LOG.index('[4.0]')]),
                     0)

class GroupsTest(unittest.TestCase):
  """The groups run.py offers."""

  def test_groups_match_run(self):
    self.assertEqual(set(fic.GROUPS), set(run.FIREFOX_INPUT_GROUPS))
    self.assertEqual(set(fic.GROUPS), set(fic.CHECKS))
    for group in fic.GROUPS:
      self.assertIn(group, run.MODESET_GROUPS)

if __name__ == '__main__':
  unittest.main()
