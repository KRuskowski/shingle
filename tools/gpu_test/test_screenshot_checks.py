"""Tests of screenshot_checks.py's pure helpers."""

import json
import os
import struct
import tempfile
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

class FakeCompositor:
  """Takes STIPC calls and appends what the tool would print to a log."""

  def __init__(self, log, answers):
    self.log = log
    self.answers = answers
    self.calls = []

  def call(self, method, data=None):
    """Records the call and writes the next answer, if any, as the tool's
    trace line."""
    self.calls.append((method, data))
    if self.answers:
      with open(self.log, 'a') as file:
        file.write(json.dumps(self.answers.pop(0)) + '\n')
    return {}

class ShotWaitTest(unittest.TestCase):

  def test_a_wait_after_an_input_ignores_states_from_before_it(self):
    # The trace already holds a state in window mode while choosing, from
    # before the choice; after the toolbar's Window button is clicked, the
    # wait for choosing in window mode must not return that old state.
    with tempfile.TemporaryDirectory() as directory:
      log = os.path.join(directory, 'shot.log')
      old = {'event': 'state', 'phase': 'select', 'mode': 'window',
             'id': 'old'}
      chosen = {'event': 'state', 'phase': 'annotate', 'mode': 'window',
                'id': 'chosen'}
      with open(log, 'w') as file:
        file.write(json.dumps(old) + '\n' + json.dumps(chosen) + '\n')
      new = {'event': 'state', 'phase': 'select', 'mode': 'window',
             'id': 'new'}
      # The first call prints nothing yet, as a tool that lags behind.
      compositor = FakeCompositor(log, [])
      shot = screenshot_checks.Shot(compositor, '/bin/false', directory,
                                    log=log)

      def choosing(state):
        return state['phase'] == 'select' and state['mode'] == 'window'
      self.assertEqual(shot.state(choosing, timeout=0.1)['id'], 'old')
      shot.click((5, 5))
      self.assertIsNone(shot.state(choosing, timeout=0.1))
      # The tool's answer to the next input is seen.
      compositor.answers.append(new)
      shot.move((6, 6))
      self.assertEqual(shot.state(choosing, timeout=0.5)['id'], 'new')
      self.assertEqual(len(compositor.calls), 4)

if __name__ == '__main__':
  unittest.main()
