"""Tests for clock_checks.py's helpers; nothing here starts a process."""

import os
import tempfile
import unittest

import checks
import clock_checks

DEBUG = """[1234.567][rs] -> wl_compositor@4.create_surface(wl_surface@9)
[1234.567][rs] -> wl_compositor@4.create_region(wl_region@10)
[1234.567][rs] -> wl_surface@9.set_input_region(wl_region@10)
[1234.567][rs] -> wl_region@10.destroy()
[1234.568][rs] -> zwlr_layer_shell_v1@6.get_layer_surface(\
zwlr_layer_surface_v1@13, wl_surface@9, wl_output@7, 1, "shingle-clock")
[1234.568][rs] -> zwlr_layer_surface_v1@13.set_exclusive_zone(0)
[1234.568][rs] -> zwlr_layer_surface_v1@13.set_keyboard_interactivity(0)
"""

def capture(width, height, green_rects):
  """A dark capture with green rectangles (x, y, width, height)."""
  pixels = bytearray([26, 26, 26] * width * height)
  for x0, y0, w, h in green_rects:
    for y in range(y0, y0 + h):
      for x in range(x0, x0 + w):
        offset = (y * width + x) * 3
        pixels[offset:offset + 3] = bytes([20, 230, 20])
  return checks.xw.Capture(width, height, bytes(pixels))

class ClockChecksTest(unittest.TestCase):

  def test_layer_requests_come_from_the_debug_log(self):
    self.assertEqual(clock_checks.layer_requests(DEBUG),
                     {'layer': 1, 'keyboard': 0, 'exclusive_zone': 0,
                      'empty_input': True})
    added = DEBUG + '[1.0][rs] -> wl_region@10.add(0, 0, 10, 10)\n'
    self.assertFalse(clock_checks.layer_requests(added)['empty_input'])
    self.assertEqual(clock_checks.layer_requests(''),
                     {'layer': None, 'keyboard': None,
                      'exclusive_zone': None, 'empty_input': False})

  def test_libwayland_writes_hashes(self):
    debug = DEBUG.replace('@', '#')
    self.assertEqual(clock_checks.layer_requests(debug)['layer'], 1)
    self.assertTrue(clock_checks.layer_requests(debug)['empty_input'])

  def test_green_needs_the_green_channel_alone(self):
    self.assertTrue(clock_checks.green(10, 240, 10))
    self.assertTrue(clock_checks.green(14, 150, 14))
    # The dimmed weekday names over the white wallpaper.
    self.assertTrue(clock_checks.green(115, 255, 115))
    self.assertFalse(clock_checks.green(26, 63, 26))
    self.assertFalse(clock_checks.green(214, 255, 214))
    self.assertFalse(clock_checks.green(255, 255, 255))
    self.assertFalse(clock_checks.green(26, 26, 26))

  def test_heights_are_measured_in_their_columns(self):
    frame = {'digits_ink': [20, 50], 'grid_span': [100, 160],
             'size': [170, 60]}
    # Digits 30 rows tall at (10, 20) + origin; the grid 31 rows with
    # its overshoot, and a date above that is not counted.
    shot = capture(300, 120, [(15, 40, 60, 30), (110, 41, 40, 30),
                              (20, 12, 40, 5)])
    measured = clock_checks.measure(shot, frame, (5, 20))
    self.assertEqual(measured['digits'], (40, 69))
    self.assertEqual(measured['grid'], (41, 70))
    self.assertEqual(measured['expected_top'], 40)
    self.assertTrue(clock_checks.equal_heights(measured, 30))
    self.assertTrue(clock_checks.placed(measured, 30))
    shot = capture(300, 120, [(15, 40, 60, 30), (110, 50, 40, 21)])
    self.assertFalse(clock_checks.equal_heights(
        clock_checks.measure(shot, frame, (5, 20)), 30))
    self.assertFalse(clock_checks.equal_heights(
        {'digits': None, 'grid': (1, 2)}, 30))
    self.assertEqual(clock_checks.tolerance(120), 6)
    self.assertFalse(clock_checks.placed(None, 30))
    self.assertEqual(clock_checks.device(256.5), 257)
    self.assertEqual(clock_checks.device(1123.5), 1124)

  def test_the_calendar_file_has_one_event_a_day(self):
    text = clock_checks.calendar_text(2026, 3, (3, 10))
    self.assertIn('DTSTART;VALUE=DATE:20260303\r\n', text)
    self.assertIn('DTSTART;VALUE=DATE:20260310\r\n', text)
    self.assertEqual(text.count('BEGIN:VEVENT'), 2)
    self.assertTrue(text.startswith('BEGIN:VCALENDAR'))

  def test_the_wrapper_adds_trace_and_keeps_the_comm(self):
    script = clock_checks.wrapper('/a b/shingle-clock', '/tmp/x.log',
                                  ('--at', '2026-01-01T00:00'))
    self.assertTrue(script.startswith('#!/bin/sh\nexec '))
    self.assertIn("'/a b/shingle-clock' --trace --at 2026-01-01T00:00", script)
    self.assertIn('>>/tmp/x.log 2>&1', script)

  def test_children_are_matched_by_parent_and_comm(self):
    with tempfile.TemporaryDirectory() as proc:
      for pid, comm, parent in ((10, 'shingle-clock', 5),
                                (11, 'shingle-clock', 6),
                                (12, 'wl_probe', 5), (13, 'a) b', 5)):
        os.makedirs(os.path.join(proc, str(pid)))
        with open(os.path.join(proc, str(pid), 'stat'), 'w') as file:
          file.write(f'{pid} ({comm}) S {parent} 1 1 0\n')
      os.makedirs(os.path.join(proc, 'self'))
      self.assertEqual(
          clock_checks.children_named(5, 'shingle-clock', proc), [10])
      self.assertEqual(clock_checks.children_named(5, 'a) b', proc), [13])

  def test_the_quiet_window_stays_inside_a_minute(self):
    for second in range(60):
      wait = clock_checks.wait_for_quiet_window(second, 20)
      start = (second + wait) % 60
      self.assertGreaterEqual(start, 3, second)
      self.assertLessEqual(start + 20, 57, second)
      self.assertLess(wait, 61)

  def test_draws_and_surfaces_are_picked_from_the_trace(self):
    events = clock_checks.trace_events(
        'shingle-clock: digits Fira Mono\n'
        '{"event": "surface", "output": "HEADLESS-1"}\n'
        '{"event": "draw", "reason": "start"}\n'
        '{"event": "draw", "reason": "time"}\n')
    self.assertEqual([event['reason']
                      for event in clock_checks.draws(events)],
                     ['start', 'time'])
    self.assertEqual(len(clock_checks.surfaces(events)), 1)

class WindowModeTest(unittest.TestCase):
  """The window group's helpers."""

  def test_tiles_side_by_side(self):
    left = {'x': 0, 'y': 0, 'width': 640, 'height': 720}
    right = {'x': 640, 'y': 0, 'width': 640, 'height': 720}
    self.assertTrue(clock_checks.side_by_side(left, right))
    self.assertTrue(clock_checks.side_by_side(right, left))
    self.assertFalse(clock_checks.side_by_side(left, dict(right, x=600)))
    self.assertFalse(clock_checks.side_by_side(left, dict(right, y=10)))

  def test_fitted_layouts(self):
    frame = {'fit': [0.5, 0.0, 300.0], 'size': [400, 700],
             'content': [800, 200]}
    self.assertTrue(clock_checks.fitted_inside(frame, 0.0))
    # Too large for its window.
    self.assertFalse(clock_checks.fitted_inside(
        dict(frame, fit=[0.6, 0.0, 300.0]), 0.0))
    # Smaller than it could be: touches no side.
    self.assertFalse(clock_checks.fitted_inside(
        dict(frame, fit=[0.4, 40.0, 300.0]), 0.0))
    # With 10 % padding the layout keeps 40 pixels from the sides.
    padded = {'fit': [0.4, 40.0, 310.0], 'size': [400, 700],
              'content': [800, 200]}
    self.assertTrue(clock_checks.fitted_inside(padded, 0.1))
    self.assertFalse(clock_checks.fitted_inside(padded, 0.12))
    self.assertEqual(clock_checks.border(padded, 0.1), 40.0)

  def test_the_background_colour(self):
    self.assertTrue(clock_checks.purple(51, 0, 51))
    self.assertFalse(clock_checks.purple(20, 230, 20))
    self.assertFalse(clock_checks.purple(26, 26, 26))

class NavigationHelpersTest(unittest.TestCase):
  """The navigation checks' helpers."""

  def test_months_shift_across_years(self):
    self.assertEqual(clock_checks.shifted_month(2026, 11, 2), [2027, 1])
    self.assertEqual(clock_checks.shifted_month(2026, 11, -10), [2026, 1])
    self.assertEqual(clock_checks.shifted_month(2026, 1, -1), [2025, 12])

  def test_targets_map_to_output_points(self):
    frame = {'targets': [
        {'target': 'Next', 'rect': [100.0, 20.0, 10.0, 6.0]},
        {'target': 'Month(3)', 'rect': [0.0, 0.0, 4.0, 4.0]}]}
    self.assertEqual(clock_checks.target_centre(frame, 'Next', (640, 0)),
                     (745, 23))
    self.assertEqual(clock_checks.target_centre(frame, 'Month(3)', (0, 0)),
                     (2, 2))
    self.assertIsNone(clock_checks.target_centre(frame, 'Header', (0, 0)))
    self.assertIsNone(clock_checks.target_centre({'targets': None}, 'Next',
                                                 (0, 0)))

  def test_cursor_shapes_come_from_wayland_debug(self):
    debug = ('[1.0][rs] -> wp_cursor_shape_device_v1@12.set_shape(7, 1)\n'
             '[1.1][rs] -> wl_surface@3.commit()\n'
             '[1.2][rs] -> wp_cursor_shape_device_v1#12.set_shape(7, 4)\n')
    self.assertEqual(clock_checks.cursor_shapes(debug), [1, 4])
    self.assertEqual(clock_checks.cursor_shapes(''), [])

class StyleTest(unittest.TestCase):
  """The padding and colour checks' helpers."""

  def test_layout_boxes_map_through_the_fit(self):
    frame = {'fit': [2.0, 100.0, 50.0]}
    self.assertEqual(
        clock_checks.drawn_rect(frame, (640, 0), 10, 20, 30, 25),
        {'x': 760, 'y': 90, 'width': 40, 'height': 10})

  def test_white_is_the_calendar(self):
    self.assertTrue(clock_checks.white(230, 230, 230))
    self.assertFalse(clock_checks.white(20, 230, 20))
    self.assertFalse(clock_checks.white(51, 0, 51))

if __name__ == '__main__':
  unittest.main()
