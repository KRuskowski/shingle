"""Tests of screenshot_checks.py's pure helpers."""

import struct
import unittest
import zlib

import screenshot_checks

def png(width, height, rows, kind=6):
  """A PNG of `rows`, each (filter, bytes)."""
  def chunk(name, data):
    return (struct.pack('>I', len(data)) + name + data
            + struct.pack('>I', zlib.crc32(name + data) & 0xffffffff))
  raw = b''.join(bytes([filter_type]) + line for filter_type, line in rows)
  return (b'\x89PNG\r\n\x1a\n'
          + chunk(b'IHDR', struct.pack('>IIBBBBB', width, height, 8, kind,
                                       0, 0, 0))
          + chunk(b'IDAT', zlib.compress(raw)) + chunk(b'IEND', b''))

class ScreenshotChecksTest(unittest.TestCase):

  def test_png_rows_are_unfiltered(self):
    # Two RGBA pixels a row: plain, then Sub, Up, Average and Paeth.
    first = bytes([10, 20, 30, 255, 40, 50, 60, 255])
    rows = [(0, first),
            (1, bytes([10, 20, 30, 255, 30, 30, 30, 0])),
            (2, bytes([1, 1, 1, 0, 1, 1, 1, 0])),
            (3, bytes([6, 11, 16, 128, 0, 0, 0, 0])),
            (4, bytes([0, 0, 0, 0, 0, 0, 0, 0]))]
    width, height, rgb = screenshot_checks.decode_png(png(2, 5, rows))
    self.assertEqual((width, height), (2, 5))
    pixels = [tuple(rgb[index:index + 3]) for index in range(0, len(rgb), 3)]
    self.assertEqual(pixels[:2], [(10, 20, 30), (40, 50, 60)])
    self.assertEqual(pixels[2:4], [(10, 20, 30), (40, 50, 60)])
    self.assertEqual(pixels[4:6], [(11, 21, 31), (41, 51, 61)])
    # Average: half of the row above plus the bytes.
    self.assertEqual(pixels[6], (11, 21, 31))
    # Paeth of zeros repeats the nearest neighbour.
    self.assertEqual(pixels[8], (11, 21, 31))
    rgb_png = png(1, 1, [(0, bytes([1, 2, 3]))], kind=2)
    self.assertEqual(screenshot_checks.decode_png(rgb_png),
                     (1, 1, b'\x01\x02\x03'))
    self.assertIsNone(screenshot_checks.decode_png(b'not a png'))

  def test_trace_lines_are_parsed(self):
    text = 'noise\n{"event": "shown", "ms": 3}\n{broken\n[1]\n'
    self.assertEqual(screenshot_checks.trace_events(text),
                     [{'event': 'shown', 'ms': 3}])

  def test_pixels_and_states_are_judged(self):
    self.assertTrue(screenshot_checks.is_yellow((250, 204, 38)))
    self.assertFalse(screenshot_checks.is_yellow((255, 255, 255)))
    self.assertTrue(screenshot_checks.near((1, 2, 3), (3, 2, 1)))
    self.assertFalse(screenshot_checks.near((1, 2, 3), None))
    state = {'selection': {'rect': {'x': 1, 'y': 2, 'width': 3,
                                    'height': 4}},
             'annotations': [{'kind': 'box'}]}
    self.assertEqual(screenshot_checks.selected(state), (1, 2, 3, 4))
    self.assertIsNone(screenshot_checks.selected({'selection': None}))
    self.assertEqual(screenshot_checks.kinds(state), ['box'])
    self.assertTrue(screenshot_checks.gone(2 ** 22 + 12345))

if __name__ == '__main__':
  unittest.main()
