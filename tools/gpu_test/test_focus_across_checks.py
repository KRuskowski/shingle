"""Tests for focus_across_checks.py's helpers; nothing here starts a
process."""

import unittest

import focus_across_checks

class FakeShot:
  """A capture whose pixels are given by a function of (x, y)."""

  def __init__(self, pixel):
    self.pixel = pixel

class HelperTest(unittest.TestCase):
  """The ini, the turn count and the outline's levels."""

  def test_the_ini_turns_the_extras_off_only_when_asked(self):
    text = focus_across_checks.ini()
    self.assertNotIn('focus_across_outputs', text)
    self.assertIn('focus_highlight_pulse_duration = 3000', text)
    self.assertIn('[output:HEADLESS-3]', text)
    self.assertIn('focus_highlight_duration = 3000', text)
    self.assertNotIn('focus_highlight_style', text)
    outline = focus_across_checks.ini(outline=True)
    self.assertIn('focus_highlight_style = outline', outline)
    self.assertIn('focus_highlight_rest_alpha = 0.25', outline)
    off = focus_across_checks.ini(across=False, highlight=False)
    self.assertIn('focus_across_outputs = false', off)
    self.assertIn('focus_highlight = false', off)

  def test_render_turns_are_counted_between_two_times(self):
    log = '\n'.join([
        'shingle: turn render 1.0 ms at 10.500000: tiles 0.1, draw 0.9',
        'shingle: turn process 0.2 ms at 10.600000: input 0.2',
        'shingle: turn render 1.1 ms at 11.000000 after 3.0 ms idle: '
        'draw 1.1',
        'shingle: turn render 1.2 ms at 12.000000: draw 1.2',
        'unrelated line',
    ])
    self.assertEqual(focus_across_checks.render_turns(log, 10.0, 12.0), 2)
    self.assertEqual(focus_across_checks.render_turns(log, 12.0, 13.0), 1)
    self.assertEqual(focus_across_checks.render_turns(log, 0.0, 1.0), 0)

  def test_the_outline_is_read_in_the_outputs_own_pixels(self):
    geometry = {'x': 20, 'y': 20, 'width': 400, 'height': 300}
    self.assertEqual(focus_across_checks.outline_rows(geometry, 1),
                     ((120, 20), (120, 30)))
    self.assertEqual(focus_across_checks.outline_rows(geometry, 2),
                     ((240, 40), (240, 60)))

  def test_levels_tell_rest_pulse_and_none_apart(self):
    geometry = {'x': 0, 'y': 0, 'width': 400, 'height': 300}
    shot = FakeShot(lambda x, y: (255, 137 if y == 0 else 0, 0))
    level = focus_across_checks.outline_level(shot, geometry, 1)
    self.assertEqual(level, (137, 0))
    self.assertTrue(focus_across_checks.at_rest(level))
    self.assertFalse(focus_across_checks.at_rest((218, 0)))
    self.assertTrue(focus_across_checks.plain((0, 0)))
    self.assertFalse(focus_across_checks.plain((137, 0)))
    self.assertIsNone(focus_across_checks.outline_level(None, geometry, 1))
    self.assertFalse(focus_across_checks.at_rest(None))

class PopTest(unittest.TestCase):
  """The pop's measure on drawn captures."""

  GEOMETRY = {'x': 100, 'y': 100, 'width': 200, 'height': 100}

  def shot(self, grow=0, tilt=0, glow=0):
    """A window of GEOMETRY grown by `grow` pixels on each side, its top
    edge `tilt` pixels lower at the left, with `glow` grey columns to
    its left."""
    left = 100 - grow
    right = 300 + grow

    def pixel(x, y):
      top = 100 - grow + (tilt if x < 200 else 0)
      if left <= x < right and top <= y < 200 + grow:
        return (255, 0, 0)
      if left - glow <= x < left and 100 <= y < 200:
        return (60, 60, 60)
      return (0, 0, 0)

    class Shot:
      width, height = 400, 300

    shot = Shot()
    shot.pixel = pixel
    return shot

  def test_a_flat_window_is_not_popped(self):
    measure = focus_across_checks.pop_measure(self.shot(), self.GEOMETRY)
    self.assertEqual(measure, {'width': 200, 'left_top': 100,
                               'right_top': 100, 'glow': 0})
    self.assertFalse(focus_across_checks.popped(measure, self.GEOMETRY))

  def test_grown_tilted_and_glowing_is_popped(self):
    measure = focus_across_checks.pop_measure(
        self.shot(grow=3, tilt=4, glow=5), self.GEOMETRY)
    self.assertEqual(measure['width'], 206)
    self.assertEqual(measure['left_top'] - measure['right_top'], 4)
    self.assertEqual(measure['glow'], 5)
    self.assertTrue(focus_across_checks.popped(measure, self.GEOMETRY))
    self.assertFalse(focus_across_checks.popped(
        focus_across_checks.pop_measure(self.shot(grow=3, glow=5),
                                        self.GEOMETRY), self.GEOMETRY))
    self.assertIsNone(focus_across_checks.pop_measure(None, self.GEOMETRY))

if __name__ == '__main__':
  unittest.main()
