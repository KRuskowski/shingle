"""Tests for drag_effects_checks.py's frame measures; nothing here starts
a process."""

import unittest

import numpy

import drag_effects_checks as drag

WIDTH, HEIGHT = drag.OUTPUT
BLUE = (0, 0, 255)
RED = (255, 0, 0)
MAGENTA = (255, 0, 255)
WHITE = (255, 255, 255)

def canvas(colour=BLUE):
  """An output-sized frame of one colour."""
  pixels = numpy.zeros((HEIGHT, WIDTH, 3), dtype=numpy.uint8)
  pixels[...] = colour
  return pixels

def fill(pixels, box, colour):
  """Paints the inclusive (left, top, right, bottom) `box`."""
  left, top, right, bottom = box
  pixels[top:bottom + 1, left:right + 1] = colour

def frame(pixels, number=0, at=1.0):
  """`measure` of `pixels` with a recorder's header."""
  info = {'frame': str(number), 'time': f'{at:.6f}'}
  return drag.measure(info, WIDTH, HEIGHT, pixels.tobytes())

def outlined(left, number=0):
  """A frame with a magenta outline whose left edge is at `left`."""
  pixels = canvas()
  fill(pixels, (left, 10, left + 99, 12), MAGENTA)
  fill(pixels, (left, 10, left + 2, 200), MAGENTA)
  return frame(pixels, number=number, at=1.0 + number / 60)

class MeasureTest(unittest.TestCase):
  """What a frame is reduced to."""

  def test_the_red_quadrant_and_the_outline(self):
    pixels = canvas()
    fill(pixels, (100, 50, 249, 199), RED)
    fill(pixels, (400, 20, 600, 22), MAGENTA)
    measured = frame(pixels, number=3, at=2.5)
    self.assertEqual(measured['red'], (100, 50, 249, 199))
    self.assertEqual(measured['magenta'], (400, 20, 600, 22))
    self.assertEqual((measured['number'], measured['time']), (3, 2.5))
    self.assertIsNone(frame(canvas())['red'])

  def test_a_few_stray_pixels_are_no_box(self):
    pixels = canvas(WHITE)
    fill(pixels, (5, 5, 6, 6), RED)
    self.assertIsNone(frame(pixels)['red'])

  def test_the_scale_comes_from_the_quadrant(self):
    pixels = canvas()
    fill(pixels, (0, 0, 91, 50), RED)
    self.assertAlmostEqual(
        drag.red_scale(frame(pixels), (0, 0, 200, 100)), 0.92)
    self.assertIsNone(drag.red_scale(frame(canvas()), (0, 0, 200, 100)))
    self.assertIsNone(drag.red_scale(None, (0, 0, 200, 100)))

class GeometryTest(unittest.TestCase):
  """Where the outline rests."""

  def test_the_outline_is_the_half_inset(self):
    self.assertEqual(drag.outline_box((320, 0, 320, 540), 'right'),
                     (486, 6, 633, 533))
    self.assertEqual(drag.outline_box((0, 0, 320, 540), 'left'),
                     (6, 6, 153, 533))

  def test_near(self):
    self.assertTrue(drag.near((1, 2, 3, 4), (2, 2, 3, 5), 1))
    self.assertFalse(drag.near((1, 2, 3, 4), (4, 2, 3, 4), 2))
    self.assertFalse(drag.near(None, (1, 2, 3, 4), 2))

class GlideTest(unittest.TestCase):
  """A gliding outline against a jumping one."""

  def test_frames_in_between_glide(self):
    frames = [outlined(left, index) for index, left
              in enumerate((100, 100, 180, 250, 290, 300, 300))]
    problem, between = drag.glide(frames, (100, 0, 0, 0), (300, 0, 0, 0))
    self.assertIsNone(problem)
    self.assertEqual(len(between), 3)

  def test_a_jump_is_no_glide(self):
    frames = [outlined(left, index)
              for index, left in enumerate((100, 100, 300, 300))]
    problem, _ = drag.glide(frames, (100, 0, 0, 0), (300, 0, 0, 0))
    self.assertIn('0 frames between', problem)
    self.assertIn('a step of 200', problem)

  def test_quiet(self):
    self.assertTrue(drag.quiet([]))
    self.assertTrue(drag.quiet([{}, {}]))
    self.assertFalse(drag.quiet([{}, {}, {}]))

if __name__ == '__main__':
  unittest.main()
