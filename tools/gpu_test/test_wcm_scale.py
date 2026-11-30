"""Tests for tools/gpu_test/wcm_scale.py."""

import struct
import unittest
import zlib

import wcm_scale

def blank(width, height):
  """A black RGB image."""
  return bytearray(width * height * 3)

def paint(pixels, width, x0, y0, x1, y1):
  """Fills a white rectangle."""
  for y in range(y0, y1):
    for x in range(x0, x1):
      offset = (y * width + x) * 3
      pixels[offset:offset + 3] = b'\xff\xff\xff'

def sidebar(scale, icon_place):
  """A sidebar of 4 rows 34 logical pixels apart at `scale`, its icons
  at `icon_place` times their place and size."""
  width, height = int(220 * scale), int(160 * scale)
  pixels = blank(width, height)
  for row in range(4):
    middle = (20 + 34 * row) * scale
    size = 16 * scale * icon_place
    x = 24 * scale * icon_place
    y = middle * icon_place - size / 2
    paint(pixels, width, int(x), int(y), int(x + size), int(y + size))
    paint(pixels, width, int(52 * scale), int(middle - 5 * scale),
          int(100 * scale), int(middle + 5 * scale))
  return wcm_scale.Image(width, height, bytes(pixels))

def png(image, filtered):
  """`image` as a PNG, its rows filtered with Sub when `filtered`."""
  rows = b''
  for y in range(image.height):
    line = image.pixels[y * image.width * 3:(y + 1) * image.width * 3]
    if filtered:
      sub = bytes((line[i] - (line[i - 3] if i >= 3 else 0)) & 255
                  for i in range(len(line)))
      rows += b'\x01' + sub
    else:
      rows += b'\x00' + line

  def chunk(kind, body):
    return (struct.pack('>I', len(body)) + kind + body
            + struct.pack('>I', zlib.crc32(kind + body) & 0xffffffff))
  header = struct.pack('>IIBBBBB', image.width, image.height, 8, 2, 0, 0, 0)
  return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', header)
          + chunk(b'IDAT', zlib.compress(rows)) + chunk(b'IEND', b''))

class AlignedTest(unittest.TestCase):
  """Icons are found beside their labels, or not."""

  def test_placed_icons_pair_with_their_labels(self):
    for scale in (1, 1.25, 1.5, 1.75, 2):
      image = sidebar(scale, 1)
      ok, evidence = wcm_scale.aligned(image, 0, 0, image.height, scale, 4)
      self.assertTrue(ok, f'{scale}: {evidence}')

  def test_icons_at_two_thirds_do_not(self):
    image = sidebar(1.5, 1 / 1.5)
    ok, evidence = wcm_scale.aligned(image, 0, 0, image.height, 1.5, 4)
    self.assertFalse(ok, evidence)

  def test_png_rows_are_unfiltered(self):
    image = sidebar(1.5, 1)
    for filtered in (False, True):
      read = wcm_scale.read_png(png(image, filtered))
      self.assertEqual((read.width, read.height), (image.width, image.height))
      self.assertEqual(read.pixels, image.pixels)
    with self.assertRaises(ValueError):
      wcm_scale.read_png(b'GIF89a')

if __name__ == '__main__':
  unittest.main()
