"""Tests for expo_checks.py's frame measures; nothing here starts a
process."""

import unittest

import numpy

import expo_checks

BLUE = (0, 0, 255)
DIM = (0, 0, 188)
MAGENTA = (255, 0, 255)
WHITE = (230, 230, 230)
WIDTH, HEIGHT = expo_checks.OUTPUT

def canvas(colour=MAGENTA):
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
  return expo_checks.measure(info, WIDTH, HEIGHT, pixels.tobytes())

def open_expo(shift=0, slant=False, border=False):
  """Expo's two cells moved right by `shift`, with a slanted left edge
  if `slant` and a light border if `border`."""
  pixels = canvas()
  for index, (left, top, right, bottom) in enumerate(expo_checks.FLAT_CELLS):
    left, right = left + shift, right + shift
    fill(pixels, (left, top, right, bottom), BLUE if index == 0 else DIM)
    if border:
      fill(pixels, (left, top, right, top + 1), WHITE)
    if slant:
      # The top half's left edge two pixels further in.
      fill(pixels, (left, top, left + 1, (top + bottom) // 2), MAGENTA)
  return pixels

def frames(boxes_shifts, slant_every=2, start=1.0):
  """Open Expo frames a sixtieth of a second apart."""
  return [frame(open_expo(shift, slant=index % slant_every == 0),
                number=index, at=start + index / 60)
          for index, shift in enumerate(boxes_shifts)]

class MeasureTest(unittest.TestCase):
  """What a frame is reduced to."""

  def test_cells_their_boxes_and_slants(self):
    measured = frame(open_expo())
    self.assertTrue(measured['expo'])
    self.assertEqual(measured['light'], 0)
    self.assertEqual([cell['box'] for cell in measured['cells']],
                     list(expo_checks.FLAT_CELLS))
    self.assertEqual([cell['slant'] for cell in measured['cells']], [0, 0])
    self.assertEqual(measured['brightness'], [255, 188])
    self.assertEqual(frame(open_expo(slant=True))['cells'][0]['slant'], 2)

  def test_a_border_is_light_and_the_flat_workspace_is_blue(self):
    self.assertGreater(frame(open_expo(border=True))['light'], 0)
    flat = frame(canvas(BLUE))
    self.assertFalse(flat['expo'])
    self.assertEqual(flat['blue'], 1.0)
    # The box around the pointer is left out.
    pixels = canvas(BLUE)
    x, y = expo_checks.POINTER
    fill(pixels, (x - 5, y - 5, x + 5, y + 5), WHITE)
    self.assertEqual(frame(pixels)['light'], 0)

class PhaseTest(unittest.TestCase):
  """The zoom's start and end and the open Expo."""

  def test_the_zoom_starts_upright_from_the_whole_output(self):
    start = canvas()
    fill(start, (0, 0, WIDTH // 2 - 3, HEIGHT - 2), BLUE)
    self.assertIsNone(expo_checks.zoom_start([frame(canvas(BLUE)),
                                              frame(start)]))
    shrunk = canvas()
    fill(shrunk, (30, 20, WIDTH // 2 - 30, HEIGHT - 20), BLUE)
    self.assertIsNotNone(expo_checks.zoom_start([frame(shrunk)]))
    self.assertEqual(expo_checks.zoom_start([frame(canvas(BLUE))]),
                     'no Expo frame')

  def test_floating_cells_pass_and_static_or_jumping_ones_fail(self):
    good = frames([0, 0, 1, 1, 2, 2, 1, 1, 0])
    self.assertIsNone(expo_checks.floating(good))
    static = frames([0] * 9, slant_every=1)
    self.assertIn('does not move', expo_checks.floating(static))
    jumping = frames([0, 3, 0, 3])
    self.assertIn('jumps by 3', expo_checks.floating(jumping))
    far = frames([20, 20])
    self.assertIn('away from', expo_checks.floating(far))
    upright = [frame(open_expo(shift), number=index)
               for index, shift in enumerate([0, 1, 0])]
    self.assertIn('never slants', expo_checks.floating(upright))
    bordered = [frame(open_expo(border=True))] * 2
    self.assertIn('light pixels', expo_checks.floating(bordered))

  def test_the_zoom_ends_flat(self):
    flat = frame(canvas(BLUE), number=10, at=3.0)
    landing = canvas()
    fill(landing, (0, 0, WIDTH // 2 - 2, HEIGHT - 2), BLUE)
    expo = [frame(landing, number=index, at=2.0 + index / 60)
            for index in range(5)]
    self.assertIsNone(expo_checks.zoom_end(expo + [flat]))
    slanted = [frame(open_expo(slant=True), number=index, at=2.0)
               for index in range(5)]
    self.assertIn('slant', expo_checks.zoom_end(slanted + [flat]))
    self.assertIsNotNone(expo_checks.zoom_end(expo))

  def test_frame_rate(self):
    self.assertAlmostEqual(expo_checks.frame_rate(frames([0] * 61)), 60.0)
    self.assertEqual(expo_checks.frame_rate([]), 0.0)

if __name__ == '__main__':
  unittest.main()
