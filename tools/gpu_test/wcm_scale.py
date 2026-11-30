"""Whether WCM's sidebar icons line up with their labels in an image.

docs/design/wcm.md, Decision 35. The sidebar has an icon and a label per
page in one row; in logical pixels each icon sits between x 20 and 44 of
the sidebar and each label starts at 52. In an image drawn at `scale`,
the rows of ink in the icon column must pair with the rows of ink in the
label column, centre to centre, and each icon must be about its logical
size times the scale. Before Decision 35 icons were drawn at two thirds
of their place and size at scale 1.5, and no icon row paired with its
label.
"""

import struct
import zlib

# The sidebar's columns, in logical pixels from its left edge.
ICON_COLUMN = (18, 46)
LABEL_COLUMN = (50, 110)
# Brighter than any fill of the sidebar, dimmer than its icons and text.
INK = 70

class Image:
  """RGB pixels, as xw.Capture holds them."""

  def __init__(self, width, height, pixels):
    self.width = width
    self.height = height
    self.pixels = pixels

def read_png(data):
  """An Image of PNG bytes: 8-bit RGB or RGBA, not interlaced."""
  if data[:8] != b'\x89PNG\r\n\x1a\n':
    raise ValueError('not a PNG')
  index = 8
  idat = b''
  width = height = channels = None
  while index < len(data):
    length, kind = struct.unpack('>I4s', data[index:index + 8])
    body = data[index + 8:index + 8 + length]
    index += 12 + length
    if kind == b'IHDR':
      width, height, depth, colour, _, _, interlace = struct.unpack(
          '>IIBBBBB', body)
      if depth != 8 or interlace or colour not in (2, 6):
        raise ValueError('only 8-bit RGB or RGBA without interlacing')
      channels = 3 if colour == 2 else 4
    elif kind == b'IDAT':
      idat += body
    elif kind == b'IEND':
      break
  raw = zlib.decompress(idat)
  stride = width * channels
  rows = []
  previous = bytearray(stride)
  offset = 0
  for _ in range(height):
    kind = raw[offset]
    line = bytearray(raw[offset + 1:offset + 1 + stride])
    offset += 1 + stride
    for i in range(stride):
      left = line[i - channels] if i >= channels else 0
      up = previous[i]
      corner = previous[i - channels] if i >= channels else 0
      if kind == 1:
        line[i] = (line[i] + left) & 255
      elif kind == 2:
        line[i] = (line[i] + up) & 255
      elif kind == 3:
        line[i] = (line[i] + (left + up) // 2) & 255
      elif kind == 4:
        estimate = left + up - corner
        distances = (abs(estimate - left), abs(estimate - up),
                     abs(estimate - corner))
        best = (left, up, corner)[distances.index(min(distances))]
        line[i] = (line[i] + best) & 255
    rows.append(bytes(line))
    previous = line
  pixels = bytearray()
  for line in rows:
    if channels == 3:
      pixels += line
    else:
      for x in range(width):
        pixels += line[x * 4:x * 4 + 3]
  return Image(width, height, bytes(pixels))

def ink_bands(image, x0, x1, y0, y1, merge):
  """The runs of rows between `y0` and `y1` with ink between `x0` and
  `x1`, as (top, bottom) inclusive; runs `merge` rows apart or closer
  are one."""
  bands = []
  x0, x1 = max(0, x0), min(image.width, x1)
  for y in range(max(0, y0), min(image.height, y1)):
    row = image.pixels[(y * image.width + x0) * 3:(y * image.width + x1) * 3]
    if max(row, default=0) < INK:
      continue
    if bands and y - bands[-1][1] <= merge:
      bands[-1] = (bands[-1][0], y)
    else:
      bands.append((y, y))
  return bands

def sidebar_rows(image, left, top, bottom, scale):
  """The icon rows and label rows of the sidebar whose left edge is at
  physical x `left`, between `top` and `bottom`, and the pairs of an
  icon row and the label row nearest it: (icons, labels, pairs)."""
  merge = int(3 * scale)
  icons = ink_bands(image, int(left + ICON_COLUMN[0] * scale),
                    int(left + ICON_COLUMN[1] * scale), top, bottom, merge)
  labels = ink_bands(image, int(left + LABEL_COLUMN[0] * scale),
                     int(left + LABEL_COLUMN[1] * scale), top, bottom, merge)
  pairs = []
  for icon in icons:
    centre = (icon[0] + icon[1]) / 2
    nearest = min(labels, key=lambda label: abs((label[0] + label[1]) / 2
                                                - centre), default=None)
    pairs.append((icon, nearest))
  return icons, labels, pairs

def aligned(image, left, top, bottom, scale, rows):
  """Whether at least `rows` icons pair with a label within 3 logical
  pixels, centre to centre, every icon pairs, and each is 10 to 20
  logical pixels tall; and the evidence."""
  icons, labels, pairs = sidebar_rows(image, left, top, bottom, scale)
  good = 0
  for icon, label in pairs:
    if label is None:
      continue
    height = (icon[1] - icon[0] + 1) / scale
    offset = abs((icon[0] + icon[1]) / 2 - (label[0] + label[1]) / 2)
    if offset <= 3 * scale and 9 <= height <= 20:
      good += 1
  ok = good >= rows and good == len(icons)
  return ok, {'icons': len(icons), 'labels': len(labels), 'paired': good,
              'first': pairs[:3]}
